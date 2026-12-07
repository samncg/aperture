//! Signing in with Discord (OAuth2), and the sessions that follow.
//!
//! Sessions live in memory, so a restart signs everyone out. The cookie holds
//! a random token; only its SHA-256 hash is kept here.

use std::collections::HashMap;
use std::sync::Mutex;

use axum::extract::{FromRequestParts, Query, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tracing::warn;

use super::{ApiError, Dash};
use crate::util;

const SESSION_COOKIE: &str = "aperture_session";
const STATE_COOKIE: &str = "aperture_state";
/// Discord access tokens last a week; sessions end with them.
const SESSION_SECS: i64 = 7 * 24 * 60 * 60;
const MAX_SESSIONS: usize = 10_000;
/// The shortest gap between two server list refreshes for one session.
const REFRESH_COOLDOWN_SECS: i64 = 10;
const API: &str = "https://discord.com/api/v10";

#[derive(Debug, Clone, Deserialize)]
pub struct DiscordUser {
    pub id: String,
    pub username: String,
    pub global_name: Option<String>,
    pub avatar: Option<String>,
}

impl DiscordUser {
    pub fn display_name(&self) -> &str {
        self.global_name.as_deref().unwrap_or(&self.username)
    }
}

/// A server from the member's own server list.
#[derive(Debug, Clone, Deserialize)]
pub struct OAuthGuild {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    #[serde(default)]
    pub owner: bool,
    /// Their permissions as a decimal string.
    #[serde(default)]
    pub permissions: String,
}

impl OAuthGuild {
    /// Whether the member can manage this server: owner, Administrator or Manage Server.
    pub fn manageable(&self) -> bool {
        const ADMINISTRATOR: u64 = 1 << 3;
        const MANAGE_GUILD: u64 = 1 << 5;
        let bits = self.permissions.parse::<u64>().unwrap_or(0);
        self.owner || bits & (ADMINISTRATOR | MANAGE_GUILD) != 0
    }
}

#[derive(Clone)]
pub struct Session {
    pub user: DiscordUser,
    pub guilds: Vec<OAuthGuild>,
    access_token: String,
    expires_at: i64,
    guilds_at: i64,
}

#[derive(Default)]
pub struct Sessions(Mutex<HashMap<String, Session>>);

impl Sessions {
    fn insert(&self, key: String, session: Session) {
        let mut sessions = self.0.lock().unwrap();
        let now = util::now();
        sessions.retain(|_, s| s.expires_at > now);
        if sessions.len() >= MAX_SESSIONS
            && let Some(oldest) = sessions
                .iter()
                .min_by_key(|(_, s)| s.expires_at)
                .map(|(k, _)| k.clone())
        {
            sessions.remove(&oldest);
        }
        sessions.insert(key, session);
    }

    fn get(&self, key: &str) -> Option<Session> {
        let mut sessions = self.0.lock().unwrap();
        match sessions.get(key) {
            Some(s) if s.expires_at > util::now() => Some(s.clone()),
            Some(_) => {
                sessions.remove(key);
                None
            }
            None => None,
        }
    }

    fn remove(&self, key: &str) {
        self.0.lock().unwrap().remove(key);
    }

    fn set_guilds(&self, key: &str, guilds: Vec<OAuthGuild>) {
        if let Some(s) = self.0.lock().unwrap().get_mut(key) {
            s.guilds = guilds;
            s.guilds_at = util::now();
        }
    }
}

/// The signed-in member, for handlers that need one.
pub struct Auth {
    key: String,
    pub session: Session,
}

impl Auth {
    pub fn user_id(&self) -> u64 {
        self.session.user.id.parse().unwrap_or(0)
    }
}

impl FromRequestParts<Dash> for Auth {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, dash: &Dash) -> Result<Self, ApiError> {
        let signed_out = || ApiError::new(StatusCode::UNAUTHORIZED, "Sign in to continue.");
        let token = cookie(&parts.headers, SESSION_COOKIE).ok_or_else(signed_out)?;
        let key = hash(token);
        let session = dash.sessions.get(&key).ok_or_else(signed_out)?;
        Ok(Self { key, session })
    }
}

fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v)
        .filter(|v| !v.is_empty())
}

fn set_cookie(dash: &Dash, name: &str, value: &str, max_age: i64) -> HeaderValue {
    let secure = if dash.config.secure() { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{name}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}"
    ))
    .expect("cookie values are hex")
}

fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).expect("the system random number generator is available");
    hex::encode(buf)
}

fn hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// Percent-encodes everything except unreserved characters.
pub fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Sends the person to Discord to approve signing in.
pub async fn login(State(dash): State<Dash>) -> Response {
    let state = random_hex(16);
    let url = format!(
        "https://discord.com/oauth2/authorize?response_type=code&client_id={}&scope=identify%20guilds&prompt=none&state={state}&redirect_uri={}",
        dash.client_id,
        encode(&dash.config.redirect_uri()),
    );
    let mut response = Redirect::to(&url).into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        set_cookie(&dash, STATE_COOKIE, &state, 600),
    );
    response
}

#[derive(Deserialize)]
pub struct Callback {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct Token {
    access_token: String,
}

/// Discord sends the person back here after they approve (or cancel).
pub async fn callback(
    State(dash): State<Dash>,
    headers: HeaderMap,
    Query(query): Query<Callback>,
) -> Response {
    let clear_state = set_cookie(&dash, STATE_COOKIE, "", 0);
    let fail = |reason: &str| {
        let mut response = Redirect::to(&format!("/?signin={reason}")).into_response();
        response
            .headers_mut()
            .insert(header::SET_COOKIE, clear_state.clone());
        response
    };
    if query.error.is_some() {
        return fail("cancelled");
    }
    let (Some(code), Some(state)) = (query.code, query.state) else {
        return fail("failed");
    };
    if cookie(&headers, STATE_COOKIE) != Some(state.as_str()) {
        return fail("expired");
    }

    let session = match start_session(&dash, &code).await {
        Ok(session) => session,
        Err(e) => {
            warn!("Dashboard sign-in failed: {e}");
            return fail("failed");
        }
    };
    let token = random_hex(32);
    dash.sessions.insert(hash(&token), session);

    let mut response = Redirect::to("/").into_response();
    let headers = response.headers_mut();
    headers.append(header::SET_COOKIE, clear_state);
    headers.append(
        header::SET_COOKIE,
        set_cookie(&dash, SESSION_COOKIE, &token, SESSION_SECS),
    );
    response
}

async fn start_session(dash: &Dash, code: &str) -> Result<Session, reqwest::Error> {
    let http = &dash.data.http_client;
    let redirect_uri = dash.config.redirect_uri();
    let token: Token = http
        .post(format!("{API}/oauth2/token"))
        .basic_auth(dash.client_id, Some(&dash.config.client_secret))
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri.as_str()),
        ])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let user: DiscordUser = http
        .get(format!("{API}/users/@me"))
        .bearer_auth(&token.access_token)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let guilds = fetch_guilds(dash, &token.access_token).await?;
    let now = util::now();
    Ok(Session {
        user,
        guilds,
        access_token: token.access_token,
        expires_at: now + SESSION_SECS,
        guilds_at: now,
    })
}

async fn fetch_guilds(dash: &Dash, access_token: &str) -> Result<Vec<OAuthGuild>, reqwest::Error> {
    dash.data
        .http_client
        .get(format!("{API}/users/@me/guilds"))
        .bearer_auth(access_token)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await
}

/// Fetches the member's server list again, e.g. after they add the bot somewhere.
pub async fn refresh_guilds(dash: &Dash, auth: &Auth) -> Result<Vec<OAuthGuild>, ApiError> {
    if util::now() - auth.session.guilds_at < REFRESH_COOLDOWN_SECS {
        return Ok(auth.session.guilds.clone());
    }
    match fetch_guilds(dash, &auth.session.access_token).await {
        Ok(guilds) => {
            dash.sessions.set_guilds(&auth.key, guilds.clone());
            Ok(guilds)
        }
        Err(e) if e.status() == Some(reqwest::StatusCode::UNAUTHORIZED) => {
            dash.sessions.remove(&auth.key);
            Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "Your Discord sign-in expired. Sign in again.",
            ))
        }
        Err(e) => {
            warn!("Couldn't refresh a dashboard server list: {e}");
            Err(ApiError::new(
                StatusCode::BAD_GATEWAY,
                "Discord didn't answer. Try again in a moment.",
            ))
        }
    }
}

pub async fn logout(State(dash): State<Dash>, headers: HeaderMap) -> Response {
    if let Some(token) = cookie(&headers, SESSION_COOKIE) {
        dash.sessions.remove(&hash(token));
    }
    let mut response = StatusCode::NO_CONTENT.into_response();
    response
        .headers_mut()
        .insert(header::SET_COOKIE, set_cookie(&dash, SESSION_COOKIE, "", 0));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_cookies() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("a=1; aperture_session=abc; b="),
        );
        assert_eq!(cookie(&headers, SESSION_COOKIE), Some("abc"));
        assert_eq!(cookie(&headers, "b"), None);
        assert_eq!(cookie(&headers, "missing"), None);
    }

    #[test]
    fn encodes_urls() {
        assert_eq!(
            encode("https://a.example/callback"),
            "https%3A%2F%2Fa.example%2Fcallback"
        );
    }

    #[test]
    fn knows_who_can_manage() {
        let guild = |owner, permissions: &str| OAuthGuild {
            id: "1".into(),
            name: "x".into(),
            icon: None,
            owner,
            permissions: permissions.into(),
        };
        assert!(guild(true, "0").manageable());
        assert!(guild(false, "8").manageable());
        assert!(guild(false, "32").manageable());
        assert!(!guild(false, "2048").manageable());
        assert!(!guild(false, "").manageable());
    }

    #[test]
    fn sessions_expire_and_are_hashed() {
        let sessions = Sessions::default();
        let session = |expires_at| Session {
            user: DiscordUser {
                id: "1".into(),
                username: "a".into(),
                global_name: None,
                avatar: None,
            },
            guilds: vec![],
            access_token: String::new(),
            expires_at,
            guilds_at: 0,
        };
        let token = random_hex(32);
        assert_eq!(token.len(), 64);
        sessions.insert(hash(&token), session(util::now() + 60));
        assert!(sessions.get(&hash(&token)).is_some());
        assert!(sessions.get(&token).is_none());

        sessions.insert("old".into(), session(util::now() - 1));
        assert!(sessions.get("old").is_none());
    }
}

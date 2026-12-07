//! The web dashboard: members with Manage Server sign in with Discord and
//! change their server's settings in the browser.
//!
//! It runs inside the bot, so it reads the same cache and database and every
//! change takes effect immediately. It's off unless `DASHBOARD_URL` and
//! `DISCORD_CLIENT_SECRET` are set.

mod api;
mod auth;
mod rules;

use std::net::SocketAddr;
use std::ops::Deref;
use std::sync::Arc;

use axum::Router;
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use poise::serenity_prelude as serenity;
use serde_json::json;
use tracing::{error, info};

use crate::data::Data;
use crate::util;

/// Where the dashboard listens when `DASHBOARD_BIND` isn't set. Only this
/// machine can reach it, so put a reverse proxy or tunnel in front.
const DEFAULT_BIND: &str = "127.0.0.1:8080";

pub struct Config {
    /// The address people open, without a trailing slash, e.g. https://aperture.example.com
    pub public_url: String,
    pub bind: SocketAddr,
    pub client_secret: String,
}

impl Config {
    /// Reads the dashboard settings. `Ok(None)` means the dashboard is off.
    pub fn from_env() -> Result<Option<Self>, String> {
        let (url, secret) = match (
            util::env_var("DASHBOARD_URL"),
            util::env_var("DISCORD_CLIENT_SECRET"),
        ) {
            (None, None) => return Ok(None),
            (Some(_), None) => {
                return Err("DASHBOARD_URL is set but DISCORD_CLIENT_SECRET isn't. Copy the client secret from the Developer Portal → your app → OAuth2.".into());
            }
            (None, Some(_)) => {
                return Err("DISCORD_CLIENT_SECRET is set but DASHBOARD_URL isn't. Set it to the address people open the dashboard at.".into());
            }
            (Some(url), Some(secret)) => (url, secret),
        };
        let public_url = url.trim_end_matches('/').to_string();
        let valid_url = public_url
            .strip_prefix("https://")
            .or_else(|| public_url.strip_prefix("http://"))
            .is_some_and(|rest| !rest.is_empty() && !rest.contains(['/', '?', '#', ' ']));
        if !valid_url {
            return Err(format!(
                "DASHBOARD_URL must be just an address like https://aperture.example.com, not {public_url}."
            ));
        }
        let bind = util::env_var("DASHBOARD_BIND").unwrap_or_else(|| DEFAULT_BIND.to_string());
        let bind = bind.parse().map_err(|_| {
            format!("DASHBOARD_BIND must be an address and port like 127.0.0.1:8080, not {bind}.")
        })?;
        Ok(Some(Self {
            public_url,
            bind,
            client_secret: secret,
        }))
    }

    fn secure(&self) -> bool {
        self.public_url.starts_with("https://")
    }

    fn redirect_uri(&self) -> String {
        format!("{}/callback", self.public_url)
    }
}

/// Shared state for every request. Cheap to clone.
#[derive(Clone)]
pub struct Dash(Arc<Inner>);

pub struct Inner {
    pub config: Config,
    pub client_id: u64,
    pub ctx: serenity::Context,
    pub data: Data,
    pub sessions: auth::Sessions,
}

impl Deref for Dash {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

/// Starts the dashboard in the background. Errors are logged, never fatal:
/// the bot keeps running without it.
pub fn spawn(config: Config, ctx: serenity::Context, data: Data, client_id: u64) {
    let bind = config.bind;
    let public_url = config.public_url.clone();
    let dash = Dash(Arc::new(Inner {
        config,
        client_id,
        ctx,
        data,
        sessions: auth::Sessions::default(),
    }));
    tokio::spawn(async move {
        let listener = match tokio::net::TcpListener::bind(bind).await {
            Ok(listener) => listener,
            Err(e) => {
                error!(
                    "The dashboard couldn't listen on {bind}: {e}. Set DASHBOARD_BIND to a free address and port."
                );
                return;
            }
        };
        info!("Dashboard listening on {bind}, open it at {public_url}");
        if let Err(e) = axum::serve(listener, router(dash)).await {
            error!("The dashboard stopped: {e}");
        }
    });
}

fn router(dash: Dash) -> Router {
    Router::new()
        .route("/", get(index))
        .route(
            "/app.css",
            get(|| asset("text/css", include_str!("web/app.css"))),
        )
        .route(
            "/app.js",
            get(|| asset("text/javascript", include_str!("web/app.js"))),
        )
        .route(
            "/favicon.svg",
            get(|| asset("image/svg+xml", include_str!("web/favicon.svg"))),
        )
        .route("/login", get(auth::login))
        .route("/callback", get(auth::callback))
        .route("/logout", post(auth::logout))
        .nest("/api", api::router())
        .fallback(not_found)
        .layer(middleware::from_fn(guard))
        .with_state(dash)
}

async fn index() -> Response {
    asset("text/html; charset=utf-8", include_str!("web/index.html")).await
}

async fn asset(kind: &'static str, body: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, kind),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response()
}

async fn not_found() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "There's nothing here.")
}

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' https://fonts.googleapis.com; \
    font-src https://fonts.gstatic.com; img-src 'self' https://cdn.discordapp.com data:; connect-src 'self'; \
    base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

/// Blocks cross-site writes and adds security headers to every response.
async fn guard(request: Request, next: Next) -> Response {
    let writes = !matches!(*request.method(), Method::GET | Method::HEAD);
    // Pages on other sites can't add custom headers to a request without
    // passing a CORS check this server never grants, so this header proves
    // the request came from the dashboard itself.
    if writes && !has_header(request.headers(), "x-aperture", "1") {
        return ApiError::new(
            StatusCode::FORBIDDEN,
            "That request didn't come from the dashboard.",
        )
        .into_response();
    }
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CONTENT_SECURITY_POLICY, CSP),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::X_FRAME_OPTIONS, "DENY"),
        (header::REFERRER_POLICY, "same-origin"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

fn has_header(headers: &HeaderMap, name: &str, expected: &str) -> bool {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v == expected)
}

/// An error the dashboard shows to the person, as `{ "error": "…" }`.
#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut response =
            (self.status, axum::Json(json!({ "error": self.message }))).into_response();
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        response
    }
}

impl From<String> for ApiError {
    fn from(message: String) -> Self {
        Self::bad_request(message)
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        error!("Dashboard database error: {e}");
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Something went wrong on our side. Try again in a moment.",
        )
    }
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use tower::ServiceExt;

    use super::*;

    async fn send(method: Method, header: Option<&str>) -> Response {
        let app = Router::new()
            .route("/", get(|| async { "ok" }).post(|| async { "ok" }))
            .layer(middleware::from_fn(guard));
        let mut request = Request::builder().method(method).uri("/");
        if let Some(value) = header {
            request = request.header("x-aperture", value);
        }
        app.oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn blocks_writes_from_other_sites() {
        assert_eq!(
            send(Method::POST, None).await.status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            send(Method::POST, Some("0")).await.status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(send(Method::POST, Some("1")).await.status(), StatusCode::OK);

        let page = send(Method::GET, None).await;
        assert_eq!(page.status(), StatusCode::OK);
        let headers = page.headers();
        assert!(
            headers[header::CONTENT_SECURITY_POLICY]
                .to_str()
                .unwrap()
                .contains("frame-ancestors 'none'")
        );
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    }

    fn with_env(url: Option<&str>, secret: Option<&str>) -> Result<Option<Config>, String> {
        // SAFETY: tests touching these variables run in this one test only.
        unsafe {
            for (name, value) in [("DASHBOARD_URL", url), ("DISCORD_CLIENT_SECRET", secret)] {
                match value {
                    Some(v) => std::env::set_var(name, v),
                    None => std::env::remove_var(name),
                }
            }
            std::env::remove_var("DASHBOARD_BIND");
        }
        Config::from_env()
    }

    #[test]
    fn reads_config_from_env() {
        assert!(with_env(None, None).unwrap().is_none());
        assert!(with_env(Some("https://a.example"), None).is_err());
        assert!(with_env(None, Some("secret")).is_err());
        assert!(with_env(Some("a.example"), Some("secret")).is_err());
        assert!(with_env(Some("https://a.example/dash"), Some("secret")).is_err());

        let config = with_env(Some("https://a.example/"), Some("secret"))
            .unwrap()
            .unwrap();
        assert_eq!(config.public_url, "https://a.example");
        assert_eq!(config.redirect_uri(), "https://a.example/callback");
        assert_eq!(config.bind.to_string(), DEFAULT_BIND);
        assert!(config.secure());
        with_env(None, None).unwrap();
    }
}

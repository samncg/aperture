//! Music playback through songbird and yt-dlp.
//!
//! YouTube links, YouTube playlists and plain searches are played directly.
//! Spotify doesn't allow streaming its audio, so Spotify links are read for
//! their track names and each track is found on YouTube instead.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use poise::serenity_prelude as serenity;
use serenity::{ChannelId, CreateEmbed, CreateMessage, GuildId, Http, UserId, async_trait};
use songbird::events::{Event, EventContext, EventHandler as VoiceEventHandler, TrackEvent};
use songbird::input::YoutubeDl;
use songbird::tracks::Track;
use std::sync::Arc;
use tracing::warn;

use crate::data::{Data, Error};
use crate::error::bail;
use crate::ui;

/// Most tracks added from one playlist or album.
pub const PLAYLIST_LIMIT: usize = 100;
/// Leave the voice channel after this long with nothing playing.
const IDLE_LEAVE: Duration = Duration::from_secs(3 * 60);

/// The yt-dlp program: `YTDLP_PATH` from the environment, or `yt-dlp` on PATH.
pub fn ytdlp() -> &'static str {
    static PROGRAM: OnceLock<String> = OnceLock::new();
    PROGRAM.get_or_init(|| std::env::var("YTDLP_PATH").unwrap_or_else(|_| "yt-dlp".to_string()))
}

/// What the queue knows about a track before and while it plays.
#[derive(Debug, Clone)]
pub struct TrackInfo {
    pub title: String,
    pub url: Option<String>,
    pub duration: Option<Duration>,
    pub thumbnail: Option<String>,
    pub requested_by: UserId,
}

impl TrackInfo {
    pub fn link(&self) -> String {
        match &self.url {
            Some(url) => format!("[{}]({url})", ui::truncate(&self.title, 80)),
            None => ui::truncate(&self.title, 80),
        }
    }
}

/// Where a track's audio comes from.
pub enum Source {
    Url(String),
    Search(String),
}

pub struct Pending {
    pub source: Source,
    pub info: TrackInfo,
}

/// Per-server music state that lives outside songbird.
#[derive(Default)]
pub struct MusicState {
    volume: Mutex<HashMap<GuildId, f32>>,
    text_channel: Mutex<HashMap<GuildId, ChannelId>>,
    idle_since: Mutex<HashMap<GuildId, Instant>>,
}

impl MusicState {
    pub fn volume(&self, guild_id: GuildId) -> f32 {
        *self.volume.lock().unwrap().get(&guild_id).unwrap_or(&0.6)
    }

    pub fn set_volume(&self, guild_id: GuildId, volume: f32) {
        self.volume.lock().unwrap().insert(guild_id, volume);
    }

    pub fn set_text_channel(&self, guild_id: GuildId, channel: ChannelId) {
        self.text_channel.lock().unwrap().insert(guild_id, channel);
    }

    fn text_channel(&self, guild_id: GuildId) -> Option<ChannelId> {
        self.text_channel.lock().unwrap().get(&guild_id).copied()
    }

    fn forget(&self, guild_id: GuildId) {
        self.text_channel.lock().unwrap().remove(&guild_id);
        self.idle_since.lock().unwrap().remove(&guild_id);
    }
}

// --- Resolving queries ----------------------------------------------------

pub async fn resolve(
    data: &Data,
    query: &str,
    requested_by: UserId,
) -> Result<Vec<Pending>, Error> {
    let query = query.trim();
    if query.contains("open.spotify.com/") || query.starts_with("spotify:") {
        return spotify::resolve(&data.http_client, query, requested_by).await;
    }
    let is_url = query.starts_with("http://") || query.starts_with("https://");
    if is_url && query.contains("list=") {
        return youtube_playlist(query, requested_by).await;
    }

    let mut lookup = if is_url {
        YoutubeDl::new_ytdl_like(ytdlp(), data.http_client.clone(), query.to_string())
    } else {
        YoutubeDl::new_search_ytdl_like(ytdlp(), data.http_client.clone(), query.to_string())
    };
    let Some(meta) = lookup
        .search(Some(1))
        .await
        .map_err(|e| ytdlp_error(&e.to_string()))?
        .next()
    else {
        bail!("Nothing came up for **{query}**.");
    };
    let url = meta.source_url.clone().unwrap_or_else(|| query.to_string());
    Ok(vec![Pending {
        source: Source::Url(url.clone()),
        info: TrackInfo {
            title: meta.title.clone().unwrap_or_else(|| query.to_string()),
            url: Some(url),
            duration: meta.duration,
            thumbnail: meta.thumbnail.clone(),
            requested_by,
        },
    }])
}

fn ytdlp_error(detail: &str) -> Error {
    if detail.contains("program not found")
        || detail.contains("cannot find")
        || detail.contains("No such file")
    {
        crate::error::user_error(
            "Music needs **yt-dlp**. Set `YTDLP_PATH` in `.env` to where yt-dlp is installed, then restart the bot.",
        )
    } else {
        warn!("yt-dlp failed: {detail}");
        crate::error::user_error("I couldn't load that. Check the link, or try a different search.")
    }
}

async fn youtube_playlist(url: &str, requested_by: UserId) -> Result<Vec<Pending>, Error> {
    let output = tokio::process::Command::new(ytdlp())
        .args([
            "--flat-playlist",
            "-J",
            "--playlist-end",
            &PLAYLIST_LIMIT.to_string(),
            url,
        ])
        .output()
        .await
        .map_err(|e| ytdlp_error(&e.to_string()))?;
    if !output.status.success() {
        return Err(ytdlp_error(&String::from_utf8_lossy(&output.stderr)));
    }
    let json: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let tracks: Vec<Pending> = json["entries"]
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| {
                    let url = entry["url"].as_str().map(str::to_string).or_else(|| {
                        entry["id"]
                            .as_str()
                            .map(|id| format!("https://www.youtube.com/watch?v={id}"))
                    })?;
                    Some(Pending {
                        source: Source::Url(url.clone()),
                        info: TrackInfo {
                            title: entry["title"]
                                .as_str()
                                .unwrap_or("Unknown title")
                                .to_string(),
                            url: Some(url),
                            duration: entry["duration"].as_f64().map(Duration::from_secs_f64),
                            thumbnail: None,
                            requested_by,
                        },
                    })
                })
                .take(PLAYLIST_LIMIT)
                .collect()
        })
        .unwrap_or_default();
    if tracks.is_empty() {
        bail!("That playlist is empty or private.");
    }
    Ok(tracks)
}

// --- Playback -------------------------------------------------------------

/// The voice channel a member is in, from the cache.
pub fn member_voice_channel(
    ctx: &serenity::Context,
    guild_id: GuildId,
    user_id: UserId,
) -> Option<ChannelId> {
    ctx.cache
        .guild(guild_id)
        .and_then(|g| g.voice_states.get(&user_id).and_then(|s| s.channel_id))
}

/// The voice channel the bot is playing in, if any.
pub async fn bot_channel(ctx: &serenity::Context, guild_id: GuildId) -> Option<ChannelId> {
    let manager = songbird::get(ctx).await?;
    let call = manager.get(guild_id)?;
    let channel = call.lock().await.current_channel()?;
    Some(ChannelId::new(channel.0.get()))
}

/// Joins the member's channel (if needed) and queues the tracks. Returns how
/// many tracks were ahead of the first new one.
pub async fn enqueue(
    ctx: &serenity::Context,
    data: &Data,
    guild_id: GuildId,
    voice_channel: ChannelId,
    text_channel: ChannelId,
    tracks: Vec<Pending>,
) -> Result<usize, Error> {
    let Some(manager) = songbird::get(ctx).await else {
        bail!("Voice isn't available right now.");
    };
    let call = match manager.get(guild_id) {
        Some(call) => call,
        None => {
            let call = manager
                .join(guild_id, voice_channel)
                .await
                .map_err(|e| {
                    warn!("Voice join failed in {guild_id}: {e}");
                    crate::error::user_error(
                        "I couldn't join your voice channel. Check that I can **Connect** and **Speak** there.",
                    )
                })?;
            {
                let mut handler = call.lock().await;
                let _ = handler.deafen(true).await;
                let announcer = Announcer {
                    http: ctx.http.clone(),
                    data: data.clone(),
                    guild_id,
                };
                handler.add_global_event(Event::Track(TrackEvent::Play), announcer.clone());
                handler.add_global_event(Event::Track(TrackEvent::Error), announcer);
            }
            call
        }
    };

    data.music().set_text_channel(guild_id, text_channel);
    data.music().idle_since.lock().unwrap().remove(&guild_id);
    let volume = data.music().volume(guild_id);
    let mut handler = call.lock().await;
    let ahead = handler.queue().len();
    for pending in tracks {
        let input = match pending.source {
            Source::Url(url) => YoutubeDl::new_ytdl_like(ytdlp(), data.http_client.clone(), url),
            Source::Search(query) => {
                YoutubeDl::new_search_ytdl_like(ytdlp(), data.http_client.clone(), query)
            }
        };
        let track = Track::new_with_data(input.into(), Arc::new(pending.info)).volume(volume);
        handler.enqueue(track).await;
    }
    Ok(ahead)
}

/// Leaves voice and clears the queue.
pub async fn leave(ctx: &serenity::Context, data: &Data, guild_id: GuildId) {
    if let Some(manager) = songbird::get(ctx).await {
        if let Some(call) = manager.get(guild_id) {
            call.lock().await.queue().stop();
        }
        let _ = manager.remove(guild_id).await;
    }
    data.music().forget(guild_id);
}

/// Leaves when the bot is the only one left in its channel.
pub async fn voice_changed(ctx: &serenity::Context, data: &Data, guild_id: GuildId) {
    let Some(channel) = bot_channel(ctx, guild_id).await else {
        return;
    };
    let bot_id = ctx.cache.current_user().id;
    let humans = crate::events::voice::occupants(ctx, guild_id, channel)
        .into_iter()
        .filter(|id| *id != bot_id)
        .count();
    if humans == 0 {
        leave(ctx, data, guild_id).await;
    }
}

/// Called every minute: leaves servers where nothing has played for a while.
pub async fn idle_check(ctx: &serenity::Context, data: &Data) {
    let Some(manager) = songbird::get(ctx).await else {
        return;
    };
    let guilds: Vec<GuildId> = manager
        .iter()
        .map(|(id, _)| GuildId::new(id.0.get()))
        .collect();
    for guild_id in guilds {
        let Some(call) = manager.get(guild_id) else {
            continue;
        };
        let idle = call.lock().await.queue().is_empty();
        let leave_now = {
            let mut idle_since = data.music().idle_since.lock().unwrap();
            if idle {
                let since = idle_since.entry(guild_id).or_insert_with(Instant::now);
                since.elapsed() >= IDLE_LEAVE
            } else {
                idle_since.remove(&guild_id);
                false
            }
        };
        if leave_now {
            leave(ctx, data, guild_id).await;
        }
    }
}

pub fn format_length(duration: Option<Duration>) -> String {
    let Some(duration) = duration else {
        return "live".to_string();
    };
    let secs = duration.as_secs();
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}

pub fn now_playing_embed(info: &TrackInfo, position: Option<Duration>) -> CreateEmbed {
    let progress = match (position, info.duration) {
        (Some(pos), Some(total)) if total.as_secs() > 0 => format!(
            "\n{}  {} / {}",
            ui::progress_bar(pos.as_secs() as i64, total.as_secs() as i64, 14),
            format_length(Some(pos)),
            format_length(Some(total))
        ),
        _ => format!("\n{}", format_length(info.duration)),
    };
    let mut embed = ui::info(format!(
        "**{}**{progress}\n-# Requested by <@{}>",
        info.link(),
        info.requested_by
    ))
    .title("Now playing");
    if let Some(thumbnail) = &info.thumbnail {
        embed = embed.thumbnail(thumbnail);
    }
    embed
}

/// Posts "Now playing" when a track starts and a notice when one fails.
#[derive(Clone)]
struct Announcer {
    http: Arc<Http>,
    data: Data,
    guild_id: GuildId,
}

#[async_trait]
impl VoiceEventHandler for Announcer {
    async fn act(&self, ctx: &EventContext<'_>) -> Option<Event> {
        let EventContext::Track(tracks) = ctx else {
            return None;
        };
        let channel = self.data.music().text_channel(self.guild_id)?;
        for (state, handle) in tracks.iter() {
            let info = handle.data::<TrackInfo>();
            let embed = if let songbird::tracks::PlayMode::Errored(_) = state.playing {
                ui::error(format!(
                    "Couldn't play **{}**, so I skipped it.",
                    info.link()
                ))
            } else {
                now_playing_embed(&info, None)
            };
            let _ = channel
                .send_message(&self.http, CreateMessage::new().embed(embed))
                .await;
        }
        None
    }
}

// --- Spotify --------------------------------------------------------------

mod spotify {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use poise::serenity_prelude::UserId;
    use serde_json::Value;

    use super::{PLAYLIST_LIMIT, Pending, Source, TrackInfo};
    use crate::data::Error;
    use crate::error::bail;

    enum Kind {
        Track,
        Album,
        Playlist,
    }

    /// Reads `open.spotify.com/{intl-xx/}track/{id}` and `spotify:track:{id}` forms.
    fn parse(link: &str) -> Option<(Kind, String)> {
        let rest = if let Some(uri) = link.strip_prefix("spotify:") {
            uri.replace(':', "/")
        } else {
            let path = link.split("open.spotify.com/").nth(1)?;
            let path = path.split(['?', '#']).next()?;
            match path.split_once('/') {
                Some((first, rest)) if first.starts_with("intl-") => rest.to_string(),
                _ => path.to_string(),
            }
        };
        let (kind, id) = rest.split_once('/')?;
        let kind = match kind {
            "track" => Kind::Track,
            "album" => Kind::Album,
            "playlist" => Kind::Playlist,
            _ => return None,
        };
        Some((kind, id.trim_end_matches('/').to_string()))
    }

    fn credentials() -> Option<(String, String)> {
        let id = std::env::var("SPOTIFY_CLIENT_ID")
            .ok()
            .filter(|v| !v.is_empty())?;
        let secret = std::env::var("SPOTIFY_CLIENT_SECRET")
            .ok()
            .filter(|v| !v.is_empty())?;
        Some((id, secret))
    }

    async fn token(client: &reqwest::Client) -> Result<Option<String>, Error> {
        static CACHE: Mutex<Option<(String, Instant)>> = Mutex::new(None);
        let Some((id, secret)) = credentials() else {
            return Ok(None);
        };
        if let Some((token, expires)) = CACHE.lock().unwrap().clone()
            && expires > Instant::now()
        {
            return Ok(Some(token));
        }
        let response: Value = client
            .post("https://accounts.spotify.com/api/token")
            .basic_auth(id, Some(secret))
            .form(&[("grant_type", "client_credentials")])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let Some(token) = response["access_token"].as_str().map(str::to_string) else {
            bail!("Spotify rejected the credentials in `.env`.");
        };
        let lifetime = response["expires_in"]
            .as_u64()
            .unwrap_or(3600)
            .saturating_sub(60);
        *CACHE.lock().unwrap() = Some((
            token.clone(),
            Instant::now() + Duration::from_secs(lifetime),
        ));
        Ok(Some(token))
    }

    fn pending(track: &Value, requested_by: UserId) -> Option<Pending> {
        let name = track["name"].as_str()?;
        let artists: Vec<&str> = track["artists"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x["name"].as_str()).collect())
            .unwrap_or_default();
        let title = if artists.is_empty() {
            name.to_string()
        } else {
            format!("{} - {name}", artists.join(", "))
        };
        Some(Pending {
            source: Source::Search(format!("{title} audio")),
            info: TrackInfo {
                title,
                url: track["external_urls"]["spotify"]
                    .as_str()
                    .map(str::to_string),
                duration: track["duration_ms"].as_u64().map(Duration::from_millis),
                thumbnail: track["album"]["images"][0]["url"]
                    .as_str()
                    .map(str::to_string),
                requested_by,
            },
        })
    }

    pub async fn resolve(
        client: &reqwest::Client,
        link: &str,
        requested_by: UserId,
    ) -> Result<Vec<Pending>, Error> {
        let Some((kind, id)) = parse(link) else {
            bail!("That Spotify link isn't a track, album or playlist.");
        };
        let Some(token) = token(client).await? else {
            return match kind {
                Kind::Track => without_api(client, &id, requested_by).await,
                _ => bail!(
                    "Spotify albums and playlists need `SPOTIFY_CLIENT_ID` and `SPOTIFY_CLIENT_SECRET` in `.env`. Single tracks work without them."
                ),
            };
        };

        let get = |url: String| {
            let token = token.clone();
            async move {
                let response = client.get(url).bearer_auth(token).send().await?;
                if response.status() == reqwest::StatusCode::NOT_FOUND {
                    bail!("Spotify couldn't find that. It may be private or region-locked.");
                }
                Ok::<Value, Error>(response.error_for_status()?.json().await?)
            }
        };

        let tracks: Vec<Pending> = match kind {
            Kind::Track => {
                let track = get(format!("https://api.spotify.com/v1/tracks/{id}")).await?;
                pending(&track, requested_by).into_iter().collect()
            }
            Kind::Album => {
                let album = get(format!("https://api.spotify.com/v1/albums/{id}")).await?;
                album["tracks"]["items"]
                    .as_array()
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|t| {
                                let mut t = t.clone();
                                t["album"] = album.clone();
                                pending(&t, requested_by)
                            })
                            .take(PLAYLIST_LIMIT)
                            .collect()
                    })
                    .unwrap_or_default()
            }
            Kind::Playlist => {
                let list = get(format!(
                    "https://api.spotify.com/v1/playlists/{id}/tracks?limit={PLAYLIST_LIMIT}"
                ))
                .await?;
                list["items"]
                    .as_array()
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| pending(&item["track"], requested_by))
                            .collect()
                    })
                    .unwrap_or_default()
            }
        };
        if tracks.is_empty() {
            bail!("I couldn't find any playable tracks in that Spotify link.");
        }
        Ok(tracks)
    }

    /// Reads a track's title and artist from its public page, for setups without API keys.
    async fn without_api(
        client: &reqwest::Client,
        id: &str,
        requested_by: UserId,
    ) -> Result<Vec<Pending>, Error> {
        let url = format!("https://open.spotify.com/track/{id}");
        let page = client
            .get(&url)
            .header("User-Agent", "Mozilla/5.0 (compatible; Aperture)")
            .send()
            .await?
            .text()
            .await?;
        let meta = |property: &str| {
            let marker = format!("property=\"{property}\" content=\"");
            page.split(&marker)
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .map(|s| {
                    s.replace("&amp;", "&")
                        .replace("&#x27;", "'")
                        .replace("&quot;", "\"")
                })
        };
        let Some(name) = meta("og:title") else {
            bail!("I couldn't read that Spotify track.");
        };
        // og:description looks like "Artist · Album · Song · 2020".
        let artist = meta("og:description")
            .and_then(|d| d.split(" · ").next().map(str::to_string))
            .filter(|a| !a.is_empty());
        let title = match artist {
            Some(artist) => format!("{artist} - {name}"),
            None => name,
        };
        Ok(vec![Pending {
            source: Source::Search(format!("{title} audio")),
            info: TrackInfo {
                title,
                url: Some(url),
                duration: None,
                thumbnail: meta("og:image"),
                requested_by,
            },
        }])
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn parses_links() {
            assert!(matches!(
                parse("https://open.spotify.com/track/abc123?si=x"),
                Some((Kind::Track, id)) if id == "abc123"
            ));
            assert!(matches!(
                parse("https://open.spotify.com/intl-de/album/xyz"),
                Some((Kind::Album, id)) if id == "xyz"
            ));
            assert!(matches!(
                parse("spotify:playlist:pl1"),
                Some((Kind::Playlist, id)) if id == "pl1"
            ));
            assert!(parse("https://open.spotify.com/artist/zzz").is_none());
        }
    }
}

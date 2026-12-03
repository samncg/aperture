use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use poise::serenity_prelude as serenity;
use serenity::{GuildId, MessageId, UserId};
use sqlx::SqlitePool;

use crate::db::{self, GuildConfig};

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Context<'a> = poise::Context<'a, Data, Error>;

/// Shared state available to every command and event. Cheap to clone.
#[derive(Clone)]
pub struct Data {
    pub db: SqlitePool,
    /// Shared HTTP client for avatars, music and Spotify lookups.
    pub http_client: reqwest::Client,
    state: Arc<State>,
}

#[derive(Default)]
struct State {
    configs: Mutex<HashMap<GuildId, Arc<GuildConfig>>>,
    point_cooldowns: Mutex<HashMap<(GuildId, UserId), Instant>>,
    recent_messages: Mutex<HashMap<(GuildId, UserId), VecDeque<Instant>>>,
    /// Messages the bot removed itself, so the message log doesn't report them twice.
    bot_deleted: Mutex<HashSet<MessageId>>,
    recent_joins: Mutex<HashMap<GuildId, VecDeque<Instant>>>,
    raids: Mutex<HashMap<GuildId, Raid>>,
    voice_sessions: Mutex<HashMap<(GuildId, UserId), Instant>>,
    /// Serialises starboard updates so a burst of reactions can't post a message twice.
    starboard_lock: tokio::sync::Mutex<()>,
    responder_cooldowns: Mutex<HashMap<(serenity::ChannelId, String), Instant>>,
    /// Serialises counting and word chain turns.
    game_lock: tokio::sync::Mutex<()>,
    pub music: crate::music::MusicState,
}

/// An active raid: a burst of joins was detected and protection is engaged.
#[derive(Debug, Clone, Copy)]
pub struct Raid {
    /// Unix time the raid was first detected.
    pub started_at: i64,
    pub until: Instant,
    pub kicked: u32,
}

/// Raid detection: this many joins within the window below.
pub const RAID_JOINS: usize = 10;
pub const RAID_WINDOW: Duration = Duration::from_secs(15);
/// How long raid mode stays on after the last spike.
pub const RAID_DURATION: Duration = Duration::from_secs(10 * 60);

/// How long a member waits between messages that earn points.
pub const POINTS_COOLDOWN: Duration = Duration::from_secs(60);
/// Spam: this many messages within the window below.
pub const SPAM_MESSAGES: usize = 5;
pub const SPAM_WINDOW: Duration = Duration::from_secs(5);

impl Data {
    pub fn new(db: SqlitePool) -> Self {
        Self {
            db,
            http_client: reqwest::Client::new(),
            state: Arc::default(),
        }
    }

    /// The server's settings, cached in memory until a setting changes.
    pub async fn config(&self, guild_id: GuildId) -> Result<Arc<GuildConfig>, sqlx::Error> {
        if let Some(config) = self.state.configs.lock().unwrap().get(&guild_id) {
            return Ok(Arc::clone(config));
        }
        let config = Arc::new(db::config::load(&self.db, guild_id).await?);
        self.state
            .configs
            .lock()
            .unwrap()
            .insert(guild_id, Arc::clone(&config));
        Ok(config)
    }

    /// Call after changing a setting so the next read comes from the database.
    pub fn invalidate_config(&self, guild_id: GuildId) {
        self.state.configs.lock().unwrap().remove(&guild_id);
    }

    /// Returns true (and starts the cooldown) if the member can earn points now.
    pub fn take_points_cooldown(&self, guild_id: GuildId, user_id: UserId) -> bool {
        let mut cooldowns = self.state.point_cooldowns.lock().unwrap();
        let now = Instant::now();
        match cooldowns.get(&(guild_id, user_id)) {
            Some(last) if now.duration_since(*last) < POINTS_COOLDOWN => false,
            _ => {
                if cooldowns.len() > 10_000 {
                    cooldowns.retain(|_, last| now.duration_since(*last) < POINTS_COOLDOWN);
                }
                cooldowns.insert((guild_id, user_id), now);
                true
            }
        }
    }

    /// Records a message and returns true if the member is sending messages too quickly.
    pub fn record_message_for_spam(&self, guild_id: GuildId, user_id: UserId) -> bool {
        let mut recent = self.state.recent_messages.lock().unwrap();
        let now = Instant::now();
        if recent.len() > 10_000 {
            recent.retain(|_, times| {
                times
                    .back()
                    .is_some_and(|t| now.duration_since(*t) < SPAM_WINDOW)
            });
        }
        let times = recent.entry((guild_id, user_id)).or_default();
        while times
            .front()
            .is_some_and(|t| now.duration_since(*t) >= SPAM_WINDOW)
        {
            times.pop_front();
        }
        times.push_back(now);
        if times.len() >= SPAM_MESSAGES {
            times.clear();
            true
        } else {
            false
        }
    }

    pub fn mark_bot_deleted(&self, message_id: MessageId) {
        let mut deleted = self.state.bot_deleted.lock().unwrap();
        if deleted.len() > 1_000 {
            deleted.clear();
        }
        deleted.insert(message_id);
    }

    /// Returns true if the bot deleted this message itself.
    pub fn take_bot_deleted(&self, message_id: MessageId) -> bool {
        self.state.bot_deleted.lock().unwrap().remove(&message_id)
    }

    // --- Raid protection ---------------------------------------------------

    /// Records a join and returns true if joins have spiked.
    pub fn record_join(&self, guild_id: GuildId) -> bool {
        let mut joins = self.state.recent_joins.lock().unwrap();
        let now = Instant::now();
        let times = joins.entry(guild_id).or_default();
        while times
            .front()
            .is_some_and(|t| now.duration_since(*t) >= RAID_WINDOW)
        {
            times.pop_front();
        }
        times.push_back(now);
        times.len() >= RAID_JOINS
    }

    /// Starts raid mode, or extends it if already active. Returns true if it just started.
    pub fn start_raid(&self, guild_id: GuildId, now_unix: i64) -> bool {
        let mut raids = self.state.raids.lock().unwrap();
        let until = Instant::now() + RAID_DURATION;
        match raids.get_mut(&guild_id) {
            Some(raid) if raid.until > Instant::now() => {
                raid.until = until;
                false
            }
            _ => {
                raids.insert(
                    guild_id,
                    Raid {
                        started_at: now_unix,
                        until,
                        kicked: 0,
                    },
                );
                true
            }
        }
    }

    pub fn active_raid(&self, guild_id: GuildId) -> Option<Raid> {
        let raids = self.state.raids.lock().unwrap();
        raids
            .get(&guild_id)
            .copied()
            .filter(|raid| raid.until > Instant::now())
    }

    pub fn note_raid_kick(&self, guild_id: GuildId) {
        if let Some(raid) = self.state.raids.lock().unwrap().get_mut(&guild_id) {
            raid.kicked += 1;
        }
    }

    /// Ends raid mode. Returns the raid if one was active.
    pub fn end_raid(&self, guild_id: GuildId) -> Option<Raid> {
        let raid = self.state.raids.lock().unwrap().remove(&guild_id);
        raid.filter(|r| r.until > Instant::now())
    }

    // --- Voice points ------------------------------------------------------

    pub fn start_voice(&self, guild_id: GuildId, user_id: UserId) {
        self.state
            .voice_sessions
            .lock()
            .unwrap()
            .entry((guild_id, user_id))
            .or_insert_with(Instant::now);
    }

    /// Ends a voice session and returns the whole minutes not yet credited.
    pub fn end_voice(&self, guild_id: GuildId, user_id: UserId) -> u64 {
        self.state
            .voice_sessions
            .lock()
            .unwrap()
            .remove(&(guild_id, user_id))
            .map_or(0, |start| start.elapsed().as_secs() / 60)
    }

    /// Takes the whole minutes earned so far by everyone in voice, keeping
    /// their sessions running. Returns (guild, user, minutes).
    pub fn drain_voice_minutes(&self) -> Vec<(GuildId, UserId, u64)> {
        let mut sessions = self.state.voice_sessions.lock().unwrap();
        let mut earned = Vec::new();
        for ((guild_id, user_id), start) in sessions.iter_mut() {
            let minutes = start.elapsed().as_secs() / 60;
            if minutes > 0 {
                *start += Duration::from_secs(minutes * 60);
                earned.push((*guild_id, *user_id, minutes));
            }
        }
        earned
    }

    pub fn starboard_lock(&self) -> &tokio::sync::Mutex<()> {
        &self.state.starboard_lock
    }

    pub fn game_lock(&self) -> &tokio::sync::Mutex<()> {
        &self.state.game_lock
    }

    pub fn music(&self) -> &crate::music::MusicState {
        &self.state.music
    }

    /// Returns true (and starts a 10 second cooldown) if an auto-responder may fire here.
    pub fn take_responder_cooldown(&self, channel: serenity::ChannelId, trigger: &str) -> bool {
        let mut cooldowns = self.state.responder_cooldowns.lock().unwrap();
        let now = Instant::now();
        let key = (channel, trigger.to_string());
        if cooldowns
            .get(&key)
            .is_some_and(|last| now.duration_since(*last) < Duration::from_secs(10))
        {
            return false;
        }
        if cooldowns.len() > 5_000 {
            cooldowns.clear();
        }
        cooldowns.insert(key, now);
        true
    }
}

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
    state: Arc<State>,
}

#[derive(Default)]
struct State {
    configs: Mutex<HashMap<GuildId, Arc<GuildConfig>>>,
    point_cooldowns: Mutex<HashMap<(GuildId, UserId), Instant>>,
    recent_messages: Mutex<HashMap<(GuildId, UserId), VecDeque<Instant>>>,
    /// Messages the bot removed itself, so the message log doesn't report them twice.
    bot_deleted: Mutex<HashSet<MessageId>>,
}

/// How long a member waits between messages that earn points.
pub const POINTS_COOLDOWN: Duration = Duration::from_secs(60);
/// Spam: this many messages within the window below.
pub const SPAM_MESSAGES: usize = 5;
pub const SPAM_WINDOW: Duration = Duration::from_secs(5);

impl Data {
    pub fn new(db: SqlitePool) -> Self {
        Self {
            db,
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
}

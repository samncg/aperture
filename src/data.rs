use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use poise::serenity_prelude as serenity;
use serenity::{ChannelId, GuildId, MessageId, UserId};
use sqlx::SqlitePool;

use crate::db::{self, GuildConfig};

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Context<'a> = poise::Context<'a, Data, Error>;

/// The words members follow in one server: (member, word).
pub type Highlights = Arc<Vec<(UserId, String)>>;

/// Shared state available to every command and event. Cheap to clone.
#[derive(Clone)]
pub struct Data {
    pub db: SqlitePool,
    /// Shared HTTP client for avatars, music and Spotify lookups.
    pub http_client: reqwest::Client,
    /// Unix time the bot started, for /botinfo.
    pub started_at: i64,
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
    /// AFK statuses: reason and the Unix time they went AFK.
    afk: Mutex<HashMap<(GuildId, UserId), (String, i64)>>,
    /// Channels with a sticky message, and a counter bumped by each new message
    /// so only the last message in a burst reposts the sticky.
    sticky: Mutex<HashMap<ChannelId, u64>>,
    /// Keyword highlights per server, loaded on first use.
    highlights: Mutex<HashMap<GuildId, Highlights>>,
    /// When each member last spoke in each channel, so highlights skip people already there.
    channel_activity: Mutex<HashMap<(ChannelId, UserId), Instant>>,
    /// When each member was last sent a highlight DM.
    highlight_cooldowns: Mutex<HashMap<UserId, Instant>>,
    /// Serialises opening tickets, so a double click can't open two.
    ticket_lock: tokio::sync::Mutex<()>,
    /// Ticket channels being closed right now, so a double click can't close twice.
    closing_tickets: Mutex<HashSet<ChannelId>>,
    /// RPG characters in a fight right now, so nobody can fight twice at once
    /// or change gear mid-fight.
    rpg_busy: Mutex<HashSet<(GuildId, UserId)>>,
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

/// Highlights skip members who spoke in the channel within this long.
pub const HIGHLIGHT_ACTIVE: Duration = Duration::from_secs(5 * 60);
/// The shortest gap between two highlight DMs to the same member.
pub const HIGHLIGHT_COOLDOWN: Duration = Duration::from_secs(60);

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
            started_at: crate::util::now(),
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

    pub fn ticket_lock(&self) -> &tokio::sync::Mutex<()> {
        &self.state.ticket_lock
    }

    /// Marks a ticket as closing. Returns false if it was already being closed.
    pub fn start_closing_ticket(&self, channel_id: ChannelId) -> bool {
        self.state
            .closing_tickets
            .lock()
            .unwrap()
            .insert(channel_id)
    }

    pub fn finish_closing_ticket(&self, channel_id: ChannelId) {
        self.state
            .closing_tickets
            .lock()
            .unwrap()
            .remove(&channel_id);
    }

    /// Marks a character as busy. Returns false if they already were.
    pub fn rpg_claim(&self, guild_id: GuildId, user_id: UserId) -> bool {
        self.state
            .rpg_busy
            .lock()
            .unwrap()
            .insert((guild_id, user_id))
    }

    pub fn rpg_release(&self, guild_id: GuildId, user_id: UserId) {
        self.state
            .rpg_busy
            .lock()
            .unwrap()
            .remove(&(guild_id, user_id));
    }

    pub fn rpg_is_busy(&self, guild_id: GuildId, user_id: UserId) -> bool {
        self.state
            .rpg_busy
            .lock()
            .unwrap()
            .contains(&(guild_id, user_id))
    }

    pub fn music(&self) -> &crate::music::MusicState {
        &self.state.music
    }

    // --- AFK -----------------------------------------------------------------

    pub fn load_afk(&self, statuses: Vec<db::presence::Afk>) {
        let mut afk = self.state.afk.lock().unwrap();
        for status in statuses {
            afk.insert(
                (
                    GuildId::new(status.guild_id as u64),
                    db::user_id(status.user_id),
                ),
                (status.reason, status.since),
            );
        }
    }

    pub fn set_afk(&self, guild_id: GuildId, user_id: UserId, reason: String, since: i64) {
        self.state
            .afk
            .lock()
            .unwrap()
            .insert((guild_id, user_id), (reason, since));
    }

    /// Clears an AFK status and returns it (reason, since), if there was one.
    pub fn take_afk(&self, guild_id: GuildId, user_id: UserId) -> Option<(String, i64)> {
        self.state.afk.lock().unwrap().remove(&(guild_id, user_id))
    }

    pub fn afk(&self, guild_id: GuildId, user_id: UserId) -> Option<(String, i64)> {
        self.state
            .afk
            .lock()
            .unwrap()
            .get(&(guild_id, user_id))
            .cloned()
    }

    // --- Sticky messages -----------------------------------------------------

    pub fn load_sticky(&self, channels: Vec<i64>) {
        let mut sticky = self.state.sticky.lock().unwrap();
        for channel in channels {
            sticky.insert(db::channel_id(channel), 0);
        }
    }

    pub fn set_sticky(&self, channel_id: ChannelId, on: bool) {
        let mut sticky = self.state.sticky.lock().unwrap();
        if on {
            sticky.entry(channel_id).or_insert(0);
        } else {
            sticky.remove(&channel_id);
        }
    }

    /// Records a new message in a sticky channel and returns its turn number,
    /// or None if the channel has no sticky message.
    pub fn bump_sticky(&self, channel_id: ChannelId) -> Option<u64> {
        let mut sticky = self.state.sticky.lock().unwrap();
        let turn = sticky.get_mut(&channel_id)?;
        *turn += 1;
        Some(*turn)
    }

    /// True if no newer message has arrived in the channel since `turn`.
    pub fn is_latest_sticky_turn(&self, channel_id: ChannelId, turn: u64) -> bool {
        self.state.sticky.lock().unwrap().get(&channel_id) == Some(&turn)
    }

    // --- Highlights ----------------------------------------------------------

    pub fn cached_highlights(&self, guild_id: GuildId) -> Option<Highlights> {
        self.state
            .highlights
            .lock()
            .unwrap()
            .get(&guild_id)
            .cloned()
    }

    pub fn cache_highlights(&self, guild_id: GuildId, words: Vec<(UserId, String)>) {
        self.state
            .highlights
            .lock()
            .unwrap()
            .insert(guild_id, Arc::new(words));
    }

    pub fn invalidate_highlights(&self, guild_id: GuildId) {
        self.state.highlights.lock().unwrap().remove(&guild_id);
    }

    /// Notes that a member spoke in a channel.
    pub fn note_activity(&self, channel_id: ChannelId, user_id: UserId) {
        let mut activity = self.state.channel_activity.lock().unwrap();
        let now = Instant::now();
        if activity.len() > 20_000 {
            activity.retain(|_, last| now.duration_since(*last) < HIGHLIGHT_ACTIVE);
        }
        activity.insert((channel_id, user_id), now);
    }

    /// True if the member spoke in the channel within the last few minutes.
    pub fn recently_active(&self, channel_id: ChannelId, user_id: UserId) -> bool {
        self.state
            .channel_activity
            .lock()
            .unwrap()
            .get(&(channel_id, user_id))
            .is_some_and(|last| last.elapsed() < HIGHLIGHT_ACTIVE)
    }

    /// Returns true (and starts the cooldown) if the member can be sent a highlight now.
    pub fn take_highlight_cooldown(&self, user_id: UserId) -> bool {
        let mut cooldowns = self.state.highlight_cooldowns.lock().unwrap();
        let now = Instant::now();
        if cooldowns
            .get(&user_id)
            .is_some_and(|last| now.duration_since(*last) < HIGHLIGHT_COOLDOWN)
        {
            return false;
        }
        if cooldowns.len() > 10_000 {
            cooldowns.retain(|_, last| now.duration_since(*last) < HIGHLIGHT_COOLDOWN);
        }
        cooldowns.insert(user_id, now);
        true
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

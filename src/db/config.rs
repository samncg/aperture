use poise::serenity_prelude::GuildId;
use sqlx::SqlitePool;

use super::SqlId;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct GuildConfig {
    pub mod_log_channel: Option<i64>,
    pub message_log_channel: Option<i64>,
    pub levelup_channel: Option<i64>,
    pub levelup_messages: bool,
    pub currency_name: String,
    pub dm_on_action: bool,
    pub automod_invites: bool,
    pub automod_links: bool,
    pub automod_spam: bool,
    pub automod_max_mentions: i64,
    pub welcome_channel: Option<i64>,
    pub welcome_message: Option<String>,
    pub goodbye_channel: Option<i64>,
    pub goodbye_message: Option<String>,
    pub autorole: Option<i64>,
    pub warn_expiry_days: i64,
    pub raid_level: i64,
    pub appeals_channel: Option<i64>,
    pub ticket_category: Option<i64>,
    pub ticket_staff_role: Option<i64>,
    pub ticket_log_channel: Option<i64>,
    pub starboard_channel: Option<i64>,
    pub starboard_threshold: i64,
    pub starboard_emoji: String,
    pub voice_points: bool,
    pub verify_role: Option<i64>,
    pub verify_question: bool,
    pub verify_min_age_days: i64,
    pub alt_age_days: i64,
    pub birthday_channel: Option<i64>,
    pub birthday_role: Option<i64>,
    pub birthday_last_date: Option<String>,
    pub suggestions_channel: Option<i64>,
    pub tempvoice_hub: Option<i64>,
    pub tempvoice_category: Option<i64>,
    pub member_log_channel: Option<i64>,
    pub levelup_message: Option<String>,
    #[sqlx(skip)]
    pub blocked_words: Vec<String>,
    #[sqlx(skip)]
    pub autoresponders: Vec<AutoResponder>,
    /// Channels running counting or word chain.
    #[sqlx(skip)]
    pub game_channels: Vec<i64>,
}

/// A trigger the bot replies to automatically.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct AutoResponder {
    pub trigger: String,
    /// "contains", "exact" or "starts".
    pub mode: String,
    pub response: String,
}

pub const DEFAULT_WELCOME: &str = "Welcome to **{server}**, {user}. You're member #{membercount}.";
pub const DEFAULT_GOODBYE: &str = "**{username}** left the server.";

impl Default for GuildConfig {
    fn default() -> Self {
        Self {
            mod_log_channel: None,
            message_log_channel: None,
            levelup_channel: None,
            levelup_messages: true,
            currency_name: "coins".to_string(),
            dm_on_action: true,
            automod_invites: false,
            automod_links: false,
            automod_spam: false,
            automod_max_mentions: 0,
            welcome_channel: None,
            welcome_message: None,
            goodbye_channel: None,
            goodbye_message: None,
            autorole: None,
            warn_expiry_days: 0,
            raid_level: 0,
            appeals_channel: None,
            ticket_category: None,
            ticket_staff_role: None,
            ticket_log_channel: None,
            starboard_channel: None,
            starboard_threshold: 3,
            starboard_emoji: "⭐".to_string(),
            voice_points: true,
            verify_role: None,
            verify_question: false,
            verify_min_age_days: 0,
            alt_age_days: 0,
            birthday_channel: None,
            birthday_role: None,
            birthday_last_date: None,
            suggestions_channel: None,
            tempvoice_hub: None,
            tempvoice_category: None,
            member_log_channel: None,
            levelup_message: None,
            blocked_words: Vec::new(),
            autoresponders: Vec::new(),
            game_channels: Vec::new(),
        }
    }
}

impl GuildConfig {
    pub fn automod_active(&self) -> bool {
        self.automod_invites
            || self.automod_links
            || self.automod_spam
            || self.automod_max_mentions > 0
            || !self.blocked_words.is_empty()
    }

    /// Warnings created before this Unix time no longer count. 0 when warnings never expire.
    pub fn warning_cutoff(&self, now: i64) -> i64 {
        if self.warn_expiry_days > 0 {
            now - self.warn_expiry_days * 86_400
        } else {
            0
        }
    }
}

pub async fn load(pool: &SqlitePool, guild_id: GuildId) -> Result<GuildConfig, sqlx::Error> {
    let mut config = sqlx::query_as::<_, GuildConfig>(
        "SELECT mod_log_channel, message_log_channel, levelup_channel, levelup_messages,
                currency_name, dm_on_action, automod_invites, automod_links, automod_spam,
                automod_max_mentions, welcome_channel, welcome_message, goodbye_channel,
                goodbye_message, autorole, warn_expiry_days, raid_level, appeals_channel,
                ticket_category, ticket_staff_role, ticket_log_channel, starboard_channel,
                starboard_threshold, starboard_emoji, voice_points, verify_role, verify_question,
                verify_min_age_days, alt_age_days, birthday_channel, birthday_role,
                birthday_last_date, suggestions_channel, tempvoice_hub, tempvoice_category,
                member_log_channel, levelup_message
         FROM guild_config WHERE guild_id = ?",
    )
    .bind(guild_id.sql())
    .fetch_optional(pool)
    .await?
    .unwrap_or_default();

    config.blocked_words =
        sqlx::query_scalar("SELECT word FROM blocked_words WHERE guild_id = ? ORDER BY word")
            .bind(guild_id.sql())
            .fetch_all(pool)
            .await?;

    config.autoresponders = sqlx::query_as(
        "SELECT trigger, mode, response FROM autoresponders WHERE guild_id = ? ORDER BY trigger",
    )
    .bind(guild_id.sql())
    .fetch_all(pool)
    .await?;

    config.game_channels =
        sqlx::query_scalar("SELECT channel_id FROM channel_games WHERE guild_id = ?")
            .bind(guild_id.sql())
            .fetch_all(pool)
            .await?;

    Ok(config)
}

/// Declares each setting with its column, and generates the update query for it.
macro_rules! settings {
    ($($variant:ident($ty:ty) => $column:literal),* $(,)?) => {
        /// One server setting and its new value.
        pub enum Setting {
            $($variant($ty)),*
        }

        pub async fn set(
            pool: &SqlitePool,
            guild_id: GuildId,
            setting: Setting,
        ) -> Result<(), sqlx::Error> {
            sqlx::query(
                "INSERT INTO guild_config (guild_id) VALUES (?) ON CONFLICT (guild_id) DO NOTHING",
            )
            .bind(guild_id.sql())
            .execute(pool)
            .await?;

            let query = match setting {
                $(Setting::$variant(value) => sqlx::query(concat!(
                    "UPDATE guild_config SET ", $column, " = ? WHERE guild_id = ?"
                ))
                .bind(value),)*
            };
            query.bind(guild_id.sql()).execute(pool).await?;
            Ok(())
        }
    };
}

settings! {
    ModLog(Option<i64>) => "mod_log_channel",
    MessageLog(Option<i64>) => "message_log_channel",
    LevelupChannel(Option<i64>) => "levelup_channel",
    LevelupMessages(bool) => "levelup_messages",
    Currency(String) => "currency_name",
    DmOnAction(bool) => "dm_on_action",
    AutomodInvites(bool) => "automod_invites",
    AutomodLinks(bool) => "automod_links",
    AutomodSpam(bool) => "automod_spam",
    AutomodMaxMentions(i64) => "automod_max_mentions",
    WelcomeChannel(Option<i64>) => "welcome_channel",
    WelcomeMessage(Option<String>) => "welcome_message",
    GoodbyeChannel(Option<i64>) => "goodbye_channel",
    GoodbyeMessage(Option<String>) => "goodbye_message",
    Autorole(Option<i64>) => "autorole",
    WarnExpiryDays(i64) => "warn_expiry_days",
    RaidLevel(i64) => "raid_level",
    AppealsChannel(Option<i64>) => "appeals_channel",
    TicketCategory(Option<i64>) => "ticket_category",
    TicketStaffRole(Option<i64>) => "ticket_staff_role",
    TicketLogChannel(Option<i64>) => "ticket_log_channel",
    StarboardChannel(Option<i64>) => "starboard_channel",
    StarboardThreshold(i64) => "starboard_threshold",
    StarboardEmoji(String) => "starboard_emoji",
    VoicePoints(bool) => "voice_points",
    VerifyRole(Option<i64>) => "verify_role",
    VerifyQuestion(bool) => "verify_question",
    VerifyMinAgeDays(i64) => "verify_min_age_days",
    AltAgeDays(i64) => "alt_age_days",
    BirthdayChannel(Option<i64>) => "birthday_channel",
    BirthdayRole(Option<i64>) => "birthday_role",
    BirthdayLastDate(Option<String>) => "birthday_last_date",
    SuggestionsChannel(Option<i64>) => "suggestions_channel",
    TempvoiceHub(Option<i64>) => "tempvoice_hub",
    TempvoiceCategory(Option<i64>) => "tempvoice_category",
    MemberLog(Option<i64>) => "member_log_channel",
    LevelupMessage(Option<String>) => "levelup_message",
}

/// Returns false if the word was already blocked.
pub async fn add_blocked_word(
    pool: &SqlitePool,
    guild_id: GuildId,
    word: &str,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "INSERT INTO blocked_words (guild_id, word) VALUES (?, ?) ON CONFLICT DO NOTHING",
    )
    .bind(guild_id.sql())
    .bind(word)
    .execute(pool)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// Returns false if the word wasn't blocked.
pub async fn remove_blocked_word(
    pool: &SqlitePool,
    guild_id: GuildId,
    word: &str,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query("DELETE FROM blocked_words WHERE guild_id = ? AND word = ?")
        .bind(guild_id.sql())
        .bind(word)
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// Adds or replaces an auto-responder.
pub async fn set_autoresponder(
    pool: &SqlitePool,
    guild_id: GuildId,
    responder: &AutoResponder,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO autoresponders (guild_id, trigger, mode, response) VALUES (?, ?, ?, ?)
         ON CONFLICT (guild_id, trigger) DO UPDATE SET mode = excluded.mode, response = excluded.response",
    )
    .bind(guild_id.sql())
    .bind(&responder.trigger)
    .bind(&responder.mode)
    .bind(&responder.response)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn remove_autoresponder(
    pool: &SqlitePool,
    guild_id: GuildId,
    trigger: &str,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query("DELETE FROM autoresponders WHERE guild_id = ? AND trigger = ?")
        .bind(guild_id.sql())
        .bind(trigger.trim())
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// Every server that has birthdays turned on, for the daily check.
pub async fn birthday_guilds(pool: &SqlitePool) -> Result<Vec<i64>, sqlx::Error> {
    sqlx::query_scalar("SELECT guild_id FROM guild_config WHERE birthday_channel IS NOT NULL")
        .fetch_all(pool)
        .await
}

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
    #[sqlx(skip)]
    pub blocked_words: Vec<String>,
}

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
            blocked_words: Vec::new(),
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
}

pub async fn load(pool: &SqlitePool, guild_id: GuildId) -> Result<GuildConfig, sqlx::Error> {
    let mut config = sqlx::query_as::<_, GuildConfig>(
        "SELECT mod_log_channel, message_log_channel, levelup_channel, levelup_messages,
                currency_name, dm_on_action, automod_invites, automod_links, automod_spam,
                automod_max_mentions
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

    Ok(config)
}

/// One server setting and its new value.
pub enum Setting {
    ModLog(Option<i64>),
    MessageLog(Option<i64>),
    LevelupChannel(Option<i64>),
    LevelupMessages(bool),
    Currency(String),
    DmOnAction(bool),
    AutomodInvites(bool),
    AutomodLinks(bool),
    AutomodSpam(bool),
    AutomodMaxMentions(i64),
}

pub async fn set(
    pool: &SqlitePool,
    guild_id: GuildId,
    setting: Setting,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO guild_config (guild_id) VALUES (?) ON CONFLICT (guild_id) DO NOTHING")
        .bind(guild_id.sql())
        .execute(pool)
        .await?;

    let query = match setting {
        Setting::ModLog(v) => {
            sqlx::query("UPDATE guild_config SET mod_log_channel = ? WHERE guild_id = ?").bind(v)
        }
        Setting::MessageLog(v) => {
            sqlx::query("UPDATE guild_config SET message_log_channel = ? WHERE guild_id = ?")
                .bind(v)
        }
        Setting::LevelupChannel(v) => {
            sqlx::query("UPDATE guild_config SET levelup_channel = ? WHERE guild_id = ?").bind(v)
        }
        Setting::LevelupMessages(v) => {
            sqlx::query("UPDATE guild_config SET levelup_messages = ? WHERE guild_id = ?").bind(v)
        }
        Setting::Currency(v) => {
            sqlx::query("UPDATE guild_config SET currency_name = ? WHERE guild_id = ?").bind(v)
        }
        Setting::DmOnAction(v) => {
            sqlx::query("UPDATE guild_config SET dm_on_action = ? WHERE guild_id = ?").bind(v)
        }
        Setting::AutomodInvites(v) => {
            sqlx::query("UPDATE guild_config SET automod_invites = ? WHERE guild_id = ?").bind(v)
        }
        Setting::AutomodLinks(v) => {
            sqlx::query("UPDATE guild_config SET automod_links = ? WHERE guild_id = ?").bind(v)
        }
        Setting::AutomodSpam(v) => {
            sqlx::query("UPDATE guild_config SET automod_spam = ? WHERE guild_id = ?").bind(v)
        }
        Setting::AutomodMaxMentions(v) => {
            sqlx::query("UPDATE guild_config SET automod_max_mentions = ? WHERE guild_id = ?")
                .bind(v)
        }
    };
    query.bind(guild_id.sql()).execute(pool).await?;
    Ok(())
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

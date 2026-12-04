//! AFK statuses, sticky messages and keyword highlights.

use poise::serenity_prelude::{ChannelId, GuildId, MessageId, UserId};
use sqlx::SqlitePool;

use super::SqlId;
use crate::util;

// --- AFK --------------------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Afk {
    pub guild_id: i64,
    pub user_id: i64,
    pub reason: String,
    pub since: i64,
}

pub async fn set_afk(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    reason: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO afk (guild_id, user_id, reason, since) VALUES (?, ?, ?, ?)
         ON CONFLICT (guild_id, user_id) DO UPDATE SET reason = excluded.reason, since = excluded.since",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(reason)
    .bind(util::now())
    .execute(pool)
    .await?;
    Ok(())
}

/// Clears an AFK status and returns it, if there was one.
pub async fn clear_afk(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
) -> Result<Option<Afk>, sqlx::Error> {
    sqlx::query_as(
        "DELETE FROM afk WHERE guild_id = ? AND user_id = ?
         RETURNING guild_id, user_id, reason, since",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .fetch_optional(pool)
    .await
}

/// Every AFK status, loaded into memory at startup.
pub async fn all_afk(pool: &SqlitePool) -> Result<Vec<Afk>, sqlx::Error> {
    sqlx::query_as("SELECT guild_id, user_id, reason, since FROM afk")
        .fetch_all(pool)
        .await
}

// --- Sticky messages ----------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Sticky {
    pub channel_id: i64,
    pub content: String,
    pub last_message: Option<i64>,
}

pub async fn set_sticky(
    pool: &SqlitePool,
    guild_id: GuildId,
    channel_id: ChannelId,
    content: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO sticky_messages (channel_id, guild_id, content) VALUES (?, ?, ?)
         ON CONFLICT (channel_id) DO UPDATE SET content = excluded.content",
    )
    .bind(channel_id.sql())
    .bind(guild_id.sql())
    .bind(content)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn get_sticky(
    pool: &SqlitePool,
    channel_id: ChannelId,
) -> Result<Option<Sticky>, sqlx::Error> {
    sqlx::query_as(
        "SELECT channel_id, content, last_message FROM sticky_messages WHERE channel_id = ?",
    )
    .bind(channel_id.sql())
    .fetch_optional(pool)
    .await
}

pub async fn guild_stickies(
    pool: &SqlitePool,
    guild_id: GuildId,
) -> Result<Vec<Sticky>, sqlx::Error> {
    sqlx::query_as(
        "SELECT channel_id, content, last_message FROM sticky_messages
         WHERE guild_id = ? ORDER BY channel_id",
    )
    .bind(guild_id.sql())
    .fetch_all(pool)
    .await
}

/// Every channel with a sticky message, loaded into memory at startup.
pub async fn sticky_channels(pool: &SqlitePool) -> Result<Vec<i64>, sqlx::Error> {
    sqlx::query_scalar("SELECT channel_id FROM sticky_messages")
        .fetch_all(pool)
        .await
}

pub async fn set_sticky_message(
    pool: &SqlitePool,
    channel_id: ChannelId,
    message_id: MessageId,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE sticky_messages SET last_message = ? WHERE channel_id = ?")
        .bind(message_id.get() as i64)
        .bind(channel_id.sql())
        .execute(pool)
        .await?;
    Ok(())
}

/// Removes a sticky message and returns it, if there was one.
pub async fn remove_sticky(
    pool: &SqlitePool,
    guild_id: GuildId,
    channel_id: ChannelId,
) -> Result<Option<Sticky>, sqlx::Error> {
    sqlx::query_as(
        "DELETE FROM sticky_messages WHERE guild_id = ? AND channel_id = ?
         RETURNING channel_id, content, last_message",
    )
    .bind(guild_id.sql())
    .bind(channel_id.sql())
    .fetch_optional(pool)
    .await
}

// --- Highlights ---------------------------------------------------------------

/// The most words one member can follow in a server.
pub const MAX_HIGHLIGHTS: i64 = 15;

/// Returns false if the member already follows the word.
pub async fn add_highlight(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    word: &str,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "INSERT INTO highlights (guild_id, user_id, word) VALUES (?, ?, ?) ON CONFLICT DO NOTHING",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(word)
    .execute(pool)
    .await?;
    Ok(result.rows_affected() > 0)
}

pub async fn remove_highlight(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    word: &str,
) -> Result<bool, sqlx::Error> {
    let result =
        sqlx::query("DELETE FROM highlights WHERE guild_id = ? AND user_id = ? AND word = ?")
            .bind(guild_id.sql())
            .bind(user_id.sql())
            .bind(word)
            .execute(pool)
            .await?;
    Ok(result.rows_affected() > 0)
}

pub async fn clear_highlights(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
) -> Result<u64, sqlx::Error> {
    let result = sqlx::query("DELETE FROM highlights WHERE guild_id = ? AND user_id = ?")
        .bind(guild_id.sql())
        .bind(user_id.sql())
        .execute(pool)
        .await?;
    Ok(result.rows_affected())
}

pub async fn user_highlights(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT word FROM highlights WHERE guild_id = ? AND user_id = ? ORDER BY word",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .fetch_all(pool)
    .await
}

/// Every (member, word) pair followed in a server.
pub async fn guild_highlights(
    pool: &SqlitePool,
    guild_id: GuildId,
) -> Result<Vec<(i64, String)>, sqlx::Error> {
    sqlx::query_as("SELECT user_id, word FROM highlights WHERE guild_id = ?")
        .bind(guild_id.sql())
        .fetch_all(pool)
        .await
}

use poise::serenity_prelude::{ChannelId, GuildId, MessageId, UserId};
use sqlx::SqlitePool;

use super::SqlId;
use crate::util;

// --- Counting and word chain ----------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ChannelGame {
    pub channel_id: i64,
    /// "counting" or "wordchain".
    pub kind: String,
    pub count: i64,
    pub last_user: Option<i64>,
    pub last_word: Option<String>,
    pub high_score: i64,
}

pub async fn game_in(
    pool: &SqlitePool,
    channel_id: ChannelId,
) -> Result<Option<ChannelGame>, sqlx::Error> {
    sqlx::query_as(
        "SELECT channel_id, kind, count, last_user, last_word, high_score
         FROM channel_games WHERE channel_id = ?",
    )
    .bind(channel_id.sql())
    .fetch_optional(pool)
    .await
}

pub async fn guild_games(
    pool: &SqlitePool,
    guild_id: GuildId,
) -> Result<Vec<ChannelGame>, sqlx::Error> {
    sqlx::query_as(
        "SELECT channel_id, kind, count, last_user, last_word, high_score
         FROM channel_games WHERE guild_id = ?",
    )
    .bind(guild_id.sql())
    .fetch_all(pool)
    .await
}

pub async fn set_game(
    pool: &SqlitePool,
    guild_id: GuildId,
    channel_id: ChannelId,
    kind: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO channel_games (channel_id, guild_id, kind) VALUES (?, ?, ?)
         ON CONFLICT (channel_id) DO UPDATE SET kind = excluded.kind, count = 0,
             last_user = NULL, last_word = NULL",
    )
    .bind(channel_id.sql())
    .bind(guild_id.sql())
    .bind(kind)
    .execute(pool)
    .await?;
    clear_chain(pool, channel_id).await
}

pub async fn remove_game(pool: &SqlitePool, channel_id: ChannelId) -> Result<bool, sqlx::Error> {
    clear_chain(pool, channel_id).await?;
    let result = sqlx::query("DELETE FROM channel_games WHERE channel_id = ?")
        .bind(channel_id.sql())
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// Records a correct turn. `expected_count` guards against two messages racing.
pub async fn advance_game(
    pool: &SqlitePool,
    channel_id: ChannelId,
    expected_count: i64,
    user_id: UserId,
    word: Option<&str>,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE channel_games
         SET count = count + 1, last_user = ?, last_word = ?, high_score = MAX(high_score, count + 1)
         WHERE channel_id = ? AND count = ?",
    )
    .bind(user_id.sql())
    .bind(word)
    .bind(channel_id.sql())
    .bind(expected_count)
    .execute(pool)
    .await?;
    if let Some(word) = word {
        sqlx::query("INSERT OR IGNORE INTO chain_words (channel_id, word) VALUES (?, ?)")
            .bind(channel_id.sql())
            .bind(word)
            .execute(pool)
            .await?;
    }
    Ok(result.rows_affected() > 0)
}

pub async fn reset_game(pool: &SqlitePool, channel_id: ChannelId) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE channel_games SET count = 0, last_user = NULL, last_word = NULL WHERE channel_id = ?",
    )
    .bind(channel_id.sql())
    .execute(pool)
    .await?;
    clear_chain(pool, channel_id).await
}

pub async fn word_used(
    pool: &SqlitePool,
    channel_id: ChannelId,
    word: &str,
) -> Result<bool, sqlx::Error> {
    let found: Option<i64> =
        sqlx::query_scalar("SELECT 1 FROM chain_words WHERE channel_id = ? AND word = ?")
            .bind(channel_id.sql())
            .bind(word)
            .fetch_optional(pool)
            .await?;
    Ok(found.is_some())
}

async fn clear_chain(pool: &SqlitePool, channel_id: ChannelId) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM chain_words WHERE channel_id = ?")
        .bind(channel_id.sql())
        .execute(pool)
        .await?;
    Ok(())
}

// --- Birthdays ------------------------------------------------------------

pub async fn set_birthday(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    month: i64,
    day: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO birthdays (guild_id, user_id, month, day) VALUES (?, ?, ?, ?)
         ON CONFLICT (guild_id, user_id) DO UPDATE SET month = excluded.month, day = excluded.day",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(month)
    .bind(day)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn remove_birthday(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query("DELETE FROM birthdays WHERE guild_id = ? AND user_id = ?")
        .bind(guild_id.sql())
        .bind(user_id.sql())
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// Every birthday in the server as (user_id, month, day).
pub async fn birthdays(
    pool: &SqlitePool,
    guild_id: GuildId,
) -> Result<Vec<(i64, i64, i64)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT user_id, month, day FROM birthdays WHERE guild_id = ? ORDER BY month, day",
    )
    .bind(guild_id.sql())
    .fetch_all(pool)
    .await
}

pub async fn birthdays_on(
    pool: &SqlitePool,
    guild_id: GuildId,
    month: i64,
    day: i64,
) -> Result<Vec<i64>, sqlx::Error> {
    sqlx::query_scalar("SELECT user_id FROM birthdays WHERE guild_id = ? AND month = ? AND day = ?")
        .bind(guild_id.sql())
        .bind(month)
        .bind(day)
        .fetch_all(pool)
        .await
}

// --- Polls ----------------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Poll {
    pub poll_id: i64,
    pub channel_id: i64,
    pub message_id: i64,
    pub question: String,
    pub options: String,
    pub ends_at: i64,
    pub ended: bool,
}

impl Poll {
    pub fn option_list(&self) -> Vec<&str> {
        self.options.lines().collect()
    }
}

pub async fn create_poll(
    pool: &SqlitePool,
    guild_id: GuildId,
    channel_id: ChannelId,
    author_id: UserId,
    question: &str,
    options: &[String],
    ends_at: i64,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO polls (guild_id, channel_id, author_id, question, options, ends_at)
         VALUES (?, ?, ?, ?, ?, ?) RETURNING poll_id",
    )
    .bind(guild_id.sql())
    .bind(channel_id.sql())
    .bind(author_id.sql())
    .bind(question)
    .bind(options.join("\n"))
    .bind(ends_at)
    .fetch_one(pool)
    .await
}

pub async fn set_poll_message(
    pool: &SqlitePool,
    poll_id: i64,
    message_id: MessageId,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE polls SET message_id = ? WHERE poll_id = ?")
        .bind(message_id.get() as i64)
        .bind(poll_id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn get_poll(pool: &SqlitePool, poll_id: i64) -> Result<Option<Poll>, sqlx::Error> {
    sqlx::query_as(
        "SELECT poll_id, guild_id, channel_id, message_id, author_id, question, options, ends_at, ended
         FROM polls WHERE poll_id = ?",
    )
    .bind(poll_id)
    .fetch_optional(pool)
    .await
}

/// Marks polls that have run out as ended and returns them.
pub async fn take_due_polls(pool: &SqlitePool, now: i64) -> Result<Vec<Poll>, sqlx::Error> {
    sqlx::query_as(
        "UPDATE polls SET ended = 1 WHERE ended = 0 AND ends_at <= ?
         RETURNING poll_id, guild_id, channel_id, message_id, author_id, question, options, ends_at, ended",
    )
    .bind(now)
    .fetch_all(pool)
    .await
}

/// Votes for an option, or removes the vote if it was already for that option.
/// Returns the option the member now has selected.
pub async fn vote(
    pool: &SqlitePool,
    poll_id: i64,
    user_id: UserId,
    option: i64,
) -> Result<Option<i64>, sqlx::Error> {
    let current: Option<i64> =
        sqlx::query_scalar("SELECT option FROM poll_votes WHERE poll_id = ? AND user_id = ?")
            .bind(poll_id)
            .bind(user_id.sql())
            .fetch_optional(pool)
            .await?;
    if current == Some(option) {
        sqlx::query("DELETE FROM poll_votes WHERE poll_id = ? AND user_id = ?")
            .bind(poll_id)
            .bind(user_id.sql())
            .execute(pool)
            .await?;
        return Ok(None);
    }
    sqlx::query(
        "INSERT INTO poll_votes (poll_id, user_id, option) VALUES (?, ?, ?)
         ON CONFLICT (poll_id, user_id) DO UPDATE SET option = excluded.option",
    )
    .bind(poll_id)
    .bind(user_id.sql())
    .bind(option)
    .execute(pool)
    .await?;
    Ok(Some(option))
}

/// Vote counts per option index.
pub async fn tally(
    pool: &SqlitePool,
    poll_id: i64,
    options: usize,
) -> Result<Vec<i64>, sqlx::Error> {
    let rows: Vec<(i64, i64)> =
        sqlx::query_as("SELECT option, COUNT(*) FROM poll_votes WHERE poll_id = ? GROUP BY option")
            .bind(poll_id)
            .fetch_all(pool)
            .await?;
    let mut counts = vec![0; options];
    for (option, count) in rows {
        if let Some(slot) = counts.get_mut(option as usize) {
            *slot = count;
        }
    }
    Ok(counts)
}

// --- Suggestions ----------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Suggestion {
    pub suggestion_id: i64,
    pub guild_id: i64,
    pub channel_id: i64,
    pub message_id: i64,
    pub author_id: i64,
    pub text: String,
    pub status: String,
    pub response: Option<String>,
}

pub async fn create_suggestion(
    pool: &SqlitePool,
    guild_id: GuildId,
    channel_id: ChannelId,
    author_id: UserId,
    text: &str,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO suggestions (guild_id, channel_id, author_id, text, created_at)
         VALUES (?, ?, ?, ?, ?) RETURNING suggestion_id",
    )
    .bind(guild_id.sql())
    .bind(channel_id.sql())
    .bind(author_id.sql())
    .bind(text)
    .bind(util::now())
    .fetch_one(pool)
    .await
}

pub async fn set_suggestion_message(
    pool: &SqlitePool,
    suggestion_id: i64,
    message_id: MessageId,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE suggestions SET message_id = ? WHERE suggestion_id = ?")
        .bind(message_id.get() as i64)
        .bind(suggestion_id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn get_suggestion(
    pool: &SqlitePool,
    suggestion_id: i64,
) -> Result<Option<Suggestion>, sqlx::Error> {
    sqlx::query_as(
        "SELECT suggestion_id, guild_id, channel_id, message_id, author_id, text, status, response, created_at
         FROM suggestions WHERE suggestion_id = ?",
    )
    .bind(suggestion_id)
    .fetch_optional(pool)
    .await
}

pub async fn set_suggestion_status(
    pool: &SqlitePool,
    suggestion_id: i64,
    status: &str,
    response: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE suggestions SET status = ?, response = ? WHERE suggestion_id = ?")
        .bind(status)
        .bind(response)
        .bind(suggestion_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Casts an up or down vote; voting the same way again removes it.
pub async fn suggestion_vote(
    pool: &SqlitePool,
    suggestion_id: i64,
    user_id: UserId,
    up: bool,
) -> Result<Option<bool>, sqlx::Error> {
    let current: Option<bool> = sqlx::query_scalar(
        "SELECT up FROM suggestion_votes WHERE suggestion_id = ? AND user_id = ?",
    )
    .bind(suggestion_id)
    .bind(user_id.sql())
    .fetch_optional(pool)
    .await?;
    if current == Some(up) {
        sqlx::query("DELETE FROM suggestion_votes WHERE suggestion_id = ? AND user_id = ?")
            .bind(suggestion_id)
            .bind(user_id.sql())
            .execute(pool)
            .await?;
        return Ok(None);
    }
    sqlx::query(
        "INSERT INTO suggestion_votes (suggestion_id, user_id, up) VALUES (?, ?, ?)
         ON CONFLICT (suggestion_id, user_id) DO UPDATE SET up = excluded.up",
    )
    .bind(suggestion_id)
    .bind(user_id.sql())
    .bind(up)
    .execute(pool)
    .await?;
    Ok(Some(up))
}

/// (upvotes, downvotes)
pub async fn suggestion_votes(
    pool: &SqlitePool,
    suggestion_id: i64,
) -> Result<(i64, i64), sqlx::Error> {
    sqlx::query_as(
        "SELECT COALESCE(SUM(up), 0), COALESCE(SUM(1 - up), 0)
         FROM suggestion_votes WHERE suggestion_id = ?",
    )
    .bind(suggestion_id)
    .fetch_one(pool)
    .await
}

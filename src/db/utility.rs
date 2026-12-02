use poise::serenity_prelude::{ChannelId, GuildId, MessageId, UserId};
use sqlx::SqlitePool;

use super::SqlId;
use crate::util;

// --- Reminders ------------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Reminder {
    pub reminder_id: i64,
    pub user_id: i64,
    pub channel_id: i64,
    pub text: String,
    pub dm: bool,
    pub created_at: i64,
    pub due_at: i64,
}

pub async fn add_reminder(
    pool: &SqlitePool,
    user_id: UserId,
    channel_id: ChannelId,
    text: &str,
    dm: bool,
    due_at: i64,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO reminders (user_id, channel_id, text, dm, created_at, due_at)
         VALUES (?, ?, ?, ?, ?, ?) RETURNING reminder_id",
    )
    .bind(user_id.sql())
    .bind(channel_id.sql())
    .bind(text)
    .bind(dm)
    .bind(util::now())
    .bind(due_at)
    .fetch_one(pool)
    .await
}

pub async fn user_reminders(
    pool: &SqlitePool,
    user_id: UserId,
) -> Result<Vec<Reminder>, sqlx::Error> {
    sqlx::query_as(
        "SELECT reminder_id, user_id, channel_id, text, dm, created_at, due_at
         FROM reminders WHERE user_id = ? ORDER BY due_at",
    )
    .bind(user_id.sql())
    .fetch_all(pool)
    .await
}

pub async fn cancel_reminder(
    pool: &SqlitePool,
    user_id: UserId,
    reminder_id: i64,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query("DELETE FROM reminders WHERE user_id = ? AND reminder_id = ?")
        .bind(user_id.sql())
        .bind(reminder_id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// Removes and returns reminders that are due.
pub async fn take_due_reminders(pool: &SqlitePool, now: i64) -> Result<Vec<Reminder>, sqlx::Error> {
    sqlx::query_as(
        "DELETE FROM reminders WHERE reminder_id IN
             (SELECT reminder_id FROM reminders WHERE due_at <= ? LIMIT 50)
         RETURNING reminder_id, user_id, channel_id, text, dm, created_at, due_at",
    )
    .bind(now)
    .fetch_all(pool)
    .await
}

// --- Message templates ----------------------------------------------------

#[derive(Debug, Clone, Default, sqlx::FromRow)]
pub struct Template {
    pub name: String,
    pub title: Option<String>,
    pub body: String,
    pub colour: Option<String>,
    pub image: Option<String>,
    pub footer: Option<String>,
    pub plain: bool,
}

pub async fn save_template(
    pool: &SqlitePool,
    guild_id: GuildId,
    template: &Template,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO message_templates (guild_id, name, title, body, colour, image, footer, plain)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (guild_id, name) DO UPDATE SET
             title = excluded.title, body = excluded.body, colour = excluded.colour,
             image = excluded.image, footer = excluded.footer, plain = excluded.plain",
    )
    .bind(guild_id.sql())
    .bind(&template.name)
    .bind(&template.title)
    .bind(&template.body)
    .bind(&template.colour)
    .bind(&template.image)
    .bind(&template.footer)
    .bind(template.plain)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn get_template(
    pool: &SqlitePool,
    guild_id: GuildId,
    name: &str,
) -> Result<Option<Template>, sqlx::Error> {
    sqlx::query_as(
        "SELECT name, title, body, colour, image, footer, plain
         FROM message_templates WHERE guild_id = ? AND name = ?",
    )
    .bind(guild_id.sql())
    .bind(name.trim())
    .fetch_optional(pool)
    .await
}

pub async fn list_templates(
    pool: &SqlitePool,
    guild_id: GuildId,
) -> Result<Vec<Template>, sqlx::Error> {
    sqlx::query_as(
        "SELECT name, title, body, colour, image, footer, plain
         FROM message_templates WHERE guild_id = ? ORDER BY name",
    )
    .bind(guild_id.sql())
    .fetch_all(pool)
    .await
}

pub async fn delete_template(
    pool: &SqlitePool,
    guild_id: GuildId,
    name: &str,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query("DELETE FROM message_templates WHERE guild_id = ? AND name = ?")
        .bind(guild_id.sql())
        .bind(name.trim())
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}

// --- Countdowns -----------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Countdown {
    pub channel_id: i64,
    pub message_id: i64,
    pub title: String,
    pub end_message: Option<String>,
    pub ends_at: i64,
}

pub async fn create_countdown(
    pool: &SqlitePool,
    guild_id: GuildId,
    channel_id: ChannelId,
    title: &str,
    end_message: Option<&str>,
    ends_at: i64,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO countdowns (guild_id, channel_id, title, end_message, ends_at)
         VALUES (?, ?, ?, ?, ?) RETURNING countdown_id",
    )
    .bind(guild_id.sql())
    .bind(channel_id.sql())
    .bind(title)
    .bind(end_message)
    .bind(ends_at)
    .fetch_one(pool)
    .await
}

pub async fn set_countdown_message(
    pool: &SqlitePool,
    countdown_id: i64,
    message_id: MessageId,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE countdowns SET message_id = ? WHERE countdown_id = ?")
        .bind(message_id.get() as i64)
        .bind(countdown_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Marks countdowns that have finished as done and returns them.
pub async fn take_due_countdowns(
    pool: &SqlitePool,
    now: i64,
) -> Result<Vec<Countdown>, sqlx::Error> {
    sqlx::query_as(
        "UPDATE countdowns SET done = 1 WHERE done = 0 AND ends_at <= ?
         RETURNING channel_id, message_id, title, end_message, ends_at",
    )
    .bind(now)
    .fetch_all(pool)
    .await
}

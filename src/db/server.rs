use poise::serenity_prelude::{ChannelId, GuildId, UserId};
use sqlx::SqlitePool;

use super::SqlId;

// --- Scheduled messages ---------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Schedule {
    pub schedule_id: i64,
    pub guild_id: i64,
    pub channel_id: i64,
    pub template: String,
    pub interval_secs: i64,
    pub next_run: i64,
}

pub async fn add_schedule(
    pool: &SqlitePool,
    guild_id: GuildId,
    channel_id: ChannelId,
    template: &str,
    interval_secs: i64,
    next_run: i64,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO scheduled_messages (guild_id, channel_id, template, interval_secs, next_run)
         VALUES (?, ?, ?, ?, ?) RETURNING schedule_id",
    )
    .bind(guild_id.sql())
    .bind(channel_id.sql())
    .bind(template)
    .bind(interval_secs)
    .bind(next_run)
    .fetch_one(pool)
    .await
}

pub async fn guild_schedules(
    pool: &SqlitePool,
    guild_id: GuildId,
) -> Result<Vec<Schedule>, sqlx::Error> {
    sqlx::query_as(
        "SELECT schedule_id, guild_id, channel_id, template, interval_secs, next_run
         FROM scheduled_messages WHERE guild_id = ? ORDER BY next_run",
    )
    .bind(guild_id.sql())
    .fetch_all(pool)
    .await
}

pub async fn remove_schedule(
    pool: &SqlitePool,
    guild_id: GuildId,
    schedule_id: i64,
) -> Result<bool, sqlx::Error> {
    let result =
        sqlx::query("DELETE FROM scheduled_messages WHERE guild_id = ? AND schedule_id = ?")
            .bind(guild_id.sql())
            .bind(schedule_id)
            .execute(pool)
            .await?;
    Ok(result.rows_affected() > 0)
}

/// Schedules that are due, with their next run already moved forward past `now`.
pub async fn take_due_schedules(pool: &SqlitePool, now: i64) -> Result<Vec<Schedule>, sqlx::Error> {
    sqlx::query_as(
        "UPDATE scheduled_messages
         SET next_run = next_run + interval_secs * ((? - next_run) / interval_secs + 1)
         WHERE next_run <= ?
         RETURNING schedule_id, guild_id, channel_id, template, interval_secs, next_run",
    )
    .bind(now)
    .bind(now)
    .fetch_all(pool)
    .await
}

// --- Temporary voice channels ---------------------------------------------

pub async fn add_temp_voice(
    pool: &SqlitePool,
    guild_id: GuildId,
    channel_id: ChannelId,
    owner_id: UserId,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO temp_voice (channel_id, guild_id, owner_id) VALUES (?, ?, ?)")
        .bind(channel_id.sql())
        .bind(guild_id.sql())
        .bind(owner_id.sql())
        .execute(pool)
        .await?;
    Ok(())
}

/// The owner of a temporary voice channel, if it is one.
pub async fn temp_voice_owner(
    pool: &SqlitePool,
    channel_id: ChannelId,
) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar("SELECT owner_id FROM temp_voice WHERE channel_id = ?")
        .bind(channel_id.sql())
        .fetch_optional(pool)
        .await
}

pub async fn set_temp_voice_owner(
    pool: &SqlitePool,
    channel_id: ChannelId,
    owner_id: UserId,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE temp_voice SET owner_id = ? WHERE channel_id = ?")
        .bind(owner_id.sql())
        .bind(channel_id.sql())
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn remove_temp_voice(
    pool: &SqlitePool,
    channel_id: ChannelId,
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM temp_voice WHERE channel_id = ?")
        .bind(channel_id.sql())
        .execute(pool)
        .await?;
    Ok(())
}

// --- Server stats channels ------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct StatChannel {
    pub channel_id: i64,
    pub guild_id: i64,
    pub kind: String,
    pub label: String,
    pub last_value: Option<String>,
}

pub async fn add_stat_channel(
    pool: &SqlitePool,
    guild_id: GuildId,
    channel_id: ChannelId,
    kind: &str,
    label: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO stat_channels (channel_id, guild_id, kind, label) VALUES (?, ?, ?, ?)",
    )
    .bind(channel_id.sql())
    .bind(guild_id.sql())
    .bind(kind)
    .bind(label)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn stat_channels(pool: &SqlitePool) -> Result<Vec<StatChannel>, sqlx::Error> {
    sqlx::query_as("SELECT channel_id, guild_id, kind, label, last_value FROM stat_channels")
        .fetch_all(pool)
        .await
}

pub async fn guild_stat_channels(
    pool: &SqlitePool,
    guild_id: GuildId,
) -> Result<Vec<StatChannel>, sqlx::Error> {
    sqlx::query_as(
        "SELECT channel_id, guild_id, kind, label, last_value FROM stat_channels WHERE guild_id = ?",
    )
    .bind(guild_id.sql())
    .fetch_all(pool)
    .await
}

pub async fn set_stat_value(
    pool: &SqlitePool,
    channel_id: ChannelId,
    value: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE stat_channels SET last_value = ? WHERE channel_id = ?")
        .bind(value)
        .bind(channel_id.sql())
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn remove_stat_channel(
    pool: &SqlitePool,
    guild_id: GuildId,
    channel_id: ChannelId,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query("DELETE FROM stat_channels WHERE guild_id = ? AND channel_id = ?")
        .bind(guild_id.sql())
        .bind(channel_id.sql())
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}

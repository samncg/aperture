use poise::serenity_prelude::{GuildId, UserId};
use sqlx::SqlitePool;

use super::SqlId;
use crate::util;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Case {
    pub case_id: i64,
    pub action: String,
    pub user_id: i64,
    pub moderator_id: i64,
    pub reason: Option<String>,
    pub duration_secs: Option<i64>,
    pub active: bool,
    pub created_at: i64,
}

pub struct NewCase<'a> {
    pub guild_id: GuildId,
    pub action: &'a str,
    pub user_id: UserId,
    pub moderator_id: UserId,
    pub reason: Option<&'a str>,
    pub duration_secs: Option<i64>,
}

/// Creates a case with the server's next case number.
pub async fn create_case(pool: &SqlitePool, new: NewCase<'_>) -> Result<Case, sqlx::Error> {
    let mut tx = pool.begin().await?;

    let case_id: i64 = sqlx::query_scalar(
        "INSERT INTO guild_config (guild_id, case_counter) VALUES (?, 1)
         ON CONFLICT (guild_id) DO UPDATE SET case_counter = case_counter + 1
         RETURNING case_counter",
    )
    .bind(new.guild_id.sql())
    .fetch_one(&mut *tx)
    .await?;

    let created_at = util::now();
    sqlx::query(
        "INSERT INTO cases (guild_id, case_id, action, user_id, moderator_id, reason, duration_secs, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(new.guild_id.sql())
    .bind(case_id)
    .bind(new.action)
    .bind(new.user_id.sql())
    .bind(new.moderator_id.sql())
    .bind(new.reason)
    .bind(new.duration_secs)
    .bind(created_at)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(Case {
        case_id,
        action: new.action.to_string(),
        user_id: new.user_id.sql(),
        moderator_id: new.moderator_id.sql(),
        reason: new.reason.map(str::to_string),
        duration_secs: new.duration_secs,
        active: true,
        created_at,
    })
}

pub async fn get_case(
    pool: &SqlitePool,
    guild_id: GuildId,
    case_id: i64,
) -> Result<Option<Case>, sqlx::Error> {
    sqlx::query_as(
        "SELECT case_id, action, user_id, moderator_id, reason, duration_secs, active, created_at
         FROM cases WHERE guild_id = ? AND case_id = ?",
    )
    .bind(guild_id.sql())
    .bind(case_id)
    .fetch_optional(pool)
    .await
}

pub async fn cases_for_user(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
) -> Result<Vec<Case>, sqlx::Error> {
    sqlx::query_as(
        "SELECT case_id, action, user_id, moderator_id, reason, duration_secs, active, created_at
         FROM cases WHERE guild_id = ? AND user_id = ? ORDER BY case_id DESC",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .fetch_all(pool)
    .await
}

/// The server's latest cases, newest first.
pub async fn recent_cases(
    pool: &SqlitePool,
    guild_id: GuildId,
    limit: i64,
) -> Result<Vec<Case>, sqlx::Error> {
    sqlx::query_as(
        "SELECT case_id, action, user_id, moderator_id, reason, duration_secs, active, created_at
         FROM cases WHERE guild_id = ? ORDER BY case_id DESC LIMIT ?",
    )
    .bind(guild_id.sql())
    .bind(limit)
    .fetch_all(pool)
    .await
}

/// How many cases the server has, and how many were opened since `since`.
pub async fn count_cases(
    pool: &SqlitePool,
    guild_id: GuildId,
    since: i64,
) -> Result<(i64, i64), sqlx::Error> {
    sqlx::query_as(
        "SELECT COUNT(*), COALESCE(SUM(created_at >= ?), 0) FROM cases WHERE guild_id = ?",
    )
    .bind(since)
    .bind(guild_id.sql())
    .fetch_one(pool)
    .await
}

/// Uncleared warnings created after `since` (see `GuildConfig::warning_cutoff`).
pub async fn active_warnings(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    since: i64,
) -> Result<Vec<Case>, sqlx::Error> {
    sqlx::query_as(
        "SELECT case_id, action, user_id, moderator_id, reason, duration_secs, active, created_at
         FROM cases WHERE guild_id = ? AND user_id = ? AND action = 'warn' AND active = 1
           AND created_at > ?
         ORDER BY case_id DESC",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(since)
    .fetch_all(pool)
    .await
}

pub async fn count_active_warnings(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    since: i64,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM cases
         WHERE guild_id = ? AND user_id = ? AND action = 'warn' AND active = 1
           AND created_at > ?",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(since)
    .fetch_one(pool)
    .await
}

/// Marks all of a member's warnings as inactive. Returns how many were cleared.
pub async fn clear_warnings(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE cases SET active = 0
         WHERE guild_id = ? AND user_id = ? AND action = 'warn' AND active = 1",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .execute(pool)
    .await?;
    Ok(result.rows_affected())
}

pub async fn update_reason(
    pool: &SqlitePool,
    guild_id: GuildId,
    case_id: i64,
    reason: &str,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query("UPDATE cases SET reason = ? WHERE guild_id = ? AND case_id = ?")
        .bind(reason)
        .bind(guild_id.sql())
        .bind(case_id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}

pub async fn delete_case(
    pool: &SqlitePool,
    guild_id: GuildId,
    case_id: i64,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query("DELETE FROM cases WHERE guild_id = ? AND case_id = ?")
        .bind(guild_id.sql())
        .bind(case_id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}

// --- Temporary bans -------------------------------------------------------

pub async fn add_temp_ban(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    expires_at: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO temp_bans (guild_id, user_id, expires_at) VALUES (?, ?, ?)
         ON CONFLICT (guild_id, user_id) DO UPDATE SET expires_at = excluded.expires_at",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(expires_at)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn remove_temp_ban(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM temp_bans WHERE guild_id = ? AND user_id = ?")
        .bind(guild_id.sql())
        .bind(user_id.sql())
        .execute(pool)
        .await?;
    Ok(())
}

/// Temporary bans whose time is up, as (guild_id, user_id).
pub async fn expired_temp_bans(
    pool: &SqlitePool,
    now: i64,
) -> Result<Vec<(i64, i64)>, sqlx::Error> {
    sqlx::query_as("SELECT guild_id, user_id FROM temp_bans WHERE expires_at <= ? LIMIT 50")
        .bind(now)
        .fetch_all(pool)
        .await
}

// --- Escalations ----------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Escalation {
    pub warnings: i64,
    pub action: String,
    pub duration_secs: Option<i64>,
}

pub async fn set_escalation(
    pool: &SqlitePool,
    guild_id: GuildId,
    escalation: &Escalation,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO escalations (guild_id, warnings, action, duration_secs) VALUES (?, ?, ?, ?)
         ON CONFLICT (guild_id, warnings)
         DO UPDATE SET action = excluded.action, duration_secs = excluded.duration_secs",
    )
    .bind(guild_id.sql())
    .bind(escalation.warnings)
    .bind(&escalation.action)
    .bind(escalation.duration_secs)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn remove_escalation(
    pool: &SqlitePool,
    guild_id: GuildId,
    warnings: i64,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query("DELETE FROM escalations WHERE guild_id = ? AND warnings = ?")
        .bind(guild_id.sql())
        .bind(warnings)
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}

pub async fn escalations(
    pool: &SqlitePool,
    guild_id: GuildId,
) -> Result<Vec<Escalation>, sqlx::Error> {
    sqlx::query_as(
        "SELECT warnings, action, duration_secs FROM escalations
         WHERE guild_id = ? ORDER BY warnings",
    )
    .bind(guild_id.sql())
    .fetch_all(pool)
    .await
}

pub async fn escalation_for(
    pool: &SqlitePool,
    guild_id: GuildId,
    warnings: i64,
) -> Result<Option<Escalation>, sqlx::Error> {
    sqlx::query_as(
        "SELECT warnings, action, duration_secs FROM escalations
         WHERE guild_id = ? AND warnings = ?",
    )
    .bind(guild_id.sql())
    .bind(warnings)
    .fetch_optional(pool)
    .await
}

// --- Appeals --------------------------------------------------------------

/// The reason on the member's most recent ban case.
pub async fn latest_ban_reason(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
) -> Result<Option<String>, sqlx::Error> {
    let reason: Option<Option<String>> = sqlx::query_scalar(
        "SELECT reason FROM cases WHERE guild_id = ? AND user_id = ? AND action = 'ban'
         ORDER BY case_id DESC LIMIT 1",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .fetch_optional(pool)
    .await?;
    Ok(reason.flatten())
}

pub async fn appeal_status(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar("SELECT status FROM appeals WHERE guild_id = ? AND user_id = ?")
        .bind(guild_id.sql())
        .bind(user_id.sql())
        .fetch_optional(pool)
        .await
}

pub async fn set_appeal_status(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    status: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO appeals (guild_id, user_id, status, created_at) VALUES (?, ?, ?, ?)
         ON CONFLICT (guild_id, user_id) DO UPDATE SET status = excluded.status",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(status)
    .bind(util::now())
    .execute(pool)
    .await?;
    Ok(())
}

// --- Moderator stats ------------------------------------------------------

/// Action counts per moderator since `since`, as (moderator_id, action, count).
pub async fn moderator_stats(
    pool: &SqlitePool,
    guild_id: GuildId,
    since: i64,
) -> Result<Vec<(i64, String, i64)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT moderator_id, action, COUNT(*) FROM cases
         WHERE guild_id = ? AND created_at > ?
         GROUP BY moderator_id, action
         ORDER BY moderator_id",
    )
    .bind(guild_id.sql())
    .bind(since)
    .fetch_all(pool)
    .await
}

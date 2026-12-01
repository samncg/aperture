use poise::serenity_prelude::{GuildId, RoleId};
use sqlx::SqlitePool;

use super::SqlId;

pub async fn set_level_role(
    pool: &SqlitePool,
    guild_id: GuildId,
    level: i64,
    role_id: RoleId,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO level_roles (guild_id, level, role_id) VALUES (?, ?, ?)
         ON CONFLICT (guild_id, level) DO UPDATE SET role_id = excluded.role_id",
    )
    .bind(guild_id.sql())
    .bind(level)
    .bind(role_id.sql())
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn remove_level_role(
    pool: &SqlitePool,
    guild_id: GuildId,
    level: i64,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query("DELETE FROM level_roles WHERE guild_id = ? AND level = ?")
        .bind(guild_id.sql())
        .bind(level)
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// All level rewards as (level, role_id), lowest level first.
pub async fn level_roles(
    pool: &SqlitePool,
    guild_id: GuildId,
) -> Result<Vec<(i64, i64)>, sqlx::Error> {
    sqlx::query_as("SELECT level, role_id FROM level_roles WHERE guild_id = ? ORDER BY level")
        .bind(guild_id.sql())
        .fetch_all(pool)
        .await
}

/// Role rewards a member at `level` has earned.
pub async fn roles_up_to(
    pool: &SqlitePool,
    guild_id: GuildId,
    level: i64,
) -> Result<Vec<i64>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT role_id FROM level_roles WHERE guild_id = ? AND level <= ? ORDER BY level",
    )
    .bind(guild_id.sql())
    .bind(level)
    .fetch_all(pool)
    .await
}

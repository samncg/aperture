use poise::serenity_prelude::{ChannelId, GuildId, MessageId, RoleId, UserId};
use sqlx::SqlitePool;

use super::SqlId;
use crate::util;

// --- Tickets --------------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Ticket {
    pub channel_id: i64,
    pub number: i64,
    pub user_id: i64,
    pub created_at: i64,
}

pub async fn open_ticket_for(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
) -> Result<Option<Ticket>, sqlx::Error> {
    sqlx::query_as(
        "SELECT channel_id, number, user_id, created_at FROM tickets
         WHERE guild_id = ? AND user_id = ? AND open = 1",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .fetch_optional(pool)
    .await
}

pub async fn ticket_in(
    pool: &SqlitePool,
    channel_id: ChannelId,
) -> Result<Option<Ticket>, sqlx::Error> {
    sqlx::query_as(
        "SELECT channel_id, number, user_id, created_at FROM tickets
         WHERE channel_id = ? AND open = 1",
    )
    .bind(channel_id.sql())
    .fetch_optional(pool)
    .await
}

pub async fn next_ticket_number(pool: &SqlitePool, guild_id: GuildId) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT COALESCE(MAX(number), 0) + 1 FROM tickets WHERE guild_id = ?")
        .bind(guild_id.sql())
        .fetch_one(pool)
        .await
}

pub async fn create_ticket(
    pool: &SqlitePool,
    guild_id: GuildId,
    channel_id: ChannelId,
    number: i64,
    user_id: UserId,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO tickets (channel_id, guild_id, number, user_id, created_at)
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(channel_id.sql())
    .bind(guild_id.sql())
    .bind(number)
    .bind(user_id.sql())
    .bind(util::now())
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn close_ticket(pool: &SqlitePool, channel_id: ChannelId) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE tickets SET open = 0 WHERE channel_id = ?")
        .bind(channel_id.sql())
        .execute(pool)
        .await?;
    Ok(())
}

// --- Role panels ----------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct RolePanel {
    pub panel_id: i64,
    pub channel_id: i64,
    pub message_id: i64,
    pub title: String,
    pub description: Option<String>,
    pub exclusive: bool,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct PanelRole {
    pub role_id: i64,
    pub label: String,
    pub emoji: Option<String>,
}

pub async fn create_panel(
    pool: &SqlitePool,
    guild_id: GuildId,
    channel_id: ChannelId,
    title: &str,
    description: Option<&str>,
    exclusive: bool,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO role_panels (guild_id, channel_id, title, description, exclusive)
         VALUES (?, ?, ?, ?, ?) RETURNING panel_id",
    )
    .bind(guild_id.sql())
    .bind(channel_id.sql())
    .bind(title)
    .bind(description)
    .bind(exclusive)
    .fetch_one(pool)
    .await
}

pub async fn set_panel_message(
    pool: &SqlitePool,
    panel_id: i64,
    message_id: MessageId,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE role_panels SET message_id = ? WHERE panel_id = ?")
        .bind(message_id.get() as i64)
        .bind(panel_id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn get_panel(
    pool: &SqlitePool,
    guild_id: GuildId,
    panel_id: i64,
) -> Result<Option<RolePanel>, sqlx::Error> {
    sqlx::query_as(
        "SELECT panel_id, channel_id, message_id, title, description, exclusive
         FROM role_panels WHERE guild_id = ? AND panel_id = ?",
    )
    .bind(guild_id.sql())
    .bind(panel_id)
    .fetch_optional(pool)
    .await
}

pub async fn list_panels(
    pool: &SqlitePool,
    guild_id: GuildId,
) -> Result<Vec<RolePanel>, sqlx::Error> {
    sqlx::query_as(
        "SELECT panel_id, channel_id, message_id, title, description, exclusive
         FROM role_panels WHERE guild_id = ? ORDER BY panel_id",
    )
    .bind(guild_id.sql())
    .fetch_all(pool)
    .await
}

pub async fn delete_panel(pool: &SqlitePool, panel_id: i64) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM role_panels WHERE panel_id = ?")
        .bind(panel_id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn panel_roles(pool: &SqlitePool, panel_id: i64) -> Result<Vec<PanelRole>, sqlx::Error> {
    sqlx::query_as(
        "SELECT role_id, label, emoji FROM role_panel_roles WHERE panel_id = ? ORDER BY position",
    )
    .bind(panel_id)
    .fetch_all(pool)
    .await
}

pub async fn add_panel_role(
    pool: &SqlitePool,
    panel_id: i64,
    role_id: RoleId,
    label: &str,
    emoji: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO role_panel_roles (panel_id, role_id, label, emoji, position)
         VALUES (?, ?, ?, ?, (SELECT COALESCE(MAX(position), 0) + 1 FROM role_panel_roles WHERE panel_id = ?))
         ON CONFLICT (panel_id, role_id) DO UPDATE SET label = excluded.label, emoji = excluded.emoji",
    )
    .bind(panel_id)
    .bind(role_id.sql())
    .bind(label)
    .bind(emoji)
    .bind(panel_id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn remove_panel_role(
    pool: &SqlitePool,
    panel_id: i64,
    role_id: RoleId,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query("DELETE FROM role_panel_roles WHERE panel_id = ? AND role_id = ?")
        .bind(panel_id)
        .bind(role_id.sql())
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}

// --- Giveaways ------------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Giveaway {
    pub giveaway_id: i64,
    pub guild_id: i64,
    pub channel_id: i64,
    pub message_id: i64,
    pub host_id: i64,
    pub prize: String,
    pub description: Option<String>,
    pub winners: i64,
    pub ends_at: i64,
    pub ended: bool,
}

pub struct NewGiveaway<'a> {
    pub guild_id: GuildId,
    pub channel_id: ChannelId,
    pub host_id: UserId,
    pub prize: &'a str,
    pub description: Option<&'a str>,
    pub winners: i64,
    pub ends_at: i64,
}

pub async fn create_giveaway(pool: &SqlitePool, new: NewGiveaway<'_>) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO giveaways (guild_id, channel_id, host_id, prize, description, winners, ends_at)
         VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING giveaway_id",
    )
    .bind(new.guild_id.sql())
    .bind(new.channel_id.sql())
    .bind(new.host_id.sql())
    .bind(new.prize)
    .bind(new.description)
    .bind(new.winners)
    .bind(new.ends_at)
    .fetch_one(pool)
    .await
}

pub async fn set_giveaway_message(
    pool: &SqlitePool,
    giveaway_id: i64,
    message_id: MessageId,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE giveaways SET message_id = ? WHERE giveaway_id = ?")
        .bind(message_id.get() as i64)
        .bind(giveaway_id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn get_giveaway(
    pool: &SqlitePool,
    giveaway_id: i64,
) -> Result<Option<Giveaway>, sqlx::Error> {
    sqlx::query_as(
        "SELECT giveaway_id, guild_id, channel_id, message_id, host_id, prize, description,
                winners, ends_at, ended
         FROM giveaways WHERE giveaway_id = ?",
    )
    .bind(giveaway_id)
    .fetch_optional(pool)
    .await
}

pub async fn guild_giveaways(
    pool: &SqlitePool,
    guild_id: GuildId,
) -> Result<Vec<Giveaway>, sqlx::Error> {
    sqlx::query_as(
        "SELECT giveaway_id, guild_id, channel_id, message_id, host_id, prize, description,
                winners, ends_at, ended
         FROM giveaways WHERE guild_id = ? ORDER BY ended, ends_at DESC LIMIT 25",
    )
    .bind(guild_id.sql())
    .fetch_all(pool)
    .await
}

pub async fn due_giveaways(pool: &SqlitePool, now: i64) -> Result<Vec<Giveaway>, sqlx::Error> {
    sqlx::query_as(
        "SELECT giveaway_id, guild_id, channel_id, message_id, host_id, prize, description,
                winners, ends_at, ended
         FROM giveaways WHERE ended = 0 AND ends_at <= ? LIMIT 20",
    )
    .bind(now)
    .fetch_all(pool)
    .await
}

pub async fn finish_giveaway(pool: &SqlitePool, giveaway_id: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE giveaways SET ended = 1 WHERE giveaway_id = ?")
        .bind(giveaway_id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn end_giveaway_now(pool: &SqlitePool, giveaway_id: i64) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE giveaways SET ends_at = ? WHERE giveaway_id = ? AND ended = 0")
        .bind(util::now())
        .bind(giveaway_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Adds the member to the giveaway, or removes them if already entered.
/// Returns true if they're now entered.
pub async fn toggle_entry(
    pool: &SqlitePool,
    giveaway_id: i64,
    user_id: UserId,
) -> Result<bool, sqlx::Error> {
    let removed = sqlx::query("DELETE FROM giveaway_entries WHERE giveaway_id = ? AND user_id = ?")
        .bind(giveaway_id)
        .bind(user_id.sql())
        .execute(pool)
        .await?
        .rows_affected()
        > 0;
    if removed {
        return Ok(false);
    }
    sqlx::query("INSERT INTO giveaway_entries (giveaway_id, user_id) VALUES (?, ?)")
        .bind(giveaway_id)
        .bind(user_id.sql())
        .execute(pool)
        .await?;
    Ok(true)
}

pub async fn entries(pool: &SqlitePool, giveaway_id: i64) -> Result<Vec<i64>, sqlx::Error> {
    sqlx::query_scalar("SELECT user_id FROM giveaway_entries WHERE giveaway_id = ?")
        .bind(giveaway_id)
        .fetch_all(pool)
        .await
}

// --- Starboard ------------------------------------------------------------

pub async fn starred(
    pool: &SqlitePool,
    guild_id: GuildId,
    source: MessageId,
) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT star_message_id FROM starboard WHERE guild_id = ? AND source_message_id = ?",
    )
    .bind(guild_id.sql())
    .bind(source.get() as i64)
    .fetch_optional(pool)
    .await
}

pub async fn set_starred(
    pool: &SqlitePool,
    guild_id: GuildId,
    source: MessageId,
    star: MessageId,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO starboard (guild_id, source_message_id, star_message_id) VALUES (?, ?, ?)
         ON CONFLICT (guild_id, source_message_id) DO UPDATE SET star_message_id = excluded.star_message_id",
    )
    .bind(guild_id.sql())
    .bind(source.get() as i64)
    .bind(star.get() as i64)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn unstar(
    pool: &SqlitePool,
    guild_id: GuildId,
    source: MessageId,
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM starboard WHERE guild_id = ? AND source_message_id = ?")
        .bind(guild_id.sql())
        .bind(source.get() as i64)
        .execute(pool)
        .await?;
    Ok(())
}

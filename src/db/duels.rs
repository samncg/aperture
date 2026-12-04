use poise::serenity_prelude::{GuildId, UserId};
use sqlx::SqlitePool;

use super::SqlId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Win,
    Loss,
    Draw,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Record {
    pub game: String,
    pub wins: i64,
    pub losses: i64,
    pub draws: i64,
}

/// Adds one result to a member's record for a game.
pub async fn record(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    game: &str,
    outcome: Outcome,
) -> Result<(), sqlx::Error> {
    let (wins, losses, draws) = match outcome {
        Outcome::Win => (1, 0, 0),
        Outcome::Loss => (0, 1, 0),
        Outcome::Draw => (0, 0, 1),
    };
    sqlx::query(
        "INSERT INTO duel_stats (guild_id, user_id, game, wins, losses, draws)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT (guild_id, user_id, game) DO UPDATE SET
             wins = wins + excluded.wins,
             losses = losses + excluded.losses,
             draws = draws + excluded.draws",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(game)
    .bind(wins)
    .bind(losses)
    .bind(draws)
    .execute(pool)
    .await?;
    Ok(())
}

/// A member's record in every game they've played.
pub async fn records(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
) -> Result<Vec<Record>, sqlx::Error> {
    sqlx::query_as(
        "SELECT game, wins, losses, draws FROM duel_stats
         WHERE guild_id = ? AND user_id = ? ORDER BY game",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .fetch_all(pool)
    .await
}

//! Coins held while a game is played. They leave the wallet when the game
//! starts and come back as winnings, or as a refund if the game never finishes.

use poise::serenity_prelude::{GuildId, UserId};
use sqlx::{SqliteConnection, SqlitePool};

use super::SqlId;

async fn credit(
    conn: &mut SqliteConnection,
    guild_id: i64,
    user_id: i64,
    amount: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO members (guild_id, user_id, balance) VALUES (?, ?, ?)
         ON CONFLICT (guild_id, user_id) DO UPDATE SET balance = balance + excluded.balance",
    )
    .bind(guild_id)
    .bind(user_id)
    .bind(amount)
    .execute(conn)
    .await?;
    Ok(())
}

/// Moves coins from a member's wallet into a held stake. Returns the stake's
/// id, or None if they can't cover it.
pub async fn hold(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    amount: i64,
    now: i64,
) -> Result<Option<i64>, sqlx::Error> {
    if amount <= 0 {
        return Ok(None);
    }
    let mut tx = pool.begin().await?;
    let spent: Option<i64> = sqlx::query_scalar(
        "UPDATE members SET balance = balance - ?
         WHERE guild_id = ? AND user_id = ? AND balance >= ? RETURNING balance",
    )
    .bind(amount)
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(amount)
    .fetch_optional(&mut *tx)
    .await?;
    if spent.is_none() {
        return Ok(None);
    }
    let id = sqlx::query_scalar(
        "INSERT INTO held_stakes (guild_id, user_id, amount, held_at) VALUES (?, ?, ?, ?)
         RETURNING id",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(amount)
    .bind(now)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some(id))
}

/// Ends a game: releases its stakes and pays out, in one step. Returns false
/// (and pays nothing) if any of the stakes was already settled or refunded.
pub async fn settle(
    pool: &SqlitePool,
    guild_id: GuildId,
    ids: &[i64],
    payouts: &[(UserId, i64)],
) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    for &id in ids {
        let released = sqlx::query("DELETE FROM held_stakes WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if released != 1 {
            return Ok(false);
        }
    }
    for &(user_id, amount) in payouts {
        if amount > 0 {
            credit(&mut tx, guild_id.sql(), user_id.sql(), amount).await?;
        }
    }
    tx.commit().await?;
    Ok(true)
}

/// Gives held stakes back to whoever put them in. Returns the coins returned.
pub async fn refund(pool: &SqlitePool, ids: &[i64]) -> Result<i64, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let mut total = 0;
    for &id in ids {
        let stake: Option<(i64, i64, i64)> = sqlx::query_as(
            "DELETE FROM held_stakes WHERE id = ? RETURNING guild_id, user_id, amount",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some((guild_id, user_id, amount)) = stake {
            credit(&mut tx, guild_id, user_id, amount).await?;
            total += amount;
        }
    }
    tx.commit().await?;
    Ok(total)
}

/// Returns every held stake. Run at startup: any game still holding coins then
/// was cut short. Returns (stakes, coins) returned.
pub async fn refund_all(pool: &SqlitePool) -> Result<(usize, i64), sqlx::Error> {
    let mut tx = pool.begin().await?;
    let stakes: Vec<(i64, i64, i64)> =
        sqlx::query_as("DELETE FROM held_stakes RETURNING guild_id, user_id, amount")
            .fetch_all(&mut *tx)
            .await?;
    let mut total = 0;
    for &(guild_id, user_id, amount) in &stakes {
        credit(&mut tx, guild_id, user_id, amount).await?;
        total += amount;
    }
    tx.commit().await?;
    Ok((stakes.len(), total))
}

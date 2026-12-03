use poise::serenity_prelude::{GuildId, UserId};
use sqlx::SqlitePool;

use super::SqlId;

#[derive(Debug, Clone, Default, sqlx::FromRow)]
pub struct Member {
    pub balance: i64,
    pub points: i64,
    pub daily_streak: i64,
    pub last_daily: Option<i64>,
    pub last_work: Option<i64>,
    pub bank: i64,
    pub last_interest: Option<i64>,
    pub boost_until: Option<i64>,
    pub job: Option<String>,
    pub shifts: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Board {
    Coins,
    Points,
}

pub async fn get(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
) -> Result<Member, sqlx::Error> {
    Ok(sqlx::query_as(
        "SELECT balance, points, daily_streak, last_daily, last_work, bank, last_interest,
                boost_until, job, shifts
         FROM members WHERE guild_id = ? AND user_id = ?",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .fetch_optional(pool)
    .await?
    .unwrap_or_default())
}

async fn ensure(pool: &SqlitePool, guild_id: GuildId, user_id: UserId) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO members (guild_id, user_id) VALUES (?, ?) ON CONFLICT DO NOTHING")
        .bind(guild_id.sql())
        .bind(user_id.sql())
        .execute(pool)
        .await?;
    Ok(())
}

/// Adds (or with a negative amount, removes) coins, never going below zero.
/// Returns the new balance.
pub async fn add_balance(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    amount: i64,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO members (guild_id, user_id, balance) VALUES (?, ?, MAX(?, 0))
         ON CONFLICT (guild_id, user_id) DO UPDATE SET balance = MAX(balance + ?, 0)
         RETURNING balance",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(amount)
    .bind(amount)
    .fetch_one(pool)
    .await
}

pub async fn set_balance(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    amount: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO members (guild_id, user_id, balance) VALUES (?, ?, ?)
         ON CONFLICT (guild_id, user_id) DO UPDATE SET balance = excluded.balance",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(amount)
    .execute(pool)
    .await?;
    Ok(())
}

/// Moves coins between members. Returns the sender's new balance, or None if
/// they can't afford it.
pub async fn transfer(
    pool: &SqlitePool,
    guild_id: GuildId,
    from: UserId,
    to: UserId,
    amount: i64,
) -> Result<Option<i64>, sqlx::Error> {
    let mut tx = pool.begin().await?;

    let remaining: Option<i64> = sqlx::query_scalar(
        "UPDATE members SET balance = balance - ?
         WHERE guild_id = ? AND user_id = ? AND balance >= ?
         RETURNING balance",
    )
    .bind(amount)
    .bind(guild_id.sql())
    .bind(from.sql())
    .bind(amount)
    .fetch_optional(&mut *tx)
    .await?;

    let Some(remaining) = remaining else {
        return Ok(None);
    };

    sqlx::query(
        "INSERT INTO members (guild_id, user_id, balance) VALUES (?, ?, ?)
         ON CONFLICT (guild_id, user_id) DO UPDATE SET balance = balance + excluded.balance",
    )
    .bind(guild_id.sql())
    .bind(to.sql())
    .bind(amount)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(Some(remaining))
}

/// Claims a daily reward if `last_daily` is still what the caller saw, which
/// stops double claims. Returns the new balance, or None if it was already claimed.
pub async fn claim_daily(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    reward: i64,
    streak: i64,
    now: i64,
    seen_last_daily: Option<i64>,
) -> Result<Option<i64>, sqlx::Error> {
    ensure(pool, guild_id, user_id).await?;
    sqlx::query_scalar(
        "UPDATE members SET balance = balance + ?, daily_streak = ?, last_daily = ?
         WHERE guild_id = ? AND user_id = ? AND last_daily IS ?
         RETURNING balance",
    )
    .bind(reward)
    .bind(streak)
    .bind(now)
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(seen_last_daily)
    .fetch_optional(pool)
    .await
}

/// Same idea as `claim_daily`, for /work.
pub async fn claim_work(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    reward: i64,
    now: i64,
    seen_last_work: Option<i64>,
) -> Result<Option<i64>, sqlx::Error> {
    ensure(pool, guild_id, user_id).await?;
    sqlx::query_scalar(
        "UPDATE members SET balance = balance + ?, last_work = ?, shifts = shifts + 1
         WHERE guild_id = ? AND user_id = ? AND last_work IS ?
         RETURNING balance",
    )
    .bind(reward)
    .bind(now)
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(seen_last_work)
    .fetch_optional(pool)
    .await
}

/// Adds (or removes) points, never going below zero. Returns the new total.
pub async fn add_points(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    amount: i64,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO members (guild_id, user_id, points) VALUES (?, ?, MAX(?, 0))
         ON CONFLICT (guild_id, user_id) DO UPDATE SET points = MAX(points + ?, 0)
         RETURNING points",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(amount)
    .bind(amount)
    .fetch_one(pool)
    .await
}

pub async fn set_points(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    amount: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO members (guild_id, user_id, points) VALUES (?, ?, ?)
         ON CONFLICT (guild_id, user_id) DO UPDATE SET points = excluded.points",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(amount)
    .execute(pool)
    .await?;
    Ok(())
}

/// The member's position on a leaderboard (1 = top).
pub async fn rank(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    board: Board,
) -> Result<i64, sqlx::Error> {
    let query = match board {
        Board::Coins => sqlx::query_scalar(
            "SELECT COUNT(*) + 1 FROM members
             WHERE guild_id = ? AND balance + bank > COALESCE(
                 (SELECT balance + bank FROM members WHERE guild_id = ? AND user_id = ?), 0)",
        ),
        Board::Points => sqlx::query_scalar(
            "SELECT COUNT(*) + 1 FROM members
             WHERE guild_id = ? AND points > COALESCE(
                 (SELECT points FROM members WHERE guild_id = ? AND user_id = ?), 0)",
        ),
    };
    query
        .bind(guild_id.sql())
        .bind(guild_id.sql())
        .bind(user_id.sql())
        .fetch_one(pool)
        .await
}

/// Top members on a leaderboard as (user_id, value), skipping zeroes.
pub async fn top(
    pool: &SqlitePool,
    guild_id: GuildId,
    board: Board,
    limit: i64,
) -> Result<Vec<(i64, i64)>, sqlx::Error> {
    let query = match board {
        Board::Coins => sqlx::query_as(
            "SELECT user_id, balance + bank AS worth FROM members
             WHERE guild_id = ? AND balance + bank > 0 ORDER BY worth DESC, user_id LIMIT ?",
        ),
        Board::Points => sqlx::query_as(
            "SELECT user_id, points FROM members
             WHERE guild_id = ? AND points > 0 ORDER BY points DESC, user_id LIMIT ?",
        ),
    };
    query.bind(guild_id.sql()).bind(limit).fetch_all(pool).await
}

/// Takes coins from the wallet if the member can afford it. Returns the new
/// balance, or None if they can't.
pub async fn try_spend(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    amount: i64,
) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar(
        "UPDATE members SET balance = balance - ?
         WHERE guild_id = ? AND user_id = ? AND balance >= ?
         RETURNING balance",
    )
    .bind(amount)
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(amount)
    .fetch_optional(pool)
    .await
}

// --- Bank -----------------------------------------------------------------

/// Daily interest, in basis points of the bank balance (100 = 1%).
pub const INTEREST_BPS: i64 = 100;
/// Most interest paid out per day.
pub const INTEREST_DAILY_CAP: i64 = 500;
const DAY: i64 = 86_400;

/// Pays any interest owed for whole days since the last payout. Returns the amount paid.
pub async fn accrue_interest(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    now: i64,
) -> Result<i64, sqlx::Error> {
    let row = get(pool, guild_id, user_id).await?;
    let Some(last) = row.last_interest else {
        return Ok(0);
    };
    let days = (now - last) / DAY;
    if days <= 0 || row.bank <= 0 {
        if row.bank <= 0 && days > 0 {
            // Nothing to pay on an empty bank; just move the clock forward.
            sqlx::query("UPDATE members SET last_interest = ? WHERE guild_id = ? AND user_id = ?")
                .bind(now)
                .bind(guild_id.sql())
                .bind(user_id.sql())
                .execute(pool)
                .await?;
        }
        return Ok(0);
    }
    let per_day = (row.bank * INTEREST_BPS / 10_000).min(INTEREST_DAILY_CAP);
    let earned = per_day * days;
    let paid = sqlx::query(
        "UPDATE members SET bank = bank + ?, last_interest = last_interest + ?
         WHERE guild_id = ? AND user_id = ? AND last_interest = ?",
    )
    .bind(earned)
    .bind(days * DAY)
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(last)
    .execute(pool)
    .await?
    .rows_affected()
        > 0;
    Ok(if paid { earned } else { 0 })
}

/// Moves coins from the wallet into the bank. Returns (wallet, bank), or None
/// if the wallet doesn't have enough.
pub async fn deposit(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    amount: i64,
    now: i64,
) -> Result<Option<(i64, i64)>, sqlx::Error> {
    sqlx::query_as(
        "UPDATE members SET balance = balance - ?, bank = bank + ?,
                last_interest = COALESCE(last_interest, ?)
         WHERE guild_id = ? AND user_id = ? AND balance >= ?
         RETURNING balance, bank",
    )
    .bind(amount)
    .bind(amount)
    .bind(now)
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(amount)
    .fetch_optional(pool)
    .await
}

/// Moves coins from the bank to the wallet. Returns (wallet, bank), or None
/// if the bank doesn't have enough.
pub async fn withdraw(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    amount: i64,
) -> Result<Option<(i64, i64)>, sqlx::Error> {
    sqlx::query_as(
        "UPDATE members SET balance = balance + ?, bank = bank - ?
         WHERE guild_id = ? AND user_id = ? AND bank >= ?
         RETURNING balance, bank",
    )
    .bind(amount)
    .bind(amount)
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(amount)
    .fetch_optional(pool)
    .await
}

// --- Boosts ---------------------------------------------------------------

/// Extends the member's double-points boost by `secs`. Returns when it now ends.
pub async fn extend_boost(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    secs: i64,
    now: i64,
) -> Result<i64, sqlx::Error> {
    ensure(pool, guild_id, user_id).await?;
    sqlx::query_scalar(
        "UPDATE members SET boost_until = MAX(COALESCE(boost_until, 0), ?) + ?
         WHERE guild_id = ? AND user_id = ?
         RETURNING boost_until",
    )
    .bind(now)
    .bind(secs)
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .fetch_one(pool)
    .await
}

pub async fn set_job(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    job: &str,
) -> Result<(), sqlx::Error> {
    ensure(pool, guild_id, user_id).await?;
    sqlx::query("UPDATE members SET job = ? WHERE guild_id = ? AND user_id = ?")
        .bind(job)
        .bind(guild_id.sql())
        .bind(user_id.sql())
        .execute(pool)
        .await?;
    Ok(())
}

/// Sum of every member's wallet and bank, for server stats.
pub async fn total_coins(pool: &SqlitePool, guild_id: GuildId) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT COALESCE(SUM(balance + bank), 0) FROM members WHERE guild_id = ?")
        .bind(guild_id.sql())
        .fetch_one(pool)
        .await
}

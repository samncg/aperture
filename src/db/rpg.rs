use poise::serenity_prelude::{GuildId, UserId};
use sqlx::{SqliteConnection, SqlitePool};

use super::SqlId;

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Character {
    pub class: String,
    pub level: i64,
    pub xp: i64,
    pub hp: i64,
    pub hp_at: i64,
    pub stamina: i64,
    pub stamina_at: i64,
    pub zone: i64,
    pub cleared: i64,
    pub weapon: Option<String>,
    pub armor: Option<String>,
    pub kills: i64,
    pub bosses: i64,
    pub deaths: i64,
    pub quest_target: Option<String>,
    pub quest_goal: i64,
    pub quest_progress: i64,
    pub quest_day: i64,
    pub created_at: i64,
}

pub async fn get(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
) -> Result<Option<Character>, sqlx::Error> {
    sqlx::query_as(
        "SELECT class, level, xp, hp, hp_at, stamina, stamina_at, zone, cleared, weapon, armor,
                kills, bosses, deaths, quest_target, quest_goal, quest_progress, quest_day, created_at
         FROM rpg_characters WHERE guild_id = ? AND user_id = ?",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .fetch_optional(pool)
    .await
}

/// Creates a character with a starter kit. Returns false if they already have one.
#[allow(clippy::too_many_arguments)]
pub async fn create(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    class: &str,
    hp: i64,
    stamina: i64,
    now: i64,
    starter_items: &[(&str, i64)],
) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let created = sqlx::query(
        "INSERT INTO rpg_characters (guild_id, user_id, class, hp, hp_at, stamina, stamina_at, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT DO NOTHING",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(class)
    .bind(hp)
    .bind(now)
    .bind(stamina)
    .bind(now)
    .bind(now)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if !created {
        return Ok(false);
    }
    for (item, amount) in starter_items {
        give(&mut tx, guild_id, user_id, item, *amount).await?;
    }
    tx.commit().await?;
    Ok(true)
}

/// Writes back everything that changes during play.
pub async fn save(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    c: &Character,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE rpg_characters SET level = ?, xp = ?, hp = ?, hp_at = ?, stamina = ?, stamina_at = ?,
             zone = ?, cleared = ?, weapon = ?, armor = ?, kills = ?, bosses = ?, deaths = ?,
             quest_target = ?, quest_goal = ?, quest_progress = ?, quest_day = ?
         WHERE guild_id = ? AND user_id = ?",
    )
    .bind(c.level)
    .bind(c.xp)
    .bind(c.hp)
    .bind(c.hp_at)
    .bind(c.stamina)
    .bind(c.stamina_at)
    .bind(c.zone)
    .bind(c.cleared)
    .bind(&c.weapon)
    .bind(&c.armor)
    .bind(c.kills)
    .bind(c.bosses)
    .bind(c.deaths)
    .bind(&c.quest_target)
    .bind(c.quest_goal)
    .bind(c.quest_progress)
    .bind(c.quest_day)
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .execute(pool)
    .await?;
    Ok(())
}

/// Deletes a character and their inventory. Returns false if there was none.
pub async fn delete(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
) -> Result<bool, sqlx::Error> {
    Ok(
        sqlx::query("DELETE FROM rpg_characters WHERE guild_id = ? AND user_id = ?")
            .bind(guild_id.sql())
            .bind(user_id.sql())
            .execute(pool)
            .await?
            .rows_affected()
            == 1,
    )
}

/// The highest characters in the server: (user, class, level, xp).
pub async fn top(
    pool: &SqlitePool,
    guild_id: GuildId,
    limit: i64,
) -> Result<Vec<(i64, String, i64, i64)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT user_id, class, level, xp FROM rpg_characters
         WHERE guild_id = ? ORDER BY level DESC, xp DESC, created_at LIMIT ?",
    )
    .bind(guild_id.sql())
    .bind(limit)
    .fetch_all(pool)
    .await
}

// --- Inventory -------------------------------------------------------------------

/// Everything in a member's bag: (item, amount), by item key.
pub async fn items(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
) -> Result<Vec<(String, i64)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT item, amount FROM rpg_items WHERE guild_id = ? AND user_id = ? ORDER BY item",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .fetch_all(pool)
    .await
}

pub async fn count(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    item: &str,
) -> Result<i64, sqlx::Error> {
    Ok(sqlx::query_scalar(
        "SELECT amount FROM rpg_items WHERE guild_id = ? AND user_id = ? AND item = ?",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(item)
    .fetch_optional(pool)
    .await?
    .unwrap_or(0))
}

async fn give(
    conn: &mut SqliteConnection,
    guild_id: GuildId,
    user_id: UserId,
    item: &str,
    amount: i64,
) -> Result<(), sqlx::Error> {
    if amount <= 0 {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO rpg_items (guild_id, user_id, item, amount) VALUES (?, ?, ?, ?)
         ON CONFLICT (guild_id, user_id, item) DO UPDATE SET amount = amount + excluded.amount",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(item)
    .bind(amount)
    .execute(conn)
    .await?;
    Ok(())
}

/// Removes items if the member has enough. Returns false if they don't.
async fn take(
    conn: &mut SqliteConnection,
    guild_id: GuildId,
    user_id: UserId,
    item: &str,
    amount: i64,
) -> Result<bool, sqlx::Error> {
    if amount <= 0 {
        return Ok(false);
    }
    let emptied = sqlx::query(
        "DELETE FROM rpg_items WHERE guild_id = ? AND user_id = ? AND item = ? AND amount = ?",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(item)
    .bind(amount)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if emptied == 1 {
        return Ok(true);
    }
    Ok(sqlx::query(
        "UPDATE rpg_items SET amount = amount - ?
         WHERE guild_id = ? AND user_id = ? AND item = ? AND amount > ?",
    )
    .bind(amount)
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(item)
    .bind(amount)
    .execute(conn)
    .await?
    .rows_affected()
        == 1)
}

pub async fn add_item(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    item: &str,
    amount: i64,
) -> Result<(), sqlx::Error> {
    let mut conn = pool.acquire().await?;
    give(&mut conn, guild_id, user_id, item, amount).await
}

pub async fn take_item(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    item: &str,
    amount: i64,
) -> Result<bool, sqlx::Error> {
    let mut conn = pool.acquire().await?;
    take(&mut conn, guild_id, user_id, item, amount).await
}

/// Swaps gear: takes `new` out of the bag and puts `old` (if any) back, in one step.
/// Returns false if the member doesn't have `new`.
pub async fn swap_gear(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    new: &str,
    old: Option<&str>,
) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    if !take(&mut tx, guild_id, user_id, new, 1).await? {
        return Ok(false);
    }
    if let Some(old) = old {
        give(&mut tx, guild_id, user_id, old, 1).await?;
    }
    tx.commit().await?;
    Ok(true)
}

/// Buys items with coins from the wallet. Returns the new balance, or None if
/// the member can't afford it.
pub async fn buy(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    item: &str,
    amount: i64,
    cost: i64,
) -> Result<Option<i64>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let balance: Option<i64> = sqlx::query_scalar(
        "UPDATE members SET balance = balance - ?
         WHERE guild_id = ? AND user_id = ? AND balance >= ? RETURNING balance",
    )
    .bind(cost)
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(cost)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(balance) = balance else {
        return Ok(None);
    };
    give(&mut tx, guild_id, user_id, item, amount).await?;
    tx.commit().await?;
    Ok(Some(balance))
}

/// Sells items for coins. Returns the new balance, or None if the member
/// doesn't have that many.
pub async fn sell(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    item: &str,
    amount: i64,
    value: i64,
) -> Result<Option<i64>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    if !take(&mut tx, guild_id, user_id, item, amount).await? {
        return Ok(None);
    }
    let balance = sqlx::query_scalar(
        "INSERT INTO members (guild_id, user_id, balance) VALUES (?, ?, ?)
         ON CONFLICT (guild_id, user_id) DO UPDATE SET balance = balance + excluded.balance
         RETURNING balance",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(value)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some(balance))
}

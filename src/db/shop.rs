use poise::serenity_prelude::{GuildId, UserId};
use sqlx::SqlitePool;

use super::SqlId;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Item {
    pub item_id: i64,
    pub name: String,
    pub description: Option<String>,
    pub price: i64,
    pub role_id: Option<i64>,
    pub stock: Option<i64>,
    /// "boost" (double points for `effect_value` minutes) or "lootbox" (up to `effect_value` coins).
    pub effect: Option<String>,
    pub effect_value: Option<i64>,
}

pub struct NewItem<'a> {
    pub name: &'a str,
    pub description: Option<&'a str>,
    pub price: i64,
    pub role_id: Option<i64>,
    pub stock: Option<i64>,
    pub effect: Option<&'a str>,
    pub effect_value: Option<i64>,
}

pub enum Purchase {
    Bought { balance: i64 },
    NotEnough,
    SoldOut,
}

pub async fn list(pool: &SqlitePool, guild_id: GuildId) -> Result<Vec<Item>, sqlx::Error> {
    sqlx::query_as(
        "SELECT item_id, name, description, price, role_id, stock, effect, effect_value FROM shop_items
         WHERE guild_id = ? ORDER BY price, name",
    )
    .bind(guild_id.sql())
    .fetch_all(pool)
    .await
}

/// Case-insensitive lookup by exact name.
pub async fn find(
    pool: &SqlitePool,
    guild_id: GuildId,
    name: &str,
) -> Result<Option<Item>, sqlx::Error> {
    sqlx::query_as(
        "SELECT item_id, name, description, price, role_id, stock, effect, effect_value FROM shop_items
         WHERE guild_id = ? AND name = ?",
    )
    .bind(guild_id.sql())
    .bind(name.trim())
    .fetch_optional(pool)
    .await
}

/// Item names containing `partial`, for autocomplete.
pub async fn search(
    pool: &SqlitePool,
    guild_id: GuildId,
    partial: &str,
) -> Result<Vec<Item>, sqlx::Error> {
    let pattern = format!(
        "%{}%",
        partial
            .trim()
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    );
    sqlx::query_as(
        "SELECT item_id, name, description, price, role_id, stock, effect, effect_value FROM shop_items
         WHERE guild_id = ? AND name LIKE ? ESCAPE '\\' ORDER BY price, name LIMIT 25",
    )
    .bind(guild_id.sql())
    .bind(pattern)
    .fetch_all(pool)
    .await
}

/// Returns false if an item with that name already exists.
pub async fn add(
    pool: &SqlitePool,
    guild_id: GuildId,
    item: NewItem<'_>,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "INSERT INTO shop_items
             (guild_id, name, description, price, role_id, stock, effect, effect_value)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT DO NOTHING",
    )
    .bind(guild_id.sql())
    .bind(item.name)
    .bind(item.description)
    .bind(item.price)
    .bind(item.role_id)
    .bind(item.stock)
    .bind(item.effect)
    .bind(item.effect_value)
    .execute(pool)
    .await?;
    Ok(result.rows_affected() > 0)
}

pub async fn remove(pool: &SqlitePool, guild_id: GuildId, item_id: i64) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM shop_items WHERE guild_id = ? AND item_id = ?")
        .bind(guild_id.sql())
        .bind(item_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Charges the member, takes one from stock and (for non-role items) adds it
/// to their inventory, all in one transaction.
pub async fn purchase(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    item: &Item,
) -> Result<Purchase, sqlx::Error> {
    let mut tx = pool.begin().await?;

    let in_stock = sqlx::query(
        "UPDATE shop_items SET stock = stock - 1
         WHERE item_id = ? AND stock IS NOT NULL AND stock > 0",
    )
    .bind(item.item_id)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        > 0;
    if item.stock.is_some() && !in_stock {
        return Ok(Purchase::SoldOut);
    }

    let balance: Option<i64> = sqlx::query_scalar(
        "UPDATE members SET balance = balance - ?
         WHERE guild_id = ? AND user_id = ? AND balance >= ?
         RETURNING balance",
    )
    .bind(item.price)
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(item.price)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(balance) = balance else {
        return Ok(Purchase::NotEnough);
    };

    if item.role_id.is_none() {
        sqlx::query(
            "INSERT INTO inventory (guild_id, user_id, item_id, quantity) VALUES (?, ?, ?, 1)
             ON CONFLICT (guild_id, user_id, item_id) DO UPDATE SET quantity = quantity + 1",
        )
        .bind(guild_id.sql())
        .bind(user_id.sql())
        .bind(item.item_id)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;
    Ok(Purchase::Bought { balance })
}

/// Undoes a purchase when the reward couldn't be delivered (e.g. role assignment failed).
pub async fn refund(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    item: &Item,
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE members SET balance = balance + ? WHERE guild_id = ? AND user_id = ?")
        .bind(item.price)
        .bind(guild_id.sql())
        .bind(user_id.sql())
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE shop_items SET stock = stock + 1 WHERE item_id = ? AND stock IS NOT NULL")
        .bind(item.item_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

/// A member's items as (name, quantity).
pub async fn inventory(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
) -> Result<Vec<(String, i64)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT s.name, i.quantity FROM inventory i
         JOIN shop_items s ON s.item_id = i.item_id
         WHERE i.guild_id = ? AND i.user_id = ? AND i.quantity > 0
         ORDER BY s.name",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .fetch_all(pool)
    .await
}

/// Removes one of an item from the member's inventory. Returns false if they don't have one.
pub async fn consume(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    item_id: i64,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "UPDATE inventory SET quantity = quantity - 1
         WHERE guild_id = ? AND user_id = ? AND item_id = ? AND quantity > 0",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(item_id)
    .execute(pool)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// A LIKE pattern matching names that contain `partial`, with wildcards escaped.
fn like_pattern(partial: &str) -> String {
    format!(
        "%{}%",
        partial
            .trim()
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    )
}

/// Item names in a member's inventory containing `partial`, for autocomplete.
pub async fn search_inventory(
    pool: &SqlitePool,
    guild_id: GuildId,
    user_id: UserId,
    partial: &str,
) -> Result<Vec<(String, i64)>, sqlx::Error> {
    let pattern = like_pattern(partial);
    sqlx::query_as(
        "SELECT s.name, i.quantity FROM inventory i
         JOIN shop_items s ON s.item_id = i.item_id
         WHERE i.guild_id = ? AND i.user_id = ? AND i.quantity > 0
           AND s.name LIKE ? ESCAPE '\\'
         ORDER BY s.name LIMIT 25",
    )
    .bind(guild_id.sql())
    .bind(user_id.sql())
    .bind(pattern)
    .fetch_all(pool)
    .await
}

/// One side of a trade: coins and optionally a quantity of one item.
#[derive(Debug, Clone, Default)]
pub struct Offer {
    pub coins: i64,
    pub item: Option<(i64, i64)>,
}

pub enum TradeResult {
    Done,
    /// Which side couldn't cover their offer.
    Short(UserId),
}

async fn take_offer(
    tx: &mut sqlx::SqliteConnection,
    guild_id: GuildId,
    user_id: UserId,
    offer: &Offer,
) -> Result<bool, sqlx::Error> {
    if offer.coins > 0 {
        let paid = sqlx::query(
            "UPDATE members SET balance = balance - ?
             WHERE guild_id = ? AND user_id = ? AND balance >= ?",
        )
        .bind(offer.coins)
        .bind(guild_id.sql())
        .bind(user_id.sql())
        .bind(offer.coins)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            > 0;
        if !paid {
            return Ok(false);
        }
    }
    if let Some((item_id, quantity)) = offer.item {
        let taken = sqlx::query(
            "UPDATE inventory SET quantity = quantity - ?
             WHERE guild_id = ? AND user_id = ? AND item_id = ? AND quantity >= ?",
        )
        .bind(quantity)
        .bind(guild_id.sql())
        .bind(user_id.sql())
        .bind(item_id)
        .bind(quantity)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            > 0;
        if !taken {
            return Ok(false);
        }
    }
    Ok(true)
}

async fn give_offer(
    tx: &mut sqlx::SqliteConnection,
    guild_id: GuildId,
    user_id: UserId,
    offer: &Offer,
) -> Result<(), sqlx::Error> {
    if offer.coins > 0 {
        sqlx::query(
            "INSERT INTO members (guild_id, user_id, balance) VALUES (?, ?, ?)
             ON CONFLICT (guild_id, user_id) DO UPDATE SET balance = balance + excluded.balance",
        )
        .bind(guild_id.sql())
        .bind(user_id.sql())
        .bind(offer.coins)
        .execute(&mut *tx)
        .await?;
    }
    if let Some((item_id, quantity)) = offer.item {
        sqlx::query(
            "INSERT INTO inventory (guild_id, user_id, item_id, quantity) VALUES (?, ?, ?, ?)
             ON CONFLICT (guild_id, user_id, item_id) DO UPDATE SET quantity = quantity + excluded.quantity",
        )
        .bind(guild_id.sql())
        .bind(user_id.sql())
        .bind(item_id)
        .bind(quantity)
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
}

/// Swaps two offers in one transaction: either both sides go through or neither does.
pub async fn trade(
    pool: &SqlitePool,
    guild_id: GuildId,
    (a, a_offer): (UserId, &Offer),
    (b, b_offer): (UserId, &Offer),
) -> Result<TradeResult, sqlx::Error> {
    let mut tx = pool.begin().await?;
    if !take_offer(&mut tx, guild_id, a, a_offer).await? {
        return Ok(TradeResult::Short(a));
    }
    if !take_offer(&mut tx, guild_id, b, b_offer).await? {
        return Ok(TradeResult::Short(b));
    }
    give_offer(&mut tx, guild_id, b, a_offer).await?;
    give_offer(&mut tx, guild_id, a, b_offer).await?;
    tx.commit().await?;
    Ok(TradeResult::Done)
}

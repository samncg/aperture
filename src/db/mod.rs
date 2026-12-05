pub mod community;
pub mod config;
pub mod duels;
pub mod engagement;
pub mod levels;
pub mod members;
pub mod moderation;
pub mod presence;
pub mod rpg;
pub mod server;
pub mod shop;
pub mod stakes;
pub mod utility;

use std::str::FromStr;
use std::time::Duration;

use poise::serenity_prelude as serenity;
use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};

pub use config::GuildConfig;

use crate::data::Error;

/// Opens (or creates) the SQLite database and applies any pending migrations.
pub async fn connect(url: &str) -> Result<SqlitePool, Error> {
    let options = SqliteConnectOptions::from_str(url)?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5));

    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(options)
        .await?;

    sqlx::migrate!("./migrations").run(&pool).await?;
    Ok(pool)
}

/// Discord IDs are u64 but SQLite stores signed 64-bit integers. Snowflakes fit
/// below i64::MAX, so the cast round-trips safely.
pub trait SqlId {
    fn sql(self) -> i64;
}

macro_rules! impl_sql_id {
    ($($ty:ty),*) => {
        $(impl SqlId for $ty {
            fn sql(self) -> i64 {
                self.get() as i64
            }
        })*
    };
}

impl_sql_id!(
    serenity::GuildId,
    serenity::UserId,
    serenity::ChannelId,
    serenity::RoleId
);

pub fn user_id(id: i64) -> serenity::UserId {
    serenity::UserId::new(id as u64)
}

pub fn channel_id(id: i64) -> serenity::ChannelId {
    serenity::ChannelId::new(id as u64)
}

pub fn role_id(id: i64) -> serenity::RoleId {
    serenity::RoleId::new(id as u64)
}

#[cfg(test)]
mod tests;

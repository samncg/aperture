//! Activity points and levels. Members earn a few points per message (once a
//! minute); levels follow a gentle curve where each level costs 100 more
//! points than the last.

use poise::serenity_prelude as serenity;
use serenity::{CreateMessage, GuildId, Http, Message, RoleId, UserId};
use tracing::warn;

use crate::data::{Data, Error};
use crate::db;
use crate::ui;

/// Points earned per eligible message.
const POINTS_PER_MESSAGE: std::ops::RangeInclusive<i64> = 15..=25;
/// Coins awarded on reaching a level, multiplied by the level number.
pub const COINS_PER_LEVEL: i64 = 50;

/// Total points needed to reach `level`: 100, 300, 600, 1000, ...
pub fn points_for_level(level: i64) -> i64 {
    50 * level * (level + 1)
}

pub fn level_for_points(points: i64) -> i64 {
    let mut level = 0;
    while points_for_level(level + 1) <= points {
        level += 1;
    }
    level
}

/// (level, points into the current level, points the level spans)
pub fn progress(points: i64) -> (i64, i64, i64) {
    let level = level_for_points(points);
    let floor = points_for_level(level);
    let ceiling = points_for_level(level + 1);
    (level, points - floor, ceiling - floor)
}

/// Awards points for a message and handles level-ups.
pub async fn on_message(ctx: &serenity::Context, data: &Data, msg: &Message) -> Result<(), Error> {
    let Some(guild_id) = msg.guild_id else {
        return Ok(());
    };
    if msg.author.bot || msg.webhook_id.is_some() {
        return Ok(());
    }
    if !data.take_points_cooldown(guild_id, msg.author.id) {
        return Ok(());
    }

    let gained = fastrand::i64(POINTS_PER_MESSAGE);
    let total = db::members::add_points(&data.db, guild_id, msg.author.id, gained).await?;
    let before = level_for_points(total - gained);
    let after = level_for_points(total);
    if after <= before {
        return Ok(());
    }

    let config = data.config(guild_id).await?;
    let reward: i64 = (before + 1..=after).map(|l| l * COINS_PER_LEVEL).sum();
    db::members::add_balance(&data.db, guild_id, msg.author.id, reward).await?;

    let current_roles = msg
        .member
        .as_ref()
        .map(|m| m.roles.clone())
        .unwrap_or_default();
    let granted = sync_level_roles(
        &ctx.http,
        data,
        guild_id,
        msg.author.id,
        after,
        &current_roles,
    )
    .await?;

    if !config.levelup_messages {
        return Ok(());
    }

    let mut lines = vec![
        format!("Reached **level {after}**"),
        format!("+{}", ui::money(reward, &config.currency_name)),
    ];
    if !granted.is_empty() {
        let roles: Vec<String> = granted.iter().map(|r| format!("<@&{r}>")).collect();
        lines.push(format!("Unlocked {}", roles.join(", ")));
    }
    let embed = ui::profile(&msg.author).description(lines.join("\n"));

    let channel = config
        .levelup_channel
        .map(db::channel_id)
        .unwrap_or(msg.channel_id);
    if let Err(e) = channel
        .send_message(&ctx.http, CreateMessage::new().embed(embed))
        .await
    {
        warn!("Couldn't send level-up message in {channel}: {e}");
    }
    Ok(())
}

/// Gives the member any level-reward roles they've earned but don't have yet.
/// Returns the roles that were added.
pub async fn sync_level_roles(
    http: &Http,
    data: &Data,
    guild_id: GuildId,
    user_id: UserId,
    level: i64,
    current_roles: &[RoleId],
) -> Result<Vec<RoleId>, Error> {
    let earned = db::levels::roles_up_to(&data.db, guild_id, level).await?;
    let mut granted = Vec::new();
    for role in earned.into_iter().map(db::role_id) {
        if current_roles.contains(&role) {
            continue;
        }
        match http
            .add_member_role(guild_id, user_id, role, Some("Level reward"))
            .await
        {
            Ok(()) => granted.push(role),
            Err(e) => warn!("Couldn't give level role {role} to {user_id}: {e}"),
        }
    }
    Ok(granted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_curve() {
        assert_eq!(points_for_level(1), 100);
        assert_eq!(points_for_level(2), 300);
        assert_eq!(points_for_level(10), 5500);
        assert_eq!(level_for_points(0), 0);
        assert_eq!(level_for_points(99), 0);
        assert_eq!(level_for_points(100), 1);
        assert_eq!(level_for_points(5499), 9);
        assert_eq!(level_for_points(5500), 10);
        assert_eq!(progress(400), (2, 100, 300));
    }
}

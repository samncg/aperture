//! The member log: joins, leaves, nickname changes and role changes.

use poise::serenity_prelude as serenity;
use serenity::{CreateEmbed, CreateEmbedAuthor, GuildId, Member, RoleId, Timestamp, User, UserId};

use crate::data::{Data, Error};
use crate::{db, moderation, ui, util};

/// Accounts younger than this are marked as new in the join log.
const NEW_ACCOUNT_DAYS: i64 = 7;

fn header(user: &User, title: &str) -> CreateEmbedAuthor {
    CreateEmbedAuthor::new(format!("{title} · {}", user.tag())).icon_url(user.face())
}

async fn send(ctx: &serenity::Context, data: &Data, guild_id: GuildId, embed: CreateEmbed) {
    let Ok(config) = data.config(guild_id).await else {
        return;
    };
    if let Some(channel) = config.member_log_channel.map(db::channel_id) {
        moderation::send_log(&ctx.http, channel, embed.timestamp(Timestamp::now())).await;
    }
}

pub async fn joined(ctx: &serenity::Context, data: &Data, member: &Member) {
    let user = &member.user;
    let created = user.id.created_at().unix_timestamp();
    let age_days = (util::now() - created) / util::DAY as i64;
    let count = ctx
        .cache
        .guild(member.guild_id)
        .map(|g| g.member_count)
        .unwrap_or_default();

    let mut lines = vec![
        format!("<@{0}> · `{0}`", user.id),
        format!("**Account created** {}", ui::timestamp(created, 'R')),
    ];
    if count > 0 {
        lines.push(format!("**Member** #{}", ui::num(count as i64)));
    }
    let (title, embed) = if user.bot {
        ("Bot added", ui::caution(""))
    } else if age_days < NEW_ACCOUNT_DAYS {
        lines.push("**New account** created less than a week ago".to_string());
        ("Member joined", ui::caution(""))
    } else {
        ("Member joined", ui::success(""))
    };
    let embed = embed
        .description(lines.join("\n"))
        .author(header(user, title))
        .thumbnail(user.face());
    send(ctx, data, member.guild_id, embed).await;
}

pub async fn left(
    ctx: &serenity::Context,
    data: &Data,
    guild_id: GuildId,
    user: &User,
    member: Option<&Member>,
) {
    let mut lines = vec![format!("<@{0}> · `{0}`", user.id)];
    if let Some(joined) = member.and_then(|m| m.joined_at) {
        lines.push(format!(
            "**Joined** {}",
            ui::timestamp(joined.unix_timestamp(), 'R')
        ));
    }
    if let Some(member) = member {
        let roles = role_list(&member.roles, guild_id);
        if !roles.is_empty() {
            lines.push(format!("**Roles** {roles}"));
        }
    }
    let title = if user.bot {
        "Bot removed"
    } else {
        "Member left"
    };
    let embed = ui::error(lines.join("\n"))
        .author(header(user, title))
        .thumbnail(user.face());
    send(ctx, data, guild_id, embed).await;
}

fn role_list(roles: &[RoleId], guild_id: GuildId) -> String {
    let everyone = guild_id.everyone_role();
    let mentions: Vec<String> = roles
        .iter()
        .filter(|r| **r != everyone)
        .take(20)
        .map(|r| format!("<@&{r}>"))
        .collect();
    let mut text = mentions.join(" ");
    if roles.len() > 20 {
        text.push_str(&format!(" and {} more", roles.len() - 20));
    }
    text
}

/// A nickname change, from the audit log. `by` is who made the change.
pub async fn nickname_changed(
    ctx: &serenity::Context,
    data: &Data,
    guild_id: GuildId,
    target: UserId,
    by: UserId,
    old: Option<&str>,
    new: Option<&str>,
) -> Result<(), Error> {
    let user = target.to_user(ctx).await?;
    let show = |nick: Option<&str>| nick.map_or("*none*".to_string(), |n| format!("`{n}`"));
    let mut lines = vec![
        format!("<@{0}> · `{0}`", user.id),
        format!("**Before** {}", show(old)),
        format!("**After** {}", show(new)),
    ];
    if by != target {
        lines.push(format!("**Changed by** <@{by}>"));
    }
    let embed = ui::info(lines.join("\n")).author(header(&user, "Nickname changed"));
    send(ctx, data, guild_id, embed).await;
    Ok(())
}

/// Roles given or taken, from the audit log. `by` is who made the change.
pub async fn roles_changed(
    ctx: &serenity::Context,
    data: &Data,
    guild_id: GuildId,
    target: UserId,
    by: UserId,
    added: &[RoleId],
    removed: &[RoleId],
) -> Result<(), Error> {
    if added.is_empty() && removed.is_empty() {
        return Ok(());
    }
    let user = target.to_user(ctx).await?;
    let mut lines = vec![format!("<@{0}> · `{0}`", user.id)];
    if !added.is_empty() {
        lines.push(format!("**Added** {}", role_list(added, guild_id)));
    }
    if !removed.is_empty() {
        lines.push(format!("**Removed** {}", role_list(removed, guild_id)));
    }
    lines.push(format!("**Changed by** <@{by}>"));
    let embed = ui::info(lines.join("\n")).author(header(&user, "Roles updated"));
    send(ctx, data, guild_id, embed).await;
    Ok(())
}

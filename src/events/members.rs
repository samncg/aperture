//! Members joining and leaving: raid protection, auto-role, welcome and goodbye messages.

use poise::serenity_prelude as serenity;
use serenity::{CreateEmbed, CreateMessage, GuildId, Member, Timestamp, User};
use tracing::warn;

use crate::data::{Data, Error, RAID_DURATION, RAID_JOINS, RAID_WINDOW};
use crate::db::config::{DEFAULT_GOODBYE, DEFAULT_WELCOME};
use crate::db::{self, GuildConfig};
use crate::template::{self, Vars};
use crate::{moderation, ui, util};

pub const RAID_LEVELS: [&str; 4] = ["Off", "Alert", "Guard", "Lockdown"];

pub fn raid_level_name(level: i64) -> &'static str {
    RAID_LEVELS
        .get(level.clamp(0, 3) as usize)
        .copied()
        .unwrap_or("Off")
}

/// What each raid protection level does, in plain words.
pub fn raid_level_summary(level: i64) -> &'static str {
    match level {
        1 => "Staff are alerted in the mod log when a join spike is detected.",
        2 => {
            "Staff are alerted, and accounts younger than 7 days are kicked while a raid is active."
        }
        3 => {
            "Staff are alerted, everyone who joins during a raid is kicked, and accounts younger than a day are always kicked."
        }
        _ => "Raid protection is off.",
    }
}

fn server_info(ctx: &serenity::Context, guild_id: GuildId) -> (String, u64) {
    ctx.cache
        .guild(guild_id)
        .map(|g| (g.name.clone(), g.member_count))
        .unwrap_or_default()
}

/// The embed used for welcome and goodbye messages (also for `/welcome test`).
pub fn greeting_embed(user: &User, text: &str, server: &str, member_count: u64) -> CreateEmbed {
    let vars = Vars {
        user: Some(user),
        server,
        member_count,
    };
    ui::profile(user).description(template::render(text, &vars))
}

pub async fn member_joined(
    ctx: &serenity::Context,
    data: &Data,
    member: &Member,
) -> Result<(), Error> {
    if member.user.bot {
        return Ok(());
    }
    let guild_id = member.guild_id;
    let config = data.config(guild_id).await?;

    if raid_check(ctx, data, &config, member).await? {
        return Ok(());
    }
    alt_check(ctx, &config, member).await;

    if let Some(role) = config.autorole
        && let Err(e) = ctx
            .http
            .add_member_role(
                guild_id,
                member.user.id,
                db::role_id(role),
                Some("Auto-role"),
            )
            .await
    {
        warn!("Couldn't give the auto-role in {guild_id}: {e}");
    }

    if let Some(channel) = config.welcome_channel.map(db::channel_id) {
        let (server, count) = server_info(ctx, guild_id);
        let text = config.welcome_message.as_deref().unwrap_or(DEFAULT_WELCOME);
        let embed = greeting_embed(&member.user, text, &server, count);
        if let Err(e) = channel
            .send_message(&ctx.http, CreateMessage::new().embed(embed))
            .await
        {
            warn!("Couldn't send welcome message in {channel}: {e}");
        }
    }
    Ok(())
}

pub async fn member_left(
    ctx: &serenity::Context,
    data: &Data,
    guild_id: GuildId,
    user: &User,
) -> Result<(), Error> {
    if user.bot || data.active_raid(guild_id).is_some() {
        return Ok(());
    }
    let config = data.config(guild_id).await?;
    let Some(channel) = config.goodbye_channel.map(db::channel_id) else {
        return Ok(());
    };
    let (server, count) = server_info(ctx, guild_id);
    let text = config.goodbye_message.as_deref().unwrap_or(DEFAULT_GOODBYE);
    let embed = greeting_embed(user, text, &server, count);
    if let Err(e) = channel
        .send_message(&ctx.http, CreateMessage::new().embed(embed))
        .await
    {
        warn!("Couldn't send goodbye message in {channel}: {e}");
    }
    Ok(())
}

/// Applies raid protection to a new member. Returns true if they were kicked.
async fn raid_check(
    ctx: &serenity::Context,
    data: &Data,
    config: &GuildConfig,
    member: &Member,
) -> Result<bool, Error> {
    let level = config.raid_level;
    if level == 0 {
        return Ok(false);
    }
    let guild_id = member.guild_id;
    let now = util::now();

    if data.record_join(guild_id) && data.start_raid(guild_id, now) {
        alert_staff(ctx, config, level).await;
    }

    let age_days = (now - member.user.id.created_at().unix_timestamp()) / util::DAY as i64;
    let raid_active = data.active_raid(guild_id).is_some();
    let reason = match (level, raid_active) {
        (3, true) => Some("Raid lockdown: the server isn't accepting new members right now"),
        (3, false) if age_days < 1 => Some("Raid protection: account is less than a day old"),
        (2, true) if age_days < 7 => Some("Raid protection: new account joined during a raid"),
        _ => None,
    };
    let Some(reason) = reason else {
        return Ok(false);
    };

    let (server, _) = server_info(ctx, guild_id);
    let notice = ui::caution(format!(
        "**{server}** isn't accepting new members right now. Please try again later."
    ));
    let _ = member
        .user
        .direct_message(&ctx.http, CreateMessage::new().embed(notice))
        .await;
    match guild_id
        .kick_with_reason(&ctx.http, member.user.id, reason)
        .await
    {
        Ok(()) => {
            data.note_raid_kick(guild_id);
            Ok(true)
        }
        Err(e) => {
            warn!("Raid protection couldn't kick {}: {e}", member.user.id);
            Ok(false)
        }
    }
}

/// Flags accounts younger than the server's threshold in the mod log, with
/// buttons to kick, ban or dismiss.
async fn alt_check(ctx: &serenity::Context, config: &GuildConfig, member: &Member) {
    let threshold = config.alt_age_days;
    let Some(channel) = config.mod_log_channel.map(db::channel_id) else {
        return;
    };
    if threshold <= 0 {
        return;
    }
    let created = member.user.id.created_at().unix_timestamp();
    let age_days = (util::now() - created) / util::DAY as i64;
    if age_days >= threshold {
        return;
    }
    let default_avatar = member.user.avatar.is_none();
    let mut lines = vec![
        format!("**Member** <@{0}> · `{0}`", member.user.id),
        format!("**Account created** {}", ui::timestamp(created, 'R')),
    ];
    if default_avatar {
        lines.push("**Avatar** default".to_string());
    }
    let embed = ui::caution(lines.join("\n"))
        .author(
            serenity::CreateEmbedAuthor::new(format!("Possible alt · {}", member.user.tag()))
                .icon_url(member.user.face()),
        )
        .footer(ui::footer(format!(
            "Accounts younger than {} are flagged",
            ui::plural(threshold, "day")
        )))
        .timestamp(Timestamp::now());
    let _ = channel
        .send_message(
            &ctx.http,
            CreateMessage::new()
                .embed(embed)
                .components(vec![crate::components::verify::alt_buttons(member.user.id)]),
        )
        .await;
}

async fn alert_staff(ctx: &serenity::Context, config: &GuildConfig, level: i64) {
    let Some(channel) = config.mod_log_channel.map(db::channel_id) else {
        return;
    };
    let ends = util::now() + RAID_DURATION.as_secs() as i64;
    let embed = ui::error(format!(
        "**Raid detected.** {RAID_JOINS} or more members joined within {} seconds.\n{}\n\nRaid mode ends {} unless joins keep spiking. End it early with `/raid end`.",
        RAID_WINDOW.as_secs(),
        raid_level_summary(level),
        ui::timestamp(ends, 'R'),
    ))
    .title("Raid protection")
    .timestamp(Timestamp::now());
    moderation::send_log(&ctx.http, channel, embed).await;
}

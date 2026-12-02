use super::{guild_id, save_setting};
use crate::data::{Context, Error, RAID_DURATION, RAID_JOINS, RAID_WINDOW};
use crate::db::config::Setting;
use crate::error::bail;
use crate::events::members::{raid_level_name, raid_level_summary};
use crate::{ui, util};

#[derive(Debug, Clone, Copy, poise::ChoiceParameter)]
pub enum RaidLevel {
    #[name = "Off"]
    Off,
    #[name = "Alert: tell staff about join spikes"]
    Alert,
    #[name = "Guard: also kick new accounts during a raid"]
    Guard,
    #[name = "Lockdown: kick everyone who joins during a raid"]
    Lockdown,
}

/// Protect the server from mass-join raids
#[poise::command(
    slash_command,
    guild_only,
    category = "Protection",
    default_member_permissions = "MANAGE_GUILD",
    subcommands("raid_level", "raid_status", "raid_start", "raid_end"),
    subcommand_required
)]
pub async fn raid(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Choose how strongly to respond to raids
#[poise::command(slash_command, guild_only, rename = "level")]
async fn raid_level(
    ctx: Context<'_>,
    #[description = "Protection level"] level: RaidLevel,
) -> Result<(), Error> {
    let level = match level {
        RaidLevel::Off => 0,
        RaidLevel::Alert => 1,
        RaidLevel::Guard => 2,
        RaidLevel::Lockdown => 3,
    };
    save_setting(ctx, Setting::RaidLevel(level)).await?;
    let mut text = format!(
        "Raid protection: **{}**.\n{}",
        raid_level_name(level),
        raid_level_summary(level)
    );
    let config = ctx.data().config(guild_id(ctx)?).await?;
    if level > 0 && config.mod_log_channel.is_none() {
        text.push_str("\n\nSet a mod log with `/config modlog` so you see raid alerts.");
    }
    ui::send_private(ctx, ui::success(text)).await
}

/// Show the protection level and whether a raid is active
#[poise::command(slash_command, guild_only, rename = "status")]
async fn raid_status(ctx: Context<'_>) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let level = ctx.data().config(guild_id).await?.raid_level;
    let mut lines = vec![
        format!("**Level** {}", raid_level_name(level)),
        raid_level_summary(level).to_string(),
        String::new(),
        format!(
            "A raid is detected when {RAID_JOINS} members join within {} seconds.",
            RAID_WINDOW.as_secs()
        ),
    ];
    match ctx.data().active_raid(guild_id) {
        Some(raid) => lines.push(format!(
            "**Raid active** since {} · {} kicked so far",
            ui::timestamp(raid.started_at, 'R'),
            ui::plural(i64::from(raid.kicked), "member")
        )),
        None => lines.push("No raid right now.".to_string()),
    }
    ui::send_private(ctx, ui::info(lines.join("\n")).title("Raid protection")).await
}

/// Turn raid mode on now, before a spike is detected
#[poise::command(slash_command, guild_only, rename = "start")]
async fn raid_start(ctx: Context<'_>) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let level = ctx.data().config(guild_id).await?.raid_level;
    if level < 2 {
        bail!(
            "Raid mode only changes anything at **Guard** or **Lockdown**. Set one with `/raid level`."
        );
    }
    ctx.data().start_raid(guild_id, util::now());
    let ends = util::now() + RAID_DURATION.as_secs() as i64;
    ui::send(
        ctx,
        ui::caution(format!(
            "Raid mode is on. {}\nIt ends {} unless joins keep spiking, or with `/raid end`.",
            raid_level_summary(level),
            ui::timestamp(ends, 'R')
        )),
    )
    .await
}

/// End raid mode
#[poise::command(slash_command, guild_only, rename = "end")]
async fn raid_end(ctx: Context<'_>) -> Result<(), Error> {
    let Some(raid) = ctx.data().end_raid(guild_id(ctx)?) else {
        bail!("There's no active raid.");
    };
    let kicked = match raid.kicked {
        0 => "Nobody was kicked.".to_string(),
        1 => "1 member was kicked.".to_string(),
        n => format!("{} members were kicked.", ui::num(i64::from(n))),
    };
    ui::send(ctx, ui::success(format!("Raid mode is off. {kicked}"))).await
}

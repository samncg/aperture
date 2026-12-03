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

/// Make new members press a button before they can see the server
#[poise::command(
    slash_command,
    guild_only,
    category = "Protection",
    default_member_permissions = "MANAGE_GUILD",
    subcommands("verification_setup", "verification_off"),
    subcommand_required
)]
pub async fn verification(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Post the Verify button and choose the role it gives
#[poise::command(slash_command, guild_only, rename = "setup")]
async fn verification_setup(
    ctx: Context<'_>,
    #[description = "Channel new members can see, for the Verify button"]
    #[channel_types("Text")]
    channel: poise::serenity_prelude::GuildChannel,
    #[description = "Role that unlocks the rest of the server"] role: poise::serenity_prelude::Role,
    #[description = "Ask a quick math question to stop bots"] question: Option<bool>,
    #[description = "Refuse accounts younger than this many days (default 0)"]
    #[min = 0]
    #[max = 365]
    min_account_age: Option<i64>,
    #[description = "Text above the button"]
    #[max_length = 1000]
    message: Option<String>,
) -> Result<(), Error> {
    super::ensure_assignable(ctx, &role).await?;
    let question = question.unwrap_or(false);
    let min_age = min_account_age.unwrap_or(0);
    let embed = ui::info(message.map(|m| m.replace("\\n", "\n")).unwrap_or_else(|| {
        "Press **Verify** to get access to the rest of the server.".to_string()
    }))
    .title("Verification");
    let posted = channel
        .id
        .send_message(
            ctx,
            poise::serenity_prelude::CreateMessage::new()
                .embed(embed)
                .components(vec![crate::components::verify::verify_button()]),
        )
        .await;
    if posted.is_err() {
        bail!(
            "I can't post in <#{}>. Check my permissions there.",
            channel.id
        );
    }
    use crate::db::SqlId;
    save_setting(ctx, Setting::VerifyRole(Some(role.id.sql()))).await?;
    save_setting(ctx, Setting::VerifyQuestion(question)).await?;
    save_setting(ctx, Setting::VerifyMinAgeDays(min_age)).await?;

    let mut text = format!(
        "Members who press **Verify** in <#{}> get <@&{}>.",
        channel.id, role.id
    );
    if question {
        text.push_str(" They'll answer a quick math question first.");
    }
    if min_age > 0 {
        text.push_str(&format!(
            " Accounts younger than {} are refused.",
            ui::plural(min_age, "day")
        ));
    }
    text.push_str(
        "\n\nTo finish: make your channels visible only to that role, and leave the verify channel visible to @everyone.",
    );
    ui::send_private(ctx, ui::success(text)).await
}

/// Stop the Verify button from giving roles
#[poise::command(slash_command, guild_only, rename = "off")]
async fn verification_off(ctx: Context<'_>) -> Result<(), Error> {
    save_setting(ctx, Setting::VerifyRole(None)).await?;
    ui::send_private(
        ctx,
        ui::success("Verification is off. Remember to make your channels visible to @everyone again if needed."),
    )
    .await
}

/// Flag new accounts that might be alts
#[poise::command(
    slash_command,
    guild_only,
    category = "Protection",
    default_member_permissions = "MANAGE_GUILD"
)]
pub async fn altcheck(
    ctx: Context<'_>,
    #[description = "Flag accounts younger than this many days. Use 0 to turn it off."]
    #[min = 0]
    #[max = 365]
    days: i64,
) -> Result<(), Error> {
    save_setting(ctx, Setting::AltAgeDays(days)).await?;
    let mut text = if days == 0 {
        "The alt check is off.".to_string()
    } else {
        format!(
            "New members with accounts younger than **{}** will be flagged in the mod log with Kick and Ban buttons.",
            ui::plural(days, "day")
        )
    };
    let config = ctx.data().config(guild_id(ctx)?).await?;
    if days > 0 && config.mod_log_channel.is_none() {
        text.push_str("\n\nSet a mod log with `/config modlog` so the flags have somewhere to go.");
    }
    ui::send_private(ctx, ui::success(text)).await
}

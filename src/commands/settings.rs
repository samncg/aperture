use poise::serenity_prelude as serenity;
use serenity::{ChannelId, CreateMessage, GuildChannel};

use super::{autocomplete_duration, guild_id, save_setting};
use crate::data::{Context, Error};
use crate::db::SqlId;
use crate::db::config::Setting;
use crate::db::moderation::{self as cases_db, Escalation};
use crate::error::bail;
use crate::moderation::{Action, MAX_TIMEOUT_SECS};
use crate::{ui, util};

/// View and change this server's settings
#[poise::command(
    slash_command,
    guild_only,
    category = "Settings",
    default_member_permissions = "MANAGE_GUILD",
    subcommands(
        "view",
        "modlog",
        "messagelog",
        "memberlog",
        "levelups",
        "currency",
        "dms",
        "appeals",
        "warnexpiry",
        "voicepoints",
        "birthdays",
        "suggestions"
    ),
    subcommand_required
)]
pub async fn config(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

fn channel_or_off(channel: Option<i64>) -> String {
    channel.map_or("Off".to_string(), |c| format!("<#{c}>"))
}

/// Show all settings
#[poise::command(slash_command, guild_only)]
async fn view(ctx: Context<'_>) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let config = ctx.data().config(guild_id).await?;
    let escalations = cases_db::escalations(&ctx.data().db, guild_id).await?;

    let levelups = match (config.levelup_messages, config.levelup_channel) {
        (false, _) => "Off".to_string(),
        (true, Some(channel)) => format!("On · in <#{channel}>"),
        (true, None) => "On · where the member chatted".to_string(),
    };
    let automod_rules = [
        config.automod_invites,
        config.automod_links,
        config.automod_spam,
        config.automod_max_mentions > 0,
        !config.blocked_words.is_empty(),
    ]
    .iter()
    .filter(|on| **on)
    .count() as i64;

    let on_off = |on: bool| if on { "On" } else { "Off" };
    let role_or_off = |role: Option<i64>| role.map_or("Off".to_string(), |r| format!("<@&{r}>"));

    let logs = [
        format!("**Mod log** {}", channel_or_off(config.mod_log_channel)),
        format!(
            "**Message log** {}",
            channel_or_off(config.message_log_channel)
        ),
        format!(
            "**Member log** {}",
            channel_or_off(config.member_log_channel)
        ),
        format!(
            "**DM members about actions** {}",
            on_off(config.dm_on_action)
        ),
    ];
    let moderation = [
        format!(
            "**Automod** {} · `/automod status`",
            if automod_rules == 0 {
                "Off".to_string()
            } else {
                ui::plural(automod_rules, "rule") + " on"
            }
        ),
        format!(
            "**Escalations** {} · `/escalation list`",
            ui::plural(escalations.len() as i64, "rule")
        ),
        format!(
            "**Warnings expire** {}",
            if config.warn_expiry_days > 0 {
                format!("after {}", ui::plural(config.warn_expiry_days, "day"))
            } else {
                "Never".to_string()
            }
        ),
        format!("**Ban appeals** {}", channel_or_off(config.appeals_channel)),
    ];
    let protection = [
        format!(
            "**Raid protection** {} · `/raid status`",
            crate::events::members::raid_level_name(config.raid_level)
        ),
        format!(
            "**Verification** {}",
            config.verify_role.map_or("Off".to_string(), |r| format!(
                "gives <@&{r}>{}",
                if config.verify_question {
                    " · math question"
                } else {
                    ""
                }
            ))
        ),
        format!(
            "**Alt check** {}",
            if config.alt_age_days > 0 {
                format!("accounts under {}", ui::plural(config.alt_age_days, "day"))
            } else {
                "Off".to_string()
            }
        ),
    ];
    let members = [
        format!("**Welcome** {}", channel_or_off(config.welcome_channel)),
        format!("**Goodbye** {}", channel_or_off(config.goodbye_channel)),
        format!("**Auto-role** {}", role_or_off(config.autorole)),
        format!(
            "**Tickets** {}",
            if config.ticket_category.is_some() {
                "Set up · `/tickets panel`"
            } else {
                "Off · `/tickets setup`"
            }
        ),
        format!("**Temp voice** {}", channel_or_off(config.tempvoice_hub)),
    ];
    let community = [
        format!("**Level-up messages** {levelups}"),
        format!("**Voice points** {}", on_off(config.voice_points)),
        format!("**Currency** {}", config.currency_name),
        format!("**Starboard** {}", channel_or_off(config.starboard_channel)),
        format!(
            "**Suggestions** {}",
            channel_or_off(config.suggestions_channel)
        ),
        format!(
            "**Birthdays** {}",
            match (config.birthday_channel, config.birthday_role) {
                (None, _) => "Off".to_string(),
                (Some(c), None) => format!("<#{c}>"),
                (Some(c), Some(r)) => format!("<#{c}> · <@&{r}>"),
            }
        ),
    ];
    let embed = ui::info("Change the basics quickly with `/setup`.")
        .title("Settings")
        .field(
            "Logs",
            logs.join(
                "
",
            ),
            false,
        )
        .field(
            "Moderation",
            moderation.join(
                "
",
            ),
            false,
        )
        .field(
            "Protection",
            protection.join(
                "
",
            ),
            false,
        )
        .field(
            "Members",
            members.join(
                "
",
            ),
            false,
        )
        .field(
            "Community",
            community.join(
                "
",
            ),
            false,
        );
    ui::send_private(ctx, embed).await
}

/// Checks the bot can post in a log channel by sending a short confirmation there.
pub(super) async fn test_log_channel(
    ctx: Context<'_>,
    channel: ChannelId,
    purpose: &str,
) -> Result<(), Error> {
    let embed = ui::info(format!("{purpose} will be logged here."));
    if channel
        .send_message(ctx, CreateMessage::new().embed(embed))
        .await
        .is_err()
    {
        bail!(
            "I can't post in <#{channel}>. Give me **View Channel**, **Send Messages** and **Embed Links** there."
        );
    }
    Ok(())
}

/// Choose where moderation actions are logged
#[poise::command(slash_command, guild_only)]
async fn modlog(
    ctx: Context<'_>,
    #[description = "Log channel. Leave empty to turn the mod log off."]
    #[channel_types("Text")]
    channel: Option<GuildChannel>,
) -> Result<(), Error> {
    if let Some(channel) = &channel {
        test_log_channel(ctx, channel.id, "Moderation actions and automod removals").await?;
    }
    save_setting(ctx, Setting::ModLog(channel.as_ref().map(|c| c.id.sql()))).await?;
    let text = match channel {
        Some(c) => format!("Moderation actions will be logged in <#{}>.", c.id),
        None => "The mod log is off.".to_string(),
    };
    ui::send_private(ctx, ui::success(text)).await
}

/// Choose where deleted and edited messages are logged
#[poise::command(slash_command, guild_only)]
async fn messagelog(
    ctx: Context<'_>,
    #[description = "Log channel. Leave empty to turn the message log off."]
    #[channel_types("Text")]
    channel: Option<GuildChannel>,
) -> Result<(), Error> {
    if let Some(channel) = &channel {
        test_log_channel(ctx, channel.id, "Deleted and edited messages").await?;
    }
    save_setting(
        ctx,
        Setting::MessageLog(channel.as_ref().map(|c| c.id.sql())),
    )
    .await?;
    let text = match channel {
        Some(c) => format!("Deleted and edited messages will be logged in <#{}>.", c.id),
        None => "The message log is off.".to_string(),
    };
    ui::send_private(ctx, ui::success(text)).await
}

/// Choose where joins, leaves, nickname and role changes are logged
#[poise::command(slash_command, guild_only)]
async fn memberlog(
    ctx: Context<'_>,
    #[description = "Log channel. Leave empty to turn the member log off."]
    #[channel_types("Text")]
    channel: Option<GuildChannel>,
) -> Result<(), Error> {
    if let Some(channel) = &channel {
        test_log_channel(ctx, channel.id, "Joins, leaves, nickname and role changes").await?;
    }
    save_setting(
        ctx,
        Setting::MemberLog(channel.as_ref().map(|c| c.id.sql())),
    )
    .await?;
    let text = match channel {
        Some(c) => format!(
            "Joins, leaves, nickname and role changes will be logged in <#{}>.",
            c.id
        ),
        None => "The member log is off.".to_string(),
    };
    ui::send_private(ctx, ui::success(text)).await
}

/// Choose whether and where level-ups are announced
#[poise::command(slash_command, guild_only)]
async fn levelups(
    ctx: Context<'_>,
    #[description = "Announce level-ups?"] enabled: bool,
    #[description = "Post them in this channel instead of where the member chatted"]
    #[channel_types("Text")]
    channel: Option<GuildChannel>,
    #[description = "Your own text with {user} and {level}. Type reset to go back to the default."]
    #[max_length = 500]
    message: Option<String>,
) -> Result<(), Error> {
    save_setting(ctx, Setting::LevelupMessages(enabled)).await?;
    save_setting(
        ctx,
        Setting::LevelupChannel(channel.as_ref().map(|c| c.id.sql())),
    )
    .await?;
    if let Some(message) = message.as_deref().map(str::trim) {
        let value = (!message.is_empty() && !message.eq_ignore_ascii_case("reset"))
            .then(|| message.to_string());
        save_setting(ctx, Setting::LevelupMessage(value)).await?;
    }
    let mut text = match (enabled, channel) {
        (false, _) => {
            "Level-up messages are off. Members still earn points, coins and roles.".to_string()
        }
        (true, Some(c)) => format!("Level-ups will be announced in <#{}>.", c.id),
        (true, None) => "Level-ups will be announced where the member chatted.".to_string(),
    };
    if enabled {
        let config = ctx.data().config(guild_id(ctx)?).await?;
        if let Some(custom) = &config.levelup_message {
            text.push_str(&format!(
                "
**Message** {}",
                ui::truncate(custom, 300)
            ));
        }
    }
    ui::send_private(ctx, ui::success(text)).await
}

/// Rename the server's currency
#[poise::command(slash_command, guild_only)]
async fn currency(
    ctx: Context<'_>,
    #[description = "Currency name, e.g. coins, gems or credits"]
    #[min_length = 1]
    #[max_length = 20]
    name: String,
) -> Result<(), Error> {
    let name = name.trim().to_string();
    if name.is_empty() {
        bail!("Give the currency a name.");
    }
    save_setting(ctx, Setting::Currency(name.clone())).await?;
    ui::send_private(
        ctx,
        ui::success(format!("The currency is now called **{name}**.")),
    )
    .await
}

/// Choose whether members get a DM when they're warned, timed out, kicked or banned
#[poise::command(slash_command, guild_only)]
async fn dms(
    ctx: Context<'_>,
    #[description = "Send the DMs?"] enabled: bool,
) -> Result<(), Error> {
    save_setting(ctx, Setting::DmOnAction(enabled)).await?;
    let text = if enabled {
        "Members will get a DM explaining actions taken against them."
    } else {
        "Members won't be messaged about actions."
    };
    ui::send_private(ctx, ui::success(text)).await
}

/// Let banned members appeal from their ban DM
#[poise::command(slash_command, guild_only)]
async fn appeals(
    ctx: Context<'_>,
    #[description = "Where appeals go for staff to review. Leave empty to turn appeals off."]
    #[channel_types("Text")]
    channel: Option<GuildChannel>,
) -> Result<(), Error> {
    if let Some(channel) = &channel {
        test_log_channel(ctx, channel.id, "Ban appeals").await?;
    }
    save_setting(
        ctx,
        Setting::AppealsChannel(channel.as_ref().map(|c| c.id.sql())),
    )
    .await?;
    let text = match channel {
        Some(c) => format!(
            "Banned members will get an **Appeal** button in their ban DM. Appeals arrive in <#{}> with Accept and Deny buttons.",
            c.id
        ),
        None => "Ban appeals are off.".to_string(),
    };
    ui::send_private(ctx, ui::success(text)).await
}

/// Make warnings stop counting after a number of days
#[poise::command(slash_command, guild_only)]
async fn warnexpiry(
    ctx: Context<'_>,
    #[description = "Days until a warning expires. Use 0 so warnings never expire."]
    #[min = 0]
    #[max = 3650]
    days: i64,
) -> Result<(), Error> {
    save_setting(ctx, Setting::WarnExpiryDays(days)).await?;
    let text = if days == 0 {
        "Warnings never expire.".to_string()
    } else {
        format!(
            "Warnings expire after **{}**. Expired warnings stay in history but no longer count toward escalations.",
            ui::plural(days, "day")
        )
    };
    ui::send_private(ctx, ui::success(text)).await
}

/// Choose whether time in voice channels earns points
#[poise::command(slash_command, guild_only)]
async fn voicepoints(
    ctx: Context<'_>,
    #[description = "Earn points in voice?"] enabled: bool,
) -> Result<(), Error> {
    save_setting(ctx, Setting::VoicePoints(enabled)).await?;
    let text = if enabled {
        format!(
            "Members earn **{} points a minute** in voice, unless they're deafened or in the AFK channel.",
            crate::levels::VOICE_POINTS_PER_MINUTE
        )
    } else {
        "Voice channels no longer earn points.".to_string()
    };
    ui::send_private(ctx, ui::success(text)).await
}

/// Announce members' birthdays and give them a role for the day
#[poise::command(slash_command, guild_only)]
async fn birthdays(
    ctx: Context<'_>,
    #[description = "Where to announce birthdays. Leave empty to turn them off."]
    #[channel_types("Text")]
    channel: Option<GuildChannel>,
    #[description = "Role members get on their birthday"] role: Option<
        poise::serenity_prelude::Role,
    >,
) -> Result<(), Error> {
    if let Some(role) = &role {
        super::ensure_assignable(ctx, role).await?;
    }
    save_setting(
        ctx,
        Setting::BirthdayChannel(channel.as_ref().map(|c| c.id.sql())),
    )
    .await?;
    save_setting(
        ctx,
        Setting::BirthdayRole(role.as_ref().map(|r| r.id.sql())),
    )
    .await?;
    let text = match (channel, role) {
        (None, _) => "Birthday announcements are off.".to_string(),
        (Some(c), Some(r)) => format!(
            "Birthdays will be announced in <#{}> at midnight UTC, and members get <@&{}> for the day. Members add theirs with `/birthday set`.",
            c.id, r.id
        ),
        (Some(c), None) => format!(
            "Birthdays will be announced in <#{}> at midnight UTC. Members add theirs with `/birthday set`.",
            c.id
        ),
    };
    ui::send_private(ctx, ui::success(text)).await
}

/// Choose where /suggest posts ideas
#[poise::command(slash_command, guild_only)]
async fn suggestions(
    ctx: Context<'_>,
    #[description = "Suggestions channel. Leave empty to turn /suggest off."]
    #[channel_types("Text")]
    channel: Option<GuildChannel>,
) -> Result<(), Error> {
    save_setting(
        ctx,
        Setting::SuggestionsChannel(channel.as_ref().map(|c| c.id.sql())),
    )
    .await?;
    let text = match channel {
        Some(c) => format!(
            "`/suggest` now posts to <#{}> with voting buttons and a discussion thread. Respond with `/suggestion`.",
            c.id
        ),
        None => "Suggestions are off.".to_string(),
    };
    ui::send_private(ctx, ui::success(text)).await
}

#[derive(Debug, Clone, Copy, poise::ChoiceParameter)]
pub enum EscalationAction {
    Timeout,
    Kick,
    Ban,
}

/// Punish members automatically when warnings pile up
#[poise::command(
    slash_command,
    guild_only,
    category = "Settings",
    default_member_permissions = "MANAGE_GUILD",
    subcommands("escalation_set", "escalation_remove", "escalation_list"),
    subcommand_required
)]
pub async fn escalation(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

fn describe(rule: &Escalation) -> String {
    let action = Action::from_key(&rule.action).unwrap_or(Action::Warn);
    match rule.duration_secs {
        Some(secs) => format!(
            "{} for {}",
            action.past_tense(),
            util::format_duration(secs as u64)
        ),
        None if action == Action::Ban => "banned permanently".to_string(),
        None => action.past_tense().to_string(),
    }
}

/// Set what happens when a member reaches a number of warnings
#[poise::command(slash_command, guild_only, rename = "set")]
async fn escalation_set(
    ctx: Context<'_>,
    #[description = "Number of active warnings"]
    #[min = 1]
    #[max = 50]
    warnings: i64,
    #[description = "What happens to them"] action: EscalationAction,
    #[description = "For timeouts and bans, e.g. 1h or 7d. Bans without one are permanent."]
    #[autocomplete = "autocomplete_duration"]
    duration: Option<String>,
) -> Result<(), Error> {
    let secs = match duration.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
        Some(input) => Some(util::parse_duration(input).ok_or_else(|| {
            crate::error::user_error(format!(
                "I couldn't read **{input}** as a duration. Try something like `1h` or `7d`."
            ))
        })?),
        None => None,
    };

    let (action, duration_secs) = match action {
        EscalationAction::Timeout => {
            let secs = secs.unwrap_or(util::HOUR);
            if secs > MAX_TIMEOUT_SECS {
                bail!("Timeouts can last at most 28 days.");
            }
            (Action::Timeout, Some(secs as i64))
        }
        EscalationAction::Kick => (Action::Kick, None),
        EscalationAction::Ban => (Action::Ban, secs.map(|s| s as i64)),
    };

    let rule = Escalation {
        warnings,
        action: action.key().to_string(),
        duration_secs,
    };
    cases_db::set_escalation(&ctx.data().db, guild_id(ctx)?, &rule).await?;
    ui::send_private(
        ctx,
        ui::success(format!(
            "At **{}**, members will be **{}**.",
            ui::plural(warnings, "warning"),
            describe(&rule)
        )),
    )
    .await
}

/// Remove an escalation rule
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn escalation_remove(
    ctx: Context<'_>,
    #[description = "The warning count of the rule to remove"]
    #[min = 1]
    #[max = 50]
    warnings: i64,
) -> Result<(), Error> {
    if !cases_db::remove_escalation(&ctx.data().db, guild_id(ctx)?, warnings).await? {
        bail!("There's no rule for {}.", ui::plural(warnings, "warning"));
    }
    ui::send_private(
        ctx,
        ui::success(format!(
            "Removed the rule for {}.",
            ui::plural(warnings, "warning")
        )),
    )
    .await
}

/// List escalation rules
#[poise::command(slash_command, guild_only, rename = "list")]
async fn escalation_list(ctx: Context<'_>) -> Result<(), Error> {
    let rules = cases_db::escalations(&ctx.data().db, guild_id(ctx)?).await?;
    let text = if rules.is_empty() {
        "No escalation rules yet. Add one with `/escalation set`.".to_string()
    } else {
        rules
            .iter()
            .map(|rule| {
                format!(
                    "**{}** · {}",
                    ui::plural(rule.warnings, "warning"),
                    describe(rule)
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    ui::send_private(
        ctx,
        ui::info(text).title("Escalations").footer(ui::footer(
            "Rules apply when a /warn brings a member to that count",
        )),
    )
    .await
}

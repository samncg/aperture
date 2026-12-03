use poise::serenity_prelude as serenity;
use serenity::{
    AutocompleteChoice, ChannelType, CreateAutocompleteResponse, CreateChannel, EditChannel,
    GuildChannel, GuildId, PermissionOverwrite, PermissionOverwriteType, Permissions,
};

use super::{autocomplete_duration, guild_id, save_setting};
use crate::data::{Context, Error};
use crate::db::config::{self as config_db, AutoResponder, Setting};
use crate::db::{self, SqlId, server, utility};
use crate::error::{bail, user_error};
use crate::events::autorespond::TEMPLATE_PREFIX;
use crate::{ui, util};

// --- Auto-responders ------------------------------------------------------

#[derive(Debug, Clone, Copy, poise::ChoiceParameter)]
pub enum MatchMode {
    #[name = "Message contains it"]
    Contains,
    #[name = "Message is exactly it"]
    Exact,
    #[name = "Message starts with it"]
    Starts,
}

async fn autocomplete_trigger(ctx: Context<'_>, partial: &str) -> CreateAutocompleteResponse {
    let responders = match ctx.guild_id() {
        Some(guild_id) => ctx
            .data()
            .config(guild_id)
            .await
            .map(|c| c.autoresponders.clone())
            .unwrap_or_default(),
        None => Vec::new(),
    };
    let partial = partial.to_lowercase();
    let choices = responders
        .into_iter()
        .filter(|r| r.trigger.to_lowercase().contains(&partial))
        .take(25)
        .map(|r| AutocompleteChoice::from(r.trigger))
        .collect();
    CreateAutocompleteResponse::new().set_choices(choices)
}

async fn autocomplete_template(ctx: Context<'_>, partial: &str) -> CreateAutocompleteResponse {
    let templates = match ctx.guild_id() {
        Some(guild_id) => utility::list_templates(&ctx.data().db, guild_id)
            .await
            .unwrap_or_default(),
        None => Vec::new(),
    };
    let partial = partial.to_lowercase();
    let choices = templates
        .into_iter()
        .filter(|t| t.name.to_lowercase().contains(&partial))
        .take(25)
        .map(|t| AutocompleteChoice::from(t.name))
        .collect();
    CreateAutocompleteResponse::new().set_choices(choices)
}

/// Reply automatically when someone says a trigger word or phrase
#[poise::command(
    slash_command,
    guild_only,
    category = "Utility",
    default_member_permissions = "MANAGE_GUILD",
    subcommands("responder_add", "responder_remove", "responder_list"),
    subcommand_required
)]
pub async fn autoresponder(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Add or update an auto-response
#[poise::command(slash_command, guild_only, rename = "add")]
async fn responder_add(
    ctx: Context<'_>,
    #[description = "Word or phrase that triggers it"]
    #[max_length = 100]
    trigger: String,
    #[description = "Text to reply with. Placeholders like {user} work."]
    #[max_length = 2000]
    response: Option<String>,
    #[description = "Or reply with a saved message from /message"]
    #[autocomplete = "autocomplete_template"]
    saved_message: Option<String>,
    #[description = "How the trigger has to appear (default: contains)"] match_mode: Option<
        MatchMode,
    >,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let trigger = trigger.trim().to_string();
    if trigger.is_empty() {
        bail!("Give it a trigger.");
    }
    let response = match (
        response
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty()),
        saved_message,
    ) {
        (Some(text), None) => text,
        (None, Some(name)) => {
            let Some(saved) = utility::get_template(&ctx.data().db, guild_id, &name).await? else {
                bail!("There's no saved message called **{}**.", name.trim());
            };
            format!("{TEMPLATE_PREFIX}{}", saved.name)
        }
        (Some(_), Some(_)) => bail!("Choose either a response or a saved message, not both."),
        (None, None) => bail!("Add a response or pick a saved message."),
    };
    let mode = match match_mode {
        Some(MatchMode::Exact) => "exact",
        Some(MatchMode::Starts) => "starts",
        _ => "contains",
    };
    config_db::set_autoresponder(
        &ctx.data().db,
        guild_id,
        &AutoResponder {
            trigger: trigger.clone(),
            mode: mode.to_string(),
            response,
        },
    )
    .await?;
    ctx.data().invalidate_config(guild_id);
    ui::send_private(
        ctx,
        ui::success(format!("I'll reply when someone says **{trigger}**.")),
    )
    .await
}

/// Remove an auto-response
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn responder_remove(
    ctx: Context<'_>,
    #[description = "Trigger to remove"]
    #[autocomplete = "autocomplete_trigger"]
    trigger: String,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    if !config_db::remove_autoresponder(&ctx.data().db, guild_id, &trigger).await? {
        bail!("There's no auto-response for **{}**.", trigger.trim());
    }
    ctx.data().invalidate_config(guild_id);
    ui::send_private(ctx, ui::success(format!("Removed **{}**.", trigger.trim()))).await
}

/// List auto-responses
#[poise::command(slash_command, guild_only, rename = "list")]
async fn responder_list(ctx: Context<'_>) -> Result<(), Error> {
    let config = ctx.data().config(guild_id(ctx)?).await?;
    let text = if config.autoresponders.is_empty() {
        "No auto-responses yet. Add one with `/autoresponder add`.".to_string()
    } else {
        config
            .autoresponders
            .iter()
            .map(|r| {
                let reply = match r.response.strip_prefix(TEMPLATE_PREFIX) {
                    Some(name) => format!("saved message **{name}**"),
                    None => ui::truncate(&r.response, 60),
                };
                format!("**{}** · {} · {reply}", r.trigger, r.mode)
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    ui::send_private(ctx, ui::info(text).title("Auto-responses")).await
}

// --- Scheduled messages ---------------------------------------------------

/// Post saved messages on a schedule
#[poise::command(
    slash_command,
    guild_only,
    category = "Utility",
    default_member_permissions = "MANAGE_MESSAGES",
    subcommands("schedule_add", "schedule_list", "schedule_remove"),
    subcommand_required
)]
pub async fn schedule(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Post a saved message repeatedly
#[poise::command(slash_command, guild_only, rename = "add")]
async fn schedule_add(
    ctx: Context<'_>,
    #[description = "Saved message to post (make one with /message create)"]
    #[autocomplete = "autocomplete_template"]
    message: String,
    #[description = "Channel to post in"]
    #[channel_types("Text", "News")]
    channel: GuildChannel,
    #[description = "How often, e.g. 1d, 12h or 1w (at least 10m)"]
    #[autocomplete = "autocomplete_duration"]
    every: String,
    #[description = "First post: a delay like 2h, or a UTC date like 2026-12-31 09:00 (default: now)"]
    start: Option<String>,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let Some(saved) = utility::get_template(&ctx.data().db, guild_id, &message).await? else {
        bail!("There's no saved message called **{}**.", message.trim());
    };
    let Some(interval) = util::parse_duration(&every) else {
        bail!("I couldn't read **{every}** as a duration.");
    };
    if interval < 10 * util::MINUTE {
        bail!("Schedules can repeat at most every 10 minutes.");
    }
    let now = util::now();
    let first = match start.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => now,
        Some(text) => match util::parse_duration(text) {
            Some(secs) => now + secs as i64,
            None => util::parse_utc_datetime(text).ok_or_else(|| {
                user_error(format!(
                    "I couldn't read **{text}** as a delay or a UTC date."
                ))
            })?,
        },
    };
    let id = server::add_schedule(
        &ctx.data().db,
        guild_id,
        channel.id,
        &saved.name,
        interval as i64,
        first.max(now),
    )
    .await?;
    ui::send_private(
        ctx,
        ui::success(format!(
            "Schedule **{id}**: **{}** posts in <#{}> every {}, starting {}.",
            saved.name,
            channel.id,
            util::format_duration(interval),
            ui::timestamp(first.max(now), 'R')
        )),
    )
    .await
}

/// List scheduled messages
#[poise::command(slash_command, guild_only, rename = "list")]
async fn schedule_list(ctx: Context<'_>) -> Result<(), Error> {
    let schedules = server::guild_schedules(&ctx.data().db, guild_id(ctx)?).await?;
    let text = if schedules.is_empty() {
        "Nothing scheduled. Add one with `/schedule add`.".to_string()
    } else {
        schedules
            .iter()
            .map(|s| {
                format!(
                    "`{}` **{}** · <#{}> · every {} · next {}",
                    s.schedule_id,
                    s.template,
                    s.channel_id,
                    util::format_duration(s.interval_secs as u64),
                    ui::timestamp(s.next_run, 'R')
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    ui::send_private(ctx, ui::info(text).title("Scheduled messages")).await
}

/// Stop a scheduled message
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn schedule_remove(
    ctx: Context<'_>,
    #[description = "Schedule number (from /schedule list)"]
    #[min = 1]
    number: i64,
) -> Result<(), Error> {
    if !server::remove_schedule(&ctx.data().db, guild_id(ctx)?, number).await? {
        bail!("There's no schedule {number}.");
    }
    ui::send_private(ctx, ui::success(format!("Removed schedule {number}."))).await
}

// --- Temporary voice channels ---------------------------------------------

/// Give members their own voice rooms on demand
#[poise::command(
    slash_command,
    guild_only,
    category = "Utility",
    default_member_permissions = "MANAGE_CHANNELS",
    subcommands("tempvoice_setup", "tempvoice_off"),
    subcommand_required
)]
pub async fn tempvoice(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Choose the "join to create" channel
#[poise::command(slash_command, guild_only, rename = "setup")]
async fn tempvoice_setup(
    ctx: Context<'_>,
    #[description = "Voice channel members join to get a room"]
    #[channel_types("Voice")]
    hub: GuildChannel,
    #[description = "Category for new rooms (defaults to the hub's)"]
    #[channel_types("Category")]
    category: Option<GuildChannel>,
) -> Result<(), Error> {
    let category = category.map(|c| c.id).or(hub.parent_id);
    save_setting(ctx, Setting::TempvoiceHub(Some(hub.id.sql()))).await?;
    save_setting(ctx, Setting::TempvoiceCategory(category.map(|c| c.sql()))).await?;
    ui::send_private(
        ctx,
        ui::success(format!(
            "Joining <#{}> now creates a private room for that member. Empty rooms are deleted automatically. Owners can manage their room with `/room`.",
            hub.id
        )),
    )
    .await
}

/// Stop creating rooms
#[poise::command(slash_command, guild_only, rename = "off")]
async fn tempvoice_off(ctx: Context<'_>) -> Result<(), Error> {
    save_setting(ctx, Setting::TempvoiceHub(None)).await?;
    ui::send_private(ctx, ui::success("Temporary voice rooms are off.")).await
}

/// The room the author is in, if they own it (or it's ownerless and they claim it).
async fn my_room(ctx: Context<'_>, claim: bool) -> Result<serenity::ChannelId, Error> {
    let guild_id = guild_id(ctx)?;
    let Some(channel) =
        crate::music::member_voice_channel(ctx.serenity_context(), guild_id, ctx.author().id)
    else {
        bail!("Join your voice room first.");
    };
    let Some(owner) = server::temp_voice_owner(&ctx.data().db, channel).await? else {
        bail!("<#{channel}> isn't a temporary room.");
    };
    if owner == ctx.author().id.get() as i64 {
        return Ok(channel);
    }
    let owner_present = crate::events::voice::occupants(ctx.serenity_context(), guild_id, channel)
        .contains(&db::user_id(owner));
    if claim && !owner_present {
        server::set_temp_voice_owner(&ctx.data().db, channel, ctx.author().id).await?;
        return Ok(channel);
    }
    if claim {
        bail!("The owner is still here.");
    }
    bail!("Only the room's owner can do that. If they've left, use `/room claim`.");
}

/// Manage your temporary voice room
#[poise::command(
    slash_command,
    guild_only,
    category = "Utility",
    subcommands("room_name", "room_limit", "room_lock", "room_unlock", "room_claim"),
    subcommand_required
)]
pub async fn room(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Rename your room
#[poise::command(slash_command, guild_only, rename = "name")]
async fn room_name(
    ctx: Context<'_>,
    #[description = "New name"]
    #[max_length = 90]
    name: String,
) -> Result<(), Error> {
    let channel = my_room(ctx, false).await?;
    channel
        .edit(ctx, EditChannel::new().name(name.trim()))
        .await?;
    ui::send_private(ctx, ui::success("Renamed your room.")).await
}

/// Limit how many people can join your room
#[poise::command(slash_command, guild_only, rename = "limit")]
async fn room_limit(
    ctx: Context<'_>,
    #[description = "Most people allowed. Use 0 for no limit."]
    #[min = 0]
    #[max = 99]
    limit: u32,
) -> Result<(), Error> {
    let channel = my_room(ctx, false).await?;
    channel
        .edit(ctx, EditChannel::new().user_limit(limit))
        .await?;
    let text = if limit == 0 {
        "Your room has no limit.".to_string()
    } else {
        format!("Your room now holds up to **{limit}**.")
    };
    ui::send_private(ctx, ui::success(text)).await
}

async fn set_room_lock(ctx: Context<'_>, locked: bool) -> Result<(), Error> {
    let channel = my_room(ctx, false).await?;
    let everyone = guild_id(ctx)?.everyone_role();
    let overwrite = PermissionOverwrite {
        allow: Permissions::empty(),
        deny: if locked {
            Permissions::CONNECT
        } else {
            Permissions::empty()
        },
        kind: PermissionOverwriteType::Role(everyone),
    };
    channel.create_permission(ctx, overwrite).await?;
    let text = if locked {
        "Your room is locked. People already inside can stay."
    } else {
        "Your room is open."
    };
    ui::send_private(ctx, ui::success(text)).await
}

/// Stop new people from joining your room
#[poise::command(slash_command, guild_only, rename = "lock")]
async fn room_lock(ctx: Context<'_>) -> Result<(), Error> {
    set_room_lock(ctx, true).await
}

/// Let people join your room again
#[poise::command(slash_command, guild_only, rename = "unlock")]
async fn room_unlock(ctx: Context<'_>) -> Result<(), Error> {
    set_room_lock(ctx, false).await
}

/// Take over a room whose owner has left
#[poise::command(slash_command, guild_only, rename = "claim")]
async fn room_claim(ctx: Context<'_>) -> Result<(), Error> {
    let channel = my_room(ctx, true).await?;
    channel
        .create_permission(
            ctx,
            PermissionOverwrite {
                allow: Permissions::MANAGE_CHANNELS | Permissions::MOVE_MEMBERS,
                deny: Permissions::empty(),
                kind: PermissionOverwriteType::Member(ctx.author().id),
            },
        )
        .await?;
    ui::send_private(ctx, ui::success("The room is yours now.")).await
}

// --- Server stats channels ------------------------------------------------

#[derive(Debug, Clone, Copy, poise::ChoiceParameter)]
pub enum StatKind {
    Members,
    Boosts,
    Channels,
    Roles,
    #[name = "Coins in circulation"]
    Coins,
}

impl StatKind {
    fn key(self) -> &'static str {
        match self {
            Self::Members => "members",
            Self::Boosts => "boosts",
            Self::Channels => "channels",
            Self::Roles => "roles",
            Self::Coins => "coins",
        }
    }

    fn default_label(self) -> &'static str {
        match self {
            Self::Members => "Members: {value}",
            Self::Boosts => "Boosts: {value}",
            Self::Channels => "Channels: {value}",
            Self::Roles => "Roles: {value}",
            Self::Coins => "Coins: {value}",
        }
    }
}

/// The current value of a stat, formatted.
pub async fn stat_value(
    ctx: &serenity::Context,
    data: &crate::data::Data,
    guild_id: GuildId,
    kind: &str,
) -> Option<String> {
    if kind == "coins" {
        return db::members::total_coins(&data.db, guild_id)
            .await
            .ok()
            .map(ui::num);
    }
    let guild = ctx.cache.guild(guild_id)?;
    let value = match kind {
        "members" => guild.member_count as i64,
        "boosts" => guild.premium_subscription_count.unwrap_or(0) as i64,
        "channels" => guild.channels.len() as i64,
        "roles" => guild.roles.len() as i64,
        _ => return None,
    };
    Some(ui::num(value))
}

/// Show live server numbers as channel names
#[poise::command(
    slash_command,
    guild_only,
    category = "Utility",
    default_member_permissions = "MANAGE_CHANNELS",
    subcommands("stats_add", "stats_remove", "stats_list"),
    subcommand_required
)]
pub async fn serverstats(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Create a channel that shows a server number
#[poise::command(slash_command, guild_only, rename = "add")]
async fn stats_add(
    ctx: Context<'_>,
    #[description = "Which number"] stat: StatKind,
    #[description = "Channel name, with {value} for the number"]
    #[max_length = 80]
    label: Option<String>,
    #[description = "Category to put it in"]
    #[channel_types("Category")]
    category: Option<GuildChannel>,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let label = label
        .map(|l| l.trim().to_string())
        .filter(|l| l.contains("{value}"))
        .unwrap_or_else(|| stat.default_label().to_string());
    let value = stat_value(ctx.serenity_context(), ctx.data(), guild_id, stat.key())
        .await
        .unwrap_or_else(|| "…".to_string());
    let name = label.replace("{value}", &value);
    // A voice channel nobody can join: it's only there to show its name.
    let locked = PermissionOverwrite {
        allow: Permissions::empty(),
        deny: Permissions::CONNECT,
        kind: PermissionOverwriteType::Role(guild_id.everyone_role()),
    };
    let mut builder = CreateChannel::new(name)
        .kind(ChannelType::Voice)
        .permissions(vec![locked]);
    if let Some(category) = &category {
        builder = builder.category(category.id);
    }
    let Ok(channel) = guild_id.create_channel(ctx, builder).await else {
        bail!("I couldn't create the channel. Check that I have **Manage Channels**.");
    };
    server::add_stat_channel(&ctx.data().db, guild_id, channel.id, stat.key(), &label).await?;
    server::set_stat_value(&ctx.data().db, channel.id, &value).await?;
    ui::send_private(
        ctx,
        ui::success(format!(
            "Created <#{}>. It updates every 10 minutes.",
            channel.id
        )),
    )
    .await
}

/// Stop updating a stats channel and delete it
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn stats_remove(
    ctx: Context<'_>,
    #[description = "The stats channel"]
    #[channel_types("Voice")]
    channel: GuildChannel,
) -> Result<(), Error> {
    if !server::remove_stat_channel(&ctx.data().db, guild_id(ctx)?, channel.id).await? {
        bail!("<#{}> isn't a stats channel.", channel.id);
    }
    let _ = channel.id.delete(ctx).await;
    ui::send_private(ctx, ui::success("Removed the stats channel.")).await
}

/// List stats channels
#[poise::command(slash_command, guild_only, rename = "list")]
async fn stats_list(ctx: Context<'_>) -> Result<(), Error> {
    let channels = server::guild_stat_channels(&ctx.data().db, guild_id(ctx)?).await?;
    let text = if channels.is_empty() {
        "No stats channels yet. Add one with `/serverstats add`.".to_string()
    } else {
        channels
            .iter()
            .map(|c| format!("<#{}> · {}", c.channel_id, c.kind))
            .collect::<Vec<_>>()
            .join("\n")
    };
    ui::send_private(ctx, ui::info(text).title("Stats channels")).await
}

use poise::serenity_prelude as serenity;
use serenity::{
    CreateEmbed, CreateMessage, EditChannel, GetMessages, GuildChannel, Member, MessageId,
    PermissionOverwrite, PermissionOverwriteType, Permissions, User,
};

use super::{autocomplete_duration, bot_user, guild_id, guild_name, top_role_position};
use crate::data::{Context, Error};
use crate::error::{bail, user_error};
use crate::moderation::{self, Action, MAX_TIMEOUT_SECS, Outcome, Request};
use crate::{db, ui, util};

/// Checks that both the moderator and the bot outrank `target`.
/// Returns their member data, or None if they aren't in the server.
pub async fn check_target(ctx: Context<'_>, target: &User) -> Result<Option<Member>, Error> {
    let guild_id = guild_id(ctx)?;
    let name = target.display_name();
    if target.id == ctx.author().id {
        bail!("You can't use this on yourself.");
    }
    let bot_id = ctx.cache().current_user().id;
    if target.id == bot_id {
        bail!("I can't use this on myself.");
    }

    let member = match guild_id.member(ctx, target.id).await {
        Ok(member) => member,
        Err(e) if util::discord_error_code(&e) == Some(util::UNKNOWN_MEMBER) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let author = ctx
        .author_member()
        .await
        .ok_or_else(|| user_error("I couldn't load your member details. Try again."))?
        .into_owned();
    let bot_member = guild_id.member(ctx, bot_id).await?;

    let (owner_id, author_top, target_top, bot_top) = {
        let Some(guild) = ctx.guild() else {
            bail!("I couldn't load this server's details. Try again in a moment.");
        };
        (
            guild.owner_id,
            top_role_position(&guild, &author.roles),
            top_role_position(&guild, &member.roles),
            top_role_position(&guild, &bot_member.roles),
        )
    };

    if target.id == owner_id {
        bail!("You can't use this on the server owner.");
    }
    if author.user.id != owner_id && author_top <= target_top {
        bail!("**{name}**'s highest role is the same as or above yours.");
    }
    if bot_top <= target_top {
        bail!(
            "My highest role needs to be above **{name}**'s. Move my role up in Server Settings → Roles."
        );
    }
    Ok(Some(member))
}

async fn require_member(ctx: Context<'_>, target: &User) -> Result<Member, Error> {
    match check_target(ctx, target).await? {
        Some(member) => Ok(member),
        None => bail!("**{}** isn't in this server.", target.display_name()),
    }
}

async fn run(
    ctx: Context<'_>,
    target: &User,
    action: Action,
    reason: Option<String>,
    duration_secs: Option<u64>,
    delete_message_days: u8,
) -> Result<Outcome, Error> {
    let guild_name = guild_name(ctx);
    moderation::execute(
        ctx.http(),
        ctx.data(),
        Request {
            guild_id: guild_id(ctx)?,
            guild_name: &guild_name,
            target,
            moderator: ctx.author(),
            action,
            reason: reason
                .map(|r| r.trim().to_string())
                .filter(|r| !r.is_empty()),
            duration_secs,
            delete_message_days,
        },
    )
    .await
}

/// The confirmation shown after an action.
fn outcome_embed(
    target: &User,
    action: Action,
    outcome: &Outcome,
    extra: Option<String>,
) -> CreateEmbed {
    let mut headline = format!("**{}** was {}", target.display_name(), action.past_tense());
    if let Some(secs) = outcome.case.duration_secs {
        headline.push_str(&format!(" for {}", util::format_duration(secs as u64)));
    }
    headline.push('.');

    let mut lines = vec![headline];
    if let Some(reason) = &outcome.case.reason {
        lines.push(format!("**Reason** {reason}"));
    }
    if let Some(extra) = extra {
        lines.push(extra);
    }

    let case = outcome.case.case_id;
    let footer = match outcome.dm_sent {
        Some(true) => format!("Case {case} · Notified by DM"),
        Some(false) => format!("Case {case} · Couldn't DM them"),
        None => format!("Case {case}"),
    };
    CreateEmbed::new()
        .colour(action.colour())
        .description(lines.join("\n"))
        .footer(ui::footer(footer))
}

fn parse_duration_arg(input: &str) -> Result<u64, Error> {
    util::parse_duration(input).ok_or_else(|| {
        user_error(format!(
            "I couldn't read **{}** as a duration. Try something like `10m`, `2h` or `1d`.",
            input.trim()
        ))
    })
}

/// Warn a member and record it on their history
#[poise::command(
    slash_command,
    guild_only,
    category = "Moderation",
    default_member_permissions = "MODERATE_MEMBERS"
)]
pub async fn warn(
    ctx: Context<'_>,
    #[description = "Who to warn"] member: User,
    #[description = "What they did"]
    #[max_length = 500]
    reason: String,
) -> Result<(), Error> {
    check_target(ctx, &member).await?;
    let embed = warn_member(ctx, &member, reason).await?;
    ui::send(ctx, embed).await
}

/// Warns a member, applies any escalation rule, and returns the confirmation.
/// The caller must run `check_target` first.
pub async fn warn_member(
    ctx: Context<'_>,
    member: &User,
    reason: String,
) -> Result<CreateEmbed, Error> {
    let outcome = run(ctx, member, Action::Warn, Some(reason), None, 0).await?;

    let guild_id = guild_id(ctx)?;
    let cutoff = ctx
        .data()
        .config(guild_id)
        .await?
        .warning_cutoff(util::now());
    let count =
        db::moderation::count_active_warnings(&ctx.data().db, guild_id, member.id, cutoff).await?;
    let mut extra = format!("They now have {}.", ui::plural(count, "active warning"));

    let bot = bot_user(ctx);
    match moderation::escalate(
        ctx.http(),
        ctx.data(),
        guild_id,
        &guild_name(ctx),
        member,
        &bot,
        count,
    )
    .await
    {
        Ok(Some(escalated)) => {
            let action = Action::from_key(&escalated.case.action).unwrap_or(Action::Warn);
            let duration = escalated
                .case
                .duration_secs
                .map(|d| format!(" for {}", util::format_duration(d as u64)))
                .unwrap_or_default();
            extra.push_str(&format!(
                "\nThat reached a limit, so they were also **{}{duration}** (case {}).",
                action.past_tense(),
                escalated.case.case_id
            ));
        }
        Ok(None) => {}
        Err(e) => extra.push_str(&format!(
            "\nThe automatic punishment couldn't be applied: {e}"
        )),
    }

    Ok(outcome_embed(member, Action::Warn, &outcome, Some(extra)))
}

/// Time out a member so they can't chat or join voice
#[poise::command(
    slash_command,
    guild_only,
    category = "Moderation",
    default_member_permissions = "MODERATE_MEMBERS",
    required_bot_permissions = "MODERATE_MEMBERS"
)]
pub async fn timeout(
    ctx: Context<'_>,
    #[description = "Who to time out"] member: User,
    #[description = "How long, e.g. 10m, 2h or 1d (max 28 days)"]
    #[autocomplete = "autocomplete_duration"]
    duration: String,
    #[description = "Why"]
    #[max_length = 500]
    reason: Option<String>,
) -> Result<(), Error> {
    let secs = parse_duration_arg(&duration)?;
    if secs > MAX_TIMEOUT_SECS {
        bail!("Timeouts can last at most 28 days.");
    }
    require_member(ctx, &member).await?;
    let outcome = run(ctx, &member, Action::Timeout, reason, Some(secs), 0).await?;
    ui::send(ctx, outcome_embed(&member, Action::Timeout, &outcome, None)).await
}

/// End a member's timeout early
#[poise::command(
    slash_command,
    guild_only,
    category = "Moderation",
    default_member_permissions = "MODERATE_MEMBERS",
    required_bot_permissions = "MODERATE_MEMBERS"
)]
pub async fn untimeout(
    ctx: Context<'_>,
    #[description = "Whose timeout to end"] member: User,
    #[description = "Why"]
    #[max_length = 500]
    reason: Option<String>,
) -> Result<(), Error> {
    let target = require_member(ctx, &member).await?;
    let timed_out = target
        .communication_disabled_until
        .is_some_and(|until| until.unix_timestamp() > util::now());
    if !timed_out {
        bail!("**{}** isn't timed out.", member.display_name());
    }
    let outcome = run(ctx, &member, Action::Untimeout, reason, None, 0).await?;
    ui::send(
        ctx,
        outcome_embed(&member, Action::Untimeout, &outcome, None),
    )
    .await
}

/// Remove a member from the server (they can rejoin with an invite)
#[poise::command(
    slash_command,
    guild_only,
    category = "Moderation",
    default_member_permissions = "KICK_MEMBERS",
    required_bot_permissions = "KICK_MEMBERS"
)]
pub async fn kick(
    ctx: Context<'_>,
    #[description = "Who to kick"] member: User,
    #[description = "Why"]
    #[max_length = 500]
    reason: Option<String>,
) -> Result<(), Error> {
    require_member(ctx, &member).await?;
    let outcome = run(ctx, &member, Action::Kick, reason, None, 0).await?;
    ui::send(ctx, outcome_embed(&member, Action::Kick, &outcome, None)).await
}

#[derive(Debug, Clone, Copy, poise::ChoiceParameter)]
pub enum DeleteMessages {
    #[name = "Don't delete any"]
    None,
    #[name = "Previous 24 hours"]
    Day,
    #[name = "Previous 7 days"]
    Week,
}

/// Ban a member, permanently or for a set time
#[poise::command(
    slash_command,
    guild_only,
    category = "Moderation",
    default_member_permissions = "BAN_MEMBERS",
    required_bot_permissions = "BAN_MEMBERS"
)]
pub async fn ban(
    ctx: Context<'_>,
    #[description = "Who to ban (you can paste a user ID)"] member: User,
    #[description = "Why"]
    #[max_length = 500]
    reason: Option<String>,
    #[description = "How long, e.g. 1d or 2w. Leave empty for a permanent ban."]
    #[autocomplete = "autocomplete_duration"]
    duration: Option<String>,
    #[description = "Delete their recent messages"] delete_messages: Option<DeleteMessages>,
) -> Result<(), Error> {
    let secs = duration
        .as_deref()
        .filter(|d| !d.trim().is_empty())
        .map(parse_duration_arg)
        .transpose()?;
    let delete_days = match delete_messages {
        Some(DeleteMessages::Day) => 1,
        Some(DeleteMessages::Week) => 7,
        _ => 0,
    };
    // Members not in the server can still be banned by ID.
    check_target(ctx, &member).await?;
    let outcome = run(ctx, &member, Action::Ban, reason, secs, delete_days).await?;
    ui::send(ctx, outcome_embed(&member, Action::Ban, &outcome, None)).await
}

/// Lift a ban
#[poise::command(
    slash_command,
    guild_only,
    category = "Moderation",
    default_member_permissions = "BAN_MEMBERS",
    required_bot_permissions = "BAN_MEMBERS"
)]
pub async fn unban(
    ctx: Context<'_>,
    #[description = "Who to unban (paste their user ID)"] user: User,
    #[description = "Why"]
    #[max_length = 500]
    reason: Option<String>,
) -> Result<(), Error> {
    let outcome = run(ctx, &user, Action::Unban, reason, None, 0).await?;
    ui::send(ctx, outcome_embed(&user, Action::Unban, &outcome, None)).await
}

/// Bulk-delete recent messages in this channel
#[poise::command(
    slash_command,
    guild_only,
    category = "Moderation",
    default_member_permissions = "MANAGE_MESSAGES",
    required_bot_permissions = "MANAGE_MESSAGES | READ_MESSAGE_HISTORY"
)]
pub async fn purge(
    ctx: Context<'_>,
    #[description = "How many messages to delete (1–100)"]
    #[min = 1]
    #[max = 100]
    amount: u8,
    #[description = "Only delete messages from this member"] from: Option<User>,
) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;

    // Discord can only bulk-delete messages younger than 14 days.
    let cutoff = util::now() - 14 * util::DAY as i64 + 60;
    let messages = ctx
        .channel_id()
        .messages(ctx, GetMessages::new().limit(100))
        .await?;
    let ids: Vec<MessageId> = messages
        .iter()
        .filter(|m| from.as_ref().is_none_or(|user| m.author.id == user.id))
        .filter(|m| m.timestamp.unix_timestamp() > cutoff)
        .take(amount as usize)
        .map(|m| m.id)
        .collect();

    if ids.is_empty() {
        bail!(
            "There's nothing here I can delete. Discord only allows bulk-deleting messages from the last 14 days."
        );
    }
    ctx.channel_id().delete_messages(ctx, &ids).await?;

    let suffix = from
        .map(|u| format!(" from **{}**", u.display_name()))
        .unwrap_or_default();
    ui::send_private(
        ctx,
        ui::success(format!(
            "Deleted {}{suffix}.",
            ui::plural(ids.len() as i64, "message")
        )),
    )
    .await
}

/// Limit how often members can send messages in a channel
#[poise::command(
    slash_command,
    guild_only,
    category = "Moderation",
    default_member_permissions = "MANAGE_CHANNELS",
    required_bot_permissions = "MANAGE_CHANNELS"
)]
pub async fn slowmode(
    ctx: Context<'_>,
    #[description = "Delay between messages, e.g. 5s, 1m or 1h. Use 0 to turn it off."]
    delay: String,
    #[description = "Channel to change (defaults to this one)"]
    #[channel_types("Text", "News")]
    channel: Option<GuildChannel>,
) -> Result<(), Error> {
    let input = delay.trim().to_lowercase();
    let secs = match input.as_str() {
        "0" | "off" | "none" => 0,
        // A bare number means seconds here, since slowmode is usually short.
        _ => match input.parse::<u64>() {
            Ok(secs) => secs,
            Err(_) => parse_duration_arg(&input)?,
        },
    };
    if secs > 6 * util::HOUR {
        bail!("Slowmode can be at most 6 hours.");
    }

    let channel_id = channel.map_or(ctx.channel_id(), |c| c.id);
    channel_id
        .edit(ctx, EditChannel::new().rate_limit_per_user(secs as u16))
        .await?;

    let message = if secs == 0 {
        format!("Slowmode is off in <#{channel_id}>.")
    } else {
        format!(
            "Members in <#{channel_id}> can now send one message every **{}**.",
            util::format_duration(secs)
        )
    };
    ui::send(ctx, ui::success(message)).await
}

fn lock_permissions() -> Permissions {
    Permissions::SEND_MESSAGES
        | Permissions::SEND_MESSAGES_IN_THREADS
        | Permissions::CREATE_PUBLIC_THREADS
        | Permissions::ADD_REACTIONS
}

async fn set_locked(
    ctx: Context<'_>,
    channel: Option<GuildChannel>,
    locked: bool,
    reason: Option<String>,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let channel = match channel {
        Some(channel) => channel,
        None => ctx
            .guild_channel()
            .await
            .ok_or_else(|| user_error("Pick a channel, or run this inside a text channel."))?,
    };

    let kind = PermissionOverwriteType::Role(guild_id.everyone_role());
    let (allow, deny) = channel
        .permission_overwrites
        .iter()
        .find(|o| o.kind == kind)
        .map_or((Permissions::empty(), Permissions::empty()), |o| {
            (o.allow, o.deny)
        });

    let is_locked = deny.contains(Permissions::SEND_MESSAGES);
    if locked && is_locked {
        bail!("<#{}> is already locked.", channel.id);
    }
    if !locked && !is_locked {
        bail!("<#{}> isn't locked.", channel.id);
    }

    let notice = if locked {
        let reason = reason
            .map(|r| format!("\n**Reason** {}", r.trim()))
            .unwrap_or_default();
        ui::caution(format!("This channel has been locked.{reason}"))
    } else {
        ui::success("This channel has been unlocked.")
    };
    let elsewhere = channel.id != ctx.channel_id();

    // Post the lock notice first, while members (and the bot) can still send there.
    if elsewhere && locked {
        let _ = channel
            .id
            .send_message(ctx, CreateMessage::new().embed(notice.clone()))
            .await;
    }

    let blocked = lock_permissions();
    let (allow, deny) = if locked {
        (allow - blocked, deny | blocked)
    } else {
        (allow, deny - blocked)
    };
    if allow.is_empty() && deny.is_empty() {
        channel.id.delete_permission(ctx, kind).await?;
    } else {
        channel
            .id
            .create_permission(ctx, PermissionOverwrite { allow, deny, kind })
            .await?;
    }

    if !elsewhere {
        return ui::send(ctx, notice).await;
    }
    if !locked {
        let _ = channel
            .id
            .send_message(ctx, CreateMessage::new().embed(notice))
            .await;
    }
    let verb = if locked { "Locked" } else { "Unlocked" };
    ui::send_private(ctx, ui::success(format!("{verb} <#{}>.", channel.id))).await
}

/// Stop members from sending messages in a channel
#[poise::command(
    slash_command,
    guild_only,
    category = "Moderation",
    default_member_permissions = "MANAGE_CHANNELS",
    required_bot_permissions = "MANAGE_ROLES | MANAGE_CHANNELS"
)]
pub async fn lock(
    ctx: Context<'_>,
    #[description = "Channel to lock (defaults to this one)"]
    #[channel_types("Text", "News")]
    channel: Option<GuildChannel>,
    #[description = "Why"]
    #[max_length = 300]
    reason: Option<String>,
) -> Result<(), Error> {
    set_locked(ctx, channel, true, reason).await
}

/// Let members send messages in a locked channel again
#[poise::command(
    slash_command,
    guild_only,
    category = "Moderation",
    default_member_permissions = "MANAGE_CHANNELS",
    required_bot_permissions = "MANAGE_ROLES | MANAGE_CHANNELS"
)]
pub async fn unlock(
    ctx: Context<'_>,
    #[description = "Channel to unlock (defaults to this one)"]
    #[channel_types("Text", "News")]
    channel: Option<GuildChannel>,
) -> Result<(), Error> {
    set_locked(ctx, channel, false, None).await
}

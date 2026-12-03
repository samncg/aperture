use std::collections::BTreeMap;
use std::time::Duration;

use poise::CreateReply;
use poise::serenity_prelude as serenity;
use serenity::{
    ButtonStyle, ComponentInteractionCollector, CreateActionRow, CreateButton,
    CreateInteractionResponse, CreateInteractionResponseMessage, Member, Timestamp, User, UserId,
};

use super::{guild_id, top_role_position};
use crate::data::{Context, Error};
use crate::db::moderation::{self as cases_db, NewCase};
use crate::error::bail;
use crate::moderation::{self, label_for_key};
use crate::{ui, util};

/// Most members one mass action can touch.
const MASS_LIMIT: usize = 200;

/// See how many actions each moderator has taken
#[poise::command(
    slash_command,
    guild_only,
    category = "Moderation",
    default_member_permissions = "MODERATE_MEMBERS"
)]
pub async fn modstats(
    ctx: Context<'_>,
    #[description = "One moderator to look at"] moderator: Option<User>,
    #[description = "How many days back (default 30)"]
    #[min = 1]
    #[max = 3650]
    days: Option<i64>,
) -> Result<(), Error> {
    let days = days.unwrap_or(30);
    let since = util::now() - days * util::DAY as i64;
    let rows = cases_db::moderator_stats(&ctx.data().db, guild_id(ctx)?, since).await?;

    let mut by_moderator: BTreeMap<i64, Vec<(String, i64)>> = BTreeMap::new();
    for (moderator_id, action, count) in rows {
        by_moderator
            .entry(moderator_id)
            .or_default()
            .push((action, count));
    }
    let period = format!("Last {}", ui::plural(days, "day"));

    if let Some(moderator) = moderator {
        let actions = by_moderator
            .remove(&(moderator.id.get() as i64))
            .unwrap_or_default();
        let total: i64 = actions.iter().map(|(_, n)| n).sum();
        let lines = if actions.is_empty() {
            "No moderation actions in this period.".to_string()
        } else {
            actions
                .iter()
                .map(|(action, count)| {
                    format!("**{}** · {}", label_for_key(action), ui::num(*count))
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let embed = ui::profile(&moderator)
            .description(format!("**{}**\n\n{lines}", ui::plural(total, "action")))
            .footer(ui::footer(period));
        return ui::send(ctx, embed).await;
    }

    if by_moderator.is_empty() {
        return ui::send(
            ctx,
            ui::info("No moderation actions in this period.").title("Moderator stats"),
        )
        .await;
    }
    let mut totals: Vec<(i64, i64, String)> = by_moderator
        .into_iter()
        .map(|(moderator_id, actions)| {
            let total = actions.iter().map(|(_, n)| n).sum();
            let breakdown = actions
                .iter()
                .map(|(action, count)| {
                    format!(
                        "{} {}",
                        ui::num(*count),
                        label_for_key(action).to_lowercase()
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            (moderator_id, total, breakdown)
        })
        .collect();
    totals.sort_by_key(|(_, total, _)| std::cmp::Reverse(*total));
    let lines: Vec<String> = totals
        .iter()
        .take(20)
        .map(|(id, total, breakdown)| {
            format!(
                "<@{id}> · **{}**\n-# {breakdown}",
                ui::plural(*total, "action")
            )
        })
        .collect();
    ui::send(
        ctx,
        ui::info(lines.join("\n"))
            .title("Moderator stats")
            .footer(ui::footer(period)),
    )
    .await
}

/// Ban, kick or time out many members at once
#[poise::command(
    slash_command,
    guild_only,
    category = "Moderation",
    rename = "mass",
    default_member_permissions = "BAN_MEMBERS",
    subcommands("mass_ban", "mass_ban_recent", "mass_kick_recent"),
    subcommand_required
)]
pub async fn mass(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MassAction {
    Ban,
    Kick,
}

impl MassAction {
    fn verb(self) -> &'static str {
        match self {
            Self::Ban => "Ban",
            Self::Kick => "Kick",
        }
    }
}

/// Reads user IDs and mentions from free text.
fn parse_ids(input: &str) -> Vec<UserId> {
    let mut ids: Vec<UserId> = input
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| (15..=20).contains(&part.len()))
        .filter_map(|part| part.parse::<u64>().ok())
        .filter(|id| *id != 0)
        .map(UserId::new)
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// Drops members the moderator or the bot can't act on.
async fn filter_targets(
    ctx: Context<'_>,
    members: Vec<Member>,
) -> Result<(Vec<UserId>, usize), Error> {
    let guild_id = guild_id(ctx)?;
    let bot_id = ctx.cache().current_user().id;
    let author = ctx.author_member().await.map(|m| m.into_owned());
    let bot_member = guild_id.member(ctx, bot_id).await?;
    let Some(guild) = ctx.guild() else {
        bail!("I couldn't load this server's details. Try again in a moment.");
    };
    let owner = guild.owner_id;
    let author_top = author
        .as_ref()
        .map_or(0, |m| top_role_position(&guild, &m.roles));
    let author_is_owner = author.as_ref().is_some_and(|m| m.user.id == owner);
    let bot_top = top_role_position(&guild, &bot_member.roles);

    let mut allowed = Vec::new();
    let mut skipped = 0;
    for member in members {
        let top = top_role_position(&guild, &member.roles);
        let protected = member.user.id == owner
            || member.user.id == bot_id
            || member.user.id == ctx.author().id
            || member.user.bot
            || top >= bot_top
            || (!author_is_owner && top >= author_top);
        if protected {
            skipped += 1;
        } else {
            allowed.push(member.user.id);
        }
    }
    Ok((allowed, skipped))
}

/// Members who joined in the last `minutes`.
async fn recent_members(ctx: Context<'_>, minutes: i64) -> Result<Vec<Member>, Error> {
    let guild_id = guild_id(ctx)?;
    let cutoff = util::now() - minutes * 60;
    let mut found = Vec::new();
    let mut after = None;
    // Walk the member list in pages of 1,000 (up to 20,000 members).
    for _ in 0..20 {
        let page = guild_id.members(ctx, Some(1000), after).await?;
        let Some(last) = page.last() else {
            break;
        };
        after = Some(last.user.id);
        let full = page.len() == 1000;
        found.extend(
            page.into_iter()
                .filter(|m| m.joined_at.is_some_and(|j| j.unix_timestamp() >= cutoff)),
        );
        if !full {
            break;
        }
    }
    Ok(found)
}

/// Shows what will happen and waits for the moderator to confirm.
async fn confirm_and_run(
    ctx: Context<'_>,
    action: MassAction,
    targets: Vec<UserId>,
    skipped: usize,
    reason: Option<String>,
    delete_seconds: u32,
) -> Result<(), Error> {
    if targets.is_empty() {
        bail!(
            "There's nobody I can {}{}.",
            action.verb().to_lowercase(),
            if skipped > 0 {
                format!(" ({skipped} skipped: their roles are too high, or they're bots)")
            } else {
                String::new()
            }
        );
    }
    if targets.len() > MASS_LIMIT {
        bail!(
            "That's {} members. One mass action can handle at most {MASS_LIMIT}.",
            targets.len()
        );
    }

    let prefix = format!("{}:mass", ctx.id());
    let mut text = format!(
        "**{} {}?** This can't be undone in one step.",
        action.verb(),
        ui::plural(targets.len() as i64, "member")
    );
    if skipped > 0 {
        text.push_str(&format!(
            "\n{} skipped because their roles are too high, or they're bots.",
            ui::plural(skipped as i64, "member")
        ));
    }
    let preview: Vec<String> = targets
        .iter()
        .take(15)
        .map(|id| format!("<@{id}>"))
        .collect();
    text.push_str(&format!("\n\n{}", preview.join(" ")));
    if targets.len() > 15 {
        text.push_str(&format!(" and {} more", targets.len() - 15));
    }
    let buttons = vec![CreateActionRow::Buttons(vec![
        CreateButton::new(format!("{prefix}:yes"))
            .label(format!("{} {}", action.verb(), targets.len()))
            .style(ButtonStyle::Danger),
        CreateButton::new(format!("{prefix}:no"))
            .label("Cancel")
            .style(ButtonStyle::Secondary),
    ])];
    let handle = ctx
        .send(
            CreateReply::default()
                .embed(ui::caution(text))
                .components(buttons)
                .ephemeral(true),
        )
        .await?;

    let author = ctx.author().id;
    let Some(press) = ComponentInteractionCollector::new(ctx)
        .filter(move |p| p.data.custom_id.starts_with(&prefix) && p.user.id == author)
        .timeout(Duration::from_secs(60))
        .await
    else {
        handle
            .edit(
                ctx,
                CreateReply::default()
                    .embed(ui::info("Timed out. Nothing was changed."))
                    .components(Vec::new()),
            )
            .await?;
        return Ok(());
    };
    if press.data.custom_id.ends_with(":no") {
        press
            .create_response(
                ctx,
                CreateInteractionResponse::UpdateMessage(
                    CreateInteractionResponseMessage::new()
                        .embed(ui::info("Cancelled. Nothing was changed."))
                        .components(Vec::new()),
                ),
            )
            .await?;
        return Ok(());
    }
    press
        .create_response(
            ctx,
            CreateInteractionResponse::UpdateMessage(
                CreateInteractionResponseMessage::new()
                    .embed(ui::info(format!(
                        "Working on {}…",
                        ui::plural(targets.len() as i64, "member")
                    )))
                    .components(Vec::new()),
            ),
        )
        .await?;

    let guild_id = guild_id(ctx)?;
    let reason_text = reason
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .unwrap_or("Mass action");
    let audit = ui::truncate(&format!("{reason_text} (by {})", ctx.author().tag()), 500);

    let mut done = Vec::new();
    match action {
        MassAction::Ban => {
            for chunk in targets.chunks(200) {
                match guild_id
                    .bulk_ban(ctx.http(), chunk, delete_seconds, Some(&audit))
                    .await
                {
                    Ok(response) => done.extend(response.banned_users),
                    Err(e) => tracing::warn!("Bulk ban failed: {e}"),
                }
            }
        }
        MassAction::Kick => {
            for id in &targets {
                if guild_id.kick_with_reason(ctx, *id, &audit).await.is_ok() {
                    done.push(*id);
                }
            }
        }
    }

    let key = if action == MassAction::Ban {
        "ban"
    } else {
        "kick"
    };
    for id in &done {
        cases_db::create_case(
            &ctx.data().db,
            NewCase {
                guild_id,
                action: key,
                user_id: *id,
                moderator_id: ctx.author().id,
                reason: Some(reason_text),
                duration_secs: None,
            },
        )
        .await?;
    }

    let config = ctx.data().config(guild_id).await?;
    let past = if action == MassAction::Ban {
        "banned"
    } else {
        "kicked"
    };
    if let Some(channel) = config.mod_log_channel {
        let embed = ui::error(format!(
            "**Mass {}** · {} {past}\n**Moderator** <@{}>\n**Reason** {reason_text}",
            action.verb().to_lowercase(),
            ui::plural(done.len() as i64, "member"),
            ctx.author().id
        ))
        .timestamp(Timestamp::now());
        moderation::send_log(ctx.http(), crate::db::channel_id(channel), embed).await;
    }

    let failed = targets.len() - done.len();
    let mut summary = format!("{} {past}.", ui::plural(done.len() as i64, "member"));
    if failed > 0 {
        summary.push_str(&format!(" {failed} couldn't be {past}."));
    }
    handle
        .edit(ctx, CreateReply::default().embed(ui::success(summary)))
        .await?;
    Ok(())
}

#[derive(Debug, Clone, Copy, poise::ChoiceParameter)]
pub enum DeleteWindow {
    #[name = "Don't delete any"]
    None,
    #[name = "Previous hour"]
    Hour,
    #[name = "Previous 24 hours"]
    Day,
    #[name = "Previous 7 days"]
    Week,
}

fn delete_seconds(window: Option<DeleteWindow>) -> u32 {
    match window {
        Some(DeleteWindow::Hour) => 3600,
        Some(DeleteWindow::Day) => 86_400,
        Some(DeleteWindow::Week) => 604_800,
        _ => 0,
    }
}

/// Ban a list of users by ID or mention
#[poise::command(
    slash_command,
    guild_only,
    rename = "ban",
    required_bot_permissions = "BAN_MEMBERS"
)]
async fn mass_ban(
    ctx: Context<'_>,
    #[description = "User IDs or mentions, separated by spaces or commas"] users: String,
    #[description = "Why"]
    #[max_length = 400]
    reason: Option<String>,
    #[description = "Delete their recent messages"] delete_messages: Option<DeleteWindow>,
) -> Result<(), Error> {
    let ids = parse_ids(&users);
    if ids.is_empty() {
        bail!("I couldn't find any user IDs in that.");
    }
    if ids.len() > MASS_LIMIT {
        bail!(
            "That's {} users. One mass ban can handle at most {MASS_LIMIT}.",
            ids.len()
        );
    }
    ctx.defer_ephemeral().await?;
    // Members can be checked against role hierarchy; non-members can be banned by ID.
    let guild_id = guild_id(ctx)?;
    let mut members = Vec::new();
    let mut outsiders = Vec::new();
    for id in ids {
        match guild_id.member(ctx, id).await {
            Ok(member) => members.push(member),
            Err(_) => outsiders.push(id),
        }
    }
    let (mut targets, skipped) = filter_targets(ctx, members).await?;
    targets.extend(outsiders.into_iter().filter(|id| *id != ctx.author().id));
    confirm_and_run(
        ctx,
        MassAction::Ban,
        targets,
        skipped,
        reason,
        delete_seconds(delete_messages),
    )
    .await
}

/// Ban everyone who joined in the last few minutes
#[poise::command(
    slash_command,
    guild_only,
    rename = "ban-recent",
    required_bot_permissions = "BAN_MEMBERS"
)]
async fn mass_ban_recent(
    ctx: Context<'_>,
    #[description = "Joined within this many minutes"]
    #[min = 1]
    #[max = 1440]
    minutes: i64,
    #[description = "Why"]
    #[max_length = 400]
    reason: Option<String>,
    #[description = "Delete their recent messages"] delete_messages: Option<DeleteWindow>,
) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    let members = recent_members(ctx, minutes).await?;
    let (targets, skipped) = filter_targets(ctx, members).await?;
    confirm_and_run(
        ctx,
        MassAction::Ban,
        targets,
        skipped,
        reason,
        delete_seconds(delete_messages),
    )
    .await
}

/// Kick everyone who joined in the last few minutes
#[poise::command(
    slash_command,
    guild_only,
    rename = "kick-recent",
    required_bot_permissions = "KICK_MEMBERS"
)]
async fn mass_kick_recent(
    ctx: Context<'_>,
    #[description = "Joined within this many minutes"]
    #[min = 1]
    #[max = 1440]
    minutes: i64,
    #[description = "Why"]
    #[max_length = 400]
    reason: Option<String>,
) -> Result<(), Error> {
    ctx.defer_ephemeral().await?;
    let members = recent_members(ctx, minutes).await?;
    let (targets, skipped) = filter_targets(ctx, members).await?;
    confirm_and_run(ctx, MassAction::Kick, targets, skipped, reason, 0).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_ids_and_mentions() {
        let ids =
            parse_ids("<@123456789012345678>, 223456789012345678 junk 12 <@!123456789012345678>");
        assert_eq!(
            ids,
            vec![
                UserId::new(123456789012345678),
                UserId::new(223456789012345678)
            ]
        );
    }
}

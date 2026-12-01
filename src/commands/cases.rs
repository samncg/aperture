use poise::serenity_prelude::User;

use super::guild_id;
use crate::data::{Context, Error};
use crate::db::{self, moderation as cases_db};
use crate::error::bail;
use crate::moderation::{self, label_for_key};
use crate::paginate::{pages_from_lines, paginate};
use crate::ui;

/// View, edit or delete a moderation case
#[poise::command(
    slash_command,
    guild_only,
    category = "Cases",
    default_member_permissions = "MODERATE_MEMBERS",
    subcommands("case_view", "case_reason", "case_delete"),
    subcommand_required
)]
pub async fn case(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Show the details of a case
#[poise::command(slash_command, guild_only, rename = "view")]
async fn case_view(
    ctx: Context<'_>,
    #[description = "Case number"]
    #[min = 1]
    number: i64,
) -> Result<(), Error> {
    let Some(case) = cases_db::get_case(&ctx.data().db, guild_id(ctx)?, number).await? else {
        bail!("There's no case {number}.");
    };
    let user = db::user_id(case.user_id).to_user(ctx).await.ok();
    ui::send(ctx, moderation::case_embed(&case, user.as_ref())).await
}

/// Change the reason on a case
#[poise::command(slash_command, guild_only, rename = "reason")]
async fn case_reason(
    ctx: Context<'_>,
    #[description = "Case number"]
    #[min = 1]
    number: i64,
    #[description = "The new reason"]
    #[max_length = 500]
    reason: String,
) -> Result<(), Error> {
    let updated =
        cases_db::update_reason(&ctx.data().db, guild_id(ctx)?, number, reason.trim()).await?;
    if !updated {
        bail!("There's no case {number}.");
    }
    ui::send_private(
        ctx,
        ui::success(format!("Updated the reason on case {number}.")),
    )
    .await
}

/// Delete a case for good
#[poise::command(slash_command, guild_only, rename = "delete")]
async fn case_delete(
    ctx: Context<'_>,
    #[description = "Case number"]
    #[min = 1]
    number: i64,
) -> Result<(), Error> {
    if !cases_db::delete_case(&ctx.data().db, guild_id(ctx)?, number).await? {
        bail!("There's no case {number}.");
    }
    ui::send_private(ctx, ui::success(format!("Deleted case {number}."))).await
}

/// Show a member's full moderation history
#[poise::command(
    slash_command,
    guild_only,
    category = "Cases",
    default_member_permissions = "MODERATE_MEMBERS"
)]
pub async fn history(
    ctx: Context<'_>,
    #[description = "Member to look up (you can paste a user ID)"] member: User,
) -> Result<(), Error> {
    let cases = cases_db::cases_for_user(&ctx.data().db, guild_id(ctx)?, member.id).await?;
    if cases.is_empty() {
        return ui::send(
            ctx,
            ui::profile(&member).description("No moderation history. Clean record."),
        )
        .await;
    }

    let active_warnings = cases
        .iter()
        .filter(|c| c.action == "warn" && c.active)
        .count() as i64;
    let summary = format!(
        "{} · {}",
        ui::plural(cases.len() as i64, "case"),
        ui::plural(active_warnings, "active warning")
    );
    let lines: Vec<String> = cases
        .iter()
        .map(|c| {
            let reason = c.reason.as_deref().unwrap_or("No reason given");
            let cleared = if c.action == "warn" && !c.active {
                " · cleared"
            } else {
                ""
            };
            format!(
                "`{}` **{}** · {} · {}{cleared}",
                c.case_id,
                label_for_key(&c.action),
                ui::truncate(reason, 60),
                ui::timestamp(c.created_at, 'R')
            )
        })
        .collect();

    let pages = pages_from_lines(&lines, 10, |text, _, _| {
        ui::profile(&member)
            .description(format!("{summary}\n\n{text}"))
            .footer(ui::footer("Use /case view for the full details of a case"))
    });
    paginate(ctx, pages, false).await
}

/// List a member's active warnings
#[poise::command(
    slash_command,
    guild_only,
    category = "Cases",
    default_member_permissions = "MODERATE_MEMBERS"
)]
pub async fn warnings(
    ctx: Context<'_>,
    #[description = "Member to look up"] member: User,
) -> Result<(), Error> {
    let warnings = cases_db::active_warnings(&ctx.data().db, guild_id(ctx)?, member.id).await?;
    if warnings.is_empty() {
        return ui::send(ctx, ui::profile(&member).description("No active warnings.")).await;
    }

    let lines: Vec<String> = warnings
        .iter()
        .map(|w| {
            format!(
                "`{}` {} · <@{}> · {}",
                w.case_id,
                ui::truncate(w.reason.as_deref().unwrap_or("No reason given"), 80),
                w.moderator_id,
                ui::timestamp(w.created_at, 'R')
            )
        })
        .collect();
    let title = ui::plural(warnings.len() as i64, "active warning");
    let pages = pages_from_lines(&lines, 10, |text, _, _| {
        ui::profile(&member).description(format!("**{title}**\n\n{text}"))
    });
    paginate(ctx, pages, false).await
}

/// Clear all of a member's active warnings
#[poise::command(
    slash_command,
    guild_only,
    category = "Cases",
    default_member_permissions = "MODERATE_MEMBERS"
)]
pub async fn clearwarnings(
    ctx: Context<'_>,
    #[description = "Whose warnings to clear"] member: User,
) -> Result<(), Error> {
    let cleared = cases_db::clear_warnings(&ctx.data().db, guild_id(ctx)?, member.id).await?;
    if cleared == 0 {
        bail!("**{}** has no active warnings.", member.display_name());
    }
    ui::send(
        ctx,
        ui::success(format!(
            "Cleared {} for **{}**. They stay in their history.",
            ui::plural(cleared as i64, "warning"),
            member.display_name()
        )),
    )
    .await
}

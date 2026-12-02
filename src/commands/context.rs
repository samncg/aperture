//! Right-click actions on messages and members.

use poise::serenity_prelude::{Message, User};

use super::cases::{add_note, history_pages};
use super::general::userinfo_embed;
use super::moderation::{check_target, warn_member};
use crate::data::{Context, Error};
use crate::modal::{self, Field};
use crate::paginate::paginate;
use crate::ui;

fn reason_field() -> Field {
    Field::paragraph("reason", "Reason")
        .max(400)
        .placeholder("What did they do?")
}

/// Warn whoever wrote a message
#[poise::command(
    context_menu_command = "Warn author",
    guild_only,
    category = "Moderation",
    default_member_permissions = "MODERATE_MEMBERS"
)]
pub async fn warn_author(ctx: Context<'_>, message: Message) -> Result<(), Error> {
    check_target(ctx, &message.author).await?;
    let title = format!("Warn {}", message.author.display_name());
    let Some(form) = modal::ask_from_command(ctx, &title, vec![reason_field()]).await? else {
        return Ok(());
    };
    let reason = form.get("reason").unwrap_or("No reason given").to_string();
    match warn_member(ctx, &message.author, reason).await {
        Ok(embed) => form.reply(ctx.http(), embed, false).await?,
        Err(e) => modal::reply_error(ctx.serenity_context(), &form, e).await,
    }
    Ok(())
}

/// Delete a message and warn whoever wrote it
#[poise::command(
    context_menu_command = "Delete and warn",
    guild_only,
    category = "Moderation",
    default_member_permissions = "MODERATE_MEMBERS",
    required_bot_permissions = "MANAGE_MESSAGES"
)]
pub async fn delete_and_warn(ctx: Context<'_>, message: Message) -> Result<(), Error> {
    check_target(ctx, &message.author).await?;
    let title = format!("Delete and warn {}", message.author.display_name());
    let Some(form) = modal::ask_from_command(ctx, &title, vec![reason_field()]).await? else {
        return Ok(());
    };
    let mut reason = form.get("reason").unwrap_or("No reason given").to_string();
    if !message.content.is_empty() {
        reason.push_str(&format!("\n> {}", ui::truncate(&message.content, 80)));
    }

    let result = async {
        ctx.data().mark_bot_deleted(message.id);
        message.delete(ctx).await?;
        warn_member(ctx, &message.author, reason).await
    }
    .await;
    match result {
        Ok(embed) => form.reply(ctx.http(), embed, false).await?,
        Err(e) => modal::reply_error(ctx.serenity_context(), &form, e).await,
    }
    Ok(())
}

/// See a member's moderation history
#[poise::command(
    context_menu_command = "Moderation history",
    guild_only,
    category = "Cases",
    default_member_permissions = "MODERATE_MEMBERS"
)]
pub async fn history_menu(ctx: Context<'_>, user: User) -> Result<(), Error> {
    let pages = history_pages(ctx, &user).await?;
    paginate(ctx, pages, true).await
}

/// Add a private note to a member's history
#[poise::command(
    context_menu_command = "Add note",
    guild_only,
    category = "Cases",
    default_member_permissions = "MODERATE_MEMBERS"
)]
pub async fn note_menu(ctx: Context<'_>, user: User) -> Result<(), Error> {
    let title = format!("Note about {}", user.display_name());
    let field = Field::paragraph("note", "Note").max(500);
    let Some(form) = modal::ask_from_command(ctx, &title, vec![field]).await? else {
        return Ok(());
    };
    let text = form.get("note").unwrap_or_default().to_string();
    match add_note(ctx, &user, text).await {
        Ok(embed) => form.reply(ctx.http(), embed, true).await?,
        Err(e) => modal::reply_error(ctx.serenity_context(), &form, e).await,
    }
    Ok(())
}

/// See details about a member
#[poise::command(context_menu_command = "User info", guild_only, category = "General")]
pub async fn userinfo_menu(ctx: Context<'_>, user: User) -> Result<(), Error> {
    let embed = userinfo_embed(ctx, &user).await?;
    ui::send_private(ctx, embed).await
}

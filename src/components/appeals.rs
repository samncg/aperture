//! Ban appeals. Banned members get an "Appeal this ban" button in their ban DM.
//! It opens a form, and the answer goes to the staff appeals channel with
//! Accept and Deny buttons. The decision is sent back to them by DM.

use poise::serenity_prelude as serenity;
use serenity::{
    ButtonStyle, ComponentInteraction, CreateActionRow, CreateButton, CreateEmbed,
    CreateEmbedAuthor, CreateEmbedFooter, CreateInteractionResponse,
    CreateInteractionResponseMessage, CreateMessage, GuildId, Timestamp, UserId,
};

use crate::data::{Data, Error};
use crate::db::{self, moderation as cases_db};
use crate::error::bail;
use crate::modal::{self, Field, Opener, Submission};
use crate::moderation::{self, Action, Request};
use crate::ui;

const PENDING: &str = "pending";

fn server_name(ctx: &serenity::Context, guild_id: GuildId) -> String {
    ctx.cache
        .guild(guild_id)
        .map(|g| g.name.clone())
        .unwrap_or_else(|| "the server".to_string())
}

/// The banned member pressed "Appeal this ban".
pub async fn open(
    ctx: &serenity::Context,
    data: &Data,
    press: &ComponentInteraction,
    guild_id: GuildId,
) -> Result<(), Error> {
    let config = data.config(guild_id).await?;
    if config.appeals_channel.is_none() {
        bail!("This server isn't taking appeals right now.");
    }
    let user_id = press.user.id;
    match cases_db::appeal_status(&data.db, guild_id, user_id)
        .await?
        .as_deref()
    {
        Some(PENDING) => bail!("You already have an appeal waiting for a decision."),
        Some("denied") => bail!("Your appeal was already reviewed and denied."),
        _ => {}
    }
    if ctx.http.get_ban(guild_id, user_id).await?.is_none() {
        bail!("You're not banned from that server anymore.");
    }

    let server = server_name(ctx, guild_id);
    let Some(submission) = modal::ask(
        ctx,
        Opener::Component(press),
        &format!("Appeal your ban from {server}"),
        vec![
            Field::paragraph("reason", "Why should you be unbanned?")
                .max(1000)
                .placeholder("Explain what happened and why it won't happen again."),
        ],
    )
    .await?
    else {
        return Ok(());
    };

    if let Err(error) = submit(ctx, data, guild_id, &server, &submission).await {
        modal::reply_error(ctx, &submission, error).await;
    }
    Ok(())
}

async fn submit(
    ctx: &serenity::Context,
    data: &Data,
    guild_id: GuildId,
    server: &str,
    submission: &Submission,
) -> Result<(), Error> {
    let config = data.config(guild_id).await?;
    let Some(channel) = config.appeals_channel.map(db::channel_id) else {
        bail!("This server stopped taking appeals.");
    };
    let user = &submission.interaction.user;
    let answer = submission.get("reason").unwrap_or("No answer given");
    let ban_reason = cases_db::latest_ban_reason(&data.db, guild_id, user.id)
        .await?
        .unwrap_or_else(|| "No reason given".to_string());

    let embed = CreateEmbed::new()
        .colour(ui::NEUTRAL)
        .author(
            CreateEmbedAuthor::new(format!("Ban appeal · {}", user.tag())).icon_url(user.face()),
        )
        .description(format!(
            "**Member** <@{0}> · `{0}`\n**Ban reason** {1}\n\n**Their appeal**\n{2}",
            user.id,
            ui::truncate(&ban_reason, 300),
            answer
        ))
        .timestamp(Timestamp::now());
    let buttons = CreateActionRow::Buttons(vec![
        CreateButton::new(format!("ap:appeal_accept:{}", user.id))
            .label("Accept and unban")
            .style(ButtonStyle::Success),
        CreateButton::new(format!("ap:appeal_deny:{}", user.id))
            .label("Deny")
            .style(ButtonStyle::Danger),
    ]);
    if channel
        .send_message(
            &ctx.http,
            CreateMessage::new().embed(embed).components(vec![buttons]),
        )
        .await
        .is_err()
    {
        bail!("Your appeal couldn't be delivered. Please try again later.");
    }

    cases_db::set_appeal_status(&data.db, guild_id, user.id, PENDING).await?;
    submission
        .reply(
            &ctx.http,
            ui::success(format!(
                "Your appeal was sent to the staff of **{server}**. You'll get a message here when they decide."
            )),
            false,
        )
        .await?;
    Ok(())
}

/// A staff member pressed Accept or Deny on an appeal.
pub async fn decide(
    ctx: &serenity::Context,
    data: &Data,
    press: &ComponentInteraction,
    user_id: UserId,
    accept: bool,
) -> Result<(), Error> {
    let Some(guild_id) = press.guild_id else {
        return Ok(());
    };
    let can_ban = press
        .member
        .as_ref()
        .and_then(|m| m.permissions)
        .is_some_and(|p| p.ban_members());
    if !can_ban {
        bail!("You need **Ban Members** to decide appeals.");
    }
    if cases_db::appeal_status(&data.db, guild_id, user_id)
        .await?
        .as_deref()
        != Some(PENDING)
    {
        bail!("This appeal was already decided.");
    }

    let target = user_id.to_user(ctx).await?;
    let server = server_name(ctx, guild_id);
    let (status, colour, verdict, dm) = if accept {
        moderation::execute(
            &ctx.http,
            data,
            Request {
                guild_id,
                guild_name: &server,
                target: &target,
                moderator: &press.user,
                action: Action::Unban,
                reason: Some("Ban appeal accepted".to_string()),
                duration_secs: None,
                delete_message_days: 0,
            },
        )
        .await?;
        (
            "accepted",
            ui::SUCCESS,
            "Accepted",
            ui::success(format!(
                "Your ban appeal for **{server}** was accepted. You can rejoin with an invite link."
            )),
        )
    } else {
        (
            "denied",
            ui::DANGER,
            "Denied",
            ui::error(format!("Your ban appeal for **{server}** was denied.")),
        )
    };

    cases_db::set_appeal_status(&data.db, guild_id, user_id, status).await?;
    let _ = target
        .direct_message(&ctx.http, CreateMessage::new().embed(dm))
        .await;

    let updated = press
        .message
        .embeds
        .first()
        .cloned()
        .map(CreateEmbed::from)
        .unwrap_or_default()
        .colour(colour)
        .footer(CreateEmbedFooter::new(format!(
            "{verdict} by {}",
            press.user.display_name()
        )));
    press
        .create_response(
            &ctx.http,
            CreateInteractionResponse::UpdateMessage(
                CreateInteractionResponseMessage::new()
                    .embed(updated)
                    .components(Vec::new()),
            ),
        )
        .await?;
    Ok(())
}

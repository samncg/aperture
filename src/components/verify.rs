//! Verification gate and alt-account flags.

use poise::serenity_prelude as serenity;
use serenity::{
    ButtonStyle, ComponentInteraction, CreateActionRow, CreateButton, CreateEmbed,
    CreateEmbedFooter, CreateInteractionResponse, CreateInteractionResponseMessage, UserId,
};

use crate::data::{Data, Error};
use crate::db;
use crate::error::bail;
use crate::modal::{self, Field, Opener};
use crate::moderation::{self, Action, Request};
use crate::{components, ui, util};

pub const VERIFY_BUTTON: &str = "ap:verify";

pub fn verify_button() -> CreateActionRow {
    CreateActionRow::Buttons(vec![
        CreateButton::new(VERIFY_BUTTON)
            .label("Verify")
            .style(ButtonStyle::Success),
    ])
}

/// A member pressed "Verify".
pub async fn verify(
    ctx: &serenity::Context,
    data: &Data,
    press: &ComponentInteraction,
) -> Result<(), Error> {
    let Some(guild_id) = press.guild_id else {
        return Ok(());
    };
    let config = data.config(guild_id).await?;
    let Some(role) = config.verify_role.map(db::role_id) else {
        bail!("Verification isn't set up anymore. Ask a moderator for help.");
    };
    if press
        .member
        .as_ref()
        .is_some_and(|m| m.roles.contains(&role))
    {
        bail!("You're already verified.");
    }
    let age_days = (util::now() - press.user.id.created_at().unix_timestamp()) / util::DAY as i64;
    if config.verify_min_age_days > 0 && age_days < config.verify_min_age_days {
        bail!(
            "Your account needs to be at least {} old to join. Try again {}.",
            ui::plural(config.verify_min_age_days, "day"),
            ui::timestamp(
                press.user.id.created_at().unix_timestamp()
                    + config.verify_min_age_days * util::DAY as i64,
                'R'
            )
        );
    }

    if !config.verify_question {
        grant(ctx, guild_id, press.user.id, role).await?;
        components::reply(ctx, press, ui::success("You're verified. Welcome in!")).await;
        return Ok(());
    }

    let (a, b) = (fastrand::i64(2..=9), fastrand::i64(2..=9));
    let Some(form) = modal::ask(
        ctx,
        Opener::Component(press),
        "Quick check",
        vec![Field::short("answer", format!("What is {a} + {b}?")).max(4)],
    )
    .await?
    else {
        return Ok(());
    };
    let correct = form
        .get("answer")
        .and_then(|v| v.parse::<i64>().ok())
        .is_some_and(|v| v == a + b);
    if !correct {
        form.reply(
            &ctx.http,
            ui::error("That's not right. Press Verify to try again."),
            true,
        )
        .await?;
        return Ok(());
    }
    match grant(ctx, guild_id, press.user.id, role).await {
        Ok(()) => {
            form.reply(&ctx.http, ui::success("You're verified. Welcome in!"), true)
                .await?
        }
        Err(e) => modal::reply_error(ctx, &form, e).await,
    }
    Ok(())
}

async fn grant(
    ctx: &serenity::Context,
    guild_id: serenity::GuildId,
    user_id: UserId,
    role: serenity::RoleId,
) -> Result<(), Error> {
    if let Err(e) = ctx
        .http
        .add_member_role(guild_id, user_id, role, Some("Verified"))
        .await
    {
        if util::discord_error_code(&e) == Some(util::MISSING_PERMISSIONS) {
            bail!(
                "I couldn't give you the verified role. Ask a moderator to check my role position."
            );
        }
        return Err(e.into());
    }
    Ok(())
}

/// Buttons attached to an alt-account flag in the mod log.
pub fn alt_buttons(user_id: UserId) -> CreateActionRow {
    CreateActionRow::Buttons(vec![
        CreateButton::new(format!("ap:alt_kick:{user_id}"))
            .label("Kick")
            .style(ButtonStyle::Secondary),
        CreateButton::new(format!("ap:alt_ban:{user_id}"))
            .label("Ban")
            .style(ButtonStyle::Danger),
        CreateButton::new(format!("ap:alt_ok:{user_id}"))
            .label("Looks fine")
            .style(ButtonStyle::Secondary),
    ])
}

/// A moderator acted on an alt-account flag.
pub async fn alt_action(
    ctx: &serenity::Context,
    data: &Data,
    press: &ComponentInteraction,
    user_id: UserId,
    action: &str,
) -> Result<(), Error> {
    let Some(guild_id) = press.guild_id else {
        return Ok(());
    };
    let perms = press
        .member
        .as_ref()
        .and_then(|m| m.permissions)
        .unwrap_or_default();
    let verdict = match action {
        "kick" => {
            if !perms.kick_members() {
                bail!("You need **Kick Members** for that.");
            }
            Some(Action::Kick)
        }
        "ban" => {
            if !perms.ban_members() {
                bail!("You need **Ban Members** for that.");
            }
            Some(Action::Ban)
        }
        _ => {
            if !perms.moderate_members() {
                bail!("You need **Moderate Members** for that.");
            }
            None
        }
    };

    let footer = match verdict {
        Some(action) => {
            let target = user_id.to_user(ctx).await?;
            let server = ctx
                .cache
                .guild(guild_id)
                .map(|g| g.name.clone())
                .unwrap_or_default();
            moderation::execute(
                &ctx.http,
                data,
                Request {
                    guild_id,
                    guild_name: &server,
                    target: &target,
                    moderator: &press.user,
                    action,
                    reason: Some("Suspected alt account".to_string()),
                    duration_secs: None,
                    delete_message_days: 0,
                },
            )
            .await?;
            let verb = if action == Action::Ban {
                "Banned"
            } else {
                "Kicked"
            };
            format!("{verb} by {}", press.user.display_name())
        }
        None => format!("Marked fine by {}", press.user.display_name()),
    };

    let updated = press
        .message
        .embeds
        .first()
        .cloned()
        .map(CreateEmbed::from)
        .unwrap_or_default()
        .colour(if verdict.is_some() {
            ui::DANGER
        } else {
            ui::SUCCESS
        })
        .footer(CreateEmbedFooter::new(footer));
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

//! Persistent buttons. Their custom IDs start with `ap:` and keep working after
//! the bot restarts, unlike short-lived collectors (help menu, pages, games).

pub mod appeals;
pub mod giveaways;
pub mod polls;
pub mod rolepanels;
pub mod tickets;
pub mod verify;

use poise::serenity_prelude as serenity;
use serenity::{
    ComponentInteraction, CreateEmbed, CreateInteractionResponse,
    CreateInteractionResponseFollowup, CreateInteractionResponseMessage, Interaction,
};
use tracing::error;

use crate::data::{Data, Error};
use crate::error::{UserError, user_error};
use crate::ui;

fn number(part: &str) -> Result<u64, Error> {
    part.parse::<u64>()
        .ok()
        .filter(|n| *n != 0)
        .ok_or_else(|| user_error("That button is out of date."))
}

pub async fn handle(ctx: &serenity::Context, data: &Data, interaction: &Interaction) {
    let Interaction::Component(press) = interaction else {
        return;
    };
    let id = press.data.custom_id.clone();
    let parts: Vec<&str> = id.split(':').collect();
    if parts.first() != Some(&"ap") {
        return;
    }

    let result: Result<(), Error> = async {
        match parts.as_slice() {
            ["ap", "appeal", guild] => {
                appeals::open(ctx, data, press, serenity::GuildId::new(number(guild)?)).await
            }
            ["ap", "appeal_accept", user] => {
                appeals::decide(ctx, data, press, serenity::UserId::new(number(user)?), true).await
            }
            ["ap", "appeal_deny", user] => {
                appeals::decide(
                    ctx,
                    data,
                    press,
                    serenity::UserId::new(number(user)?),
                    false,
                )
                .await
            }
            ["ap", "ticket_open"] => tickets::open_from_button(ctx, data, press).await,
            ["ap", "ticket_close"] => tickets::close_from_button(ctx, data, press).await,
            ["ap", "ticket_claim"] => tickets::claim_from_button(ctx, data, press).await,
            ["ap", "role", panel, role] => {
                rolepanels::toggle(
                    ctx,
                    data,
                    press,
                    number(panel)? as i64,
                    serenity::RoleId::new(number(role)?),
                )
                .await
            }
            ["ap", "gw", giveaway] => {
                giveaways::enter(ctx, data, press, number(giveaway)? as i64).await
            }
            ["ap", "verify"] => verify::verify(ctx, data, press).await,
            ["ap", kind @ ("alt_kick" | "alt_ban" | "alt_ok"), user] => {
                let action = kind.trim_start_matches("alt_");
                verify::alt_action(
                    ctx,
                    data,
                    press,
                    serenity::UserId::new(number(user)?),
                    action,
                )
                .await
            }
            ["ap", "poll", poll, option] => {
                let option = option
                    .parse::<i64>()
                    .map_err(|_| user_error("That button is out of date."))?;
                polls::vote(ctx, data, press, number(poll)? as i64, option).await
            }
            ["ap", "sg", suggestion, direction] => {
                polls::suggestion_vote(
                    ctx,
                    data,
                    press,
                    number(suggestion)? as i64,
                    *direction == "up",
                )
                .await
            }
            _ => Ok(()),
        }
    }
    .await;

    if let Err(error) = result {
        let message = match error.downcast_ref::<UserError>() {
            Some(user_error) => user_error.0.clone(),
            None => {
                error!("Button {id} failed: {error:?}");
                "Something went wrong. Please try again.".to_string()
            }
        };
        reply(ctx, press, ui::error(message)).await;
    }
}

/// Replies privately to a button press, as a follow-up if it was already answered.
pub async fn reply(ctx: &serenity::Context, press: &ComponentInteraction, embed: CreateEmbed) {
    let response = CreateInteractionResponse::Message(
        CreateInteractionResponseMessage::new()
            .embed(embed.clone())
            .ephemeral(true),
    );
    if press.create_response(&ctx.http, response).await.is_err() {
        let _ = press
            .create_followup(
                &ctx.http,
                CreateInteractionResponseFollowup::new()
                    .embed(embed)
                    .ephemeral(true),
            )
            .await;
    }
}

mod audit;
mod automod;
pub mod autorespond;
mod channelgames;
mod logs;
pub mod memberlog;
pub mod members;
pub mod onboarding;
pub mod presence;
pub mod starboard;
pub mod voice;

use poise::serenity_prelude as serenity;
use serenity::FullEvent;
use tracing::info;

use crate::data::{Data, Error};
use crate::{components, levels};

pub async fn handle(
    framework: poise::FrameworkContext<'_, Data, Error>,
    event: &FullEvent,
) -> Result<(), Error> {
    let ctx = framework.serenity_context;
    let data = framework.user_data;

    match event {
        FullEvent::Ready { data_about_bot } => {
            info!(
                "Connected as {} in {} server(s)",
                data_about_bot.user.name,
                data_about_bot.guilds.len()
            );
        }
        FullEvent::Message { new_message } => {
            if new_message.guild_id.is_none() || new_message.author.bot {
                return Ok(());
            }
            let removed = automod::check(ctx, data, new_message).await?;
            if !removed {
                let game_turn = channelgames::on_message(ctx, data, new_message).await?;
                if !game_turn {
                    autorespond::on_message(ctx, data, new_message).await?;
                }
                presence::on_message(ctx, data, new_message).await?;
                levels::on_message(ctx, data, new_message).await?;
            }
        }
        FullEvent::MessageDelete {
            channel_id,
            deleted_message_id,
            guild_id,
        } => {
            logs::message_deleted(ctx, data, *channel_id, *deleted_message_id, *guild_id).await?;
        }
        FullEvent::MessageDeleteBulk {
            channel_id,
            multiple_deleted_messages_ids,
            guild_id,
        } => {
            logs::messages_bulk_deleted(
                ctx,
                data,
                *channel_id,
                multiple_deleted_messages_ids.len(),
                *guild_id,
            )
            .await?;
        }
        FullEvent::MessageUpdate {
            old_if_available,
            new,
            event,
        } => {
            logs::message_edited(ctx, data, old_if_available.as_ref(), new.as_ref(), event).await?;
        }
        FullEvent::GuildMemberAddition { new_member } => {
            memberlog::joined(ctx, data, new_member).await;
            members::member_joined(ctx, data, new_member).await?;
        }
        FullEvent::GuildMemberRemoval {
            guild_id,
            user,
            member_data_if_available,
        } => {
            memberlog::left(
                ctx,
                data,
                *guild_id,
                user,
                member_data_if_available.as_ref(),
            )
            .await;
            members::member_left(ctx, data, *guild_id, user).await?;
        }
        FullEvent::GuildAuditLogEntryCreate { entry, guild_id } => {
            audit::entry_created(ctx, data, entry, *guild_id).await?;
        }
        FullEvent::GuildCreate { guild, is_new } => {
            voice::seed(ctx, data, guild);
            if *is_new == Some(true) {
                onboarding::joined_guild(ctx, guild).await;
            }
        }
        FullEvent::VoiceStateUpdate { old, new } => {
            voice::state_changed(ctx, data, old.as_ref(), new).await?;
        }
        FullEvent::ReactionAdd { add_reaction } => {
            starboard::reaction_changed(ctx, data, add_reaction).await?;
        }
        FullEvent::ReactionRemove { removed_reaction } => {
            starboard::reaction_changed(ctx, data, removed_reaction).await?;
        }
        FullEvent::InteractionCreate { interaction } => {
            components::handle(ctx, data, interaction).await;
        }
        _ => {}
    }
    Ok(())
}

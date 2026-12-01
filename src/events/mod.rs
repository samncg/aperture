mod automod;
mod logs;

use poise::serenity_prelude as serenity;
use serenity::FullEvent;
use tracing::info;

use crate::data::{Data, Error};
use crate::levels;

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
        _ => {}
    }
    Ok(())
}

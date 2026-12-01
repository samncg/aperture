//! Message logs: deleted and edited messages go to the configured log channel.

use poise::serenity_prelude as serenity;
use serenity::{
    ChannelId, CreateEmbed, CreateEmbedAuthor, GuildId, Message, MessageId, MessageUpdateEvent,
    Timestamp,
};

use crate::data::{Data, Error};
use crate::{db, moderation, ui};

pub async fn message_deleted(
    ctx: &serenity::Context,
    data: &Data,
    channel_id: ChannelId,
    message_id: MessageId,
    guild_id: Option<GuildId>,
) -> Result<(), Error> {
    let Some(guild_id) = guild_id else {
        return Ok(());
    };
    if data.take_bot_deleted(message_id) {
        return Ok(());
    }
    let Some(log_channel) = log_channel_for(data, guild_id, channel_id).await? else {
        return Ok(());
    };
    // Only messages seen since the bot started are cached; others can't be shown.
    let Some(message) = ctx.cache.message(channel_id, message_id).map(|m| m.clone()) else {
        return Ok(());
    };
    if message.author.bot {
        return Ok(());
    }

    let mut body = if message.content.is_empty() {
        "*No text*".to_string()
    } else {
        ui::truncate(&message.content, 3500)
    };
    if !message.attachments.is_empty() {
        let names: Vec<&str> = message
            .attachments
            .iter()
            .map(|a| a.filename.as_str())
            .collect();
        body.push_str(&format!("\n**Attachments** {}", names.join(", ")));
    }

    let embed = author_embed(&message)
        .colour(ui::DANGER)
        .description(format!("**Message deleted** in <#{channel_id}>\n{body}"));
    moderation::send_log(&ctx.http, log_channel, embed).await;
    Ok(())
}

pub async fn messages_bulk_deleted(
    ctx: &serenity::Context,
    data: &Data,
    channel_id: ChannelId,
    count: usize,
    guild_id: Option<GuildId>,
) -> Result<(), Error> {
    let Some(guild_id) = guild_id else {
        return Ok(());
    };
    let Some(log_channel) = log_channel_for(data, guild_id, channel_id).await? else {
        return Ok(());
    };
    let embed = ui::info(format!(
        "**{}** deleted in <#{channel_id}>",
        ui::plural(count as i64, "message")
    ))
    .timestamp(Timestamp::now());
    moderation::send_log(&ctx.http, log_channel, embed).await;
    Ok(())
}

pub async fn message_edited(
    ctx: &serenity::Context,
    data: &Data,
    old: Option<&Message>,
    new: Option<&Message>,
    event: &MessageUpdateEvent,
) -> Result<(), Error> {
    let Some(guild_id) = event.guild_id else {
        return Ok(());
    };
    // Without the old version cached there's nothing useful to compare.
    let Some(old) = old else {
        return Ok(());
    };
    if old.author.bot {
        return Ok(());
    }
    let Some(new_content) = new
        .map(|m| m.content.clone())
        .or_else(|| event.content.clone())
    else {
        return Ok(());
    };
    // Link previews loading also fire edit events; ignore those.
    if new_content == old.content {
        return Ok(());
    }
    let Some(log_channel) = log_channel_for(data, guild_id, event.channel_id).await? else {
        return Ok(());
    };

    let field = |text: &str| {
        if text.is_empty() {
            "*No text*".to_string()
        } else {
            ui::truncate(text, 1000)
        }
    };
    let embed = author_embed(old)
        .colour(ui::CAUTION)
        .description(format!(
            "**Message edited** in <#{}> · [Jump to message]({})",
            event.channel_id,
            old.link()
        ))
        .field("Before", field(&old.content), false)
        .field("After", field(&new_content), false);
    moderation::send_log(&ctx.http, log_channel, embed).await;
    Ok(())
}

/// The server's message log channel, unless logging is off or the event
/// happened in the log channel itself.
async fn log_channel_for(
    data: &Data,
    guild_id: GuildId,
    source: ChannelId,
) -> Result<Option<ChannelId>, Error> {
    let config = data.config(guild_id).await?;
    Ok(config
        .message_log_channel
        .map(db::channel_id)
        .filter(|channel| *channel != source))
}

fn author_embed(message: &Message) -> CreateEmbed {
    CreateEmbed::new()
        .author(CreateEmbedAuthor::new(message.author.tag()).icon_url(message.author.face()))
        .footer(ui::footer(format!("User ID {}", message.author.id)))
        .timestamp(Timestamp::now())
}

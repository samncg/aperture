//! Starboard: messages that collect enough of the star emoji are reposted to a
//! highlights channel, and the count there stays in sync.

use poise::serenity_prelude as serenity;
use serenity::{
    CreateEmbed, CreateEmbedAuthor, CreateMessage, EditMessage, MessageId, Reaction, ReactionType,
};

use crate::data::{Data, Error};
use crate::db::{self, community};
use crate::ui;

/// True if a reaction is the configured star emoji (unicode or a custom emoji).
pub fn emoji_matches(reaction: &ReactionType, configured: &str) -> bool {
    match reaction {
        ReactionType::Unicode(emoji) => {
            emoji.trim_end_matches('\u{fe0f}') == configured.trim_end_matches('\u{fe0f}')
        }
        ReactionType::Custom { id, .. } => configured.contains(&id.to_string()),
        _ => false,
    }
}

pub async fn reaction_changed(
    ctx: &serenity::Context,
    data: &Data,
    reaction: &Reaction,
) -> Result<(), Error> {
    let Some(guild_id) = reaction.guild_id else {
        return Ok(());
    };
    let config = data.config(guild_id).await?;
    let Some(board) = config.starboard_channel.map(db::channel_id) else {
        return Ok(());
    };
    if reaction.channel_id == board || !emoji_matches(&reaction.emoji, &config.starboard_emoji) {
        return Ok(());
    }

    let _guard = data.starboard_lock().lock().await;
    let message = reaction
        .channel_id
        .message(&ctx.http, reaction.message_id)
        .await?;
    if message.author.bot {
        return Ok(());
    }
    let count = message
        .reactions
        .iter()
        .find(|r| emoji_matches(&r.reaction_type, &config.starboard_emoji))
        .map_or(0, |r| r.count) as i64;
    let existing = community::starred(&data.db, guild_id, message.id).await?;

    if count < config.starboard_threshold {
        if let Some(star_id) = existing {
            let _ = board
                .delete_message(&ctx.http, MessageId::new(star_id as u64))
                .await;
            community::unstar(&data.db, guild_id, message.id).await?;
        }
        return Ok(());
    }

    let header = format!(
        "{} **{count}** · <#{}>",
        config.starboard_emoji, message.channel_id
    );
    let mut body = if message.content.is_empty() {
        String::new()
    } else {
        format!("{}\n\n", ui::truncate(&message.content, 3800))
    };
    body.push_str(&format!("[Jump to message]({})", message.link()));
    let mut embed = CreateEmbed::new()
        .colour(ui::CAUTION)
        .author(
            CreateEmbedAuthor::new(message.author.display_name()).icon_url(message.author.face()),
        )
        .description(body)
        .timestamp(message.timestamp);
    if let Some(image) = message.attachments.iter().find(|a| {
        a.content_type
            .as_deref()
            .is_some_and(|t| t.starts_with("image/"))
    }) {
        embed = embed.image(&image.url);
    }

    if let Some(star_id) = existing {
        let edited = board
            .edit_message(
                &ctx.http,
                MessageId::new(star_id as u64),
                EditMessage::new().content(&header).embed(embed.clone()),
            )
            .await;
        if edited.is_ok() {
            return Ok(());
        }
    }
    let posted = board
        .send_message(&ctx.http, CreateMessage::new().content(header).embed(embed))
        .await?;
    community::set_starred(&data.db, guild_id, message.id, posted.id).await?;
    Ok(())
}

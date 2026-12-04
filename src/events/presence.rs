//! Per-message helpers for members: AFK replies, sticky messages that stay at
//! the bottom of a channel, and keyword highlight DMs.

use std::time::Duration;

use poise::serenity_prelude as serenity;
use serenity::{
    ChannelId, CreateAllowedMentions, CreateButton, CreateEmbed, CreateEmbedAuthor, CreateMessage,
    GuildId, Message, Permissions, UserId,
};
use tracing::warn;

use crate::data::{Data, Error};
use crate::db::{self, presence};
use crate::{ui, util};

/// Wait this long after the last message before reposting a sticky message,
/// so a busy channel doesn't make the bot repost on every line.
const STICKY_DELAY: Duration = Duration::from_secs(4);
/// AFK replies and welcome-backs delete themselves after this long.
const AFK_NOTICE_LIFETIME: Duration = Duration::from_secs(12);
/// At most this many members are DMed for one message.
const MAX_HIGHLIGHTS_PER_MESSAGE: usize = 10;

pub async fn on_message(ctx: &serenity::Context, data: &Data, msg: &Message) -> Result<(), Error> {
    let Some(guild_id) = msg.guild_id else {
        return Ok(());
    };
    afk(ctx, data, guild_id, msg).await;
    if let Some(turn) = data.bump_sticky(msg.channel_id) {
        schedule_sticky(ctx, data, msg.channel_id, turn);
    }
    if let Err(e) = highlights(ctx, data, guild_id, msg).await {
        warn!("Highlight check failed in {guild_id}: {e}");
    }
    data.note_activity(msg.channel_id, msg.author.id);
    Ok(())
}

// --- AFK ----------------------------------------------------------------------

async fn afk(ctx: &serenity::Context, data: &Data, guild_id: GuildId, msg: &Message) {
    // Talking again ends your own AFK.
    if let Some((_, since)) = data.take_afk(guild_id, msg.author.id) {
        if let Err(e) = presence::clear_afk(&data.db, guild_id, msg.author.id).await {
            warn!("Couldn't clear AFK for {}: {e}", msg.author.id);
        }
        let away = util::format_duration((util::now() - since).max(1) as u64);
        let embed = ui::info(format!(
            "Welcome back, <@{}>. Your AFK is off. You were away for {away}.",
            msg.author.id
        ));
        notice(ctx, data, msg, embed).await;
    }

    // Mentioning someone who's away gets a short note.
    let mut away = Vec::new();
    for user in msg
        .mentions
        .iter()
        .filter(|u| u.id != msg.author.id && !u.bot)
    {
        if let Some((reason, since)) = data.afk(guild_id, user.id) {
            away.push(format!(
                "**{}** is AFK: {} · {}",
                user.display_name(),
                reason,
                ui::timestamp(since, 'R')
            ));
        }
        if away.len() == 3 {
            break;
        }
    }
    if !away.is_empty() {
        notice(ctx, data, msg, ui::info(away.join("\n"))).await;
    }
}

/// Replies to a message without pinging, then removes the reply after a while.
async fn notice(ctx: &serenity::Context, data: &Data, msg: &Message, embed: CreateEmbed) {
    let reply = msg
        .channel_id
        .send_message(
            &ctx.http,
            CreateMessage::new()
                .embed(embed)
                .reference_message(msg)
                .allowed_mentions(CreateAllowedMentions::new()),
        )
        .await;
    let Ok(reply) = reply else {
        return;
    };
    let http = ctx.http.clone();
    let data = data.clone();
    tokio::spawn(async move {
        tokio::time::sleep(AFK_NOTICE_LIFETIME).await;
        data.mark_bot_deleted(reply.id);
        let _ = reply.delete(&http).await;
    });
}

// --- Sticky messages ------------------------------------------------------------

fn schedule_sticky(ctx: &serenity::Context, data: &Data, channel_id: ChannelId, turn: u64) {
    let ctx = ctx.clone();
    let data = data.clone();
    tokio::spawn(async move {
        tokio::time::sleep(STICKY_DELAY).await;
        if !data.is_latest_sticky_turn(channel_id, turn) {
            return;
        }
        if let Err(e) = repost_sticky(&ctx, &data, channel_id).await {
            warn!("Couldn't repost the sticky message in {channel_id}: {e}");
        }
    });
}

/// The embed a sticky message is shown as.
pub fn sticky_embed(content: &str) -> CreateEmbed {
    ui::info(content.replace("\\n", "\n")).footer(ui::footer("Sticky message"))
}

/// Deletes the old copy of a channel's sticky message and posts it again at the bottom.
pub async fn repost_sticky(
    ctx: &serenity::Context,
    data: &Data,
    channel_id: ChannelId,
) -> Result<(), Error> {
    let Some(sticky) = presence::get_sticky(&data.db, channel_id).await? else {
        data.set_sticky(channel_id, false);
        return Ok(());
    };
    if let Some(old) = sticky.last_message {
        let old = serenity::MessageId::new(old as u64);
        data.mark_bot_deleted(old);
        let _ = channel_id.delete_message(&ctx.http, old).await;
    }
    let posted = channel_id
        .send_message(
            &ctx.http,
            CreateMessage::new()
                .embed(sticky_embed(&sticky.content))
                .allowed_mentions(CreateAllowedMentions::new()),
        )
        .await?;
    presence::set_sticky_message(&data.db, channel_id, posted.id).await?;
    Ok(())
}

// --- Highlights -------------------------------------------------------------------

/// True if `word` appears in `content` as a whole word or phrase, ignoring case.
pub fn mentions_word(content: &str, word: &str) -> bool {
    // Lowercase, turn punctuation into spaces and collapse runs of spaces, so
    // "Big  idea!" matches "big idea" but "trusty" doesn't match "rust".
    let words = |s: &str| {
        s.to_lowercase()
            .replace(|c: char| !c.is_alphanumeric(), " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let needle = words(word);
    !needle.is_empty() && format!(" {} ", words(content)).contains(&format!(" {needle} "))
}

async fn highlights(
    ctx: &serenity::Context,
    data: &Data,
    guild_id: GuildId,
    msg: &Message,
) -> Result<(), Error> {
    if msg.content.is_empty() {
        return Ok(());
    }
    let words = match data.cached_highlights(guild_id) {
        Some(words) => words,
        None => {
            let rows = presence::guild_highlights(&data.db, guild_id).await?;
            let words = rows
                .into_iter()
                .map(|(user, word)| (db::user_id(user), word))
                .collect();
            data.cache_highlights(guild_id, words);
            data.cached_highlights(guild_id).unwrap_or_default()
        }
    };
    if words.is_empty() {
        return Ok(());
    }

    // Who follows a word in this message, and which word.
    let mut matched: Vec<(UserId, &str)> = Vec::new();
    for (user_id, word) in words.iter() {
        if *user_id == msg.author.id
            || matched.iter().any(|(u, _)| u == user_id)
            || msg.mentions.iter().any(|u| u.id == *user_id)
            || data.recently_active(msg.channel_id, *user_id)
        {
            continue;
        }
        if mentions_word(&msg.content, word) {
            matched.push((*user_id, word));
        }
        if matched.len() >= MAX_HIGHLIGHTS_PER_MESSAGE {
            break;
        }
    }

    for (user_id, word) in matched {
        if !can_see(ctx, guild_id, msg.channel_id, user_id).await
            || !data.take_highlight_cooldown(user_id)
        {
            continue;
        }
        let server = ctx
            .cache
            .guild(guild_id)
            .map(|g| g.name.clone())
            .unwrap_or_default();
        let embed = ui::info(ui::truncate(&msg.content, 1500))
            .author(CreateEmbedAuthor::new(msg.author.display_name()).icon_url(msg.author.face()))
            .title(format!(
                "“{word}” in #{}",
                channel_name(ctx, guild_id, msg.channel_id)
            ))
            .footer(ui::footer(format!(
                "{server} · Stop with /highlight remove"
            )))
            .timestamp(msg.timestamp);
        let jump = CreateButton::new_link(msg.link()).label("Jump to message");
        let dm = CreateMessage::new()
            .embed(embed)
            .components(vec![serenity::CreateActionRow::Buttons(vec![jump])]);
        if let Ok(user) = user_id.to_user(ctx).await {
            let _ = user.direct_message(&ctx.http, dm).await;
        }
    }
    Ok(())
}

fn channel_name(ctx: &serenity::Context, guild_id: GuildId, channel_id: ChannelId) -> String {
    ctx.cache
        .guild(guild_id)
        .and_then(|g| {
            g.channels
                .get(&channel_id)
                .map(|c| c.name.clone())
                .or_else(|| {
                    g.threads
                        .iter()
                        .find(|t| t.id == channel_id)
                        .map(|t| t.name.clone())
                })
        })
        .unwrap_or_else(|| "a channel".to_string())
}

/// True if the member can read the channel the message was sent in.
async fn can_see(
    ctx: &serenity::Context,
    guild_id: GuildId,
    channel_id: ChannelId,
    user_id: UserId,
) -> bool {
    let Ok(member) = guild_id.member(ctx, user_id).await else {
        return false;
    };
    let Some(guild) = ctx.cache.guild(guild_id) else {
        return false;
    };
    // Threads take their permissions from the channel they're in.
    let channel = guild.channels.get(&channel_id).or_else(|| {
        guild
            .threads
            .iter()
            .find(|t| t.id == channel_id)
            .and_then(|t| t.parent_id)
            .and_then(|parent| guild.channels.get(&parent))
    });
    let Some(channel) = channel else {
        return false;
    };
    guild
        .user_permissions_in(channel, &member)
        .contains(Permissions::VIEW_CHANNEL | Permissions::READ_MESSAGE_HISTORY)
}

#[cfg(test)]
mod tests {
    use super::mentions_word;

    #[test]
    fn highlights_match_whole_words() {
        assert!(mentions_word("Anyone up for Rust tonight?", "rust"));
        assert!(mentions_word("the Big   idea! is", "big idea"));
        assert!(!mentions_word("trusty old car", "rust"));
        assert!(!mentions_word("anything", ""));
    }
}

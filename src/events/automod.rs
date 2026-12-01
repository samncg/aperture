use std::time::Duration;

use poise::serenity_prelude as serenity;
use serenity::{CreateEmbed, CreateEmbedAuthor, CreateMessage, Message, Timestamp, User};
use tracing::warn;

use crate::data::{Data, Error};
use crate::db::{self, GuildConfig};
use crate::moderation::{self, Action, Request};
use crate::{ui, util};

/// How long an automod timeout for spam lasts.
const SPAM_TIMEOUT_SECS: u64 = 5 * util::MINUTE;
/// How long the "message removed" notice stays in the channel.
const NOTICE_LIFETIME: Duration = Duration::from_secs(6);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Violation {
    BlockedWord,
    Invite,
    Link,
    Mentions,
    Spam,
}

impl Violation {
    fn rule(self) -> &'static str {
        match self {
            Self::BlockedWord => "Blocked word",
            Self::Invite => "Invite link",
            Self::Link => "Link",
            Self::Mentions => "Mass mention",
            Self::Spam => "Spam",
        }
    }

    fn notice(self) -> &'static str {
        match self {
            Self::BlockedWord => "that message contained a blocked word.",
            Self::Invite => "invite links aren't allowed here.",
            Self::Link => "links aren't allowed here.",
            Self::Mentions => "that message mentioned too many people.",
            Self::Spam => {
                "you're sending messages too quickly, so you've been timed out for 5 minutes."
            }
        }
    }
}

/// Runs automod on a message. Returns true if the message was removed.
pub async fn check(ctx: &serenity::Context, data: &Data, msg: &Message) -> Result<bool, Error> {
    let Some(guild_id) = msg.guild_id else {
        return Ok(false);
    };
    let config = data.config(guild_id).await?;
    if !config.automod_active() {
        return Ok(false);
    }

    // Track every message so bursts are measured even when other rules match.
    let spamming = config.automod_spam && data.record_message_for_spam(guild_id, msg.author.id);

    // Moderators are exempt. If permissions can't be worked out, let the message through.
    match msg.author_permissions(&ctx.cache) {
        Some(perms) if !perms.manage_messages() && !perms.administrator() => {}
        _ => return Ok(false),
    }

    let Some(violation) = detect(&config, msg, spamming) else {
        return Ok(false);
    };

    data.mark_bot_deleted(msg.id);
    if let Err(e) = msg.delete(&ctx.http).await {
        warn!(
            "Automod couldn't delete a message in {}: {e}",
            msg.channel_id
        );
        return Ok(false);
    }

    let notice = ui::caution(format!("<@{}>, {}", msg.author.id, violation.notice()));
    if let Ok(sent) = msg
        .channel_id
        .send_message(&ctx.http, CreateMessage::new().embed(notice))
        .await
    {
        let http = ctx.http.clone();
        tokio::spawn(async move {
            tokio::time::sleep(NOTICE_LIFETIME).await;
            let _ = sent.delete(&http).await;
        });
    }

    if violation == Violation::Spam {
        let bot = User::clone(&ctx.cache.current_user());
        let guild_name = ctx
            .cache
            .guild(guild_id)
            .map(|g| g.name.clone())
            .unwrap_or_default();
        let result = moderation::execute(
            &ctx.http,
            data,
            Request {
                guild_id,
                guild_name: &guild_name,
                target: &msg.author,
                moderator: &bot,
                action: Action::Timeout,
                reason: Some("Automod: sending messages too quickly".to_string()),
                duration_secs: Some(SPAM_TIMEOUT_SECS),
                delete_message_days: 0,
            },
        )
        .await;
        if let Err(e) = result {
            warn!("Automod couldn't time out {}: {e}", msg.author.id);
        }
        // The timeout's case already lands in the mod log.
        return Ok(true);
    }

    if let Some(channel) = config.mod_log_channel {
        let content = if msg.content.is_empty() {
            "*No text*".to_string()
        } else {
            ui::truncate(&msg.content, 1000)
        };
        let embed = CreateEmbed::new()
            .colour(ui::CAUTION)
            .author(
                CreateEmbedAuthor::new(format!("Automod · {}", violation.rule()))
                    .icon_url(msg.author.face()),
            )
            .description(format!(
                "**Member** <@{0}> · `{0}`\n**Channel** <#{1}>\n**Message** {2}",
                msg.author.id, msg.channel_id, content
            ))
            .timestamp(Timestamp::now());
        moderation::send_log(&ctx.http, db::channel_id(channel), embed).await;
    }

    Ok(true)
}

fn detect(config: &GuildConfig, msg: &Message, spamming: bool) -> Option<Violation> {
    let content = msg.content.to_lowercase();

    if contains_blocked_word(&content, &config.blocked_words) {
        return Some(Violation::BlockedWord);
    }
    if config.automod_invites && has_invite(&content) {
        return Some(Violation::Invite);
    }
    if config.automod_links && has_link(&content) {
        return Some(Violation::Link);
    }
    if config.automod_max_mentions > 0 {
        let mentions =
            msg.mentions.len() + msg.mention_roles.len() + usize::from(msg.mention_everyone);
        if mentions as i64 > config.automod_max_mentions {
            return Some(Violation::Mentions);
        }
    }
    if spamming {
        return Some(Violation::Spam);
    }
    None
}

/// Single words match whole words only (so "ass" doesn't catch "class");
/// phrases with spaces match anywhere.
fn contains_blocked_word(content: &str, words: &[String]) -> bool {
    if words.is_empty() {
        return false;
    }
    let tokens: Vec<&str> = content
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    words.iter().any(|word| {
        if word.contains(' ') {
            content.contains(word.as_str())
        } else {
            tokens.contains(&word.as_str())
        }
    })
}

fn has_invite(content: &str) -> bool {
    [
        "discord.gg/",
        "discord.com/invite/",
        "discordapp.com/invite/",
        "discord.me/",
        "dsc.gg/",
    ]
    .iter()
    .any(|pattern| content.contains(pattern))
}

fn has_link(content: &str) -> bool {
    content.contains("http://") || content.contains("https://") || content.contains("www.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocked_words_match_whole_words() {
        let words = vec!["darn".to_string(), "bad phrase".to_string()];
        assert!(contains_blocked_word("well darn it", &words));
        assert!(contains_blocked_word("darn!", &words));
        assert!(!contains_blocked_word("darning socks", &words));
        assert!(contains_blocked_word("this is a bad phrase here", &words));
        assert!(!contains_blocked_word("anything", &[]));
    }

    #[test]
    fn finds_invites_and_links() {
        assert!(has_invite("join discord.gg/abc"));
        assert!(has_invite("https://discord.com/invite/abc"));
        assert!(!has_invite("discord is fun"));
        assert!(has_link("see https://example.com"));
        assert!(!has_link("no links here"));
    }
}

//! Auto-responders: reply automatically when a message matches a trigger.

use poise::serenity_prelude as serenity;
use serenity::{CreateAllowedMentions, CreateMessage, Message};

use crate::data::{Data, Error};
use crate::db::config::AutoResponder;
use crate::db::utility;
use crate::template::{self, Vars};

/// Responses that point at a saved message are stored as `template:<name>`.
pub const TEMPLATE_PREFIX: &str = "template:";

pub fn matches(responder: &AutoResponder, content: &str) -> bool {
    let content = content.trim().to_lowercase();
    let trigger = responder.trigger.to_lowercase();
    match responder.mode.as_str() {
        "exact" => content == trigger,
        "starts" => content.starts_with(&trigger),
        _ => {
            // "contains": whole words or phrases, not parts of words.
            let padded = format!(" {} ", content.replace(|c: char| !c.is_alphanumeric(), " "));
            let needle = format!(" {} ", trigger.replace(|c: char| !c.is_alphanumeric(), " "));
            padded.contains(&needle)
        }
    }
}

pub async fn on_message(ctx: &serenity::Context, data: &Data, msg: &Message) -> Result<(), Error> {
    let Some(guild_id) = msg.guild_id else {
        return Ok(());
    };
    let config = data.config(guild_id).await?;
    let Some(responder) = config
        .autoresponders
        .iter()
        .find(|r| matches(r, &msg.content))
    else {
        return Ok(());
    };
    if !data.take_responder_cooldown(msg.channel_id, &responder.trigger) {
        return Ok(());
    }

    let (server, member_count) = ctx
        .cache
        .guild(guild_id)
        .map(|g| (g.name.clone(), g.member_count))
        .unwrap_or_default();
    let vars = Vars {
        user: Some(&msg.author),
        server: &server,
        member_count,
    };
    let message = match responder.response.strip_prefix(TEMPLATE_PREFIX) {
        Some(name) => match utility::get_template(&data.db, guild_id, name).await? {
            Some(saved) => template::message(&saved, &vars),
            None => return Ok(()),
        },
        None => CreateMessage::new().content(template::render(&responder.response, &vars)),
    };
    let _ = msg
        .channel_id
        .send_message(
            &ctx.http,
            message
                .reference_message(msg)
                .allowed_mentions(CreateAllowedMentions::new()),
        )
        .await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn responder(trigger: &str, mode: &str) -> AutoResponder {
        AutoResponder {
            trigger: trigger.into(),
            mode: mode.into(),
            response: String::new(),
        }
    }

    #[test]
    fn matching_modes() {
        assert!(matches(
            &responder("ip", "contains"),
            "what's the server ip?"
        ));
        assert!(!matches(&responder("ip", "contains"), "shipping soon"));
        assert!(matches(&responder("rules", "exact"), "  Rules "));
        assert!(!matches(&responder("rules", "exact"), "rules please"));
        assert!(matches(&responder("!help", "starts"), "!help me"));
    }
}

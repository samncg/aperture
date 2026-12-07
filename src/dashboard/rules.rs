//! What the dashboard accepts: every change is checked here against the same
//! limits the slash commands use, before anything is saved.

use std::collections::HashMap;

use poise::serenity_prelude::ReactionType;
use serde_json::{Map, Value, json};

use crate::db::config::{AutoResponder, GuildConfig, Setting};
use crate::db::moderation::Escalation;
use crate::events::autorespond::TEMPLATE_PREFIX;
use crate::moderation::{Action, MAX_TIMEOUT_SECS};
use crate::util;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Voice,
    Category,
}

impl Kind {
    pub fn key(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Voice => "voice",
            Self::Category => "category",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ChannelInfo {
    pub name: String,
    pub kind: Kind,
    pub parent: Option<u64>,
    pub position: u16,
    /// The bot can view, send and embed there.
    pub bot_can_post: bool,
}

#[derive(Debug, Clone)]
pub struct RoleInfo {
    pub name: String,
    pub colour: u32,
    pub position: u16,
    pub managed: bool,
}

/// A snapshot of one server, taken from the cache, for checking changes.
#[derive(Debug, Clone, Default)]
pub struct GuildView {
    pub everyone: u64,
    pub channels: HashMap<u64, ChannelInfo>,
    pub roles: HashMap<u64, RoleInfo>,
    /// Position of the bot's highest role.
    pub bot_top: u16,
    /// Position of the signed-in member's highest role.
    pub user_top: u16,
    pub user_is_owner: bool,
    pub user_manages_roles: bool,
}

impl GuildView {
    /// Why the signed-in member can't hand out this role through the bot, if they can't.
    pub fn role_problem(&self, id: u64) -> Option<String> {
        let Some(role) = self.roles.get(&id) else {
            return Some("That role no longer exists.".into());
        };
        if id == self.everyone {
            return Some("You can't use @everyone here. Pick a regular role.".into());
        }
        if role.managed {
            return Some(format!(
                "@{} is managed by an integration and can't be given out.",
                role.name
            ));
        }
        if role.position >= self.bot_top {
            return Some(format!(
                "I can't give out @{} because it's above my highest role. Move my role higher in Server Settings → Roles.",
                role.name
            ));
        }
        if !self.user_is_owner && !self.user_manages_roles {
            return Some("You need the Manage Roles permission to change role settings.".into());
        }
        if !self.user_is_owner && role.position >= self.user_top {
            return Some(format!(
                "@{} is at or above your highest role, so you can't hand it out.",
                role.name
            ));
        }
        None
    }

    fn channel(&self, value: &Value, label: &str) -> Result<Option<i64>, String> {
        let Some(id) = id(value, label)? else {
            return Ok(None);
        };
        let Some(channel) = self.channels.get(&id) else {
            return Err(format!("{label}: that channel no longer exists."));
        };
        if channel.kind != Kind::Text {
            return Err(format!("{label}: pick a text channel."));
        }
        if !channel.bot_can_post {
            return Err(format!(
                "{label}: I can't post in #{}. Give me View Channel, Send Messages and Embed Links there.",
                channel.name
            ));
        }
        Ok(Some(id as i64))
    }

    fn role(&self, value: &Value, label: &str) -> Result<Option<i64>, String> {
        let Some(id) = id(value, label)? else {
            return Ok(None);
        };
        match self.role_problem(id) {
            Some(problem) => Err(format!("{label}: {problem}")),
            None => Ok(Some(id as i64)),
        }
    }
}

/// One checked change, ready to save.
pub struct Change {
    pub setting: Setting,
    pub label: &'static str,
}

impl std::fmt::Debug for Change {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label)
    }
}

fn id(value: &Value, label: &str) -> Result<Option<u64>, String> {
    match value {
        Value::Null => Ok(None),
        Value::String(s) if s.is_empty() => Ok(None),
        Value::String(s) => s
            .parse::<u64>()
            .ok()
            .filter(|id| *id > 0 && *id < i64::MAX as u64)
            .map(Some)
            .ok_or_else(|| format!("{label}: that isn't a valid ID.")),
        _ => Err(format!("{label}: expected an ID.")),
    }
}

fn flag(value: &Value, label: &str) -> Result<bool, String> {
    value
        .as_bool()
        .ok_or_else(|| format!("{label}: expected on or off."))
}

fn number(value: &Value, label: &str, min: i64, max: i64) -> Result<i64, String> {
    match value.as_i64() {
        Some(n) if (min..=max).contains(&n) => Ok(n),
        _ => Err(format!("{label}: pick a whole number from {min} to {max}.")),
    }
}

/// Trimmed text up to `max` characters; empty means "use the default".
fn text(value: &Value, label: &str, max: usize) -> Result<Option<String>, String> {
    let s = match value {
        Value::Null => return Ok(None),
        Value::String(s) => s.trim(),
        _ => return Err(format!("{label}: expected text.")),
    };
    if s.chars().count() > max {
        return Err(format!("{label}: keep it under {max} characters."));
    }
    Ok((!s.is_empty()).then(|| s.to_string()))
}

/// Checks a batch of setting changes. Nothing is saved unless every one passes.
pub fn plan(
    body: &Map<String, Value>,
    view: &GuildView,
    config: &GuildConfig,
) -> Result<Vec<Change>, String> {
    let mut changes = Vec::with_capacity(body.len());
    for (key, value) in body {
        let (setting, label) = match key.as_str() {
            "mod_log_channel" => (Setting::ModLog(view.channel(value, "Mod log")?), "Mod log"),
            "message_log_channel" => (
                Setting::MessageLog(view.channel(value, "Message log")?),
                "Message log",
            ),
            "member_log_channel" => (
                Setting::MemberLog(view.channel(value, "Member log")?),
                "Member log",
            ),
            "dm_on_action" => (
                Setting::DmOnAction(flag(value, "Action DMs")?),
                "Action DMs",
            ),
            "appeals_channel" => (
                Setting::AppealsChannel(view.channel(value, "Ban appeals")?),
                "Ban appeals",
            ),
            "automod_invites" => (
                Setting::AutomodInvites(flag(value, "Block invites")?),
                "Block invites",
            ),
            "automod_links" => (
                Setting::AutomodLinks(flag(value, "Block links")?),
                "Block links",
            ),
            "automod_spam" => (
                Setting::AutomodSpam(flag(value, "Block spam")?),
                "Block spam",
            ),
            "automod_max_mentions" => (
                Setting::AutomodMaxMentions(number(value, "Mention limit", 0, 50)?),
                "Mention limit",
            ),
            "warn_expiry_days" => (
                Setting::WarnExpiryDays(number(value, "Warning expiry", 0, 3650)?),
                "Warning expiry",
            ),
            "raid_level" => (
                Setting::RaidLevel(number(value, "Raid protection", 0, 3)?),
                "Raid protection",
            ),
            "verify_role" => {
                let role = view.role(value, "Verification role")?;
                if role.is_some() && config.verify_role.is_none() {
                    return Err("Verification is off. Post the Verify button with /verification setup first, then change its role here.".into());
                }
                (Setting::VerifyRole(role), "Verification role")
            }
            "verify_question" => (
                Setting::VerifyQuestion(flag(value, "Verification question")?),
                "Verification question",
            ),
            "verify_min_age_days" => (
                Setting::VerifyMinAgeDays(number(value, "Minimum account age", 0, 365)?),
                "Minimum account age",
            ),
            "alt_age_days" => (
                Setting::AltAgeDays(number(value, "Alt check", 0, 365)?),
                "Alt check",
            ),
            "welcome_channel" => (
                Setting::WelcomeChannel(view.channel(value, "Welcome channel")?),
                "Welcome channel",
            ),
            "welcome_message" => (
                Setting::WelcomeMessage(text(value, "Welcome message", 1000)?),
                "Welcome message",
            ),
            "goodbye_channel" => (
                Setting::GoodbyeChannel(view.channel(value, "Goodbye channel")?),
                "Goodbye channel",
            ),
            "goodbye_message" => (
                Setting::GoodbyeMessage(text(value, "Goodbye message", 1000)?),
                "Goodbye message",
            ),
            "autorole" => (
                Setting::Autorole(view.role(value, "Auto-role")?),
                "Auto-role",
            ),
            "levelup_messages" => (
                Setting::LevelupMessages(flag(value, "Level-up messages")?),
                "Level-up messages",
            ),
            "levelup_channel" => (
                Setting::LevelupChannel(view.channel(value, "Level-up channel")?),
                "Level-up channel",
            ),
            "levelup_message" => (
                Setting::LevelupMessage(text(value, "Level-up message", 500)?),
                "Level-up message",
            ),
            "voice_points" => (
                Setting::VoicePoints(flag(value, "Voice points")?),
                "Voice points",
            ),
            "currency_name" => match text(value, "Currency name", 20)? {
                Some(name) => (Setting::Currency(name), "Currency name"),
                None => return Err("Currency name: give the currency a name.".into()),
            },
            "starboard_channel" => (
                Setting::StarboardChannel(view.channel(value, "Starboard")?),
                "Starboard",
            ),
            "starboard_threshold" => (
                Setting::StarboardThreshold(number(value, "Starboard reactions", 1, 100)?),
                "Starboard reactions",
            ),
            "starboard_emoji" => {
                let emoji = text(value, "Starboard emoji", 100)?.unwrap_or_else(|| "⭐".into());
                if emoji.parse::<ReactionType>().is_err() || emoji.chars().any(char::is_whitespace)
                {
                    return Err(format!(
                        "Starboard emoji: {emoji} isn't an emoji I can use."
                    ));
                }
                (Setting::StarboardEmoji(emoji), "Starboard emoji")
            }
            "suggestions_channel" => (
                Setting::SuggestionsChannel(view.channel(value, "Suggestions")?),
                "Suggestions",
            ),
            "birthday_channel" => (
                Setting::BirthdayChannel(view.channel(value, "Birthday channel")?),
                "Birthday channel",
            ),
            "birthday_role" => (
                Setting::BirthdayRole(view.role(value, "Birthday role")?),
                "Birthday role",
            ),
            other => return Err(format!("There's no setting called {other}.")),
        };
        changes.push(Change { setting, label });
    }
    Ok(changes)
}

fn sid(id: Option<i64>) -> Value {
    id.map_or(Value::Null, |id| Value::String(id.to_string()))
}

/// The settings the dashboard edits, with IDs as strings so JavaScript keeps them exact.
pub fn settings_json(c: &GuildConfig) -> Value {
    json!({
        "mod_log_channel": sid(c.mod_log_channel),
        "message_log_channel": sid(c.message_log_channel),
        "member_log_channel": sid(c.member_log_channel),
        "dm_on_action": c.dm_on_action,
        "appeals_channel": sid(c.appeals_channel),
        "automod_invites": c.automod_invites,
        "automod_links": c.automod_links,
        "automod_spam": c.automod_spam,
        "automod_max_mentions": c.automod_max_mentions,
        "warn_expiry_days": c.warn_expiry_days,
        "raid_level": c.raid_level,
        "verify_role": sid(c.verify_role),
        "verify_question": c.verify_question,
        "verify_min_age_days": c.verify_min_age_days,
        "alt_age_days": c.alt_age_days,
        "welcome_channel": sid(c.welcome_channel),
        "welcome_message": c.welcome_message,
        "goodbye_channel": sid(c.goodbye_channel),
        "goodbye_message": c.goodbye_message,
        "autorole": sid(c.autorole),
        "levelup_messages": c.levelup_messages,
        "levelup_channel": sid(c.levelup_channel),
        "levelup_message": c.levelup_message,
        "voice_points": c.voice_points,
        "currency_name": c.currency_name,
        "starboard_channel": sid(c.starboard_channel),
        "starboard_threshold": c.starboard_threshold,
        "starboard_emoji": c.starboard_emoji,
        "suggestions_channel": sid(c.suggestions_channel),
        "birthday_channel": sid(c.birthday_channel),
        "birthday_role": sid(c.birthday_role),
    })
}

fn field<'a>(body: &'a Map<String, Value>, key: &str) -> &'a Value {
    body.get(key).unwrap_or(&Value::Null)
}

pub fn blocked_word(body: &Map<String, Value>) -> Result<String, String> {
    match text(field(body, "word"), "Word", 100)? {
        Some(word) => Ok(word.to_lowercase()),
        None => Err("Give me a word or phrase to block.".into()),
    }
}

/// An auto-responder from the dashboard. `templates` are the server's saved message names.
pub fn autoresponder(
    body: &Map<String, Value>,
    templates: &[String],
) -> Result<AutoResponder, String> {
    let Some(trigger) = text(field(body, "trigger"), "Trigger", 100)? else {
        return Err("Give it a trigger.".into());
    };
    let mode = match field(body, "mode").as_str().unwrap_or("contains") {
        m @ ("contains" | "exact" | "starts") => m,
        _ => return Err("Pick how the trigger has to appear.".into()),
    };
    let response = match (
        text(field(body, "response"), "Response", 2000)?,
        text(field(body, "template"), "Saved message", 100)?,
    ) {
        (Some(text), None) => {
            if text.starts_with(TEMPLATE_PREFIX) {
                return Err(format!(
                    "Responses can't start with \"{TEMPLATE_PREFIX}\". Pick a saved message instead."
                ));
            }
            text
        }
        (None, Some(name)) => {
            let Some(found) = templates.iter().find(|t| t.eq_ignore_ascii_case(&name)) else {
                return Err(format!("There's no saved message called {name}."));
            };
            format!("{TEMPLATE_PREFIX}{found}")
        }
        (Some(_), Some(_)) => {
            return Err("Choose either a response or a saved message, not both.".into());
        }
        (None, None) => return Err("Add a response or pick a saved message.".into()),
    };
    Ok(AutoResponder {
        trigger,
        mode: mode.to_string(),
        response,
    })
}

pub fn trigger(body: &Map<String, Value>) -> Result<String, String> {
    text(field(body, "trigger"), "Trigger", 100)?.ok_or_else(|| "Which trigger?".into())
}

pub fn escalation(body: &Map<String, Value>) -> Result<Escalation, String> {
    let warnings = number(field(body, "warnings"), "Warnings", 1, 50)?;
    let duration = match text(field(body, "duration"), "Duration", 20)? {
        Some(input) => Some(util::parse_duration(&input).ok_or_else(|| {
            format!("I couldn't read {input} as a duration. Try something like 1h or 7d.")
        })?),
        None => None,
    };
    let (action, duration_secs) = match field(body, "action").as_str() {
        Some("timeout") => {
            let secs = duration.unwrap_or(util::HOUR);
            if secs > MAX_TIMEOUT_SECS {
                return Err("Timeouts can last at most 28 days.".into());
            }
            (Action::Timeout, Some(secs as i64))
        }
        Some("kick") => (Action::Kick, None),
        Some("ban") => (Action::Ban, duration.map(|s| s as i64)),
        _ => return Err("Pick timeout, kick or ban.".into()),
    };
    Ok(Escalation {
        warnings,
        action: action.key().to_string(),
        duration_secs,
    })
}

pub fn warnings(body: &Map<String, Value>) -> Result<i64, String> {
    number(field(body, "warnings"), "Warnings", 1, 50)
}

pub fn level(body: &Map<String, Value>) -> Result<i64, String> {
    number(field(body, "level"), "Level", 1, 500)
}

/// A level reward: (level, role).
pub fn level_role(body: &Map<String, Value>, view: &GuildView) -> Result<(i64, u64), String> {
    let level = level(body)?;
    match view.role(field(body, "role"), "Role")? {
        Some(role) => Ok((level, role as u64)),
        None => Err("Pick a role.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> GuildView {
        let mut v = GuildView {
            everyone: 1,
            bot_top: 10,
            user_top: 8,
            user_manages_roles: true,
            ..Default::default()
        };
        let channel = |name: &str, kind, bot_can_post| ChannelInfo {
            name: name.into(),
            kind,
            parent: None,
            position: 0,
            bot_can_post,
        };
        v.channels.insert(100, channel("general", Kind::Text, true));
        v.channels.insert(101, channel("locked", Kind::Text, false));
        v.channels.insert(102, channel("Lounge", Kind::Voice, true));
        let role = |name: &str, position, managed| RoleInfo {
            name: name.into(),
            colour: 0,
            position,
            managed,
        };
        v.roles.insert(1, role("@everyone", 0, false));
        v.roles.insert(200, role("Member", 2, false));
        v.roles.insert(201, role("Admin", 9, false));
        v.roles.insert(202, role("Bot role", 3, true));
        v.roles.insert(203, role("Owner", 12, false));
        v
    }

    fn body(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    fn check(value: Value) -> Result<Vec<Change>, String> {
        plan(&body(value), &view(), &GuildConfig::default())
    }

    #[test]
    fn accepts_valid_changes() {
        let changes = check(json!({
            "mod_log_channel": "100",
            "welcome_message": "  Hi {user}  ",
            "raid_level": 2,
            "autorole": "200",
            "currency_name": "gems",
            "levelup_channel": null,
        }))
        .unwrap();
        assert_eq!(changes.len(), 6);
        assert!(changes.iter().any(|c| matches!(
            &c.setting,
            Setting::WelcomeMessage(Some(m)) if m == "Hi {user}"
        )));
        assert!(
            changes
                .iter()
                .any(|c| matches!(c.setting, Setting::LevelupChannel(None)))
        );
    }

    #[test]
    fn rejects_bad_channels() {
        assert!(
            check(json!({ "mod_log_channel": "101" }))
                .unwrap_err()
                .contains("can't post")
        );
        assert!(
            check(json!({ "mod_log_channel": "102" }))
                .unwrap_err()
                .contains("text channel")
        );
        assert!(
            check(json!({ "mod_log_channel": "999" }))
                .unwrap_err()
                .contains("no longer exists")
        );
        assert!(check(json!({ "mod_log_channel": "abc" })).is_err());
        assert!(check(json!({ "mod_log_channel": 100 })).is_err());
    }

    #[test]
    fn rejects_roles_nobody_should_hand_out() {
        assert!(
            check(json!({ "autorole": "1" }))
                .unwrap_err()
                .contains("@everyone")
        );
        assert!(
            check(json!({ "autorole": "202" }))
                .unwrap_err()
                .contains("integration")
        );
        assert!(
            check(json!({ "autorole": "203" }))
                .unwrap_err()
                .contains("above my highest")
        );
        // Below the bot, but at or above the member's own top role.
        assert!(
            check(json!({ "autorole": "201" }))
                .unwrap_err()
                .contains("your highest role")
        );

        let mut owner = view();
        owner.user_is_owner = true;
        owner.user_manages_roles = false;
        assert!(
            plan(
                &body(json!({ "autorole": "201" })),
                &owner,
                &GuildConfig::default()
            )
            .is_ok()
        );

        let mut no_perm = view();
        no_perm.user_manages_roles = false;
        let err = plan(
            &body(json!({ "autorole": "200" })),
            &no_perm,
            &GuildConfig::default(),
        );
        assert!(err.unwrap_err().contains("Manage Roles"));
    }

    #[test]
    fn rejects_out_of_range_and_unknown() {
        assert!(check(json!({ "raid_level": 4 })).is_err());
        assert!(check(json!({ "automod_max_mentions": -1 })).is_err());
        assert!(check(json!({ "starboard_threshold": 0 })).is_err());
        assert!(check(json!({ "voice_points": "yes" })).is_err());
        assert!(check(json!({ "currency_name": "   " })).is_err());
        assert!(check(json!({ "currency_name": "x".repeat(21) })).is_err());
        assert!(check(json!({ "welcome_message": "x".repeat(1001) })).is_err());
        assert!(check(json!({ "birthday_last_date": "2026-01-01" })).is_err());
        assert!(check(json!({ "starboard_emoji": "two words" })).is_err());
        assert!(check(json!({ "starboard_emoji": "🔥" })).is_ok());
    }

    #[test]
    fn verification_role_needs_the_button_first() {
        let err = check(json!({ "verify_role": "200" })).unwrap_err();
        assert!(err.contains("/verification setup"));
        assert!(check(json!({ "verify_role": null })).is_ok());

        let config = GuildConfig {
            verify_role: Some(200),
            ..Default::default()
        };
        assert!(plan(&body(json!({ "verify_role": "200" })), &view(), &config).is_ok());
    }

    #[test]
    fn checks_autoresponders() {
        let templates = vec!["Rules".to_string()];
        let ok = autoresponder(
            &body(json!({ "trigger": " hi ", "response": "hello" })),
            &templates,
        )
        .unwrap();
        assert_eq!((ok.trigger.as_str(), ok.mode.as_str()), ("hi", "contains"));

        let saved = autoresponder(
            &body(json!({ "trigger": "rules", "template": "rules" })),
            &templates,
        )
        .unwrap();
        assert_eq!(saved.response, format!("{TEMPLATE_PREFIX}Rules"));

        for bad in [
            json!({ "trigger": "", "response": "x" }),
            json!({ "trigger": "a" }),
            json!({ "trigger": "a", "response": "x", "template": "Rules" }),
            json!({ "trigger": "a", "template": "Missing" }),
            json!({ "trigger": "a", "response": format!("{TEMPLATE_PREFIX}Rules") }),
            json!({ "trigger": "a", "response": "x", "mode": "regex" }),
        ] {
            assert!(
                autoresponder(&body(bad.clone()), &templates).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn checks_escalations_and_level_roles() {
        let timeout = escalation(&body(json!({ "warnings": 3, "action": "timeout" }))).unwrap();
        assert_eq!(timeout.duration_secs, Some(util::HOUR as i64));
        let ban = escalation(&body(
            json!({ "warnings": 5, "action": "ban", "duration": "7d" }),
        ))
        .unwrap();
        assert_eq!(ban.duration_secs, Some(7 * util::DAY as i64));
        assert!(
            escalation(&body(
                json!({ "warnings": 3, "action": "timeout", "duration": "30d" })
            ))
            .is_err()
        );
        assert!(escalation(&body(json!({ "warnings": 0, "action": "kick" }))).is_err());
        assert!(
            escalation(&body(
                json!({ "warnings": 2, "action": "kick", "duration": "soon" })
            ))
            .is_err()
        );

        assert_eq!(
            level_role(&body(json!({ "level": 5, "role": "200" })), &view()).unwrap(),
            (5, 200)
        );
        assert!(level_role(&body(json!({ "level": 501, "role": "200" })), &view()).is_err());
        assert!(level_role(&body(json!({ "level": 5, "role": "203" })), &view()).is_err());
        assert!(level_role(&body(json!({ "level": 5 })), &view()).is_err());
    }
}

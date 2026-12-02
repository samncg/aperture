//! The moderation engine shared by commands, automod, warning escalations and
//! the temporary-ban timer: perform the action, record a case, notify, log.

use poise::serenity_prelude as serenity;
use serenity::{
    ButtonStyle, ChannelId, Colour, CreateActionRow, CreateButton, CreateEmbed, CreateEmbedAuthor,
    CreateEmbedFooter, CreateMessage, EditMember, GuildId, Http, Timestamp, User, UserId,
};
use tracing::warn;

use crate::data::{Data, Error};
use crate::db::moderation::{self as cases_db, Case, NewCase};
use crate::db::{self, GuildConfig};
use crate::error::bail;
use crate::{ui, util};

/// Discord's maximum timeout length.
pub const MAX_TIMEOUT_SECS: u64 = 28 * util::DAY;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Warn,
    Timeout,
    Untimeout,
    Kick,
    Ban,
    Unban,
    /// A private moderator note. Nothing happens to the member.
    Note,
}

impl Action {
    pub fn key(self) -> &'static str {
        match self {
            Self::Warn => "warn",
            Self::Timeout => "timeout",
            Self::Untimeout => "untimeout",
            Self::Kick => "kick",
            Self::Ban => "ban",
            Self::Unban => "unban",
            Self::Note => "note",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "warn" => Self::Warn,
            "timeout" => Self::Timeout,
            "untimeout" => Self::Untimeout,
            "kick" => Self::Kick,
            "ban" => Self::Ban,
            "unban" => Self::Unban,
            "note" => Self::Note,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Warn => "Warn",
            Self::Timeout => "Timeout",
            Self::Untimeout => "Timeout removed",
            Self::Kick => "Kick",
            Self::Ban => "Ban",
            Self::Unban => "Unban",
            Self::Note => "Note",
        }
    }

    pub fn past_tense(self) -> &'static str {
        match self {
            Self::Warn => "warned",
            Self::Timeout => "timed out",
            Self::Untimeout => "released from timeout",
            Self::Kick => "kicked",
            Self::Ban => "banned",
            Self::Unban => "unbanned",
            Self::Note => "given a note",
        }
    }

    pub fn colour(self) -> Colour {
        match self {
            Self::Warn | Self::Timeout => ui::CAUTION,
            Self::Kick | Self::Ban => ui::DANGER,
            Self::Untimeout | Self::Unban => ui::SUCCESS,
            Self::Note => ui::NEUTRAL,
        }
    }

    /// How the member is told about it by DM, or None if they aren't told.
    fn dm_phrase(self) -> Option<&'static str> {
        match self {
            Self::Warn => Some("You received a warning in"),
            Self::Timeout => Some("You were timed out in"),
            Self::Kick => Some("You were kicked from"),
            Self::Ban => Some("You were banned from"),
            Self::Untimeout | Self::Unban | Self::Note => None,
        }
    }
}

pub fn label_for_key(key: &str) -> &'static str {
    Action::from_key(key).map_or("Action", Action::label)
}

pub fn colour_for_key(key: &str) -> Colour {
    Action::from_key(key).map_or(ui::NEUTRAL, Action::colour)
}

pub struct Request<'a> {
    pub guild_id: GuildId,
    pub guild_name: &'a str,
    pub target: &'a User,
    pub moderator: &'a User,
    pub action: Action,
    pub reason: Option<String>,
    /// For timeouts and temporary bans.
    pub duration_secs: Option<u64>,
    /// For bans: how many days of the member's messages to delete (0–7).
    pub delete_message_days: u8,
}

pub struct Outcome {
    pub case: Case,
    /// None when the action doesn't send a DM (or DMs are off in settings).
    pub dm_sent: Option<bool>,
}

pub async fn execute(http: &Http, data: &Data, req: Request<'_>) -> Result<Outcome, Error> {
    let config = data.config(req.guild_id).await?;
    let reason_text = req.reason.as_deref().unwrap_or("No reason given");
    let audit_reason = ui::truncate(&format!("{reason_text} (by {})", req.moderator.tag()), 500);
    let name = req.target.display_name();

    if req.action == Action::Timeout {
        match req.duration_secs {
            Some(d) if d <= MAX_TIMEOUT_SECS => {}
            Some(_) => bail!("Timeouts can last at most 28 days."),
            None => bail!("A timeout needs a duration."),
        }
    }

    // DM before acting: after a kick or ban the bot no longer shares a server with them.
    let dm_sent = match req.action.dm_phrase() {
        Some(phrase) if config.dm_on_action && !req.target.bot => {
            let appeals = req.action == Action::Ban && config.appeals_channel.is_some();
            Some(notify(http, &req, phrase, reason_text, appeals).await)
        }
        _ => None,
    };

    let result = match req.action {
        Action::Warn | Action::Note => Ok(()),
        Action::Timeout => {
            let until = Timestamp::from_unix_timestamp(
                util::now() + req.duration_secs.unwrap_or(0) as i64,
            )?;
            req.guild_id
                .edit_member(
                    http,
                    req.target.id,
                    EditMember::new()
                        .disable_communication_until_datetime(until)
                        .audit_log_reason(&audit_reason),
                )
                .await
                .map(|_| ())
        }
        Action::Untimeout => req
            .guild_id
            .edit_member(
                http,
                req.target.id,
                EditMember::new()
                    .enable_communication()
                    .audit_log_reason(&audit_reason),
            )
            .await
            .map(|_| ()),
        Action::Kick => {
            req.guild_id
                .kick_with_reason(http, req.target.id, &audit_reason)
                .await
        }
        Action::Ban => {
            req.guild_id
                .ban_with_reason(
                    http,
                    req.target.id,
                    req.delete_message_days.min(7),
                    &audit_reason,
                )
                .await
        }
        Action::Unban => req.guild_id.unban(http, req.target.id).await,
    };

    if let Err(error) = result {
        match util::discord_error_code(&error) {
            Some(util::MISSING_PERMISSIONS) => bail!(
                "I couldn't do that to **{name}**. Make sure my role is above theirs and has the needed permission."
            ),
            Some(util::UNKNOWN_MEMBER) => bail!("**{name}** isn't in this server."),
            Some(util::UNKNOWN_BAN) => bail!("**{name}** isn't banned."),
            _ => return Err(error.into()),
        }
    }

    let case = record(
        http,
        data,
        &config,
        Record {
            guild_id: req.guild_id,
            target: req.target,
            moderator_id: req.moderator.id,
            action: req.action,
            reason: req.reason.as_deref(),
            duration_secs: req.duration_secs,
        },
    )
    .await?;
    Ok(Outcome { case, dm_sent })
}

pub struct Record<'a> {
    pub guild_id: GuildId,
    pub target: &'a User,
    pub moderator_id: UserId,
    pub action: Action,
    pub reason: Option<&'a str>,
    pub duration_secs: Option<u64>,
}

/// Records an action that already happened: updates temporary bans, creates
/// the case and posts it to the mod log. Used for the bot's own actions and
/// for ones moderators take through Discord's menus.
pub async fn record(
    http: &Http,
    data: &Data,
    config: &GuildConfig,
    rec: Record<'_>,
) -> Result<Case, Error> {
    match (rec.action, rec.duration_secs) {
        (Action::Ban, Some(secs)) => {
            cases_db::add_temp_ban(
                &data.db,
                rec.guild_id,
                rec.target.id,
                util::now() + secs as i64,
            )
            .await?;
        }
        (Action::Ban | Action::Unban, _) => {
            cases_db::remove_temp_ban(&data.db, rec.guild_id, rec.target.id).await?;
        }
        _ => {}
    }

    let case = cases_db::create_case(
        &data.db,
        NewCase {
            guild_id: rec.guild_id,
            action: rec.action.key(),
            user_id: rec.target.id,
            moderator_id: rec.moderator_id,
            reason: rec.reason,
            duration_secs: match rec.action {
                Action::Timeout | Action::Ban => rec.duration_secs.map(|d| d as i64),
                _ => None,
            },
        },
    )
    .await?;

    log_case(http, config, &case, Some(rec.target)).await;
    Ok(case)
}

/// The custom ID of the "Appeal" button sent with ban DMs.
pub fn appeal_button_id(guild_id: GuildId) -> String {
    format!("ap:appeal:{guild_id}")
}

async fn notify(http: &Http, req: &Request<'_>, phrase: &str, reason: &str, appeals: bool) -> bool {
    let mut lines = vec![format!("{phrase} **{}**.", req.guild_name)];
    if let Some(secs) = req.duration_secs {
        lines.push(format!("**Duration** {}", util::format_duration(secs)));
    }
    lines.push(format!("**Reason** {reason}"));
    let embed = CreateEmbed::new()
        .colour(req.action.colour())
        .description(lines.join("\n"));
    let mut message = CreateMessage::new().embed(embed);
    if appeals {
        message = message.components(vec![CreateActionRow::Buttons(vec![
            CreateButton::new(appeal_button_id(req.guild_id))
                .label("Appeal this ban")
                .style(ButtonStyle::Secondary),
        ])]);
    }
    req.target.direct_message(http, message).await.is_ok()
}

/// The standard case card, used for the mod log and `/case view`.
pub fn case_embed(case: &Case, target: Option<&User>) -> CreateEmbed {
    let mut lines = vec![
        format!("**Member** <@{0}> · `{0}`", case.user_id),
        format!("**Moderator** <@{}>", case.moderator_id),
    ];
    if let Some(secs) = case.duration_secs {
        lines.push(format!(
            "**Duration** {} · ends {}",
            util::format_duration(secs as u64),
            ui::timestamp(case.created_at + secs, 'R')
        ));
    }
    lines.push(format!(
        "**Reason** {}",
        case.reason.as_deref().unwrap_or("No reason given")
    ));
    if case.action == "warn" && !case.active {
        lines.push("*This warning has been cleared.*".to_string());
    }

    let mut author = CreateEmbedAuthor::new(format!(
        "{} · Case {}",
        label_for_key(&case.action),
        case.case_id
    ));
    if let Some(user) = target {
        author = author.icon_url(user.face());
    }

    let mut embed = CreateEmbed::new()
        .colour(colour_for_key(&case.action))
        .author(author)
        .description(lines.join("\n"));
    if let Ok(ts) = Timestamp::from_unix_timestamp(case.created_at) {
        embed = embed.timestamp(ts);
    }
    if let Some(user) = target {
        embed = embed.footer(CreateEmbedFooter::new(user.tag()));
    }
    embed
}

pub async fn log_case(http: &Http, config: &GuildConfig, case: &Case, target: Option<&User>) {
    let Some(channel) = config.mod_log_channel else {
        return;
    };
    send_log(http, db::channel_id(channel), case_embed(case, target)).await;
}

/// Posts to a log channel, logging (not failing) if the channel is gone or locked.
pub async fn send_log(http: &Http, channel: ChannelId, embed: CreateEmbed) {
    if let Err(e) = channel
        .send_message(http, CreateMessage::new().embed(embed))
        .await
    {
        warn!("Couldn't post to log channel {channel}: {e}");
    }
}

/// Applies the server's escalation rule, if one matches this many active warnings.
pub async fn escalate(
    http: &Http,
    data: &Data,
    guild_id: GuildId,
    guild_name: &str,
    target: &User,
    bot: &User,
    warnings: i64,
) -> Result<Option<Outcome>, Error> {
    let Some(rule) = cases_db::escalation_for(&data.db, guild_id, warnings).await? else {
        return Ok(None);
    };
    let Some(action) = Action::from_key(&rule.action) else {
        return Ok(None);
    };
    let outcome = execute(
        http,
        data,
        Request {
            guild_id,
            guild_name,
            target,
            moderator: bot,
            action,
            reason: Some(format!("Reached {warnings} warnings")),
            duration_secs: rule.duration_secs.map(|d| d as u64),
            delete_message_days: 0,
        },
    )
    .await?;
    Ok(Some(outcome))
}

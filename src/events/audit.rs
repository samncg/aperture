//! Records moderation done through Discord's own menus (right-click → Ban,
//! Timeout, and so on) as cases, so the mod log has the full picture.

use poise::serenity_prelude as serenity;
use serenity::audit_log::{Action as AuditAction, Change, MemberAction};
use serenity::{AuditLogEntry, GuildId, UserId};

use crate::data::{Data, Error};
use crate::moderation::{self, Action, Record};
use crate::util;

pub async fn entry_created(
    ctx: &serenity::Context,
    data: &Data,
    entry: &AuditLogEntry,
    guild_id: GuildId,
) -> Result<(), Error> {
    // The bot already records its own actions.
    if entry.user_id == ctx.cache.current_user().id {
        return Ok(());
    }
    let Some(target_id) = entry.target_id.map(|id| UserId::new(id.get())) else {
        return Ok(());
    };

    let (action, duration_secs) = match entry.action {
        AuditAction::Member(MemberAction::BanAdd) => (Action::Ban, None),
        AuditAction::Member(MemberAction::BanRemove) => (Action::Unban, None),
        AuditAction::Member(MemberAction::Kick) => (Action::Kick, None),
        AuditAction::Member(MemberAction::Update) => {
            let Some(change) = entry
                .changes
                .iter()
                .flatten()
                .find_map(|change| match change {
                    Change::CommunicationDisabledUntil { old, new } => Some((*old, *new)),
                    _ => None,
                })
            else {
                return Ok(());
            };
            match change {
                (_, Some(until)) if until.unix_timestamp() > util::now() => (
                    Action::Timeout,
                    Some((until.unix_timestamp() - util::now()).max(1) as u64),
                ),
                (Some(_), None) => (Action::Untimeout, None),
                _ => return Ok(()),
            }
        }
        _ => return Ok(()),
    };

    let target = target_id.to_user(ctx).await?;
    let config = data.config(guild_id).await?;
    moderation::record(
        &ctx.http,
        data,
        &config,
        Record {
            guild_id,
            target: &target,
            moderator_id: entry.user_id,
            action,
            reason: entry.reason.as_deref(),
            duration_secs,
        },
    )
    .await?;
    Ok(())
}

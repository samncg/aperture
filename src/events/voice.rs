//! Voice activity points: members earn points for each minute spent talking
//! in voice (not deafened, not in the AFK channel).

use poise::serenity_prelude as serenity;
use serenity::{GuildId, UserId, VoiceState};
use tracing::warn;

use crate::data::{Data, Error};
use crate::levels::{self, VOICE_POINTS_PER_MINUTE};

fn eligible(ctx: &serenity::Context, state: &VoiceState) -> bool {
    let Some(channel) = state.channel_id else {
        return false;
    };
    if state.self_deaf || state.deaf {
        return false;
    }
    if state.member.as_ref().is_some_and(|m| m.user.bot) {
        return false;
    }
    let afk = state.guild_id.and_then(|g| {
        ctx.cache
            .guild(g)
            .and_then(|guild| guild.afk_metadata.as_ref().map(|a| a.afk_channel_id))
    });
    afk != Some(channel)
}

pub async fn state_changed(
    ctx: &serenity::Context,
    data: &Data,
    new: &VoiceState,
) -> Result<(), Error> {
    let Some(guild_id) = new.guild_id else {
        return Ok(());
    };
    if eligible(ctx, new) {
        data.start_voice(guild_id, new.user_id);
        return Ok(());
    }
    let minutes = data.end_voice(guild_id, new.user_id);
    credit(ctx, data, guild_id, new.user_id, minutes).await
}

/// Starts sessions for everyone already in voice when a server loads, so
/// members in a call while the bot restarts keep earning.
pub fn seed(ctx: &serenity::Context, data: &Data, guild: &serenity::Guild) {
    for state in guild.voice_states.values() {
        let mut state = state.clone();
        state.guild_id = Some(guild.id);
        if eligible(ctx, &state) {
            data.start_voice(guild.id, state.user_id);
        }
    }
}

/// Credits minutes spent in voice as points.
pub async fn credit(
    ctx: &serenity::Context,
    data: &Data,
    guild_id: GuildId,
    user_id: UserId,
    minutes: u64,
) -> Result<(), Error> {
    if minutes == 0 || !data.config(guild_id).await?.voice_points {
        return Ok(());
    }
    let user = match ctx.cache.user(user_id).map(|u| u.clone()) {
        Some(user) => user,
        None => user_id.to_user(ctx).await?,
    };
    if user.bot {
        return Ok(());
    }
    levels::award(
        ctx,
        data,
        guild_id,
        &user,
        minutes as i64 * VOICE_POINTS_PER_MINUTE,
        None,
        None,
    )
    .await
}

/// Called every minute: credits everyone still in voice.
pub async fn flush(ctx: &serenity::Context, data: &Data) {
    for (guild_id, user_id, minutes) in data.drain_voice_minutes() {
        if let Err(e) = credit(ctx, data, guild_id, user_id, minutes).await {
            warn!("Couldn't credit voice points to {user_id}: {e}");
        }
    }
}

//! Voice activity points: members earn points for each minute spent talking
//! in voice (not deafened, not in the AFK channel).

use poise::serenity_prelude as serenity;
use serenity::{
    ChannelId, ChannelType, CreateChannel, GuildId, PermissionOverwrite, PermissionOverwriteType,
    Permissions, UserId, VoiceState,
};
use tracing::warn;

use crate::data::{Data, Error};
use crate::db::{self, server};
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
    old: Option<&VoiceState>,
    new: &VoiceState,
) -> Result<(), Error> {
    let Some(guild_id) = new.guild_id else {
        return Ok(());
    };
    temp_voice(ctx, data, guild_id, old, new).await?;
    crate::music::voice_changed(ctx, data, guild_id).await;

    if eligible(ctx, new) {
        data.start_voice(guild_id, new.user_id);
        return Ok(());
    }
    let minutes = data.end_voice(guild_id, new.user_id);
    credit(ctx, data, guild_id, new.user_id, minutes).await
}

/// Members in a voice channel, from the cache.
pub fn occupants(ctx: &serenity::Context, guild_id: GuildId, channel: ChannelId) -> Vec<UserId> {
    ctx.cache
        .guild(guild_id)
        .map(|g| {
            g.voice_states
                .values()
                .filter(|s| s.channel_id == Some(channel))
                .map(|s| s.user_id)
                .collect()
        })
        .unwrap_or_default()
}

/// Temporary voice rooms: joining the hub creates a room; empty rooms are deleted.
async fn temp_voice(
    ctx: &serenity::Context,
    data: &Data,
    guild_id: GuildId,
    old: Option<&VoiceState>,
    new: &VoiceState,
) -> Result<(), Error> {
    // Clean up the room they left, if it's now empty.
    if let Some(left) = old.and_then(|o| o.channel_id)
        && Some(left) != new.channel_id
        && server::temp_voice_owner(&data.db, left).await?.is_some()
        && occupants(ctx, guild_id, left).is_empty()
    {
        let _ = left.delete(&ctx.http).await;
        server::remove_temp_voice(&data.db, left).await?;
    }

    let config = data.config(guild_id).await?;
    let Some(hub) = config.tempvoice_hub.map(db::channel_id) else {
        return Ok(());
    };
    if new.channel_id != Some(hub) {
        return Ok(());
    }
    let name = new
        .member
        .as_ref()
        .map(|m| m.display_name().to_string())
        .unwrap_or_else(|| "Voice".to_string());
    let owner = PermissionOverwrite {
        allow: Permissions::MANAGE_CHANNELS
            | Permissions::MOVE_MEMBERS
            | Permissions::CONNECT
            | Permissions::SPEAK,
        deny: Permissions::empty(),
        kind: PermissionOverwriteType::Member(new.user_id),
    };
    let mut builder = CreateChannel::new(crate::ui::truncate(&format!("{name}'s room"), 90))
        .kind(ChannelType::Voice)
        .permissions(vec![owner]);
    if let Some(category) = config.tempvoice_category.map(db::channel_id) {
        builder = builder.category(category);
    }
    let room = match guild_id.create_channel(&ctx.http, builder).await {
        Ok(room) => room,
        Err(e) => {
            warn!("Couldn't create a temporary voice room in {guild_id}: {e}");
            return Ok(());
        }
    };
    server::add_temp_voice(&data.db, guild_id, room.id, new.user_id).await?;
    if guild_id
        .move_member(&ctx.http, new.user_id, room.id)
        .await
        .is_err()
    {
        let _ = room.id.delete(&ctx.http).await;
        server::remove_temp_voice(&data.db, room.id).await?;
    }
    Ok(())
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

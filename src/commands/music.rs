use std::sync::Arc;

use poise::serenity_prelude::GuildId;
use songbird::Call;
use tokio::sync::Mutex;

use super::guild_id;
use crate::data::{Context, Error};
use crate::error::bail;
use crate::music::{self, TrackInfo, format_length, now_playing_embed};
use crate::paginate::{pages_from_lines, paginate};
use crate::ui;

/// The call in this server, if the bot is connected.
async fn call(ctx: Context<'_>) -> Result<Arc<Mutex<Call>>, Error> {
    let guild_id = guild_id(ctx)?;
    let manager = songbird::get(ctx.serenity_context())
        .await
        .ok_or("voice isn't set up")?;
    manager
        .get(guild_id)
        .ok_or_else(|| crate::error::user_error("Nothing is playing right now."))
}

/// Music controls are for people listening in the same channel.
async fn require_listener(ctx: Context<'_>, guild_id: GuildId) -> Result<(), Error> {
    let mine = music::member_voice_channel(ctx.serenity_context(), guild_id, ctx.author().id);
    let bots = music::bot_channel(ctx.serenity_context(), guild_id).await;
    match (mine, bots) {
        (_, None) => bail!("Nothing is playing right now."),
        (Some(a), Some(b)) if a == b => Ok(()),
        (_, Some(b)) => bail!("Join <#{b}> to control the music."),
    }
}

/// Play a song or playlist from YouTube or Spotify, or search by name
#[poise::command(slash_command, guild_only, category = "Music")]
pub async fn play(
    ctx: Context<'_>,
    #[description = "A YouTube or Spotify link, or what to search for"]
    #[max_length = 500]
    query: String,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let Some(voice) =
        music::member_voice_channel(ctx.serenity_context(), guild_id, ctx.author().id)
    else {
        bail!("Join a voice channel first.");
    };
    if let Some(current) = music::bot_channel(ctx.serenity_context(), guild_id).await
        && current != voice
    {
        bail!("I'm already playing in <#{current}>. Join it to add songs.");
    }
    ctx.defer().await?;

    let tracks = music::resolve(ctx.data(), &query, ctx.author().id).await?;
    let first = tracks[0].info.clone();
    let count = tracks.len();
    let ahead = music::enqueue(
        ctx.serenity_context(),
        ctx.data(),
        guild_id,
        voice,
        ctx.channel_id(),
        tracks,
    )
    .await?;

    let embed = if count > 1 {
        ui::success(format!(
            "Added **{count} tracks** to the queue, starting with {}.",
            first.link()
        ))
    } else if ahead == 0 {
        ui::success(format!("Starting {}.", first.link()))
    } else {
        ui::success(format!(
            "Added {} · {}\n-# Position {} in the queue",
            first.link(),
            format_length(first.duration),
            ahead + 1
        ))
    };
    ui::send(ctx, embed).await
}

/// Skip the current song
#[poise::command(slash_command, guild_only, category = "Music")]
pub async fn skip(ctx: Context<'_>) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    require_listener(ctx, guild_id).await?;
    let call = call(ctx).await?;
    let handler = call.lock().await;
    let Some(current) = handler.queue().current() else {
        bail!("Nothing is playing right now.");
    };
    let info = current.data::<TrackInfo>();
    let _ = handler.queue().skip();
    ui::send(ctx, ui::success(format!("Skipped {}.", info.link()))).await
}

/// Stop the music, clear the queue and leave
#[poise::command(slash_command, guild_only, category = "Music")]
pub async fn stop(ctx: Context<'_>) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    require_listener(ctx, guild_id).await?;
    music::leave(ctx.serenity_context(), ctx.data(), guild_id).await;
    ui::send(ctx, ui::success("Stopped the music and cleared the queue.")).await
}

/// Pause the current song
#[poise::command(slash_command, guild_only, category = "Music")]
pub async fn pause(ctx: Context<'_>) -> Result<(), Error> {
    require_listener(ctx, guild_id(ctx)?).await?;
    let call = call(ctx).await?;
    call.lock().await.queue().pause()?;
    ui::send(ctx, ui::success("Paused. Use `/resume` to carry on.")).await
}

/// Resume a paused song
#[poise::command(slash_command, guild_only, category = "Music")]
pub async fn resume(ctx: Context<'_>) -> Result<(), Error> {
    require_listener(ctx, guild_id(ctx)?).await?;
    let call = call(ctx).await?;
    call.lock().await.queue().resume()?;
    ui::send(ctx, ui::success("Resumed.")).await
}

/// Show what's playing now
#[poise::command(slash_command, guild_only, category = "Music")]
pub async fn nowplaying(ctx: Context<'_>) -> Result<(), Error> {
    let call = call(ctx).await?;
    let current = call.lock().await.queue().current();
    let Some(current) = current else {
        bail!("Nothing is playing right now.");
    };
    let position = current.get_info().await.ok().map(|s| s.position);
    let info = current.data::<TrackInfo>();
    ui::send(ctx, now_playing_embed(&info, position)).await
}

/// See what's coming up
#[poise::command(slash_command, guild_only, category = "Music")]
pub async fn queue(ctx: Context<'_>) -> Result<(), Error> {
    let call = call(ctx).await?;
    let tracks = call.lock().await.queue().current_queue();
    let Some((current, upcoming)) = tracks.split_first() else {
        bail!("The queue is empty. Add something with `/play`.");
    };
    let now = current.data::<TrackInfo>();
    let total: u64 = upcoming
        .iter()
        .filter_map(|t| t.data::<TrackInfo>().duration)
        .map(|d| d.as_secs())
        .sum();
    let header = format!(
        "**Now** {} · {}\n\n**Up next** · {} · {}",
        now.link(),
        format_length(now.duration),
        ui::plural(upcoming.len() as i64, "track"),
        format_length(Some(std::time::Duration::from_secs(total)))
    );
    let lines: Vec<String> = upcoming
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let info = t.data::<TrackInfo>();
            format!(
                "`{:>2}` {} · {}",
                i + 1,
                info.link(),
                format_length(info.duration)
            )
        })
        .collect();
    if lines.is_empty() {
        return ui::send(
            ctx,
            ui::info(format!("{header}\nNothing else queued.")).title("Queue"),
        )
        .await;
    }
    let pages = pages_from_lines(&lines, 10, |text, _, _| {
        ui::info(format!("{header}\n{text}")).title("Queue")
    });
    paginate(ctx, pages, false).await
}

/// Set the volume for everyone (default 60)
#[poise::command(slash_command, guild_only, category = "Music")]
pub async fn volume(
    ctx: Context<'_>,
    #[description = "Volume from 0 to 150"]
    #[min = 0]
    #[max = 150]
    level: u8,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    require_listener(ctx, guild_id).await?;
    let volume = f32::from(level) / 100.0;
    ctx.data().music().set_volume(guild_id, volume);
    let call = call(ctx).await?;
    for track in call.lock().await.queue().current_queue() {
        let _ = track.set_volume(volume);
    }
    ui::send(ctx, ui::success(format!("Volume set to **{level}**."))).await
}

/// Repeat the current song on or off
#[poise::command(slash_command, guild_only, rename = "loop", category = "Music")]
pub async fn loop_track(ctx: Context<'_>) -> Result<(), Error> {
    require_listener(ctx, guild_id(ctx)?).await?;
    let call = call(ctx).await?;
    let current = call.lock().await.queue().current();
    let Some(current) = current else {
        bail!("Nothing is playing right now.");
    };
    let looping = matches!(
        current.get_info().await?.loops,
        songbird::tracks::LoopState::Infinite
    );
    if looping {
        current.disable_loop()?;
        ui::send(ctx, ui::success("Stopped repeating this song.")).await
    } else {
        current.enable_loop()?;
        ui::send(
            ctx,
            ui::success("Repeating this song. Run `/loop` again to stop."),
        )
        .await
    }
}

/// Shuffle the songs that are up next
#[poise::command(slash_command, guild_only, category = "Music")]
pub async fn shuffle(ctx: Context<'_>) -> Result<(), Error> {
    require_listener(ctx, guild_id(ctx)?).await?;
    let call = call(ctx).await?;
    let count = call.lock().await.queue().modify_queue(|queue| {
        if queue.len() > 2 {
            let upcoming = &mut queue.make_contiguous()[1..];
            fastrand::shuffle(upcoming);
        }
        queue.len().saturating_sub(1)
    });
    if count < 2 {
        bail!("There needs to be at least two songs up next to shuffle.");
    }
    ui::send(ctx, ui::success(format!("Shuffled {} songs.", count))).await
}

/// Remove a song from the queue
#[poise::command(slash_command, guild_only, rename = "unqueue", category = "Music")]
pub async fn unqueue(
    ctx: Context<'_>,
    #[description = "Its number in /queue"]
    #[min = 1]
    position: usize,
) -> Result<(), Error> {
    require_listener(ctx, guild_id(ctx)?).await?;
    let call = call(ctx).await?;
    let removed = call.lock().await.queue().dequeue(position);
    let Some(removed) = removed else {
        bail!("There's no song at position {position}.");
    };
    let info = removed.handle().data::<TrackInfo>();
    let _ = removed.stop();
    ui::send(ctx, ui::success(format!("Removed {}.", info.link()))).await
}

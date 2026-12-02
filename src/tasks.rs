//! Background jobs: lifting temporary bans, delivering reminders, ending
//! giveaways and countdowns, and crediting voice activity.

use std::time::Duration;

use poise::serenity_prelude as serenity;
use serenity::{CreateAllowedMentions, CreateMessage, EditMessage, GuildId, MessageId, User};
use tracing::{error, warn};

use crate::components::giveaways;
use crate::data::{Data, Error};
use crate::db::{self, community, moderation as cases_db, utility};
use crate::events::voice;
use crate::moderation::{self, Action, Request};
use crate::{template, ui, util};

const TICK: Duration = Duration::from_secs(15);

/// Starts the scheduler. Runs every 15 seconds; voice points are credited every minute.
pub fn spawn(ctx: serenity::Context, data: Data, bot: User) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(TICK);
        let mut tick: u64 = 0;
        loop {
            interval.tick().await;
            tick += 1;
            if let Err(e) = lift_expired_bans(&ctx, &data, &bot).await {
                error!("Temporary ban check failed: {e:?}");
            }
            if let Err(e) = deliver_reminders(&ctx, &data).await {
                error!("Reminder delivery failed: {e:?}");
            }
            if let Err(e) = end_giveaways(&ctx, &data).await {
                error!("Giveaway check failed: {e:?}");
            }
            if let Err(e) = end_countdowns(&ctx, &data).await {
                error!("Countdown check failed: {e:?}");
            }
            if tick.is_multiple_of(4) {
                voice::flush(&ctx, &data).await;
            }
        }
    });
}

async fn lift_expired_bans(ctx: &serenity::Context, data: &Data, bot: &User) -> Result<(), Error> {
    for (guild_id, user_id) in cases_db::expired_temp_bans(&data.db, util::now()).await? {
        let guild_id = GuildId::new(guild_id as u64);
        let user_id = db::user_id(user_id);

        let target = match user_id.to_user(ctx).await {
            Ok(user) => user,
            Err(e) => {
                warn!("Couldn't look up {user_id} to lift their ban: {e}");
                cases_db::remove_temp_ban(&data.db, guild_id, user_id).await?;
                continue;
            }
        };

        let result = moderation::execute(
            &ctx.http,
            data,
            Request {
                guild_id,
                guild_name: "",
                target: &target,
                moderator: bot,
                action: Action::Unban,
                reason: Some("Temporary ban expired".to_string()),
                duration_secs: None,
                delete_message_days: 0,
            },
        )
        .await;

        if let Err(e) = result {
            // Already unbanned by hand, or the bot lost access: stop retrying either way.
            warn!("Couldn't lift temporary ban for {user_id} in {guild_id}: {e}");
            cases_db::remove_temp_ban(&data.db, guild_id, user_id).await?;
        }
    }
    Ok(())
}

async fn deliver_reminders(ctx: &serenity::Context, data: &Data) -> Result<(), Error> {
    for reminder in utility::take_due_reminders(&data.db, util::now()).await? {
        let user_id = db::user_id(reminder.user_id);
        let embed = ui::info(format!(
            "{}\n\n-# You set this {}",
            reminder.text,
            ui::timestamp(reminder.created_at, 'R')
        ))
        .title("Reminder");

        if !reminder.dm {
            let sent = db::channel_id(reminder.channel_id)
                .send_message(
                    &ctx.http,
                    CreateMessage::new()
                        .content(format!("<@{user_id}>"))
                        .allowed_mentions(CreateAllowedMentions::new().users(vec![user_id]))
                        .embed(embed.clone()),
                )
                .await;
            if sent.is_ok() {
                continue;
            }
        }
        // DM if asked to, or if the channel is gone.
        if let Ok(user) = user_id.to_user(ctx).await
            && let Err(e) = user
                .direct_message(&ctx.http, CreateMessage::new().embed(embed))
                .await
        {
            warn!(
                "Couldn't deliver reminder {} to {user_id}: {e}",
                reminder.reminder_id
            );
        }
    }
    Ok(())
}

async fn end_giveaways(ctx: &serenity::Context, data: &Data) -> Result<(), Error> {
    for giveaway in community::due_giveaways(&data.db, util::now()).await? {
        if let Err(e) = giveaways::finish(&ctx.http, data, &giveaway).await {
            warn!("Couldn't finish giveaway {}: {e}", giveaway.giveaway_id);
        }
    }
    Ok(())
}

async fn end_countdowns(ctx: &serenity::Context, data: &Data) -> Result<(), Error> {
    for countdown in utility::take_due_countdowns(&data.db, util::now()).await? {
        let channel = db::channel_id(countdown.channel_id);
        let message_id = MessageId::new(countdown.message_id.max(1) as u64);
        let _ = channel
            .edit_message(
                &ctx.http,
                message_id,
                EditMessage::new().embed(template::countdown_embed(
                    &countdown.title,
                    countdown.ends_at,
                    true,
                )),
            )
            .await;
        if let Some(text) = &countdown.end_message {
            let mut message = CreateMessage::new().embed(ui::success(text.replace("\\n", "\n")));
            if countdown.message_id != 0 {
                message = message.reference_message((channel, message_id));
            }
            let _ = channel.send_message(&ctx.http, message).await;
        }
    }
    Ok(())
}

//! Background jobs: lifting temporary bans, delivering reminders, ending
//! giveaways and countdowns, and crediting voice activity.

use std::time::Duration;

use poise::serenity_prelude as serenity;
use serenity::{
    CreateAllowedMentions, CreateMessage, EditChannel, EditMessage, GuildId, MessageId, User,
};
use tracing::{error, warn};

use crate::components::giveaways;
use crate::data::{Data, Error};
use crate::db::config::Setting;
use crate::db::{self, community, engagement, moderation as cases_db, server, utility};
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
            if let Err(e) = end_polls(&ctx, &data).await {
                error!("Poll check failed: {e:?}");
            }
            if let Err(e) = post_schedules(&ctx, &data).await {
                error!("Scheduled messages failed: {e:?}");
            }
            if tick.is_multiple_of(4) {
                voice::flush(&ctx, &data).await;
                crate::music::idle_check(&ctx, &data).await;
                if let Err(e) = birthdays(&ctx, &data).await {
                    error!("Birthday check failed: {e:?}");
                }
            }
            // Discord allows two channel renames per 10 minutes.
            if tick % 40 == 1
                && let Err(e) = update_stat_channels(&ctx, &data).await
            {
                error!("Stats channel update failed: {e:?}");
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

async fn end_polls(ctx: &serenity::Context, data: &Data) -> Result<(), Error> {
    for poll in engagement::take_due_polls(&data.db, util::now()).await? {
        if let Err(e) = crate::components::polls::close(&ctx.http, data, &poll).await {
            warn!("Couldn't close poll {}: {e}", poll.poll_id);
        }
    }
    Ok(())
}

async fn post_schedules(ctx: &serenity::Context, data: &Data) -> Result<(), Error> {
    for schedule in server::take_due_schedules(&data.db, util::now()).await? {
        let guild_id = GuildId::new(schedule.guild_id as u64);
        let Some(saved) = utility::get_template(&data.db, guild_id, &schedule.template).await?
        else {
            warn!(
                "Schedule {} points at a deleted message",
                schedule.schedule_id
            );
            continue;
        };
        let (server_name, member_count) = ctx
            .cache
            .guild(guild_id)
            .map(|g| (g.name.clone(), g.member_count))
            .unwrap_or_default();
        let vars = template::Vars {
            user: None,
            server: &server_name,
            member_count,
        };
        if let Err(e) = db::channel_id(schedule.channel_id)
            .send_message(&ctx.http, template::message(&saved, &vars))
            .await
        {
            warn!("Couldn't post schedule {}: {e}", schedule.schedule_id);
        }
    }
    Ok(())
}

/// Once per UTC day per server: announce birthdays, move the birthday role.
async fn birthdays(ctx: &serenity::Context, data: &Data) -> Result<(), Error> {
    let now = util::now();
    let (year, month, day) = util::utc_date(now);
    let today = format!("{year:04}-{month:02}-{day:02}");
    let (_, y_month, y_day) = util::utc_date(now - util::DAY as i64);

    for guild_id in db::config::birthday_guilds(&data.db).await? {
        let guild_id = GuildId::new(guild_id as u64);
        let config = data.config(guild_id).await?;
        if config.birthday_last_date.as_deref() == Some(today.as_str()) {
            continue;
        }
        db::config::set(
            &data.db,
            guild_id,
            Setting::BirthdayLastDate(Some(today.clone())),
        )
        .await?;
        data.invalidate_config(guild_id);

        let role = config.birthday_role.map(db::role_id);
        // Yesterday's birthdays lose the role (Feb 29 birthdays are celebrated on Feb 28 otherwise).
        if let Some(role) = role {
            let mut yesterday =
                engagement::birthdays_on(&data.db, guild_id, y_month, y_day).await?;
            if y_month == 2 && y_day == 28 && !util::is_leap_year(year) {
                yesterday.extend(engagement::birthdays_on(&data.db, guild_id, 2, 29).await?);
            }
            for user in yesterday {
                let _ = ctx
                    .http
                    .remove_member_role(guild_id, db::user_id(user), role, Some("Birthday over"))
                    .await;
            }
        }

        let mut celebrating = engagement::birthdays_on(&data.db, guild_id, month, day).await?;
        if month == 2 && day == 28 && !util::is_leap_year(year) {
            celebrating.extend(engagement::birthdays_on(&data.db, guild_id, 2, 29).await?);
        }
        // Only celebrate people still in the server.
        let mut present = Vec::new();
        for user in celebrating {
            let user_id = db::user_id(user);
            if guild_id.member(ctx, user_id).await.is_ok() {
                present.push(user_id);
            }
        }
        if present.is_empty() {
            continue;
        }
        if let Some(role) = role {
            for user_id in &present {
                let _ = ctx
                    .http
                    .add_member_role(guild_id, *user_id, role, Some("Birthday"))
                    .await;
            }
        }
        if let Some(channel) = config.birthday_channel.map(db::channel_id) {
            let mentions: Vec<String> = present.iter().map(|u| format!("<@{u}>")).collect();
            let text = match mentions.len() {
                1 => format!("Happy birthday, {}!", mentions[0]),
                _ => format!("Happy birthday to {}!", mentions.join(", ")),
            };
            let _ = channel
                .send_message(
                    &ctx.http,
                    CreateMessage::new()
                        .content(text)
                        .allowed_mentions(CreateAllowedMentions::new().users(present.clone()))
                        .embed(
                            ui::success("Wishing you a great day from everyone here.")
                                .title("Happy birthday"),
                        ),
                )
                .await;
        }
    }
    Ok(())
}

async fn update_stat_channels(ctx: &serenity::Context, data: &Data) -> Result<(), Error> {
    for stat in server::stat_channels(&data.db).await? {
        let guild_id = GuildId::new(stat.guild_id as u64);
        let Some(value) = crate::commands::stat_value(ctx, data, guild_id, &stat.kind).await else {
            continue;
        };
        if stat.last_value.as_deref() == Some(value.as_str()) {
            continue;
        }
        let channel = db::channel_id(stat.channel_id);
        let name = stat.label.replace("{value}", &value);
        match channel.edit(&ctx.http, EditChannel::new().name(name)).await {
            Ok(_) => server::set_stat_value(&data.db, channel, &value).await?,
            Err(e) => warn!("Couldn't update stats channel {channel}: {e}"),
        }
    }
    Ok(())
}

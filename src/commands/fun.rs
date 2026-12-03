use poise::serenity_prelude as serenity;
use serenity::{
    AutoArchiveDuration, ChannelType, CreateMessage, CreateThread, EditMessage, GuildChannel,
    MessageId,
};

use super::{autocomplete_duration, guild_id};
use crate::components::polls::{poll_buttons, poll_embed, suggestion_buttons, suggestion_embed};
use crate::data::{Context, Error};
use crate::db::{self, engagement};
use crate::error::{bail, user_error};
use crate::{ui, util};

// --- Counting and word chain ----------------------------------------------

#[derive(Debug, Clone, Copy, poise::ChoiceParameter)]
pub enum GameKind {
    #[name = "Counting"]
    Counting,
    #[name = "Word chain"]
    WordChain,
}

/// Run counting or word chain games in a channel
#[poise::command(
    slash_command,
    guild_only,
    category = "Games",
    default_member_permissions = "MANAGE_CHANNELS",
    subcommands("gamechannel_set", "gamechannel_stop", "gamechannel_list"),
    subcommand_required
)]
pub async fn gamechannel(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Turn a channel into a counting or word chain channel
#[poise::command(slash_command, guild_only, rename = "set")]
async fn gamechannel_set(
    ctx: Context<'_>,
    #[description = "Which game"] game: GameKind,
    #[description = "Channel to use"]
    #[channel_types("Text")]
    channel: GuildChannel,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let (kind, rules) = match game {
        GameKind::Counting => (
            "counting",
            "Count up one number at a time, starting from **1**. Don't count twice in a row.",
        ),
        GameKind::WordChain => (
            "wordchain",
            "Post one word that starts with the last letter of the previous word. No repeats, and don't go twice in a row.",
        ),
    };
    engagement::set_game(&ctx.data().db, guild_id, channel.id, kind).await?;
    ctx.data().invalidate_config(guild_id);
    let _ = channel
        .id
        .send_message(
            ctx,
            CreateMessage::new().embed(ui::info(rules).title(match game {
                GameKind::Counting => "Counting",
                GameKind::WordChain => "Word chain",
            })),
        )
        .await;
    ui::send_private(
        ctx,
        ui::success(format!("<#{}> is ready. {rules}", channel.id)),
    )
    .await
}

/// Stop the game in a channel
#[poise::command(slash_command, guild_only, rename = "stop")]
async fn gamechannel_stop(
    ctx: Context<'_>,
    #[description = "Channel to stop"]
    #[channel_types("Text")]
    channel: GuildChannel,
) -> Result<(), Error> {
    if !engagement::remove_game(&ctx.data().db, channel.id).await? {
        bail!("<#{}> isn't running a game.", channel.id);
    }
    ctx.data().invalidate_config(guild_id(ctx)?);
    ui::send_private(
        ctx,
        ui::success(format!("Stopped the game in <#{}>.", channel.id)),
    )
    .await
}

/// Show game channels and their records
#[poise::command(slash_command, guild_only, rename = "list")]
async fn gamechannel_list(ctx: Context<'_>) -> Result<(), Error> {
    let games = engagement::guild_games(&ctx.data().db, guild_id(ctx)?).await?;
    let text = if games.is_empty() {
        "No game channels yet. Start one with `/gamechannel set`.".to_string()
    } else {
        games
            .iter()
            .map(|g| {
                let name = if g.kind == "counting" {
                    "Counting"
                } else {
                    "Word chain"
                };
                format!(
                    "<#{}> · {name} · now at **{}** · best **{}**",
                    g.channel_id,
                    ui::num(g.count),
                    ui::num(g.high_score.max(g.count))
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    ui::send(ctx, ui::info(text).title("Game channels")).await
}

// --- Birthdays ------------------------------------------------------------

#[derive(Debug, Clone, Copy, poise::ChoiceParameter)]
pub enum Month {
    January,
    February,
    March,
    April,
    May,
    June,
    July,
    August,
    September,
    October,
    November,
    December,
}

fn days_in_month(month: i64) -> i64 {
    match month {
        2 => 29,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days from today (UTC) until the next (month, day).
fn days_until(month: i64, day: i64) -> i64 {
    let now = util::now();
    for offset in 0..=366 {
        let (year, m, d) = util::utc_date(now + offset * util::DAY as i64);
        let (bm, bd) = if month == 2 && day == 29 && !util::is_leap_year(year) {
            (2, 28)
        } else {
            (month, day)
        };
        if m == bm && d == bd {
            return offset;
        }
    }
    366
}

/// Share your birthday and see upcoming ones
#[poise::command(
    slash_command,
    guild_only,
    category = "Community",
    subcommands("birthday_set", "birthday_remove", "birthday_upcoming"),
    subcommand_required
)]
pub async fn birthday(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Save your birthday so the server can celebrate it
#[poise::command(slash_command, guild_only, rename = "set")]
async fn birthday_set(
    ctx: Context<'_>,
    #[description = "Month"] month: Month,
    #[description = "Day of the month"]
    #[min = 1]
    #[max = 31]
    day: i64,
) -> Result<(), Error> {
    let month = month as i64 + 1;
    if day > days_in_month(month) {
        bail!(
            "{} only has {} days.",
            util::MONTHS[month as usize - 1],
            days_in_month(month)
        );
    }
    engagement::set_birthday(&ctx.data().db, guild_id(ctx)?, ctx.author().id, month, day).await?;
    let config = ctx.data().config(guild_id(ctx)?).await?;
    let mut text = format!(
        "Saved your birthday: **{} {day}**.",
        util::MONTHS[month as usize - 1]
    );
    if config.birthday_channel.is_none() {
        text.push_str(" Birthday announcements aren't set up here yet, so ask an admin about `/config birthdays`.");
    }
    ui::send_private(ctx, ui::success(text)).await
}

/// Forget your birthday
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn birthday_remove(ctx: Context<'_>) -> Result<(), Error> {
    if !engagement::remove_birthday(&ctx.data().db, guild_id(ctx)?, ctx.author().id).await? {
        bail!("You haven't saved a birthday here.");
    }
    ui::send_private(ctx, ui::success("Removed your birthday.")).await
}

/// See whose birthday is coming up
#[poise::command(slash_command, guild_only, rename = "upcoming")]
async fn birthday_upcoming(ctx: Context<'_>) -> Result<(), Error> {
    let mut birthdays = engagement::birthdays(&ctx.data().db, guild_id(ctx)?).await?;
    if birthdays.is_empty() {
        return ui::send(
            ctx,
            ui::info("No birthdays saved yet. Add yours with `/birthday set`.").title("Birthdays"),
        )
        .await;
    }
    birthdays.sort_by_key(|(_, m, d)| days_until(*m, *d));
    let lines: Vec<String> = birthdays
        .iter()
        .take(15)
        .map(|(user, month, day)| {
            let when = match days_until(*month, *day) {
                0 => "today".to_string(),
                1 => "tomorrow".to_string(),
                n => format!("in {n} days"),
            };
            format!(
                "<@{user}> · {} {day} · {when}",
                util::MONTHS[*month as usize - 1]
            )
        })
        .collect();
    ui::send(ctx, ui::info(lines.join("\n")).title("Upcoming birthdays")).await
}

// --- Polls ----------------------------------------------------------------

/// Ask a question with up to 10 answers and live results
#[poise::command(slash_command, guild_only, category = "Community")]
pub async fn poll(
    ctx: Context<'_>,
    #[description = "The question"]
    #[max_length = 250]
    question: String,
    #[description = "Answers separated by | e.g. Pizza | Tacos | Sushi"]
    #[max_length = 900]
    options: String,
    #[description = "How long it runs, e.g. 1h or 2d (default 1d)"]
    #[autocomplete = "autocomplete_duration"]
    duration: Option<String>,
) -> Result<(), Error> {
    let options: Vec<String> = options
        .split('|')
        .map(|o| ui::truncate(o.trim(), 75))
        .filter(|o| !o.is_empty())
        .collect();
    if !(2..=10).contains(&options.len()) {
        bail!("A poll needs 2 to 10 answers, separated by `|`.");
    }
    let secs = match duration.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
        Some(d) => util::parse_duration(d)
            .ok_or_else(|| user_error(format!("I couldn't read **{d}** as a duration.")))?,
        None => util::DAY,
    };
    if !(60..=30 * util::DAY).contains(&secs) {
        bail!("Polls can run from 1 minute to 30 days.");
    }

    let guild_id = guild_id(ctx)?;
    let db = &ctx.data().db;
    let id = engagement::create_poll(
        db,
        guild_id,
        ctx.channel_id(),
        ctx.author().id,
        question.trim(),
        &options,
        util::now() + secs as i64,
    )
    .await?;
    let poll = engagement::get_poll(db, id).await?.ok_or("poll vanished")?;
    let counts = vec![0; options.len()];
    let reply = ctx
        .send(
            poise::CreateReply::default()
                .embed(poll_embed(&poll, &counts, false))
                .components(poll_buttons(&poll, false)),
        )
        .await?;
    let message = reply.message().await?;
    engagement::set_poll_message(db, id, message.id).await?;
    Ok(())
}

// --- Suggestions ----------------------------------------------------------

/// Suggest an idea for the server
#[poise::command(slash_command, guild_only, category = "Community")]
pub async fn suggest(
    ctx: Context<'_>,
    #[description = "Your idea"]
    #[max_length = 1500]
    idea: String,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let config = ctx.data().config(guild_id).await?;
    let Some(channel) = config.suggestions_channel.map(db::channel_id) else {
        bail!("Suggestions aren't set up here. Ask an admin about `/config suggestions`.");
    };
    let db = &ctx.data().db;
    let id =
        engagement::create_suggestion(db, guild_id, channel, ctx.author().id, idea.trim()).await?;
    let suggestion = engagement::get_suggestion(db, id)
        .await?
        .ok_or("suggestion vanished")?;
    let Ok(message) = channel
        .send_message(
            ctx,
            CreateMessage::new()
                .embed(suggestion_embed(&suggestion, Some(ctx.author())))
                .components(suggestion_buttons(id, 0, 0, true)),
        )
        .await
    else {
        bail!("I can't post in the suggestions channel. Ask an admin to check my permissions.");
    };
    engagement::set_suggestion_message(db, id, message.id).await?;
    // A thread keeps discussion out of the main channel.
    let _ = channel
        .create_thread_from_message(
            ctx,
            message.id,
            CreateThread::new(ui::truncate(
                &format!("Suggestion {id}: {}", idea.trim()),
                90,
            ))
            .kind(ChannelType::PublicThread)
            .auto_archive_duration(AutoArchiveDuration::OneWeek),
        )
        .await;
    ui::send_private(
        ctx,
        ui::success(format!("Posted your suggestion in <#{channel}>. Thanks!")),
    )
    .await
}

#[derive(Debug, Clone, Copy, poise::ChoiceParameter)]
pub enum Verdict {
    Approved,
    #[name = "Under consideration"]
    Considering,
    Implemented,
    Denied,
}

/// Mark a suggestion as approved, denied or implemented
#[poise::command(
    slash_command,
    guild_only,
    category = "Community",
    default_member_permissions = "MANAGE_GUILD"
)]
pub async fn suggestion(
    ctx: Context<'_>,
    #[description = "Suggestion number"]
    #[min = 1]
    number: i64,
    #[description = "The decision"] status: Verdict,
    #[description = "A note shown on the suggestion"]
    #[max_length = 1000]
    response: Option<String>,
) -> Result<(), Error> {
    let db = &ctx.data().db;
    let guild_id = guild_id(ctx)?;
    let Some(found) = engagement::get_suggestion(db, number)
        .await?
        .filter(|s| s.guild_id == guild_id.get() as i64)
    else {
        bail!("There's no suggestion {number}.");
    };
    let key = match status {
        Verdict::Approved => "approved",
        Verdict::Considering => "considering",
        Verdict::Implemented => "implemented",
        Verdict::Denied => "denied",
    };
    let response = response
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty());
    engagement::set_suggestion_status(db, number, key, response.as_deref()).await?;
    let updated = engagement::get_suggestion(db, number)
        .await?
        .ok_or("suggestion vanished")?;
    let author = db::user_id(found.author_id).to_user(ctx).await.ok();
    let (ups, downs) = engagement::suggestion_votes(db, number).await?;
    let open = key == "considering";
    let _ = db::channel_id(found.channel_id)
        .edit_message(
            ctx,
            MessageId::new(found.message_id.max(1) as u64),
            EditMessage::new()
                .embed(suggestion_embed(&updated, author.as_ref()))
                .components(suggestion_buttons(number, ups, downs, open)),
        )
        .await;

    let (label, _) = crate::components::polls::status_style(key);
    if let Some(author) = &author {
        let mut text = format!(
            "Your suggestion in **{}** was marked **{}**.\n> {}",
            super::guild_name(ctx),
            label.to_lowercase(),
            ui::truncate(&found.text, 200)
        );
        if let Some(response) = &response {
            text.push_str(&format!("\n\n{response}"));
        }
        let _ = author
            .direct_message(ctx, CreateMessage::new().embed(ui::info(text)))
            .await;
    }
    ui::send_private(
        ctx,
        ui::success(format!(
            "Suggestion {number} is now **{}**.",
            label.to_lowercase()
        )),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn month_lengths() {
        assert_eq!(days_in_month(2), 29);
        assert_eq!(days_in_month(4), 30);
        assert_eq!(days_in_month(12), 31);
        assert!(days_until(1, 1) <= 366);
    }
}

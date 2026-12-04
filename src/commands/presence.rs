//! /afk, /sticky and /highlight.

use poise::serenity_prelude as serenity;
use serenity::{AutocompleteChoice, CreateAutocompleteResponse, GuildChannel};

use super::guild_id;
use crate::data::{Context, Error};
use crate::db::presence::{self, MAX_HIGHLIGHTS};
use crate::error::bail;
use crate::events::presence::repost_sticky;
use crate::{ui, util};

// --- AFK ------------------------------------------------------------------------

/// Let people know you're away. It turns off when you next send a message.
#[poise::command(slash_command, guild_only, category = "Utility")]
pub async fn afk(
    ctx: Context<'_>,
    #[description = "Why you're away (shown to people who mention you)"]
    #[max_length = 200]
    reason: Option<String>,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let reason = reason
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty())
        .unwrap_or_else(|| "Away".to_string());
    let since = util::now();
    presence::set_afk(&ctx.data().db, guild_id, ctx.author().id, &reason).await?;
    ctx.data()
        .set_afk(guild_id, ctx.author().id, reason.clone(), since);
    ui::send(
        ctx,
        ui::info(format!(
            "<@{}> is now AFK: {reason}\nAnyone who mentions you will see this. It turns off when you next send a message.",
            ctx.author().id
        )),
    )
    .await
}

// --- Sticky messages --------------------------------------------------------------

/// Keep a message pinned to the bottom of a channel
#[poise::command(
    slash_command,
    guild_only,
    category = "Utility",
    default_member_permissions = "MANAGE_MESSAGES",
    subcommands("sticky_set", "sticky_remove", "sticky_list"),
    subcommand_required
)]
pub async fn sticky(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Set the sticky message for a channel
#[poise::command(slash_command, guild_only, rename = "set")]
async fn sticky_set(
    ctx: Context<'_>,
    #[description = "The text to keep at the bottom. Use \\n for a new line."]
    #[max_length = 2000]
    message: String,
    #[description = "Channel (defaults to this one)"]
    #[channel_types("Text", "News")]
    channel: Option<GuildChannel>,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let channel_id = channel.map_or(ctx.channel_id(), |c| c.id);
    let message = message.trim();
    if message.is_empty() {
        bail!("The sticky message can't be empty.");
    }
    ctx.defer_ephemeral().await?;
    presence::set_sticky(&ctx.data().db, guild_id, channel_id, message).await?;
    ctx.data().set_sticky(channel_id, true);
    if repost_sticky(ctx.serenity_context(), ctx.data(), channel_id)
        .await
        .is_err()
    {
        presence::remove_sticky(&ctx.data().db, guild_id, channel_id).await?;
        ctx.data().set_sticky(channel_id, false);
        bail!(
            "I can't post in <#{channel_id}>. Give me **View Channel**, **Send Messages** and **Embed Links** there."
        );
    }
    ui::send_private(
        ctx,
        ui::success(format!(
            "The sticky message is set in <#{channel_id}>. I'll repost it at the bottom a few seconds after people chat."
        )),
    )
    .await
}

/// Remove a channel's sticky message
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn sticky_remove(
    ctx: Context<'_>,
    #[description = "Channel (defaults to this one)"]
    #[channel_types("Text", "News")]
    channel: Option<GuildChannel>,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let channel_id = channel.map_or(ctx.channel_id(), |c| c.id);
    let Some(removed) = presence::remove_sticky(&ctx.data().db, guild_id, channel_id).await? else {
        bail!("<#{channel_id}> doesn't have a sticky message.");
    };
    ctx.data().set_sticky(channel_id, false);
    if let Some(old) = removed.last_message {
        let old = serenity::MessageId::new(old as u64);
        ctx.data().mark_bot_deleted(old);
        let _ = channel_id.delete_message(ctx, old).await;
    }
    ui::send_private(
        ctx,
        ui::success(format!("Removed the sticky message from <#{channel_id}>.")),
    )
    .await
}

/// List the sticky messages in this server
#[poise::command(slash_command, guild_only, rename = "list")]
async fn sticky_list(ctx: Context<'_>) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let stickies = presence::guild_stickies(&ctx.data().db, guild_id).await?;
    if stickies.is_empty() {
        return ui::send_private(
            ctx,
            ui::info("No sticky messages yet. Add one with `/sticky set`."),
        )
        .await;
    }
    let lines: Vec<String> = stickies
        .iter()
        .map(|s| {
            format!(
                "<#{}> · {}",
                s.channel_id,
                ui::truncate(&s.content.replace("\\n", " "), 80)
            )
        })
        .collect();
    ui::send_private(ctx, ui::info(lines.join("\n")).title("Sticky messages")).await
}

// --- Highlights --------------------------------------------------------------------

/// Get a DM when someone says a word you follow
#[poise::command(
    slash_command,
    guild_only,
    category = "Utility",
    subcommands(
        "highlight_add",
        "highlight_remove",
        "highlight_list",
        "highlight_clear"
    ),
    subcommand_required
)]
pub async fn highlight(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

async fn autocomplete_highlight(ctx: Context<'_>, partial: &str) -> CreateAutocompleteResponse {
    let Some(guild_id) = ctx.guild_id() else {
        return CreateAutocompleteResponse::new();
    };
    let words = presence::user_highlights(&ctx.data().db, guild_id, ctx.author().id)
        .await
        .unwrap_or_default();
    let partial = partial.to_lowercase();
    let choices = words
        .into_iter()
        .filter(|w| w.contains(&partial))
        .take(25)
        .map(|w| AutocompleteChoice::new(w.clone(), w))
        .collect();
    CreateAutocompleteResponse::new().set_choices(choices)
}

/// Follow a word or phrase
#[poise::command(slash_command, guild_only, rename = "add")]
async fn highlight_add(
    ctx: Context<'_>,
    #[description = "Word or short phrase, e.g. your name or a game you play"]
    #[min_length = 2]
    #[max_length = 50]
    word: String,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let db = &ctx.data().db;
    let word = word.trim().to_lowercase();
    if word.chars().filter(|c| c.is_alphanumeric()).count() < 2 {
        bail!("Pick a word with at least two letters or numbers.");
    }
    let existing = presence::user_highlights(db, guild_id, ctx.author().id).await?;
    if existing.len() as i64 >= MAX_HIGHLIGHTS {
        bail!(
            "You follow {MAX_HIGHLIGHTS} words already, the most allowed. Remove one with `/highlight remove`."
        );
    }
    if !presence::add_highlight(db, guild_id, ctx.author().id, &word).await? {
        bail!("You already follow **{word}**.");
    }
    ctx.data().invalidate_highlights(guild_id);
    ui::send_private(
        ctx,
        ui::success(format!(
            "You'll get a DM when someone says **{word}** in a channel you can see, unless you've chatted there in the last 5 minutes.\nMake sure DMs from server members are on."
        )),
    )
    .await
}

/// Stop following a word
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn highlight_remove(
    ctx: Context<'_>,
    #[description = "Word to stop following"]
    #[autocomplete = "autocomplete_highlight"]
    word: String,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let word = word.trim().to_lowercase();
    if !presence::remove_highlight(&ctx.data().db, guild_id, ctx.author().id, &word).await? {
        bail!("You don't follow **{word}**.");
    }
    ctx.data().invalidate_highlights(guild_id);
    ui::send_private(
        ctx,
        ui::success(format!("You no longer follow **{word}**.")),
    )
    .await
}

/// Show the words you follow
#[poise::command(slash_command, guild_only, rename = "list")]
async fn highlight_list(ctx: Context<'_>) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let words = presence::user_highlights(&ctx.data().db, guild_id, ctx.author().id).await?;
    let embed = if words.is_empty() {
        ui::info("You don't follow any words here. Add one with `/highlight add`.")
    } else {
        let list: Vec<String> = words.iter().map(|w| format!("`{w}`")).collect();
        ui::info(list.join(" "))
            .title("Your highlights")
            .footer(ui::footer(format!("{} of {MAX_HIGHLIGHTS}", words.len())))
    };
    ui::send_private(ctx, embed).await
}

/// Stop following every word
#[poise::command(slash_command, guild_only, rename = "clear")]
async fn highlight_clear(ctx: Context<'_>) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let removed = presence::clear_highlights(&ctx.data().db, guild_id, ctx.author().id).await?;
    ctx.data().invalidate_highlights(guild_id);
    let text = if removed == 0 {
        "You didn't follow any words.".to_string()
    } else {
        format!("Cleared {}.", ui::plural(removed as i64, "highlight"))
    };
    ui::send_private(ctx, ui::success(text)).await
}

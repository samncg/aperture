use poise::serenity_prelude as serenity;
use serenity::{AutocompleteChoice, CreateAutocompleteResponse};

use super::{guild_id, save_setting};
use crate::data::{Context, Error, SPAM_MESSAGES, SPAM_WINDOW};
use crate::db::config::{self as config_db, Setting};
use crate::error::bail;
use crate::ui;

/// Automatically remove unwanted messages
#[poise::command(
    slash_command,
    guild_only,
    category = "Automod",
    default_member_permissions = "MANAGE_GUILD",
    subcommands("status", "invites", "links", "spam", "mentions", "block", "unblock"),
    subcommand_required
)]
pub async fn automod(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

fn on_off(enabled: bool) -> &'static str {
    if enabled { "On" } else { "Off" }
}

/// Show which automod rules are on
#[poise::command(slash_command, guild_only)]
async fn status(ctx: Context<'_>) -> Result<(), Error> {
    let config = ctx.data().config(guild_id(ctx)?).await?;

    let spam = if config.automod_spam {
        format!(
            "On · {SPAM_MESSAGES} messages in {}s leads to a 5 minute timeout",
            SPAM_WINDOW.as_secs()
        )
    } else {
        "Off".to_string()
    };
    let mentions = if config.automod_max_mentions > 0 {
        format!("Up to {} per message", config.automod_max_mentions)
    } else {
        "Off".to_string()
    };
    let words = if config.blocked_words.is_empty() {
        "None".to_string()
    } else {
        let list: Vec<String> = config
            .blocked_words
            .iter()
            .map(|w| format!("`{w}`"))
            .collect();
        ui::truncate(&list.join(", "), 1000)
    };

    let mut lines = vec![
        format!("**Invite links** {}", on_off(config.automod_invites)),
        format!("**All links** {}", on_off(config.automod_links)),
        format!("**Spam** {spam}"),
        format!("**Mentions** {mentions}"),
        format!("**Blocked words** {words}"),
    ];
    if config.mod_log_channel.is_none() {
        lines.push(String::new());
        lines.push("Set a mod log with `/config modlog` to see what automod removes.".to_string());
    }

    let embed = ui::info(lines.join("\n"))
        .title("Automod")
        .footer(ui::footer(
            "Members with Manage Messages are never filtered",
        ));
    ui::send_private(ctx, embed).await
}

/// Remove Discord server invites
#[poise::command(slash_command, guild_only)]
async fn invites(
    ctx: Context<'_>,
    #[description = "Turn the invite filter on or off"] enabled: bool,
) -> Result<(), Error> {
    save_setting(ctx, Setting::AutomodInvites(enabled)).await?;
    let text = if enabled {
        "Invite links will be removed."
    } else {
        "Invite links are allowed again."
    };
    ui::send_private(ctx, ui::success(text)).await
}

/// Remove all links
#[poise::command(slash_command, guild_only)]
async fn links(
    ctx: Context<'_>,
    #[description = "Turn the link filter on or off"] enabled: bool,
) -> Result<(), Error> {
    save_setting(ctx, Setting::AutomodLinks(enabled)).await?;
    let text = if enabled {
        "Messages with links will be removed."
    } else {
        "Links are allowed again."
    };
    ui::send_private(ctx, ui::success(text)).await
}

/// Time out members who send messages too quickly
#[poise::command(slash_command, guild_only)]
async fn spam(
    ctx: Context<'_>,
    #[description = "Turn spam protection on or off"] enabled: bool,
) -> Result<(), Error> {
    save_setting(ctx, Setting::AutomodSpam(enabled)).await?;
    let text = if enabled {
        format!(
            "Spam protection is on. Sending {SPAM_MESSAGES} messages within {} seconds earns a 5 minute timeout.",
            SPAM_WINDOW.as_secs()
        )
    } else {
        "Spam protection is off.".to_string()
    };
    ui::send_private(ctx, ui::success(text)).await
}

/// Limit how many people one message can mention
#[poise::command(slash_command, guild_only)]
async fn mentions(
    ctx: Context<'_>,
    #[description = "Most mentions allowed per message. Use 0 to turn off."]
    #[min = 0]
    #[max = 50]
    limit: u8,
) -> Result<(), Error> {
    save_setting(ctx, Setting::AutomodMaxMentions(i64::from(limit))).await?;
    let text = if limit == 0 {
        "The mention limit is off.".to_string()
    } else {
        format!("Messages mentioning more than **{limit}** people or roles will be removed.")
    };
    ui::send_private(ctx, ui::success(text)).await
}

/// Block a word or phrase
#[poise::command(slash_command, guild_only)]
async fn block(
    ctx: Context<'_>,
    #[description = "Word or phrase to block. Single words only match whole words."]
    #[max_length = 100]
    word: String,
) -> Result<(), Error> {
    let word = word.trim().to_lowercase();
    if word.is_empty() {
        bail!("Give me a word or phrase to block.");
    }
    let guild_id = guild_id(ctx)?;
    if !config_db::add_blocked_word(&ctx.data().db, guild_id, &word).await? {
        bail!("`{word}` is already blocked.");
    }
    ctx.data().invalidate_config(guild_id);
    ui::send_private(ctx, ui::success(format!("Blocked `{word}`."))).await
}

async fn autocomplete_blocked(ctx: Context<'_>, partial: &str) -> CreateAutocompleteResponse {
    let partial = partial.to_lowercase();
    let words = match ctx.guild_id() {
        Some(guild_id) => ctx
            .data()
            .config(guild_id)
            .await
            .map(|c| c.blocked_words.clone())
            .unwrap_or_default(),
        None => Vec::new(),
    };
    let choices = words
        .into_iter()
        .filter(|w| w.contains(&partial))
        .take(25)
        .map(AutocompleteChoice::from)
        .collect();
    CreateAutocompleteResponse::new().set_choices(choices)
}

/// Unblock a word or phrase
#[poise::command(slash_command, guild_only)]
async fn unblock(
    ctx: Context<'_>,
    #[description = "Word or phrase to unblock"]
    #[autocomplete = "autocomplete_blocked"]
    word: String,
) -> Result<(), Error> {
    let word = word.trim().to_lowercase();
    let guild_id = guild_id(ctx)?;
    if !config_db::remove_blocked_word(&ctx.data().db, guild_id, &word).await? {
        bail!("`{word}` isn't blocked.");
    }
    ctx.data().invalidate_config(guild_id);
    ui::send_private(ctx, ui::success(format!("Unblocked `{word}`."))).await
}

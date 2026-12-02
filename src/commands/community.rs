use poise::serenity_prelude as serenity;
use serenity::{CreateMessage, GuildChannel, ReactionType, Role};

use super::{ensure_assignable, guild_id, save_setting};
use crate::data::{Context, Error};
use crate::db::config::{DEFAULT_GOODBYE, DEFAULT_WELCOME, Setting};
use crate::db::{self, SqlId};
use crate::error::bail;
use crate::events::members::greeting_embed;
use crate::ui;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Greeting {
    Welcome,
    Goodbye,
}

impl Greeting {
    fn noun(self) -> &'static str {
        match self {
            Self::Welcome => "Welcome",
            Self::Goodbye => "Goodbye",
        }
    }
}

fn server_info(ctx: Context<'_>) -> (String, u64) {
    ctx.guild()
        .map(|g| (g.name.clone(), g.member_count))
        .unwrap_or_default()
}

async fn set_greeting(
    ctx: Context<'_>,
    kind: Greeting,
    channel: GuildChannel,
    message: Option<String>,
) -> Result<(), Error> {
    let message = message
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty());
    let (channel_setting, message_setting) = match kind {
        Greeting::Welcome => (
            Setting::WelcomeChannel(Some(channel.id.sql())),
            Setting::WelcomeMessage(message.clone()),
        ),
        Greeting::Goodbye => (
            Setting::GoodbyeChannel(Some(channel.id.sql())),
            Setting::GoodbyeMessage(message.clone()),
        ),
    };
    save_setting(ctx, channel_setting).await?;
    save_setting(ctx, message_setting).await?;

    let default = match kind {
        Greeting::Welcome => DEFAULT_WELCOME,
        Greeting::Goodbye => DEFAULT_GOODBYE,
    };
    let (server, count) = server_info(ctx);
    let preview = greeting_embed(
        ctx.author(),
        message.as_deref().unwrap_or(default),
        &server,
        count,
    );
    let confirmation = ui::success(format!(
        "{} messages will go to <#{}>. Here's a preview:",
        kind.noun(),
        channel.id
    ));
    ctx.send(
        poise::CreateReply::default()
            .embed(confirmation)
            .embed(preview)
            .ephemeral(true),
    )
    .await?;
    Ok(())
}

async fn test_greeting(ctx: Context<'_>, kind: Greeting) -> Result<(), Error> {
    let config = ctx.data().config(guild_id(ctx)?).await?;
    let (channel, text, default) = match kind {
        Greeting::Welcome => (
            config.welcome_channel,
            &config.welcome_message,
            DEFAULT_WELCOME,
        ),
        Greeting::Goodbye => (
            config.goodbye_channel,
            &config.goodbye_message,
            DEFAULT_GOODBYE,
        ),
    };
    let Some(channel) = channel.map(db::channel_id) else {
        bail!(
            "{} messages are off. Turn them on with `/{} set`.",
            kind.noun(),
            kind.noun().to_lowercase()
        );
    };
    let (server, count) = server_info(ctx);
    let embed = greeting_embed(
        ctx.author(),
        text.as_deref().unwrap_or(default),
        &server,
        count,
    );
    if channel
        .send_message(ctx, CreateMessage::new().embed(embed))
        .await
        .is_err()
    {
        bail!("I can't post in <#{channel}>. Check my permissions there.");
    }
    ui::send_private(
        ctx,
        ui::success(format!("Sent a test message to <#{channel}>.")),
    )
    .await
}

/// Greet new members in a channel
#[poise::command(
    slash_command,
    guild_only,
    category = "Community",
    default_member_permissions = "MANAGE_GUILD",
    subcommands("welcome_set", "welcome_off", "welcome_test"),
    subcommand_required
)]
pub async fn welcome(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Choose the welcome channel and message
#[poise::command(slash_command, guild_only, rename = "set")]
async fn welcome_set(
    ctx: Context<'_>,
    #[description = "Channel for welcome messages"]
    #[channel_types("Text")]
    channel: GuildChannel,
    #[description = "Text with {user} {username} {server} {membercount}. Use \\n for a new line."]
    #[max_length = 1000]
    message: Option<String>,
) -> Result<(), Error> {
    set_greeting(ctx, Greeting::Welcome, channel, message).await
}

/// Stop sending welcome messages
#[poise::command(slash_command, guild_only, rename = "off")]
async fn welcome_off(ctx: Context<'_>) -> Result<(), Error> {
    save_setting(ctx, Setting::WelcomeChannel(None)).await?;
    ui::send_private(ctx, ui::success("Welcome messages are off.")).await
}

/// Send a welcome message for yourself to check how it looks
#[poise::command(slash_command, guild_only, rename = "test")]
async fn welcome_test(ctx: Context<'_>) -> Result<(), Error> {
    test_greeting(ctx, Greeting::Welcome).await
}

/// Say goodbye when members leave
#[poise::command(
    slash_command,
    guild_only,
    category = "Community",
    default_member_permissions = "MANAGE_GUILD",
    subcommands("goodbye_set", "goodbye_off", "goodbye_test"),
    subcommand_required
)]
pub async fn goodbye(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Choose the goodbye channel and message
#[poise::command(slash_command, guild_only, rename = "set")]
async fn goodbye_set(
    ctx: Context<'_>,
    #[description = "Channel for goodbye messages"]
    #[channel_types("Text")]
    channel: GuildChannel,
    #[description = "Text with {user} {username} {server} {membercount}. Use \\n for a new line."]
    #[max_length = 1000]
    message: Option<String>,
) -> Result<(), Error> {
    set_greeting(ctx, Greeting::Goodbye, channel, message).await
}

/// Stop sending goodbye messages
#[poise::command(slash_command, guild_only, rename = "off")]
async fn goodbye_off(ctx: Context<'_>) -> Result<(), Error> {
    save_setting(ctx, Setting::GoodbyeChannel(None)).await?;
    ui::send_private(ctx, ui::success("Goodbye messages are off.")).await
}

/// Send a goodbye message for yourself to check how it looks
#[poise::command(slash_command, guild_only, rename = "test")]
async fn goodbye_test(ctx: Context<'_>) -> Result<(), Error> {
    test_greeting(ctx, Greeting::Goodbye).await
}

/// Give new members a role automatically
#[poise::command(
    slash_command,
    guild_only,
    category = "Community",
    default_member_permissions = "MANAGE_ROLES"
)]
pub async fn autorole(
    ctx: Context<'_>,
    #[description = "Role for new members. Leave empty to turn auto-role off."] role: Option<Role>,
) -> Result<(), Error> {
    if let Some(role) = &role {
        ensure_assignable(ctx, role).await?;
    }
    save_setting(ctx, Setting::Autorole(role.as_ref().map(|r| r.id.sql()))).await?;
    let text = match role {
        Some(role) => format!("New members will get <@&{}>.", role.id),
        None => "Auto-role is off.".to_string(),
    };
    ui::send_private(ctx, ui::success(text)).await
}

/// Highlight popular messages in a starboard channel
#[poise::command(
    slash_command,
    guild_only,
    category = "Community",
    default_member_permissions = "MANAGE_GUILD",
    subcommands("starboard_set", "starboard_off"),
    subcommand_required
)]
pub async fn starboard(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Set up the starboard
#[poise::command(slash_command, guild_only, rename = "set")]
async fn starboard_set(
    ctx: Context<'_>,
    #[description = "Channel where starred messages are posted"]
    #[channel_types("Text")]
    channel: GuildChannel,
    #[description = "Reactions needed (default 3)"]
    #[min = 1]
    #[max = 100]
    threshold: Option<i64>,
    #[description = "Emoji to count (default ⭐)"] emoji: Option<String>,
) -> Result<(), Error> {
    let emoji = emoji
        .map(|e| e.trim().to_string())
        .filter(|e| !e.is_empty())
        .unwrap_or_else(|| "⭐".to_string());
    if emoji.parse::<ReactionType>().is_err() {
        bail!("**{emoji}** isn't an emoji I can use.");
    }
    let threshold = threshold.unwrap_or(3);
    save_setting(ctx, Setting::StarboardChannel(Some(channel.id.sql()))).await?;
    save_setting(ctx, Setting::StarboardThreshold(threshold)).await?;
    save_setting(ctx, Setting::StarboardEmoji(emoji.clone())).await?;
    ui::send_private(
        ctx,
        ui::success(format!(
            "Messages with **{threshold}** {emoji} reactions will be posted to <#{}>.",
            channel.id
        )),
    )
    .await
}

/// Turn the starboard off
#[poise::command(slash_command, guild_only, rename = "off")]
async fn starboard_off(ctx: Context<'_>) -> Result<(), Error> {
    save_setting(ctx, Setting::StarboardChannel(None)).await?;
    ui::send_private(ctx, ui::success("The starboard is off.")).await
}

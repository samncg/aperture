//! A short hello when the bot is added to a server, pointing staff at /setup.

use poise::serenity_prelude as serenity;
use serenity::{
    ChannelType, CreateActionRow, CreateButton, CreateEmbed, CreateMessage, Guild, Permissions,
};
use tracing::{info, warn};

use crate::ui;

pub const GUIDE_URL: &str = "https://ncgg.dev/aperture";
pub const SOURCE_URL: &str = "https://github.com/samncg/aperture";

pub fn welcome_embed() -> CreateEmbed {
    ui::info(
        "Thanks for adding **Aperture**. Here's how to get going:\n\n\
         **1.** Run `/setup` to pick log channels, a welcome channel, auto-role and protection, all from one menu.\n\
         **2.** Run `/help` any time to browse every command by category.\n\
         **3.** Make sure my role sits above the roles I should moderate or hand out (**Server Settings → Roles**).\n\n\
         Staff commands only show up for members with the right permissions.",
    )
    .title("Hi, I'm Aperture")
    .footer(ui::footer("Moderation · protection · tickets · economy · levels · music"))
}

pub fn link_buttons() -> CreateActionRow {
    CreateActionRow::Buttons(vec![
        CreateButton::new_link(GUIDE_URL).label("Guide"),
        CreateButton::new_link(SOURCE_URL).label("Source code"),
    ])
}

/// Posts the welcome in the system channel, or the first channel the bot can talk in.
pub async fn joined_guild(ctx: &serenity::Context, guild: &Guild) {
    info!("Added to {} ({})", guild.name, guild.id);
    let bot_id = ctx.cache.current_user().id;
    let Some(bot) = guild.members.get(&bot_id) else {
        return;
    };
    let needed = Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES | Permissions::EMBED_LINKS;
    let can_post = |channel: &serenity::GuildChannel| {
        channel.kind == ChannelType::Text
            && guild.user_permissions_in(channel, bot).contains(needed)
    };

    let system = guild
        .system_channel_id
        .and_then(|id| guild.channels.get(&id))
        .filter(|c| can_post(c));
    let channel = system.or_else(|| {
        let mut channels: Vec<_> = guild.channels.values().filter(|c| can_post(c)).collect();
        channels.sort_by_key(|c| (c.position, c.id));
        channels.into_iter().next()
    });
    let Some(channel) = channel else {
        return;
    };
    let message = CreateMessage::new()
        .embed(welcome_embed())
        .components(vec![link_buttons()]);
    if let Err(e) = channel.id.send_message(&ctx.http, message).await {
        warn!("Couldn't send the welcome message in {}: {e}", guild.id);
    }
}

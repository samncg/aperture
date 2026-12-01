mod automod;
mod cases;
mod economy;
mod general;
mod levels;
mod moderation;
mod settings;
mod shop;

use poise::serenity_prelude as serenity;
use serenity::{
    AutocompleteChoice, CreateAutocompleteResponse, Guild, GuildId, Role, RoleId, User,
};

use crate::data::{Context, Data, Error};
use crate::db::config::Setting;
use crate::error::{bail, user_error};
use crate::util;

/// The order categories appear in /help.
pub const CATEGORIES: [&str; 8] = [
    "General",
    "Moderation",
    "Cases",
    "Automod",
    "Economy",
    "Shop",
    "Levels",
    "Settings",
];

pub fn all() -> Vec<poise::Command<Data, Error>> {
    vec![
        general::help(),
        general::ping(),
        general::userinfo(),
        general::serverinfo(),
        general::avatar(),
        moderation::warn(),
        moderation::timeout(),
        moderation::untimeout(),
        moderation::kick(),
        moderation::ban(),
        moderation::unban(),
        moderation::purge(),
        moderation::slowmode(),
        moderation::lock(),
        moderation::unlock(),
        cases::case(),
        cases::history(),
        cases::warnings(),
        cases::clearwarnings(),
        automod::automod(),
        economy::balance(),
        economy::daily(),
        economy::work(),
        economy::pay(),
        economy::coinflip(),
        economy::leaderboard(),
        economy::eco(),
        shop::shop(),
        shop::buy(),
        shop::inventory(),
        shop::manageshop(),
        levels::rank(),
        levels::points(),
        levels::levelroles(),
        settings::config(),
        settings::escalation(),
    ]
}

pub fn guild_id(ctx: Context<'_>) -> Result<GuildId, Error> {
    ctx.guild_id()
        .ok_or_else(|| user_error("This command only works inside a server."))
}

pub fn guild_name(ctx: Context<'_>) -> String {
    ctx.guild().map(|g| g.name.clone()).unwrap_or_default()
}

pub fn bot_user(ctx: Context<'_>) -> User {
    User::clone(&ctx.cache().current_user())
}

/// Saves a server setting and refreshes the cached copy.
pub async fn save_setting(ctx: Context<'_>, setting: Setting) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    crate::db::config::set(&ctx.data().db, guild_id, setting).await?;
    ctx.data().invalidate_config(guild_id);
    Ok(())
}

pub fn top_role_position(guild: &Guild, roles: &[RoleId]) -> u16 {
    roles
        .iter()
        .filter_map(|id| guild.roles.get(id))
        .map(|role| role.position)
        .max()
        .unwrap_or(0)
}

/// The position of the bot's highest role.
pub async fn bot_top_position(ctx: Context<'_>) -> Result<u16, Error> {
    let guild_id = guild_id(ctx)?;
    let bot_id = ctx.cache().current_user().id;
    let bot_member = guild_id.member(ctx, bot_id).await?;
    let Some(guild) = ctx.guild() else {
        bail!("I couldn't load this server's details. Try again in a moment.");
    };
    Ok(top_role_position(&guild, &bot_member.roles))
}

/// Makes sure the bot is able to hand out `role`.
pub async fn ensure_assignable(ctx: Context<'_>, role: &Role) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    if role.id == guild_id.everyone_role() {
        bail!("You can't use @everyone here. Pick a regular role.");
    }
    if role.managed {
        bail!(
            "<@&{}> is managed by an integration and can't be given out.",
            role.id
        );
    }
    if role.position >= bot_top_position(ctx).await? {
        bail!(
            "I can't give out <@&{}> because it's above my highest role. Move my role higher in Server Settings → Roles.",
            role.id
        );
    }
    Ok(())
}

/// Suggests common durations, plus whatever the user has typed if it parses.
pub async fn autocomplete_duration(_ctx: Context<'_>, partial: &str) -> CreateAutocompleteResponse {
    const PRESETS: [(&str, &str); 9] = [
        ("5 minutes", "5m"),
        ("10 minutes", "10m"),
        ("30 minutes", "30m"),
        ("1 hour", "1h"),
        ("6 hours", "6h"),
        ("1 day", "1d"),
        ("3 days", "3d"),
        ("1 week", "1w"),
        ("28 days", "28d"),
    ];
    let typed = partial.trim().to_lowercase();
    let mut choices = Vec::new();
    if let Some(secs) = util::parse_duration(&typed) {
        choices.push(AutocompleteChoice::new(
            util::format_duration(secs),
            typed.clone(),
        ));
    }
    for (name, value) in PRESETS {
        let matches = typed.is_empty() || name.contains(&typed) || value.starts_with(&typed);
        if matches && value != typed {
            choices.push(AutocompleteChoice::new(name, value));
        }
    }
    CreateAutocompleteResponse::new().set_choices(choices)
}

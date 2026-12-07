mod automod;
mod cases;
mod community;
mod context;
mod duel;
mod economy;
mod fun;
mod games;
pub(crate) mod general;
mod giveaways;
mod jobs;
mod levels;
mod moderation;
mod music;
mod party;
mod presence;
mod protection;
mod rolepanels;
mod rpg;
mod server;
mod settings;
mod setup;
mod shop;
mod staff;
mod tickets;
mod trade;
mod utility;

pub use server::stat_value;

use poise::serenity_prelude as serenity;
use serenity::{
    AutocompleteChoice, CreateAutocompleteResponse, Guild, GuildId, Role, RoleId, User,
};

use crate::data::{Context, Data, Error};
use crate::db::config::Setting;
use crate::error::{bail, user_error};
use crate::util;

/// The order categories appear in /help.
pub const CATEGORIES: [&str; 15] = [
    "General",
    "Moderation",
    "Cases",
    "Automod",
    "Protection",
    "Economy",
    "Games",
    "RPG",
    "Fun",
    "Shop",
    "Levels",
    "Community",
    "Music",
    "Utility",
    "Settings",
];

pub fn all() -> Vec<poise::Command<Data, Error>> {
    vec![
        // General
        general::help(),
        general::botinfo(),
        general::ping(),
        general::userinfo(),
        general::serverinfo(),
        general::avatar(),
        general::roleinfo(),
        context::userinfo_menu(),
        // Moderation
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
        context::warn_author(),
        context::delete_and_warn(),
        staff::modstats(),
        staff::mass(),
        // Cases
        cases::case(),
        cases::history(),
        cases::warnings(),
        cases::clearwarnings(),
        cases::note(),
        context::history_menu(),
        context::note_menu(),
        // Automod and protection
        automod::automod(),
        protection::raid(),
        protection::verification(),
        protection::altcheck(),
        // Economy and games
        economy::balance(),
        economy::deposit(),
        economy::withdraw(),
        economy::daily(),
        economy::work(),
        economy::pay(),
        economy::leaderboard(),
        economy::eco(),
        jobs::job(),
        trade::trade(),
        games::coinflip(),
        games::dice(),
        games::slots(),
        games::blackjack(),
        duel::duel(),
        fun::gamechannel(),
        // RPG
        rpg::rpg(),
        // Fun
        party::eight_ball(),
        party::rps(),
        party::roll(),
        party::choose(),
        // Shop
        shop::shop(),
        shop::buy(),
        shop::use_item(),
        shop::inventory(),
        shop::manageshop(),
        // Levels
        levels::rank(),
        levels::points(),
        levels::levelroles(),
        // Community
        community::welcome(),
        community::goodbye(),
        community::autorole(),
        community::starboard(),
        rolepanels::rolepanel(),
        giveaways::giveaway(),
        tickets::tickets(),
        tickets::ticket(),
        fun::birthday(),
        fun::poll(),
        fun::suggest(),
        fun::suggestion(),
        // Music
        music::play(),
        music::skip(),
        music::stop(),
        music::pause(),
        music::resume(),
        music::nowplaying(),
        music::queue(),
        music::volume(),
        music::loop_track(),
        music::shuffle(),
        music::unqueue(),
        // Utility
        utility::remind(),
        utility::reminders(),
        utility::announce(),
        utility::message(),
        utility::countdown(),
        presence::afk(),
        presence::highlight(),
        presence::sticky(),
        server::autoresponder(),
        server::schedule(),
        server::tempvoice(),
        server::room(),
        server::serverstats(),
        // Settings
        setup::setup(),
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

#[cfg(test)]
mod tests {
    /// Discord rejects the whole registration if any of these limits is broken,
    /// so check them here instead of finding out at startup.
    #[test]
    fn commands_fit_discord_limits() {
        let commands = super::all();
        let slash: Vec<_> = commands
            .iter()
            .filter(|c| c.slash_action.is_some() || !c.subcommands.is_empty())
            .collect();
        assert!(slash.len() <= 100, "{} slash commands", slash.len());
        let menus = commands
            .iter()
            .filter(|c| c.context_menu_action.is_some())
            .count();
        assert!(menus <= 10, "{menus} context menu commands");

        let check = |name: &str, description: Option<&str>, path: &str| {
            assert!(
                (1..=32).contains(&name.chars().count())
                    && name
                        .chars()
                        .all(|c| c.is_lowercase() || c.is_ascii_digit() || c == '_' || c == '-'),
                "bad name {path}"
            );
            let description = description.unwrap_or_default();
            assert!(
                (1..=100).contains(&description.chars().count()),
                "description of {path} is {} characters",
                description.chars().count()
            );
        };

        for command in slash {
            check(&command.name, command.description.as_deref(), &command.name);
            assert!(command.subcommands.len() <= 25, "/{}", command.name);
            let leaves: Vec<_> = if command.subcommands.is_empty() {
                vec![command]
            } else {
                command.subcommands.iter().collect()
            };
            for leaf in leaves {
                let path = format!("/{} {}", command.name, leaf.name);
                if !command.subcommands.is_empty() {
                    check(&leaf.name, leaf.description.as_deref(), &path);
                }
                assert!(leaf.parameters.len() <= 25, "{path}");
                // Required options must come before optional ones.
                let first_optional = leaf.parameters.iter().position(|p| !p.required);
                if let Some(first) = first_optional {
                    assert!(
                        leaf.parameters[first..].iter().all(|p| !p.required),
                        "{path}: required option after an optional one"
                    );
                }
                for parameter in &leaf.parameters {
                    check(
                        &parameter.name,
                        parameter.description.as_deref(),
                        &format!("{path} {}", parameter.name),
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod export {
    use serde_json::{Value, json};

    /// Writes the command catalogue to `target/commands.js` in the format the website's
    /// command list and demo read (`aperture/commands.js` on ncgg.dev).
    /// Run with `cargo test export_commands -- --ignored`.
    #[test]
    #[ignore]
    fn export_commands() {
        let commands = super::all();
        let mut categories = Vec::new();
        for category in super::CATEGORIES {
            let mut list: Vec<Value> = Vec::new();
            let in_category = commands
                .iter()
                .filter(|c| c.category.as_deref().unwrap_or("General") == category);
            for command in in_category {
                let staff = !command.default_member_permissions.is_empty();
                if command.slash_action.is_none() && command.subcommands.is_empty() {
                    let mut entry = json!({
                        "n": command.context_menu_name.as_deref().unwrap_or_default(),
                        "d": command.description.as_deref().unwrap_or_default(),
                        "menu": 1,
                    });
                    if staff {
                        entry["s"] = json!(1);
                    }
                    list.push(entry);
                    continue;
                }
                let leaves: Vec<(String, &poise::Command<_, _>)> = if command.subcommands.is_empty()
                {
                    vec![(command.name.to_string(), command)]
                } else {
                    command
                        .subcommands
                        .iter()
                        .map(|s| (format!("{} {}", command.name, s.name), s))
                        .collect()
                };
                for (name, leaf) in leaves {
                    let mut entry = json!({
                        "n": name,
                        "d": leaf.description.as_deref().unwrap_or_default(),
                    });
                    // Optional options end in "?".
                    let options: Vec<String> = leaf
                        .parameters
                        .iter()
                        .map(|p| {
                            if p.required {
                                p.name.to_string()
                            } else {
                                format!("{}?", p.name)
                            }
                        })
                        .collect();
                    if !options.is_empty() {
                        entry["o"] = json!(options);
                    }
                    if staff {
                        entry["s"] = json!(1);
                    }
                    list.push(entry);
                }
            }
            categories.push(json!({
                "name": category,
                "blurb": super::general::category_blurb(category),
                "commands": list,
            }));
        }
        let body = serde_json::to_string(&json!({ "categories": categories })).unwrap();
        std::fs::write(
            "target/commands.js",
            format!(
                "/* Generated from the bot's source (cargo test export_commands -- --ignored). */\nwindow.APERTURE = {body};\n"
            ),
        )
        .unwrap();
    }
}

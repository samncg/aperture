use std::time::Duration;

use poise::CreateReply;
use poise::serenity_prelude as serenity;
use serenity::{
    AutocompleteChoice, ComponentInteractionCollector, ComponentInteractionDataKind,
    CreateActionRow, CreateAutocompleteResponse, CreateButton, CreateEmbed, CreateEmbedAuthor,
    CreateInteractionResponse, CreateInteractionResponseMessage, CreateSelectMenu,
    CreateSelectMenuKind, CreateSelectMenuOption, Permissions, PremiumTier, Role, RoleId, User,
};

use super::{CATEGORIES, guild_id};
use crate::data::{Context, Error};
use crate::db;
use crate::error::bail;
use crate::levels::level_for_points;
use crate::live;
use crate::ui;

const HELP_TIMEOUT: Duration = Duration::from_secs(300);

pub(crate) fn category_blurb(category: &str) -> &'static str {
    match category {
        "General" => "Info about members, roles and the server",
        "Moderation" => "Warn, time out, kick, ban and clean up",
        "Cases" => "Look up and manage moderation history",
        "Automod" => "Filter invites, links, spam and words",
        "Protection" => "Raid protection, verification, alt checks, appeals",
        "Economy" => "Earn, bank, trade and send coins",
        "Games" => "Casino games, plus duels with friends: tic-tac-toe, Connect Four and more",
        "RPG" => "A long-term adventure: explore, fight, loot and raid bosses with friends",
        "Fun" => "8-ball, rock paper scissors, dice rolls and picks",
        "Shop" => "Spend coins on roles and usable items",
        "Levels" => "Activity points, rank cards and role rewards",
        "Community" => "Welcomes, roles, tickets, giveaways, polls, birthdays",
        "Music" => "Play songs from YouTube and Spotify in voice",
        "Utility" => "Reminders, AFK, highlights, sticky messages, schedules",
        "Settings" => "Set up the server, logs, currency and escalations",
        _ => "",
    }
}

/// (usage, description) for each command in a category, with subcommands spelled out.
fn commands_in(ctx: Context<'_>, category: &str) -> Vec<(String, String)> {
    let mut commands = Vec::new();
    for command in &ctx.framework().options().commands {
        if command.hide_in_help || command.category.as_deref() != Some(category) {
            continue;
        }
        if command.slash_action.is_none() {
            if let Some(name) = &command.context_menu_name {
                commands.push((
                    format!("Right-click › {name}"),
                    command
                        .description
                        .as_deref()
                        .unwrap_or_default()
                        .to_string(),
                ));
            }
        } else if command.subcommands.is_empty() {
            commands.push((
                format!("/{}", command.name),
                command
                    .description
                    .as_deref()
                    .unwrap_or_default()
                    .to_string(),
            ));
        } else {
            for sub in &command.subcommands {
                commands.push((
                    format!("/{} {}", command.name, sub.name),
                    sub.description.as_deref().unwrap_or_default().to_string(),
                ));
            }
        }
    }
    commands
}

fn overview_embed() -> CreateEmbed {
    let lines: Vec<String> = CATEGORIES
        .iter()
        .map(|c| format!("**{c}** · {}", category_blurb(c)))
        .collect();
    ui::info(format!(
        "Pick a category below to see its commands, or look one up with `/help command:`.\nStaff can set up the server from one menu with `/setup`.\n\n{}",
        lines.join("\n")
    ))
    .title("Aperture · Help")
    .footer(ui::footer(
        "Commands you don't have permission for are hidden in Discord's command list",
    ))
}

fn category_embed(ctx: Context<'_>, category: &str) -> CreateEmbed {
    let lines: Vec<String> = commands_in(ctx, category)
        .into_iter()
        .map(|(usage, description)| format!("`{usage}` · {description}"))
        .collect();
    ui::info(lines.join("\n")).title(category)
}

fn category_menu(id: &str, selected: Option<&str>) -> Vec<CreateActionRow> {
    let options = CATEGORIES
        .iter()
        .map(|c| {
            CreateSelectMenuOption::new(*c, *c)
                .description(category_blurb(c))
                .default_selection(selected == Some(*c))
        })
        .collect();
    vec![CreateActionRow::SelectMenu(
        CreateSelectMenu::new(id, CreateSelectMenuKind::String { options })
            .placeholder("Choose a category"),
    )]
}

/// Every slash command and subcommand: (full name, command).
fn all_commands(ctx: Context<'_>) -> Vec<(String, &poise::Command<crate::data::Data, Error>)> {
    let mut out = Vec::new();
    for command in &ctx.framework().options().commands {
        if command.slash_action.is_none() && command.subcommands.is_empty() {
            continue;
        }
        if command.subcommands.is_empty() {
            out.push((command.name.to_string(), command));
        } else {
            for sub in &command.subcommands {
                out.push((format!("{} {}", command.name, sub.name), sub));
            }
        }
    }
    out
}

async fn autocomplete_command(ctx: Context<'_>, partial: &str) -> CreateAutocompleteResponse {
    let partial = partial.trim().trim_start_matches('/').to_lowercase();
    let choices = all_commands(ctx)
        .into_iter()
        .filter(|(name, _)| name.contains(&partial))
        .take(25)
        .map(|(name, _)| AutocompleteChoice::new(format!("/{name}"), name))
        .collect();
    CreateAutocompleteResponse::new().set_choices(choices)
}

/// Detailed help for one command: what it does, its options and who can use it.
fn command_embed(ctx: Context<'_>, name: &str) -> Option<CreateEmbed> {
    let name = name.trim().trim_start_matches('/').to_lowercase();
    let commands = &ctx.framework().options().commands;
    let (full, command) = all_commands(ctx)
        .into_iter()
        .find(|(full, _)| *full == name)?;
    let parent = commands
        .iter()
        .find(|c| c.name == full.split(' ').next().unwrap_or_default())?;

    let mut text = command
        .description
        .as_deref()
        .unwrap_or("No description.")
        .to_string();
    if !command.parameters.is_empty() {
        let options: Vec<String> = command
            .parameters
            .iter()
            .map(|p| {
                format!(
                    "`{}`{} · {}",
                    p.name,
                    if p.required { "" } else { " *(optional)*" },
                    p.description.as_deref().unwrap_or_default()
                )
            })
            .collect();
        text.push_str(&format!("\n\n**Options**\n{}", options.join("\n")));
    }
    let usage = std::iter::once(format!("/{full}"))
        .chain(
            command
                .parameters
                .iter()
                .filter(|p| p.required)
                .map(|p| format!("{}:", p.name)),
        )
        .collect::<Vec<_>>()
        .join(" ");
    text.push_str(&format!("\n\n**Usage** `{usage}`"));

    let permissions = parent.default_member_permissions;
    let who = if permissions.is_empty() {
        "Everyone".to_string()
    } else {
        format!(
            "Members with **{}**",
            permissions.get_permission_names().join(", ")
        )
    };
    let mut embed = ui::info(text)
        .title(format!("/{full}"))
        .field(
            "Category",
            parent.category.as_deref().unwrap_or("General"),
            true,
        )
        .field("Who can use it", who, true);
    if permissions.contains(Permissions::ADMINISTRATOR) {
        embed = embed.footer(ui::footer(
            "Admins can change who sees it in Server Settings → Integrations",
        ));
    }
    Some(embed)
}

/// Show everything the bot can do
#[poise::command(slash_command, category = "General")]
pub async fn help(
    ctx: Context<'_>,
    #[description = "Look up one command"]
    #[autocomplete = "autocomplete_command"]
    command: Option<String>,
) -> Result<(), Error> {
    if let Some(name) = command {
        let Some(embed) = command_embed(ctx, &name) else {
            bail!(
                "There's no command called `/{}`. Run `/help` to browse them all.",
                name.trim().trim_start_matches('/')
            );
        };
        return ui::send_private(ctx, embed).await;
    }
    let menu_id = format!("{}:help", ctx.id());
    let mut current = overview_embed();
    let handle = ctx
        .send(
            CreateReply::default()
                .embed(current.clone())
                .components(category_menu(&menu_id, None))
                .ephemeral(true),
        )
        .await?;

    while let Some(press) = ComponentInteractionCollector::new(ctx)
        .filter({
            let menu_id = menu_id.clone();
            move |press| press.data.custom_id == menu_id
        })
        .timeout(HELP_TIMEOUT)
        .await
    {
        let ComponentInteractionDataKind::StringSelect { values } = &press.data.kind else {
            continue;
        };
        let Some(category) = values.first() else {
            continue;
        };
        current = category_embed(ctx, category);
        press
            .create_response(
                ctx,
                CreateInteractionResponse::UpdateMessage(
                    CreateInteractionResponseMessage::new()
                        .embed(current.clone())
                        .components(category_menu(&menu_id, Some(category))),
                ),
            )
            .await?;
    }

    let closed = CreateReply::default().embed(current).components(Vec::new());
    live::close(ctx, &handle, closed).await;
    Ok(())
}

/// The permissions the invite link asks for: everything the README's setup
/// steps list.
pub(crate) const INVITE_PERMISSIONS: u64 = 1_134_159_981_782;

/// Show what Aperture is, how it's running and where to find it
#[poise::command(slash_command, category = "General")]
pub async fn botinfo(ctx: Context<'_>) -> Result<(), Error> {
    let bot = ctx.cache().current_user().clone();
    let (servers, members) = {
        let cache = ctx.cache();
        let guilds = cache.guilds();
        let members: u64 = guilds
            .iter()
            .filter_map(|id| cache.guild(*id).map(|g| g.member_count))
            .sum();
        (guilds.len(), members)
    };
    // Counted like /help and the website: each subcommand and menu action is one.
    let commands: usize = ctx
        .framework()
        .options()
        .commands
        .iter()
        .map(|c| c.subcommands.len().max(1))
        .sum();
    let latency = ctx.ping().await;
    let latency = if latency.is_zero() {
        "Settling".to_string()
    } else {
        format!("{} ms", latency.as_millis())
    };
    // Who runs this copy, and whether others can invite it. Optional: the
    // rest of the card works without it.
    let app = ctx.http().get_current_application_info().await.ok();
    let owner = app.as_ref().and_then(|app| match (&app.team, &app.owner) {
        (Some(team), _) => Some(format!("**{}**", team.name)),
        (None, Some(owner)) => Some(format!("<@{}>", owner.id)),
        (None, None) => None,
    });
    let invite = app.as_ref().filter(|app| app.bot_public).map(|app| {
        app.custom_install_url.clone().unwrap_or_else(|| {
            let permissions = app
                .install_params
                .as_ref()
                .map_or(INVITE_PERMISSIONS, |p| p.permissions.bits());
            format!(
                "https://discord.com/oauth2/authorize?client_id={}&scope=bot+applications.commands&permissions={permissions}",
                app.id
            )
        })
    });

    let mut embed = CreateEmbed::new()
        .colour(ui::NEUTRAL)
        .author(CreateEmbedAuthor::new(bot.display_name()).icon_url(bot.face()))
        .thumbnail(bot.face())
        .description(
            "An all-in-one Discord bot: moderation, raid protection, tickets, an economy with \
             games, duels with friends, an RPG, levels, music and community tools. Open source \
             and self-hosted.\n\nRun `/help` to see everything it can do.",
        )
        .field("Version", env!("CARGO_PKG_VERSION"), true)
        .field(
            "Online since",
            ui::timestamp(ctx.data().started_at, 'R'),
            true,
        )
        .field("Latency", latency, true)
        .field("Servers", ui::num(servers as i64), true)
        .field("Members", ui::num(members as i64), true)
        .field("Commands", ui::num(commands as i64), true);
    if let Some(owner) = owner {
        embed = embed.field("Run by", owner, true);
    }
    let embed = embed.footer(ui::footer(format!(
        "Built in Rust with serenity and poise · ID {}",
        bot.id
    )));

    let mut links = vec![
        CreateButton::new_link(env!("CARGO_PKG_HOMEPAGE")).label("Website"),
        CreateButton::new_link(env!("CARGO_PKG_REPOSITORY")).label("Source code"),
    ];
    if let Some(invite) = invite {
        links.push(CreateButton::new_link(invite).label("Invite"));
    }
    ctx.send(
        CreateReply::default()
            .embed(embed)
            .components(vec![CreateActionRow::Buttons(links)]),
    )
    .await?;
    Ok(())
}

/// Check that the bot is responding
#[poise::command(slash_command, category = "General")]
pub async fn ping(ctx: Context<'_>) -> Result<(), Error> {
    let latency = ctx.ping().await;
    let text = if latency.is_zero() {
        "**Pong.** Latency shows up once the connection has settled.".to_string()
    } else {
        format!("**Pong.** Gateway latency {} ms.", latency.as_millis())
    };
    ui::send(ctx, ui::info(text)).await
}

/// Show details about a member
#[poise::command(slash_command, guild_only, category = "General")]
pub async fn userinfo(
    ctx: Context<'_>,
    #[description = "Member to look up"] member: Option<User>,
) -> Result<(), Error> {
    let user = member.as_ref().unwrap_or_else(|| ctx.author());
    let embed = userinfo_embed(ctx, user).await?;
    ui::send(ctx, embed).await
}

/// The member card shared by `/userinfo` and the "User info" right-click action.
pub async fn userinfo_embed(ctx: Context<'_>, user: &User) -> Result<CreateEmbed, Error> {
    let guild_id = guild_id(ctx)?;
    let target = guild_id.member(ctx, user.id).await.ok();
    let row = db::members::get(&ctx.data().db, guild_id, user.id).await?;
    let currency = ctx.data().config(guild_id).await?.currency_name.clone();

    let mut embed = ui::profile(user)
        .thumbnail(user.face())
        .field("User", format!("<@{0}>\n`{0}`", user.id), true)
        .field(
            "Account created",
            ui::timestamp(user.id.created_at().unix_timestamp(), 'R'),
            true,
        );

    embed = match target.as_ref().and_then(|m| m.joined_at) {
        Some(joined) => embed.field("Joined", ui::timestamp(joined.unix_timestamp(), 'R'), true),
        None => embed.field("Joined", "Not in this server", true),
    };

    embed = embed
        .field(
            "Level",
            format!(
                "{} · {} points",
                level_for_points(row.points),
                ui::num(row.points)
            ),
            true,
        )
        .field(
            "Coins",
            format!(
                "{} · {} banked",
                ui::money(row.balance, &currency),
                ui::num(row.bank)
            ),
            true,
        );

    if let Some(target) = &target {
        let mut roles: Vec<(u16, RoleId)> = match ctx.guild() {
            Some(guild) => target
                .roles
                .iter()
                .filter_map(|id| guild.roles.get(id).map(|r| (r.position, *id)))
                .collect(),
            None => Vec::new(),
        };
        roles.sort_by_key(|(position, _)| std::cmp::Reverse(*position));
        let mut text: Vec<String> = roles
            .iter()
            .take(15)
            .map(|(_, id)| format!("<@&{id}>"))
            .collect();
        if roles.len() > 15 {
            text.push(format!("and {} more", roles.len() - 15));
        }
        let text = if text.is_empty() {
            "None".to_string()
        } else {
            text.join(" ")
        };
        embed = embed.field(format!("Roles ({})", roles.len()), text, false);
    }

    if user.bot {
        embed = embed.footer(ui::footer("Bot account"));
    }
    Ok(embed)
}

/// Show details about this server
#[poise::command(slash_command, guild_only, category = "General")]
pub async fn serverinfo(ctx: Context<'_>) -> Result<(), Error> {
    let (name, icon, owner, members, channels, roles, tier, boosts, id) = {
        let Some(guild) = ctx.guild() else {
            bail!("I couldn't load this server's details. Try again in a moment.");
        };
        (
            guild.name.clone(),
            guild.icon_url(),
            guild.owner_id,
            guild.member_count,
            guild.channels.len(),
            guild.roles.len(),
            guild.premium_tier,
            guild.premium_subscription_count.unwrap_or(0),
            guild.id,
        )
    };
    let tier = match tier {
        PremiumTier::Tier1 => 1,
        PremiumTier::Tier2 => 2,
        PremiumTier::Tier3 => 3,
        _ => 0,
    };

    let mut author = CreateEmbedAuthor::new(&name);
    if let Some(icon) = &icon {
        author = author.icon_url(icon);
    }
    let mut embed = CreateEmbed::new()
        .colour(ui::NEUTRAL)
        .author(author)
        .field("Owner", format!("<@{owner}>"), true)
        .field("Members", ui::num(members as i64), true)
        .field(
            "Created",
            ui::timestamp(id.created_at().unix_timestamp(), 'D'),
            true,
        )
        .field("Channels", ui::num(channels as i64), true)
        .field("Roles", ui::num(roles as i64), true)
        .field(
            "Boosts",
            format!("{} · level {tier}", ui::num(boosts as i64)),
            true,
        )
        .footer(ui::footer(format!("ID {id}")));
    if let Some(icon) = icon {
        embed = embed.thumbnail(icon);
    }
    ui::send(ctx, embed).await
}

/// Show a member's avatar in full size
#[poise::command(slash_command, category = "General")]
pub async fn avatar(
    ctx: Context<'_>,
    #[description = "Whose avatar"] member: Option<User>,
) -> Result<(), Error> {
    let user = member.as_ref().unwrap_or_else(|| ctx.author());
    let url = user.face();
    let embed = ui::profile(user)
        .description(format!("[Open original]({url})"))
        .image(url);
    ui::send(ctx, embed).await
}

/// Show details about a role
#[poise::command(slash_command, guild_only, category = "General")]
pub async fn roleinfo(
    ctx: Context<'_>,
    #[description = "Role to look up"] role: Role,
) -> Result<(), Error> {
    let (members, total) = match ctx.guild() {
        Some(guild) => (
            guild
                .members
                .values()
                .filter(|m| m.roles.contains(&role.id))
                .count(),
            guild.member_count,
        ),
        None => (0, 0),
    };
    let colour = role.colour;
    let colour_text = if colour.0 == 0 {
        "Default".to_string()
    } else {
        format!("#{:06X}", colour.0)
    };
    let key_permissions = [
        (Permissions::ADMINISTRATOR, "Administrator"),
        (Permissions::MANAGE_GUILD, "Manage Server"),
        (Permissions::MANAGE_ROLES, "Manage Roles"),
        (Permissions::MANAGE_CHANNELS, "Manage Channels"),
        (Permissions::MANAGE_MESSAGES, "Manage Messages"),
        (Permissions::BAN_MEMBERS, "Ban Members"),
        (Permissions::KICK_MEMBERS, "Kick Members"),
        (Permissions::MODERATE_MEMBERS, "Timeout Members"),
        (Permissions::MENTION_EVERYONE, "Mention Everyone"),
    ];
    let notable: Vec<&str> = key_permissions
        .iter()
        .filter(|(p, _)| role.permissions.contains(*p))
        .map(|(_, name)| *name)
        .collect();

    let mut embed = CreateEmbed::new()
        .colour(if colour.0 == 0 { ui::NEUTRAL } else { colour })
        .title(&role.name)
        .field("Role", format!("<@&{0}>\n`{0}`", role.id), true)
        .field(
            "Created",
            ui::timestamp(role.id.created_at().unix_timestamp(), 'R'),
            true,
        )
        .field("Colour", colour_text, true)
        .field("Position", ui::num(i64::from(role.position)), true)
        .field(
            "Shown separately",
            if role.hoist { "Yes" } else { "No" },
            true,
        )
        .field(
            "Mentionable",
            if role.mentionable { "Yes" } else { "No" },
            true,
        )
        .field(
            "Key permissions",
            if notable.is_empty() {
                "None".to_string()
            } else {
                notable.join(", ")
            },
            false,
        );
    // The member list in the cache is only complete for smaller servers.
    if total > 0 && (ctx.guild().map(|g| g.members.len() as u64).unwrap_or(0)) >= total {
        embed = embed.field("Members", ui::num(members as i64), true);
    }
    if role.managed {
        embed = embed.footer(ui::footer("Managed by an integration"));
    }
    ui::send(ctx, embed).await
}

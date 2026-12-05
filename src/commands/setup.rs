//! /setup: one menu to see what's configured and set up the essentials.

use std::time::Duration;

use poise::CreateReply;
use poise::serenity_prelude as serenity;
use serenity::{
    ButtonStyle, ChannelId, ChannelType, ComponentInteraction, ComponentInteractionCollector,
    ComponentInteractionDataKind, CreateActionRow, CreateButton, CreateEmbed,
    CreateInteractionResponse, CreateInteractionResponseMessage, CreateSelectMenu,
    CreateSelectMenuKind, CreateSelectMenuOption, RoleId,
};

use super::settings::test_log_channel;
use super::{ensure_assignable, guild_id, save_setting};
use crate::data::{Context, Error};
use crate::db::GuildConfig;
use crate::db::config::Setting;
use crate::error::{UserError, user_error};
use crate::events::members::{RAID_LEVELS, raid_level_name, raid_level_summary};
use crate::{live, ui};

const SETUP_TIMEOUT: Duration = Duration::from_secs(600);

/// Everything /setup can change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    ModLog,
    MessageLog,
    MemberLog,
    Welcome,
    Goodbye,
    Autorole,
    Raid,
    Levelups,
    Starboard,
    Suggestions,
    Birthdays,
    Appeals,
}

impl Item {
    const ALL: [Item; 12] = [
        Item::ModLog,
        Item::MessageLog,
        Item::MemberLog,
        Item::Welcome,
        Item::Goodbye,
        Item::Autorole,
        Item::Raid,
        Item::Levelups,
        Item::Starboard,
        Item::Suggestions,
        Item::Birthdays,
        Item::Appeals,
    ];

    fn key(self) -> &'static str {
        match self {
            Item::ModLog => "modlog",
            Item::MessageLog => "messagelog",
            Item::MemberLog => "memberlog",
            Item::Welcome => "welcome",
            Item::Goodbye => "goodbye",
            Item::Autorole => "autorole",
            Item::Raid => "raid",
            Item::Levelups => "levelups",
            Item::Starboard => "starboard",
            Item::Suggestions => "suggestions",
            Item::Birthdays => "birthdays",
            Item::Appeals => "appeals",
        }
    }

    fn from_key(key: &str) -> Option<Item> {
        Item::ALL.into_iter().find(|i| i.key() == key)
    }

    fn label(self) -> &'static str {
        match self {
            Item::ModLog => "Mod log",
            Item::MessageLog => "Message log",
            Item::MemberLog => "Member log",
            Item::Welcome => "Welcome messages",
            Item::Goodbye => "Goodbye messages",
            Item::Autorole => "Auto-role",
            Item::Raid => "Raid protection",
            Item::Levelups => "Level-up channel",
            Item::Starboard => "Starboard",
            Item::Suggestions => "Suggestions",
            Item::Birthdays => "Birthdays",
            Item::Appeals => "Ban appeals",
        }
    }

    fn blurb(self) -> &'static str {
        match self {
            Item::ModLog => "Cases, automod removals and raid alerts",
            Item::MessageLog => "Deleted and edited messages",
            Item::MemberLog => "Joins, leaves, nicknames and roles",
            Item::Welcome => "Greet new members in a channel",
            Item::Goodbye => "Say goodbye when members leave",
            Item::Autorole => "A role every new member gets",
            Item::Raid => "What happens during a join spike",
            Item::Levelups => "Where level-ups are announced",
            Item::Starboard => "Repost messages with enough ⭐",
            Item::Suggestions => "Where /suggest posts ideas",
            Item::Birthdays => "Where birthdays are announced",
            Item::Appeals => "Where banned members' appeals go",
        }
    }

    /// The current value as shown in the checklist, or None when off.
    fn status(self, config: &GuildConfig) -> Option<String> {
        let channel = |c: Option<i64>| c.map(|c| format!("<#{c}>"));
        match self {
            Item::ModLog => channel(config.mod_log_channel),
            Item::MessageLog => channel(config.message_log_channel),
            Item::MemberLog => channel(config.member_log_channel),
            Item::Welcome => channel(config.welcome_channel),
            Item::Goodbye => channel(config.goodbye_channel),
            Item::Autorole => config.autorole.map(|r| format!("<@&{r}>")),
            Item::Raid => {
                (config.raid_level > 0).then(|| raid_level_name(config.raid_level).to_string())
            }
            Item::Levelups => match (config.levelup_messages, config.levelup_channel) {
                (false, _) => None,
                (true, Some(c)) => Some(format!("<#{c}>")),
                (true, None) => Some("where members chat".to_string()),
            },
            Item::Starboard => channel(config.starboard_channel),
            Item::Suggestions => channel(config.suggestions_channel),
            Item::Birthdays => channel(config.birthday_channel),
            Item::Appeals => channel(config.appeals_channel),
        }
    }

    /// Where to go for the options /setup doesn't cover.
    fn more(self) -> &'static str {
        match self {
            Item::Welcome => {
                "Change the text with `/welcome set` and preview it with `/welcome test`."
            }
            Item::Goodbye => "Change the text with `/goodbye set`.",
            Item::Starboard => {
                "Change the emoji or how many reactions it needs with `/starboard set`."
            }
            Item::Birthdays => "Give members a role on their birthday with `/config birthdays`.",
            Item::Levelups => "Write your own level-up message with `/config levelups`.",
            Item::Raid => "Check on a raid or end it early with `/raid status` and `/raid end`.",
            _ => "",
        }
    }

    fn is_log(self) -> bool {
        matches!(
            self,
            Item::ModLog | Item::MessageLog | Item::MemberLog | Item::Appeals
        )
    }
}

fn checklist(config: &GuildConfig) -> String {
    let groups: [(&str, &[Item]); 4] = [
        ("Logs", &[Item::ModLog, Item::MessageLog, Item::MemberLog]),
        (
            "Members",
            &[Item::Welcome, Item::Goodbye, Item::Autorole, Item::Levelups],
        ),
        ("Safety", &[Item::Raid, Item::Appeals]),
        (
            "Community",
            &[Item::Starboard, Item::Suggestions, Item::Birthdays],
        ),
    ];
    groups
        .iter()
        .map(|(title, items)| {
            let lines: Vec<String> = items
                .iter()
                .map(|item| match item.status(config) {
                    Some(value) => format!("✅ **{}** · {value}", item.label()),
                    None => format!("▫️ {} · off", item.label()),
                })
                .collect();
            format!("**{title}**\n{}", lines.join("\n"))
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn dashboard(
    config: &GuildConfig,
    selected: Option<Item>,
    notice: Option<CreateEmbed>,
) -> Vec<CreateEmbed> {
    let done = Item::ALL
        .iter()
        .filter(|i| i.status(config).is_some())
        .count();
    let mut main = ui::info(format!(
        "Pick something below to set it up. Changes save straight away.\n\n{}",
        checklist(config)
    ))
    .title("Server setup")
    .footer(ui::footer(format!(
        "{done} of {} set up · More options in /config, /automod, /verification and /tickets",
        Item::ALL.len()
    )));
    if let Some(item) = selected {
        let more = item.more();
        let mut text = format!("**{}** · {}", item.label(), item.blurb());
        if item == Item::Raid {
            text.push_str(&format!("\n{}", raid_level_summary(config.raid_level)));
        }
        if !more.is_empty() {
            text.push_str(&format!("\n{more}"));
        }
        main = main.field("Editing", text, false);
    }
    let mut embeds = vec![main];
    if let Some(notice) = notice {
        embeds.push(notice);
    }
    embeds
}

fn components(id: &str, config: &GuildConfig, selected: Option<Item>) -> Vec<CreateActionRow> {
    let options = Item::ALL
        .iter()
        .map(|item| {
            CreateSelectMenuOption::new(item.label(), item.key())
                .description(item.blurb())
                .default_selection(selected == Some(*item))
        })
        .collect();
    let mut rows = vec![CreateActionRow::SelectMenu(
        CreateSelectMenu::new(
            format!("{id}:item"),
            CreateSelectMenuKind::String { options },
        )
        .placeholder("What do you want to set up?"),
    )];

    if let Some(item) = selected {
        let picker = match item {
            Item::Autorole => CreateSelectMenu::new(
                format!("{id}:role"),
                CreateSelectMenuKind::Role {
                    default_roles: config.autorole.map(|r| vec![crate::db::role_id(r)]),
                },
            )
            .placeholder("Pick the role new members get"),
            Item::Raid => CreateSelectMenu::new(
                format!("{id}:raid"),
                CreateSelectMenuKind::String {
                    options: RAID_LEVELS
                        .iter()
                        .enumerate()
                        .map(|(level, name)| {
                            CreateSelectMenuOption::new(*name, level.to_string())
                                .description(raid_option_blurb(level as i64))
                                .default_selection(config.raid_level == level as i64)
                        })
                        .collect(),
                },
            )
            .placeholder("Pick a protection level"),
            _ => CreateSelectMenu::new(
                format!("{id}:channel"),
                CreateSelectMenuKind::Channel {
                    channel_types: Some(vec![ChannelType::Text, ChannelType::News]),
                    default_channels: current_channel(item, config).map(|c| vec![c]),
                },
            )
            .placeholder("Pick a channel"),
        };
        rows.push(CreateActionRow::SelectMenu(picker));
    }

    let mut buttons = Vec::new();
    if let Some(item) = selected
        && item.status(config).is_some()
    {
        buttons.push(
            CreateButton::new(format!("{id}:off"))
                .label(format!("Turn off {}", item.label().to_lowercase()))
                .style(ButtonStyle::Secondary),
        );
    }
    buttons.push(
        CreateButton::new(format!("{id}:done"))
            .label("Done")
            .style(ButtonStyle::Primary),
    );
    rows.push(CreateActionRow::Buttons(buttons));
    rows
}

fn raid_option_blurb(level: i64) -> &'static str {
    match level {
        1 => "Alert staff about join spikes",
        2 => "Also kick new accounts during a raid",
        3 => "Also kick everyone who joins during a raid",
        _ => "No raid protection",
    }
}

fn current_channel(item: Item, config: &GuildConfig) -> Option<ChannelId> {
    let id = match item {
        Item::ModLog => config.mod_log_channel,
        Item::MessageLog => config.message_log_channel,
        Item::MemberLog => config.member_log_channel,
        Item::Welcome => config.welcome_channel,
        Item::Goodbye => config.goodbye_channel,
        Item::Levelups => config.levelup_channel,
        Item::Starboard => config.starboard_channel,
        Item::Suggestions => config.suggestions_channel,
        Item::Birthdays => config.birthday_channel,
        Item::Appeals => config.appeals_channel,
        Item::Autorole | Item::Raid => None,
    }?;
    Some(crate::db::channel_id(id))
}

/// Saves a channel for an item. Returns the confirmation text.
async fn set_channel(ctx: Context<'_>, item: Item, channel: ChannelId) -> Result<String, Error> {
    if item.is_log() {
        let purpose = match item {
            Item::ModLog => "Moderation actions and automod removals",
            Item::MessageLog => "Deleted and edited messages",
            Item::MemberLog => "Joins, leaves, nickname and role changes",
            _ => "Ban appeals",
        };
        test_log_channel(ctx, channel, purpose).await?;
    }
    let id = Some(channel.get() as i64);
    let setting = match item {
        Item::ModLog => Setting::ModLog(id),
        Item::MessageLog => Setting::MessageLog(id),
        Item::MemberLog => Setting::MemberLog(id),
        Item::Welcome => Setting::WelcomeChannel(id),
        Item::Goodbye => Setting::GoodbyeChannel(id),
        Item::Levelups => {
            save_setting(ctx, Setting::LevelupMessages(true)).await?;
            Setting::LevelupChannel(id)
        }
        Item::Starboard => Setting::StarboardChannel(id),
        Item::Suggestions => Setting::SuggestionsChannel(id),
        Item::Birthdays => Setting::BirthdayChannel(id),
        Item::Appeals => Setting::AppealsChannel(id),
        Item::Autorole | Item::Raid => return Err(user_error("Pick a channel setting first.")),
    };
    save_setting(ctx, setting).await?;
    Ok(format!("**{}** is now set to <#{channel}>.", item.label()))
}

async fn turn_off(ctx: Context<'_>, item: Item) -> Result<String, Error> {
    let setting = match item {
        Item::ModLog => Setting::ModLog(None),
        Item::MessageLog => Setting::MessageLog(None),
        Item::MemberLog => Setting::MemberLog(None),
        Item::Welcome => Setting::WelcomeChannel(None),
        Item::Goodbye => Setting::GoodbyeChannel(None),
        Item::Autorole => Setting::Autorole(None),
        Item::Raid => Setting::RaidLevel(0),
        Item::Levelups => Setting::LevelupMessages(false),
        Item::Starboard => Setting::StarboardChannel(None),
        Item::Suggestions => Setting::SuggestionsChannel(None),
        Item::Birthdays => Setting::BirthdayChannel(None),
        Item::Appeals => Setting::AppealsChannel(None),
    };
    save_setting(ctx, setting).await?;
    Ok(format!("**{}** is off.", item.label()))
}

async fn set_role(ctx: Context<'_>, role_id: RoleId) -> Result<String, Error> {
    let role = ctx
        .guild()
        .and_then(|g| g.roles.get(&role_id).cloned())
        .ok_or_else(|| user_error("I couldn't find that role. Try again in a moment."))?;
    ensure_assignable(ctx, &role).await?;
    save_setting(ctx, Setting::Autorole(Some(role_id.get() as i64))).await?;
    Ok(format!("New members will get <@&{role_id}>."))
}

/// Turns the result of a change into the notice shown under the dashboard.
fn outcome(result: Result<String, Error>) -> Result<CreateEmbed, Error> {
    match result {
        Ok(text) => Ok(ui::success(text)),
        Err(e) => match e.downcast_ref::<UserError>() {
            Some(user_error) => Ok(ui::error(user_error.0.clone())),
            None => Err(e),
        },
    }
}

async fn update(
    ctx: Context<'_>,
    press: &ComponentInteraction,
    id: &str,
    selected: Option<Item>,
    notice: Option<CreateEmbed>,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let config = ctx.data().config(guild_id).await?;
    press
        .create_response(
            ctx,
            CreateInteractionResponse::UpdateMessage(
                CreateInteractionResponseMessage::new()
                    .embeds(dashboard(&config, selected, notice))
                    .components(components(id, &config, selected)),
            ),
        )
        .await?;
    Ok(())
}

fn reply(embeds: Vec<CreateEmbed>, rows: Vec<CreateActionRow>) -> CreateReply {
    embeds
        .into_iter()
        .fold(CreateReply::default(), |reply, embed| reply.embed(embed))
        .components(rows)
}

/// Set up logs, welcomes, auto-role, protection and more from one menu
#[poise::command(
    slash_command,
    guild_only,
    category = "Settings",
    default_member_permissions = "MANAGE_GUILD"
)]
pub async fn setup(ctx: Context<'_>) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let id = format!("{}:setup", ctx.id());
    let config = ctx.data().config(guild_id).await?;
    let handle = ctx
        .send(
            reply(
                dashboard(&config, None, None),
                components(&id, &config, None),
            )
            .ephemeral(true),
        )
        .await?;

    let mut selected: Option<Item> = None;
    while let Some(press) = ComponentInteractionCollector::new(ctx)
        .filter({
            let id = id.clone();
            move |press| press.data.custom_id.starts_with(&id)
        })
        .timeout(SETUP_TIMEOUT)
        .await
    {
        let action = press
            .data
            .custom_id
            .rsplit(':')
            .next()
            .unwrap_or_default()
            .to_string();
        let notice = match (action.as_str(), &press.data.kind) {
            ("item", ComponentInteractionDataKind::StringSelect { values }) => {
                selected = values.first().and_then(|v| Item::from_key(v));
                None
            }
            ("channel", ComponentInteractionDataKind::ChannelSelect { values }) => {
                match (selected, values.first()) {
                    (Some(item), Some(channel)) => {
                        Some(outcome(set_channel(ctx, item, *channel).await)?)
                    }
                    _ => None,
                }
            }
            ("role", ComponentInteractionDataKind::RoleSelect { values }) => match values.first() {
                Some(role) => Some(outcome(set_role(ctx, *role).await)?),
                None => None,
            },
            ("raid", ComponentInteractionDataKind::StringSelect { values }) => {
                let level = values
                    .first()
                    .and_then(|v| v.parse::<i64>().ok())
                    .unwrap_or(0)
                    .clamp(0, 3);
                save_setting(ctx, Setting::RaidLevel(level)).await?;
                Some(ui::success(format!(
                    "Raid protection is set to **{}**. {}",
                    raid_level_name(level),
                    raid_level_summary(level)
                )))
            }
            ("off", _) => match selected {
                Some(item) => Some(outcome(turn_off(ctx, item).await)?),
                None => None,
            },
            ("done", _) => {
                let config = ctx.data().config(guild_id).await?;
                press
                    .create_response(
                        ctx,
                        CreateInteractionResponse::UpdateMessage(
                            CreateInteractionResponseMessage::new()
                                .embeds(dashboard(&config, None, None))
                                .components(Vec::new()),
                        ),
                    )
                    .await?;
                return Ok(());
            }
            _ => None,
        };
        update(ctx, &press, &id, selected, notice).await?;
    }

    let config = ctx.data().config(guild_id).await?;
    live::close(
        ctx,
        &handle,
        reply(dashboard(&config, None, None), Vec::new()),
    )
    .await;
    Ok(())
}

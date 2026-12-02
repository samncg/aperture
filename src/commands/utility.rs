use poise::serenity_prelude as serenity;
use serenity::{
    AutocompleteChoice, CreateAllowedMentions, CreateAutocompleteResponse, CreateMessage,
    GuildChannel, Role,
};

use super::{autocomplete_duration, guild_id};
use crate::data::{Context, Error};
use crate::db::utility::{self, Template};
use crate::error::{bail, user_error};
use crate::modal::{self, Field, Submission};
use crate::template::{self, PLACEHOLDER_HELP, Vars};
use crate::{ui, util};

/// Most reminders one person can have waiting.
const MAX_REMINDERS: usize = 25;

// --- Reminders ------------------------------------------------------------

/// Get a reminder after some time
#[poise::command(slash_command, category = "Utility")]
pub async fn remind(
    ctx: Context<'_>,
    #[description = "When, e.g. 10m, 2h or 3d"]
    #[autocomplete = "autocomplete_duration"]
    when: String,
    #[description = "What to remind you about"]
    #[max_length = 500]
    what: String,
    #[description = "Send it by DM instead of in this channel"] dm: Option<bool>,
) -> Result<(), Error> {
    let Some(secs) = util::parse_duration(&when) else {
        bail!("I couldn't read **{when}** as a time. Try `10m`, `2h` or `3d`.");
    };
    if secs > 365 * util::DAY {
        bail!("Reminders can be at most a year away.");
    }
    let user_id = ctx.author().id;
    let db = &ctx.data().db;
    if utility::user_reminders(db, user_id).await?.len() >= MAX_REMINDERS {
        bail!("You have {MAX_REMINDERS} reminders waiting. Cancel some with `/reminders cancel`.");
    }
    let due = util::now() + secs as i64;
    let what = what.trim().to_string();
    utility::add_reminder(
        db,
        user_id,
        ctx.channel_id(),
        &what,
        dm.unwrap_or(false),
        due,
    )
    .await?;
    ui::send_private(
        ctx,
        ui::success(format!(
            "I'll remind you {}: {}",
            ui::timestamp(due, 'R'),
            what
        )),
    )
    .await
}

async fn autocomplete_reminder(ctx: Context<'_>, partial: &str) -> CreateAutocompleteResponse {
    let reminders = utility::user_reminders(&ctx.data().db, ctx.author().id)
        .await
        .unwrap_or_default();
    let partial = partial.to_lowercase();
    let choices = reminders
        .into_iter()
        .filter(|r| r.text.to_lowercase().contains(&partial))
        .take(25)
        .map(|r| {
            AutocompleteChoice::new(
                ui::truncate(&format!("{} · {}", r.reminder_id, r.text), 100),
                r.reminder_id,
            )
        })
        .collect();
    CreateAutocompleteResponse::new().set_choices(choices)
}

/// See or cancel your reminders
#[poise::command(
    slash_command,
    category = "Utility",
    subcommands("reminders_list", "reminders_cancel"),
    subcommand_required
)]
pub async fn reminders(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// List your upcoming reminders
#[poise::command(slash_command, rename = "list")]
async fn reminders_list(ctx: Context<'_>) -> Result<(), Error> {
    let reminders = utility::user_reminders(&ctx.data().db, ctx.author().id).await?;
    let text = if reminders.is_empty() {
        "No reminders. Set one with `/remind`.".to_string()
    } else {
        reminders
            .iter()
            .map(|r| {
                format!(
                    "`{}` {} · {}",
                    r.reminder_id,
                    ui::truncate(&r.text, 80),
                    ui::timestamp(r.due_at, 'R')
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    ui::send_private(ctx, ui::info(text).title("Your reminders")).await
}

/// Cancel a reminder
#[poise::command(slash_command, rename = "cancel")]
async fn reminders_cancel(
    ctx: Context<'_>,
    #[description = "Which reminder"]
    #[autocomplete = "autocomplete_reminder"]
    reminder: i64,
) -> Result<(), Error> {
    if !utility::cancel_reminder(&ctx.data().db, ctx.author().id, reminder).await? {
        bail!("You don't have a reminder {reminder}.");
    }
    ui::send_private(ctx, ui::success("Cancelled that reminder.")).await
}

// --- Custom messages ------------------------------------------------------

fn vars(ctx: Context<'_>) -> (String, u64) {
    ctx.guild()
        .map(|g| (g.name.clone(), g.member_count))
        .unwrap_or_default()
}

/// The form for writing a message, optionally prefilled.
fn message_fields(existing: Option<&Template>, plain: bool) -> Vec<Field> {
    let body = Field::paragraph("body", "Message")
        .max(if plain { 2000 } else { 4000 })
        .placeholder("Markdown works: **bold**, *italic*, # headings, - lists, [links](https://…)")
        .value(existing.map(|t| t.body.clone()));
    if plain {
        return vec![body];
    }
    vec![
        Field::short("title", "Title")
            .optional()
            .max(256)
            .value(existing.and_then(|t| t.title.clone())),
        body,
        Field::short("colour", "Colour")
            .optional()
            .max(30)
            .placeholder("#5865F2, blue, green, red…")
            .value(existing.and_then(|t| t.colour.clone())),
        Field::short("image", "Image link")
            .optional()
            .max(500)
            .placeholder("https://…")
            .value(existing.and_then(|t| t.image.clone())),
        Field::short("footer", "Footer")
            .optional()
            .max(200)
            .value(existing.and_then(|t| t.footer.clone())),
    ]
}

fn template_from(form: &Submission, name: &str, plain: bool) -> Result<Template, Error> {
    let template = Template {
        name: name.to_string(),
        title: form.get("title").map(str::to_string),
        body: form.get("body").unwrap_or_default().to_string(),
        colour: form.get("colour").map(str::to_string),
        image: form.get("image").map(str::to_string),
        footer: form.get("footer").map(str::to_string),
        plain,
    };
    template::validate(&template).map_err(user_error)?;
    Ok(template)
}

/// Post an announcement written in a form
#[poise::command(
    slash_command,
    guild_only,
    category = "Utility",
    default_member_permissions = "MANAGE_MESSAGES"
)]
pub async fn announce(
    ctx: Context<'_>,
    #[description = "Channel to post in (defaults to this one)"]
    #[channel_types("Text", "News")]
    channel: Option<GuildChannel>,
    #[description = "Role to ping with the announcement"] ping: Option<Role>,
) -> Result<(), Error> {
    let channel_id = channel.map_or(ctx.channel_id(), |c| c.id);
    let Some(form) =
        modal::ask_from_command(ctx, "Announcement", message_fields(None, false)).await?
    else {
        return Ok(());
    };

    let result = async {
        let template = template_from(&form, "announcement", false)?;
        let (server, member_count) = vars(ctx);
        let vars = Vars {
            user: Some(ctx.author()),
            server: &server,
            member_count,
        };
        let mut message = template::message(&template, &vars);
        if let Some(role) = &ping {
            if role.id == guild_id(ctx)?.everyone_role() {
                message = message
                    .content("@everyone")
                    .allowed_mentions(CreateAllowedMentions::new().everyone(true));
            } else {
                message = message
                    .content(format!("<@&{}>", role.id))
                    .allowed_mentions(CreateAllowedMentions::new().roles(vec![role.id]));
            }
        }
        if channel_id.send_message(ctx, message).await.is_err() {
            bail!("I can't post in <#{channel_id}>. Check my permissions there.");
        }
        Ok(())
    }
    .await;

    match result {
        Ok(()) => {
            form.reply(
                ctx.http(),
                ui::success(format!("Posted in <#{channel_id}>.")),
                true,
            )
            .await?
        }
        Err(e) => modal::reply_error(ctx.serenity_context(), &form, e).await,
    }
    Ok(())
}

async fn autocomplete_template(ctx: Context<'_>, partial: &str) -> CreateAutocompleteResponse {
    let templates = match ctx.guild_id() {
        Some(guild_id) => utility::list_templates(&ctx.data().db, guild_id)
            .await
            .unwrap_or_default(),
        None => Vec::new(),
    };
    let partial = partial.to_lowercase();
    let choices = templates
        .into_iter()
        .filter(|t| t.name.to_lowercase().contains(&partial))
        .take(25)
        .map(|t| AutocompleteChoice::from(t.name))
        .collect();
    CreateAutocompleteResponse::new().set_choices(choices)
}

async fn load_template(ctx: Context<'_>, name: &str) -> Result<Template, Error> {
    utility::get_template(&ctx.data().db, guild_id(ctx)?, name)
        .await?
        .ok_or_else(|| {
            user_error(format!(
                "There's no saved message called **{}**.",
                name.trim()
            ))
        })
}

/// Save, edit and send custom messages
#[poise::command(
    slash_command,
    guild_only,
    category = "Utility",
    default_member_permissions = "MANAGE_MESSAGES",
    subcommands(
        "message_create",
        "message_edit",
        "message_send",
        "message_preview",
        "message_list",
        "message_delete"
    ),
    subcommand_required
)]
pub async fn message(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

async fn save_from_form(
    ctx: Context<'_>,
    name: &str,
    plain: bool,
    existing: Option<&Template>,
) -> Result<(), Error> {
    let title = if existing.is_some() {
        format!("Edit {name}")
    } else {
        format!("New message: {name}")
    };
    let Some(form) = modal::ask_from_command(ctx, &title, message_fields(existing, plain)).await?
    else {
        return Ok(());
    };
    let result = async {
        let template = template_from(&form, name, plain)?;
        utility::save_template(&ctx.data().db, guild_id(ctx)?, &template).await?;
        Ok::<_, Error>(template)
    }
    .await;
    match result {
        Ok(template) => {
            let (server, member_count) = vars(ctx);
            let vars = Vars {
                user: Some(ctx.author()),
                server: &server,
                member_count,
            };
            let confirmation = ui::success(format!(
                "Saved **{name}**. Post it with `/message send`. Placeholders: {PLACEHOLDER_HELP}"
            ));
            let mut response = serenity::CreateInteractionResponseMessage::new()
                .embed(confirmation)
                .ephemeral(true);
            if template.plain {
                response = response.content(template::render(&template.body, &vars));
            } else {
                response = response.embed(template::embed(&template, &vars));
            }
            form.interaction
                .create_response(
                    ctx.http(),
                    serenity::CreateInteractionResponse::Message(response),
                )
                .await?;
        }
        Err(e) => modal::reply_error(ctx.serenity_context(), &form, e).await,
    }
    Ok(())
}

/// Write a new message to reuse later
#[poise::command(slash_command, guild_only, rename = "create")]
async fn message_create(
    ctx: Context<'_>,
    #[description = "Name to save it under"]
    #[max_length = 50]
    name: String,
    #[description = "Send as plain text instead of an embed"] plain: Option<bool>,
) -> Result<(), Error> {
    let name = name.trim().to_string();
    if name.is_empty() {
        bail!("Give the message a name.");
    }
    if utility::get_template(&ctx.data().db, guild_id(ctx)?, &name)
        .await?
        .is_some()
    {
        bail!("There's already a message called **{name}**. Change it with `/message edit`.");
    }
    save_from_form(ctx, &name, plain.unwrap_or(false), None).await
}

/// Change a saved message
#[poise::command(slash_command, guild_only, rename = "edit")]
async fn message_edit(
    ctx: Context<'_>,
    #[description = "Which message"]
    #[autocomplete = "autocomplete_template"]
    name: String,
) -> Result<(), Error> {
    let template = load_template(ctx, &name).await?;
    save_from_form(ctx, &template.name, template.plain, Some(&template)).await
}

/// Post a saved message
#[poise::command(slash_command, guild_only, rename = "send")]
async fn message_send(
    ctx: Context<'_>,
    #[description = "Which message"]
    #[autocomplete = "autocomplete_template"]
    name: String,
    #[description = "Channel to post in (defaults to this one)"]
    #[channel_types("Text", "News")]
    channel: Option<GuildChannel>,
) -> Result<(), Error> {
    let template = load_template(ctx, &name).await?;
    let channel_id = channel.map_or(ctx.channel_id(), |c| c.id);
    let (server, member_count) = vars(ctx);
    let vars = Vars {
        user: Some(ctx.author()),
        server: &server,
        member_count,
    };
    if channel_id
        .send_message(ctx, template::message(&template, &vars))
        .await
        .is_err()
    {
        bail!("I can't post in <#{channel_id}>. Check my permissions there.");
    }
    ui::send_private(
        ctx,
        ui::success(format!("Posted **{}** in <#{channel_id}>.", template.name)),
    )
    .await
}

/// See a saved message without posting it
#[poise::command(slash_command, guild_only, rename = "preview")]
async fn message_preview(
    ctx: Context<'_>,
    #[description = "Which message"]
    #[autocomplete = "autocomplete_template"]
    name: String,
) -> Result<(), Error> {
    let template = load_template(ctx, &name).await?;
    let (server, member_count) = vars(ctx);
    let vars = Vars {
        user: Some(ctx.author()),
        server: &server,
        member_count,
    };
    let reply = if template.plain {
        poise::CreateReply::default().content(template::render(&template.body, &vars))
    } else {
        poise::CreateReply::default().embed(template::embed(&template, &vars))
    };
    ctx.send(reply.ephemeral(true)).await?;
    Ok(())
}

/// List saved messages
#[poise::command(slash_command, guild_only, rename = "list")]
async fn message_list(ctx: Context<'_>) -> Result<(), Error> {
    let templates = utility::list_templates(&ctx.data().db, guild_id(ctx)?).await?;
    let text = if templates.is_empty() {
        "No saved messages yet. Write one with `/message create`.".to_string()
    } else {
        templates
            .iter()
            .map(|t| {
                let kind = if t.plain { "text" } else { "embed" };
                let label = t.title.as_deref().unwrap_or(&t.body);
                format!("**{}** · {kind} · {}", t.name, ui::truncate(label, 60))
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    ui::send_private(ctx, ui::info(text).title("Saved messages")).await
}

/// Delete a saved message
#[poise::command(slash_command, guild_only, rename = "delete")]
async fn message_delete(
    ctx: Context<'_>,
    #[description = "Which message"]
    #[autocomplete = "autocomplete_template"]
    name: String,
) -> Result<(), Error> {
    if !utility::delete_template(&ctx.data().db, guild_id(ctx)?, &name).await? {
        bail!("There's no saved message called **{}**.", name.trim());
    }
    ui::send_private(ctx, ui::success(format!("Deleted **{}**.", name.trim()))).await
}

// --- Countdowns -----------------------------------------------------------

/// Post a live countdown to a moment
#[poise::command(
    slash_command,
    guild_only,
    category = "Utility",
    default_member_permissions = "MANAGE_MESSAGES"
)]
pub async fn countdown(
    ctx: Context<'_>,
    #[description = "What it's counting down to"]
    #[max_length = 200]
    title: String,
    #[description = "A duration like 3d 4h, or a UTC date like 2026-12-31 23:59"] until: String,
    #[description = "Channel to post in (defaults to this one)"]
    #[channel_types("Text", "News")]
    channel: Option<GuildChannel>,
    #[description = "Message posted when it reaches zero"]
    #[max_length = 1000]
    end_message: Option<String>,
) -> Result<(), Error> {
    let now = util::now();
    let ends_at = match util::parse_duration(&until) {
        Some(secs) => now + secs as i64,
        None => util::parse_utc_datetime(&until).ok_or_else(|| {
            user_error(format!(
                "I couldn't read **{until}**. Use a duration like `3d 4h` or a UTC date like `2026-12-31 23:59`."
            ))
        })?,
    };
    if ends_at <= now {
        bail!("That time has already passed.");
    }
    if ends_at - now > 2 * 365 * util::DAY as i64 {
        bail!("Countdowns can be at most two years long.");
    }

    let guild_id = guild_id(ctx)?;
    let channel_id = channel.map_or(ctx.channel_id(), |c| c.id);
    let title = title.trim().to_string();
    let end_message = end_message
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty());
    let db = &ctx.data().db;
    let Ok(message) = channel_id
        .send_message(
            ctx,
            CreateMessage::new().embed(template::countdown_embed(&title, ends_at, false)),
        )
        .await
    else {
        bail!("I can't post in <#{channel_id}>. Check my permissions there.");
    };
    let id = utility::create_countdown(
        db,
        guild_id,
        channel_id,
        &title,
        end_message.as_deref(),
        ends_at,
    )
    .await?;
    utility::set_countdown_message(db, id, message.id).await?;
    ui::send_private(
        ctx,
        ui::success(format!(
            "Countdown posted in <#{channel_id}>. It ends {}.",
            ui::timestamp(ends_at, 'R')
        )),
    )
    .await
}

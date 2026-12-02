use poise::serenity_prelude as serenity;
use serenity::{
    AutocompleteChoice, CreateAutocompleteResponse, CreateMessage, EditMessage, GuildChannel,
    MessageId, ReactionType, Role,
};

use super::{ensure_assignable, guild_id};
use crate::components::rolepanels::{MAX_ROLES, panel_buttons, panel_embed};
use crate::data::{Context, Error};
use crate::db::{self, community};
use crate::error::bail;
use crate::ui;

async fn autocomplete_panel(ctx: Context<'_>, partial: &str) -> CreateAutocompleteResponse {
    let panels = match ctx.guild_id() {
        Some(guild_id) => community::list_panels(&ctx.data().db, guild_id)
            .await
            .unwrap_or_default(),
        None => Vec::new(),
    };
    let partial = partial.to_lowercase();
    let choices = panels
        .into_iter()
        .filter(|p| p.title.to_lowercase().contains(&partial) || p.panel_id.to_string() == partial)
        .take(25)
        .map(|p| AutocompleteChoice::new(format!("{} · {}", p.panel_id, p.title), p.panel_id))
        .collect();
    CreateAutocompleteResponse::new().set_choices(choices)
}

/// Re-renders a panel's message after its roles change.
async fn refresh(ctx: Context<'_>, panel_id: i64) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let Some(panel) = community::get_panel(&ctx.data().db, guild_id, panel_id).await? else {
        bail!("There's no panel {panel_id}.");
    };
    let roles = community::panel_roles(&ctx.data().db, panel_id).await?;
    let edited = db::channel_id(panel.channel_id)
        .edit_message(
            ctx,
            MessageId::new(panel.message_id.max(1) as u64),
            EditMessage::new()
                .embed(panel_embed(&panel, &roles))
                .components(panel_buttons(&panel, &roles)),
        )
        .await;
    if edited.is_err() {
        bail!(
            "I couldn't update the panel message. If it was deleted, remove this panel with `/rolepanel delete` and make a new one."
        );
    }
    Ok(())
}

/// Let members pick their own roles with buttons
#[poise::command(
    slash_command,
    guild_only,
    category = "Community",
    default_member_permissions = "MANAGE_ROLES",
    subcommands(
        "panel_create",
        "panel_add",
        "panel_remove",
        "panel_delete",
        "panel_list"
    ),
    subcommand_required
)]
pub async fn rolepanel(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Post a new, empty role panel
#[poise::command(slash_command, guild_only, rename = "create")]
async fn panel_create(
    ctx: Context<'_>,
    #[description = "Channel to post the panel in"]
    #[channel_types("Text", "News")]
    channel: GuildChannel,
    #[description = "Panel title, e.g. Pick your colour"]
    #[max_length = 100]
    title: String,
    #[description = "Text shown under the title"]
    #[max_length = 1000]
    description: Option<String>,
    #[description = "Only allow one role from this panel at a time"] exclusive: Option<bool>,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let description = description
        .map(|d| d.trim().replace("\\n", "\n"))
        .filter(|d| !d.is_empty());
    let exclusive = exclusive.unwrap_or(false);
    let db = &ctx.data().db;
    let panel_id = community::create_panel(
        db,
        guild_id,
        channel.id,
        title.trim(),
        description.as_deref(),
        exclusive,
    )
    .await?;
    let panel = community::get_panel(db, guild_id, panel_id)
        .await?
        .ok_or("panel vanished after creation")?;

    let posted = channel
        .id
        .send_message(ctx, CreateMessage::new().embed(panel_embed(&panel, &[])))
        .await;
    let message = match posted {
        Ok(message) => message,
        Err(_) => {
            community::delete_panel(db, panel_id).await?;
            bail!(
                "I can't post in <#{}>. Check my permissions there.",
                channel.id
            );
        }
    };
    community::set_panel_message(db, panel_id, message.id).await?;
    ui::send_private(
        ctx,
        ui::success(format!(
            "Created panel **{panel_id}** in <#{}>. Add roles with `/rolepanel add`.",
            channel.id
        )),
    )
    .await
}

/// Add a role button to a panel
#[poise::command(slash_command, guild_only, rename = "add")]
async fn panel_add(
    ctx: Context<'_>,
    #[description = "Which panel"]
    #[autocomplete = "autocomplete_panel"]
    panel: i64,
    #[description = "Role the button gives"] role: Role,
    #[description = "Button text (defaults to the role name)"]
    #[max_length = 80]
    label: Option<String>,
    #[description = "Emoji shown on the button"] emoji: Option<String>,
) -> Result<(), Error> {
    ensure_assignable(ctx, &role).await?;
    let guild_id = guild_id(ctx)?;
    let db = &ctx.data().db;
    if community::get_panel(db, guild_id, panel).await?.is_none() {
        bail!("There's no panel {panel}.");
    }
    let roles = community::panel_roles(db, panel).await?;
    let already = roles.iter().any(|r| db::role_id(r.role_id) == role.id);
    if !already && roles.len() >= MAX_ROLES {
        bail!("A panel can hold at most {MAX_ROLES} roles.");
    }
    let emoji = emoji
        .map(|e| e.trim().to_string())
        .filter(|e| !e.is_empty());
    if let Some(emoji) = &emoji
        && emoji.parse::<ReactionType>().is_err()
    {
        bail!("**{emoji}** isn't an emoji I can use.");
    }
    let label = label
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| role.name.clone());

    community::add_panel_role(db, panel, role.id, &label, emoji.as_deref()).await?;
    refresh(ctx, panel).await?;
    ui::send_private(
        ctx,
        ui::success(format!("Added <@&{}> to panel {panel}.", role.id)),
    )
    .await
}

/// Remove a role button from a panel
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn panel_remove(
    ctx: Context<'_>,
    #[description = "Which panel"]
    #[autocomplete = "autocomplete_panel"]
    panel: i64,
    #[description = "Role to remove"] role: Role,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let db = &ctx.data().db;
    if community::get_panel(db, guild_id, panel).await?.is_none() {
        bail!("There's no panel {panel}.");
    }
    if !community::remove_panel_role(db, panel, role.id).await? {
        bail!("<@&{}> isn't on panel {panel}.", role.id);
    }
    refresh(ctx, panel).await?;
    ui::send_private(
        ctx,
        ui::success(format!(
            "Removed <@&{}> from panel {panel}. Members keep it if they already have it.",
            role.id
        )),
    )
    .await
}

/// Delete a panel and its message
#[poise::command(slash_command, guild_only, rename = "delete")]
async fn panel_delete(
    ctx: Context<'_>,
    #[description = "Which panel"]
    #[autocomplete = "autocomplete_panel"]
    panel: i64,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let db = &ctx.data().db;
    let Some(found) = community::get_panel(db, guild_id, panel).await? else {
        bail!("There's no panel {panel}.");
    };
    if found.message_id != 0 {
        let _ = db::channel_id(found.channel_id)
            .delete_message(ctx, MessageId::new(found.message_id as u64))
            .await;
    }
    community::delete_panel(db, panel).await?;
    ui::send_private(ctx, ui::success(format!("Deleted panel {panel}."))).await
}

/// List this server's role panels
#[poise::command(slash_command, guild_only, rename = "list")]
async fn panel_list(ctx: Context<'_>) -> Result<(), Error> {
    let panels = community::list_panels(&ctx.data().db, guild_id(ctx)?).await?;
    let text = if panels.is_empty() {
        "No role panels yet. Make one with `/rolepanel create`.".to_string()
    } else {
        let mut lines = Vec::new();
        for panel in &panels {
            let count = community::panel_roles(&ctx.data().db, panel.panel_id)
                .await?
                .len();
            lines.push(format!(
                "`{}` **{}** · <#{}> · {}",
                panel.panel_id,
                panel.title,
                panel.channel_id,
                ui::plural(count as i64, "role")
            ));
        }
        lines.join("\n")
    };
    ui::send_private(ctx, ui::info(text).title("Role panels")).await
}

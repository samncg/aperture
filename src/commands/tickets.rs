use poise::serenity_prelude as serenity;
use serenity::{
    CreateMessage, GuildChannel, PermissionOverwrite, PermissionOverwriteType, Permissions, Role,
    User,
};

use super::{guild_id, save_setting};
use crate::components::tickets::{self as ticket_flow, is_staff, open_button};
use crate::data::{Context, Error};
use crate::db::config::Setting;
use crate::db::{self, SqlId, community, community::Ticket};
use crate::error::{bail, user_error};
use crate::ui;

/// Set up support tickets
#[poise::command(
    slash_command,
    guild_only,
    category = "Community",
    default_member_permissions = "MANAGE_GUILD",
    subcommands("tickets_setup", "tickets_panel"),
    subcommand_required
)]
pub async fn tickets(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Choose where tickets open and who handles them
#[poise::command(slash_command, guild_only, rename = "setup")]
async fn tickets_setup(
    ctx: Context<'_>,
    #[description = "Category new ticket channels are created in"]
    #[channel_types("Category")]
    category: GuildChannel,
    #[description = "Role that can see and answer tickets"] staff_role: Role,
    #[description = "Where transcripts of closed tickets go"]
    #[channel_types("Text")]
    log_channel: Option<GuildChannel>,
) -> Result<(), Error> {
    save_setting(ctx, Setting::TicketCategory(Some(category.id.sql()))).await?;
    save_setting(ctx, Setting::TicketStaffRole(Some(staff_role.id.sql()))).await?;
    save_setting(
        ctx,
        Setting::TicketLogChannel(log_channel.as_ref().map(|c| c.id.sql())),
    )
    .await?;
    let log = log_channel.map_or(
        "Transcripts are only sent to the member.".to_string(),
        |c| format!("Transcripts go to <#{}>.", c.id),
    );
    ui::send_private(
        ctx,
        ui::success(format!(
            "Tickets open in **{}** and <@&{}> can answer them. {log}\nPost the button with `/tickets panel`.",
            category.name, staff_role.id
        )),
    )
    .await
}

/// Post the "Open a ticket" button
#[poise::command(slash_command, guild_only, rename = "panel")]
async fn tickets_panel(
    ctx: Context<'_>,
    #[description = "Channel to post the button in"]
    #[channel_types("Text", "News")]
    channel: GuildChannel,
    #[description = "Title (default: Support)"]
    #[max_length = 100]
    title: Option<String>,
    #[description = "Text above the button"]
    #[max_length = 1000]
    description: Option<String>,
) -> Result<(), Error> {
    let config = ctx.data().config(guild_id(ctx)?).await?;
    if config.ticket_category.is_none() {
        bail!("Run `/tickets setup` first.");
    }
    let embed = ui::info(
        description
            .map(|d| d.replace("\\n", "\n"))
            .unwrap_or_else(|| {
                "Need help? Open a ticket and staff will reply in a private channel.".to_string()
            }),
    )
    .title(title.unwrap_or_else(|| "Support".to_string()));
    if channel
        .id
        .send_message(
            ctx,
            CreateMessage::new()
                .embed(embed)
                .components(vec![open_button()]),
        )
        .await
        .is_err()
    {
        bail!(
            "I can't post in <#{}>. Check my permissions there.",
            channel.id
        );
    }
    ui::send_private(
        ctx,
        ui::success(format!("Posted the ticket button in <#{}>.", channel.id)),
    )
    .await
}

/// The ticket in this channel, if the author may manage it.
async fn current_ticket(ctx: Context<'_>, staff_only: bool) -> Result<Ticket, Error> {
    let Some(ticket) = community::ticket_in(&ctx.data().db, ctx.channel_id()).await? else {
        bail!("This isn't an open ticket channel.");
    };
    let config = ctx.data().config(guild_id(ctx)?).await?;
    let staff = config.ticket_staff_role.map(db::role_id);
    let member = ctx
        .author_member()
        .await
        .ok_or_else(|| user_error("I couldn't load your member details."))?;
    let owner = ticket.user_id == ctx.author().id.get() as i64;
    if !is_staff(&member, staff) && (staff_only || !owner) {
        bail!("Only staff can do that here.");
    }
    Ok(ticket)
}

/// Manage the ticket you're in
#[poise::command(
    slash_command,
    guild_only,
    category = "Community",
    subcommands("ticket_close", "ticket_add", "ticket_remove"),
    subcommand_required
)]
pub async fn ticket(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Close this ticket and save a transcript
#[poise::command(slash_command, guild_only, rename = "close")]
async fn ticket_close(ctx: Context<'_>) -> Result<(), Error> {
    let ticket = current_ticket(ctx, false).await?;
    let channel = ctx.channel_id();
    if !ctx.data().start_closing_ticket(channel) {
        bail!("This ticket is already closing.");
    }
    let result = async {
        ui::send(
            ctx,
            ui::info("Closing this ticket and saving a transcript…"),
        )
        .await?;
        ticket_flow::close(
            ctx.serenity_context(),
            ctx.data(),
            guild_id(ctx)?,
            &ticket,
            ctx.author(),
        )
        .await
    }
    .await;
    ctx.data().finish_closing_ticket(channel);
    result
}

async fn set_access(ctx: Context<'_>, member: &User, allow: bool) -> Result<(), Error> {
    current_ticket(ctx, true).await?;
    let kind = PermissionOverwriteType::Member(member.id);
    if allow {
        ctx.channel_id()
            .create_permission(
                ctx,
                PermissionOverwrite {
                    allow: Permissions::VIEW_CHANNEL
                        | Permissions::SEND_MESSAGES
                        | Permissions::READ_MESSAGE_HISTORY
                        | Permissions::ATTACH_FILES,
                    deny: Permissions::empty(),
                    kind,
                },
            )
            .await?;
    } else {
        ctx.channel_id().delete_permission(ctx, kind).await?;
    }
    let text = if allow {
        format!("Added **{}** to this ticket.", member.display_name())
    } else {
        format!("Removed **{}** from this ticket.", member.display_name())
    };
    ui::send(ctx, ui::success(text)).await
}

/// Let another member see this ticket
#[poise::command(slash_command, guild_only, rename = "add")]
async fn ticket_add(
    ctx: Context<'_>,
    #[description = "Member to add"] member: User,
) -> Result<(), Error> {
    set_access(ctx, &member, true).await
}

/// Remove a member from this ticket
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn ticket_remove(
    ctx: Context<'_>,
    #[description = "Member to remove"] member: User,
) -> Result<(), Error> {
    set_access(ctx, &member, false).await
}

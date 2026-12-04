//! Support tickets: a panel button opens a private channel between a member and
//! staff. Closing it saves a transcript to the ticket log and deletes the channel.

use poise::serenity_prelude as serenity;
use serenity::{
    ButtonStyle, ChannelId, ChannelType, ComponentInteraction, CreateActionRow,
    CreateAllowedMentions, CreateAttachment, CreateButton, CreateChannel, CreateEmbed,
    CreateInteractionResponse, CreateInteractionResponseMessage, CreateMessage,
    EditInteractionResponse, GetMessages, GuildId, Member, MessageId, PermissionOverwrite,
    PermissionOverwriteType, Permissions, RoleId, Timestamp, User,
};

use crate::data::{Data, Error};
use crate::db::{self, community, community::Ticket};
use crate::error::bail;
use crate::ui;

pub const OPEN_BUTTON: &str = "ap:ticket_open";
const CLOSE_BUTTON: &str = "ap:ticket_close";
const CLAIM_BUTTON: &str = "ap:ticket_claim";
/// Transcripts include at most this many messages.
const TRANSCRIPT_LIMIT: usize = 1000;

pub fn open_button() -> CreateActionRow {
    CreateActionRow::Buttons(vec![
        CreateButton::new(OPEN_BUTTON)
            .label("Open a ticket")
            .style(ButtonStyle::Primary),
    ])
}

fn member_permissions() -> Permissions {
    Permissions::VIEW_CHANNEL
        | Permissions::SEND_MESSAGES
        | Permissions::READ_MESSAGE_HISTORY
        | Permissions::ATTACH_FILES
        | Permissions::EMBED_LINKS
}

/// Whether a member may manage tickets: staff role or Manage Channels.
pub fn is_staff(member: &Member, staff_role: Option<RoleId>) -> bool {
    member.permissions.is_some_and(|p| p.manage_channels())
        || staff_role.is_some_and(|role| member.roles.contains(&role))
}

pub async fn open_from_button(
    ctx: &serenity::Context,
    data: &Data,
    press: &ComponentInteraction,
) -> Result<(), Error> {
    let Some(guild_id) = press.guild_id else {
        return Ok(());
    };
    let config = data.config(guild_id).await?;
    let Some(category) = config.ticket_category.map(db::channel_id) else {
        bail!("Tickets aren't set up yet. Ask an admin to run `/tickets setup`.");
    };
    let _opening = data.ticket_lock().lock().await;
    if let Some(ticket) = community::open_ticket_for(&data.db, guild_id, press.user.id).await? {
        bail!("You already have an open ticket: <#{}>.", ticket.channel_id);
    }

    // Creating a channel can take a moment, so acknowledge the click first.
    press
        .create_response(
            &ctx.http,
            CreateInteractionResponse::Defer(
                CreateInteractionResponseMessage::new().ephemeral(true),
            ),
        )
        .await?;

    let staff = config.ticket_staff_role.map(db::role_id);
    let channel = create(ctx, data, guild_id, &press.user, category, staff).await?;
    press
        .edit_response(
            &ctx.http,
            EditInteractionResponse::new()
                .embed(ui::success(format!("Your ticket is open: <#{channel}>"))),
        )
        .await?;
    Ok(())
}

async fn create(
    ctx: &serenity::Context,
    data: &Data,
    guild_id: GuildId,
    user: &User,
    category: ChannelId,
    staff: Option<RoleId>,
) -> Result<ChannelId, Error> {
    let number = community::next_ticket_number(&data.db, guild_id).await?;
    let bot_id = ctx.cache.current_user().id;
    let mut overwrites = vec![
        PermissionOverwrite {
            allow: Permissions::empty(),
            deny: Permissions::VIEW_CHANNEL,
            kind: PermissionOverwriteType::Role(guild_id.everyone_role()),
        },
        PermissionOverwrite {
            allow: member_permissions(),
            deny: Permissions::empty(),
            kind: PermissionOverwriteType::Member(user.id),
        },
        PermissionOverwrite {
            allow: member_permissions() | Permissions::MANAGE_CHANNELS,
            deny: Permissions::empty(),
            kind: PermissionOverwriteType::Member(bot_id),
        },
    ];
    if let Some(role) = staff {
        overwrites.push(PermissionOverwrite {
            allow: member_permissions(),
            deny: Permissions::empty(),
            kind: PermissionOverwriteType::Role(role),
        });
    }

    let channel = match guild_id
        .create_channel(
            &ctx.http,
            CreateChannel::new(format!("ticket-{number:04}"))
                .kind(ChannelType::Text)
                .category(category)
                .topic(format!("Ticket #{number} · opened by {}", user.tag()))
                .permissions(overwrites),
        )
        .await
    {
        Ok(channel) => channel,
        Err(_) => bail!(
            "I couldn't create the ticket channel. Ask an admin to check that I have **Manage Channels** and **Manage Roles**."
        ),
    };
    community::create_ticket(&data.db, guild_id, channel.id, number, user.id).await?;

    let mut content = format!("<@{}>", user.id);
    let mut mentions = CreateAllowedMentions::new().users(vec![user.id]);
    if let Some(role) = staff {
        content.push_str(&format!(" <@&{role}>"));
        mentions = mentions.roles(vec![role]);
    }
    let embed = ui::info(format!(
        "Thanks for reaching out, <@{}>. Describe what you need and staff will be with you soon.",
        user.id
    ))
    .title(format!("Ticket #{number}"))
    .footer(ui::footer(
        "Close this ticket with the button below or /ticket close",
    ));
    let close = ticket_buttons(true);
    channel
        .send_message(
            &ctx.http,
            CreateMessage::new()
                .content(content)
                .allowed_mentions(mentions)
                .embed(embed)
                .components(vec![close]),
        )
        .await?;
    Ok(channel.id)
}

/// The buttons under a ticket's first message. Claim disappears once someone claims it.
fn ticket_buttons(claimable: bool) -> CreateActionRow {
    let mut buttons = Vec::new();
    if claimable {
        buttons.push(
            CreateButton::new(CLAIM_BUTTON)
                .label("Claim")
                .style(ButtonStyle::Primary),
        );
    }
    buttons.push(
        CreateButton::new(CLOSE_BUTTON)
            .label("Close ticket")
            .style(ButtonStyle::Secondary),
    );
    CreateActionRow::Buttons(buttons)
}

/// Staff take a ticket, so others know it's being handled.
pub async fn claim_from_button(
    ctx: &serenity::Context,
    data: &Data,
    press: &ComponentInteraction,
) -> Result<(), Error> {
    let Some(guild_id) = press.guild_id else {
        return Ok(());
    };
    if community::ticket_in(&data.db, press.channel_id)
        .await?
        .is_none()
    {
        bail!("This ticket is already closed.");
    }
    let config = data.config(guild_id).await?;
    let staff = config.ticket_staff_role.map(db::role_id);
    if !press.member.as_ref().is_some_and(|m| is_staff(m, staff)) {
        bail!("Only staff can claim tickets.");
    }
    let embed = press
        .message
        .embeds
        .first()
        .cloned()
        .map(CreateEmbed::from)
        .unwrap_or_else(|| ui::info(""))
        .field("Claimed by", format!("<@{}>", press.user.id), true);
    press
        .create_response(
            &ctx.http,
            CreateInteractionResponse::UpdateMessage(
                CreateInteractionResponseMessage::new()
                    .embed(embed)
                    .components(vec![ticket_buttons(false)]),
            ),
        )
        .await?;
    let _ = press
        .channel_id
        .send_message(
            &ctx.http,
            CreateMessage::new().embed(ui::success(format!(
                "<@{}> is handling this ticket.",
                press.user.id
            ))),
        )
        .await;
    Ok(())
}

pub async fn close_from_button(
    ctx: &serenity::Context,
    data: &Data,
    press: &ComponentInteraction,
) -> Result<(), Error> {
    let Some(guild_id) = press.guild_id else {
        return Ok(());
    };
    let Some(ticket) = community::ticket_in(&data.db, press.channel_id).await? else {
        bail!("This ticket is already closed.");
    };
    let config = data.config(guild_id).await?;
    let staff = config.ticket_staff_role.map(db::role_id);
    let allowed = ticket.user_id == press.user.id.get() as i64
        || press.member.as_ref().is_some_and(|m| is_staff(m, staff));
    if !allowed {
        bail!("Only the person who opened this ticket or staff can close it.");
    }
    if !data.start_closing_ticket(press.channel_id) {
        bail!("This ticket is already closing.");
    }
    let result = async {
        press
            .create_response(
                &ctx.http,
                CreateInteractionResponse::Message(
                    CreateInteractionResponseMessage::new()
                        .embed(ui::info("Closing this ticket and saving a transcript…")),
                ),
            )
            .await?;
        close(ctx, data, guild_id, &ticket, &press.user).await
    }
    .await;
    data.finish_closing_ticket(press.channel_id);
    result
}

/// Saves the transcript, posts it to the ticket log, and deletes the channel.
pub async fn close(
    ctx: &serenity::Context,
    data: &Data,
    guild_id: GuildId,
    ticket: &Ticket,
    closed_by: &User,
) -> Result<(), Error> {
    let channel = db::channel_id(ticket.channel_id);
    let (transcript, count) = transcript(ctx, channel).await?;
    let config = data.config(guild_id).await?;
    let filename = format!("ticket-{:04}.txt", ticket.number);

    let summary = CreateEmbed::new()
        .colour(ui::NEUTRAL)
        .title(format!("Ticket #{} closed", ticket.number))
        .description(format!(
            "**Opened by** <@{}> · {}\n**Closed by** <@{}>\n**Messages** {}",
            ticket.user_id,
            ui::timestamp(ticket.created_at, 'f'),
            closed_by.id,
            ui::num(count as i64)
        ))
        .timestamp(Timestamp::now());

    if let Some(log) = config.ticket_log_channel.map(db::channel_id) {
        let _ = log
            .send_message(
                &ctx.http,
                CreateMessage::new()
                    .embed(summary.clone())
                    .add_file(CreateAttachment::bytes(
                        transcript.clone(),
                        filename.clone(),
                    )),
            )
            .await;
    }
    // Give the opener a copy too.
    if let Ok(opener) = db::user_id(ticket.user_id).to_user(ctx).await {
        let _ = opener
            .direct_message(
                &ctx.http,
                CreateMessage::new()
                    .embed(summary)
                    .add_file(CreateAttachment::bytes(transcript, filename)),
            )
            .await;
    }

    community::close_ticket(&data.db, channel).await?;
    channel.delete(&ctx.http).await?;
    Ok(())
}

/// Plain-text transcript of a channel, oldest first. Returns (text, message count).
async fn transcript(ctx: &serenity::Context, channel: ChannelId) -> Result<(String, usize), Error> {
    let mut messages = Vec::new();
    let mut before: Option<MessageId> = None;
    while messages.len() < TRANSCRIPT_LIMIT {
        let mut request = GetMessages::new().limit(100);
        if let Some(id) = before {
            request = request.before(id);
        }
        let batch = channel.messages(&ctx.http, request).await?;
        if batch.is_empty() {
            break;
        }
        before = batch.last().map(|m| m.id);
        let done = batch.len() < 100;
        messages.extend(batch);
        if done {
            break;
        }
    }
    messages.reverse();

    let mut text = String::new();
    for message in &messages {
        let time = message
            .timestamp
            .to_rfc3339()
            .map(|t| t.get(..16).unwrap_or(&t).replace('T', " "))
            .unwrap_or_default();
        let mut line = format!("[{time}] {}: {}", message.author.tag(), message.content);
        for embed in &message.embeds {
            if let Some(description) = &embed.description {
                line.push_str(&format!(" [embed] {description}"));
            }
        }
        for attachment in &message.attachments {
            line.push_str(&format!(" [file] {}", attachment.url));
        }
        text.push_str(&line);
        text.push('\n');
    }
    Ok((text, messages.len()))
}

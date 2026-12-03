//! Polls and suggestions: button votes with live results.

use poise::serenity_prelude as serenity;
use serenity::{
    ButtonStyle, ComponentInteraction, CreateActionRow, CreateButton, CreateEmbed,
    CreateEmbedAuthor, CreateInteractionResponse, CreateInteractionResponseFollowup,
    CreateInteractionResponseMessage, EditMessage, Http, MessageId, User,
};

use crate::data::{Data, Error};
use crate::db::{self, engagement, engagement::Poll, engagement::Suggestion};
use crate::error::bail;
use crate::{ui, util};

// --- Polls ----------------------------------------------------------------

pub fn poll_embed(poll: &Poll, counts: &[i64], ended: bool) -> CreateEmbed {
    let total: i64 = counts.iter().sum();
    let leader = counts.iter().copied().max().unwrap_or(0);
    let mut lines = Vec::new();
    for (i, option) in poll.option_list().iter().enumerate() {
        let votes = counts.get(i).copied().unwrap_or(0);
        let percent = if total > 0 { votes * 100 / total } else { 0 };
        let marker = if ended && votes == leader && votes > 0 {
            " ✓"
        } else {
            ""
        };
        lines.push(format!(
            "**{}. {option}**{marker}\n{}  {percent}% · {}",
            i + 1,
            ui::progress_bar(votes, total.max(1), 12),
            ui::plural(votes, "vote")
        ));
    }
    let footer = if ended {
        format!(
            "Final results · {} · Ended {}",
            ui::plural(total, "vote"),
            ui::timestamp(poll.ends_at, 'R')
        )
    } else {
        format!(
            "{} · Ends {} · Vote again to change or remove your vote",
            ui::plural(total, "vote"),
            ui::timestamp(poll.ends_at, 'R')
        )
    };
    ui::info(format!("{}\n\n-# {footer}", lines.join("\n\n")))
        .title(&poll.question)
        .footer(ui::footer(format!("Poll {}", poll.poll_id)))
}

pub fn poll_buttons(poll: &Poll, ended: bool) -> Vec<CreateActionRow> {
    let options = poll.option_list();
    options
        .iter()
        .enumerate()
        .collect::<Vec<_>>()
        .chunks(5)
        .map(|chunk| {
            CreateActionRow::Buttons(
                chunk
                    .iter()
                    .map(|(i, option)| {
                        CreateButton::new(format!("ap:poll:{}:{i}", poll.poll_id))
                            .label(ui::truncate(&format!("{}. {option}", i + 1), 80))
                            .style(ButtonStyle::Secondary)
                            .disabled(ended)
                    })
                    .collect(),
            )
        })
        .collect()
}

pub async fn vote(
    ctx: &serenity::Context,
    data: &Data,
    press: &ComponentInteraction,
    poll_id: i64,
    option: i64,
) -> Result<(), Error> {
    let Some(poll) = engagement::get_poll(&data.db, poll_id).await? else {
        bail!("This poll no longer exists.");
    };
    if poll.ended || poll.ends_at <= util::now() {
        bail!("This poll has closed.");
    }
    let options = poll.option_list();
    let Some(label) = options.get(option as usize).map(|s| s.to_string()) else {
        return Ok(());
    };
    let chosen = engagement::vote(&data.db, poll_id, press.user.id, option).await?;
    let counts = engagement::tally(&data.db, poll_id, options.len()).await?;
    press
        .create_response(
            &ctx.http,
            CreateInteractionResponse::UpdateMessage(
                CreateInteractionResponseMessage::new().embed(poll_embed(&poll, &counts, false)),
            ),
        )
        .await?;
    let text = match chosen {
        Some(_) => format!("You voted for **{label}**."),
        None => "Your vote was removed.".to_string(),
    };
    let _ = press
        .create_followup(
            &ctx.http,
            CreateInteractionResponseFollowup::new()
                .embed(ui::success(text))
                .ephemeral(true),
        )
        .await;
    Ok(())
}

/// Shows the final results on the poll message.
pub async fn close(http: &Http, data: &Data, poll: &Poll) -> Result<(), Error> {
    let counts = engagement::tally(&data.db, poll.poll_id, poll.option_list().len()).await?;
    if poll.message_id != 0 {
        db::channel_id(poll.channel_id)
            .edit_message(
                http,
                MessageId::new(poll.message_id as u64),
                EditMessage::new()
                    .embed(poll_embed(poll, &counts, true))
                    .components(poll_buttons(poll, true)),
            )
            .await?;
    }
    Ok(())
}

// --- Suggestions ----------------------------------------------------------

pub fn status_style(status: &str) -> (&'static str, serenity::Colour) {
    match status {
        "approved" => ("Approved", ui::SUCCESS),
        "implemented" => ("Implemented", ui::SUCCESS),
        "denied" => ("Denied", ui::DANGER),
        "considering" => ("Under consideration", ui::CAUTION),
        _ => ("Open for votes", ui::NEUTRAL),
    }
}

pub fn suggestion_embed(suggestion: &Suggestion, author: Option<&User>) -> CreateEmbed {
    let (status, colour) = status_style(&suggestion.status);
    let mut author_line = CreateEmbedAuthor::new(
        author.map_or("Suggestion".to_string(), |a| a.display_name().to_string()),
    );
    if let Some(author) = author {
        author_line = author_line.icon_url(author.face());
    }
    let mut embed = CreateEmbed::new()
        .colour(colour)
        .author(author_line)
        .description(&suggestion.text)
        .field("Status", status, true)
        .footer(ui::footer(format!(
            "Suggestion {}",
            suggestion.suggestion_id
        )));
    if let Some(response) = &suggestion.response {
        embed = embed.field("Response", response, false);
    }
    embed
}

pub fn suggestion_buttons(
    suggestion_id: i64,
    up: i64,
    down: i64,
    open: bool,
) -> Vec<CreateActionRow> {
    vec![CreateActionRow::Buttons(vec![
        CreateButton::new(format!("ap:sg:{suggestion_id}:up"))
            .label(format!("▲ {up}"))
            .style(ButtonStyle::Secondary)
            .disabled(!open),
        CreateButton::new(format!("ap:sg:{suggestion_id}:down"))
            .label(format!("▼ {down}"))
            .style(ButtonStyle::Secondary)
            .disabled(!open),
    ])]
}

pub async fn suggestion_vote(
    ctx: &serenity::Context,
    data: &Data,
    press: &ComponentInteraction,
    suggestion_id: i64,
    up: bool,
) -> Result<(), Error> {
    let Some(suggestion) = engagement::get_suggestion(&data.db, suggestion_id).await? else {
        bail!("This suggestion no longer exists.");
    };
    if suggestion.status != "open" && suggestion.status != "considering" {
        bail!("Voting on this suggestion has closed.");
    }
    engagement::suggestion_vote(&data.db, suggestion_id, press.user.id, up).await?;
    let (ups, downs) = engagement::suggestion_votes(&data.db, suggestion_id).await?;
    press
        .create_response(
            &ctx.http,
            CreateInteractionResponse::UpdateMessage(
                CreateInteractionResponseMessage::new().components(suggestion_buttons(
                    suggestion_id,
                    ups,
                    downs,
                    true,
                )),
            ),
        )
        .await?;
    Ok(())
}

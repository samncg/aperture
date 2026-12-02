//! Giveaways: an Enter button, then winners drawn automatically when time is up.

use poise::serenity_prelude as serenity;
use serenity::{
    ButtonStyle, ComponentInteraction, CreateActionRow, CreateAllowedMentions, CreateButton,
    CreateEmbed, CreateMessage, EditMessage, Http, MessageId, UserId,
};

use crate::data::{Data, Error};
use crate::db::community::{self, Giveaway};
use crate::db::{self};
use crate::error::bail;
use crate::{components, ui, util};

pub fn giveaway_embed(giveaway: &Giveaway, result: Option<(&[i64], usize)>) -> CreateEmbed {
    let mut lines = Vec::new();
    if let Some(description) = &giveaway.description {
        lines.push(description.clone());
        lines.push(String::new());
    }
    match result {
        None => {
            lines.push(format!(
                "Ends {} · {}",
                ui::timestamp(giveaway.ends_at, 'R'),
                ui::timestamp(giveaway.ends_at, 'f')
            ));
            lines.push(format!(
                "**Winners** {} · **Hosted by** <@{}>",
                giveaway.winners, giveaway.host_id
            ));
        }
        Some((winners, entries)) => {
            let winners = if winners.is_empty() {
                "No valid entries".to_string()
            } else {
                winners
                    .iter()
                    .map(|w| format!("<@{w}>"))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            lines.push(format!("Ended {}", ui::timestamp(giveaway.ends_at, 'R')));
            lines.push(format!("**Winners** {winners}"));
            lines.push(format!(
                "**Entries** {} · **Hosted by** <@{}>",
                ui::num(entries as i64),
                giveaway.host_id
            ));
        }
    }
    let footer = if result.is_some() {
        format!("Giveaway {} · Ended", giveaway.giveaway_id)
    } else {
        format!("Giveaway {} · Press Enter to join", giveaway.giveaway_id)
    };
    ui::info(lines.join("\n"))
        .title(&giveaway.prize)
        .footer(ui::footer(footer))
}

pub fn enter_button(giveaway_id: i64, ended: bool) -> Vec<CreateActionRow> {
    vec![CreateActionRow::Buttons(vec![
        CreateButton::new(format!("ap:gw:{giveaway_id}"))
            .label(if ended { "Ended" } else { "Enter" })
            .style(ButtonStyle::Primary)
            .disabled(ended),
    ])]
}

pub async fn enter(
    ctx: &serenity::Context,
    data: &Data,
    press: &ComponentInteraction,
    giveaway_id: i64,
) -> Result<(), Error> {
    let Some(giveaway) = community::get_giveaway(&data.db, giveaway_id).await? else {
        bail!("This giveaway no longer exists.");
    };
    if giveaway.ended || giveaway.ends_at <= util::now() {
        bail!("This giveaway has ended.");
    }
    let entered = community::toggle_entry(&data.db, giveaway_id, press.user.id).await?;
    let text = if entered {
        format!(
            "You're entered. Winners are drawn {}. Press Enter again to leave.",
            ui::timestamp(giveaway.ends_at, 'R')
        )
    } else {
        "You left the giveaway.".to_string()
    };
    components::reply(ctx, press, ui::success(text)).await;
    Ok(())
}

fn draw(mut entries: Vec<i64>, count: i64) -> Vec<i64> {
    fastrand::shuffle(&mut entries);
    entries.truncate(count.max(0) as usize);
    entries
}

/// Draws winners, updates the giveaway message and announces the result.
pub async fn finish(http: &Http, data: &Data, giveaway: &Giveaway) -> Result<Vec<i64>, Error> {
    community::finish_giveaway(&data.db, giveaway.giveaway_id).await?;
    let entries = community::entries(&data.db, giveaway.giveaway_id).await?;
    let total = entries.len();
    let winners = draw(entries, giveaway.winners);
    announce(http, giveaway, &winners, total, false).await;
    Ok(winners)
}

/// Draws new winners for an ended giveaway.
pub async fn reroll(
    http: &Http,
    data: &Data,
    giveaway: &Giveaway,
    count: i64,
) -> Result<Vec<i64>, Error> {
    let entries = community::entries(&data.db, giveaway.giveaway_id).await?;
    let total = entries.len();
    let winners = draw(entries, count);
    announce(http, giveaway, &winners, total, true).await;
    Ok(winners)
}

async fn announce(http: &Http, giveaway: &Giveaway, winners: &[i64], entries: usize, reroll: bool) {
    let channel = db::channel_id(giveaway.channel_id);
    let mut ended = giveaway.clone();
    ended.ended = true;
    if giveaway.message_id != 0 {
        let _ = channel
            .edit_message(
                http,
                MessageId::new(giveaway.message_id as u64),
                EditMessage::new()
                    .embed(giveaway_embed(&ended, Some((winners, entries))))
                    .components(enter_button(giveaway.giveaway_id, true)),
            )
            .await;
    }

    let message = if winners.is_empty() {
        CreateMessage::new().embed(ui::info(format!(
            "No one entered the giveaway for **{}**, so there's no winner.",
            giveaway.prize
        )))
    } else {
        let mentions: Vec<String> = winners.iter().map(|w| format!("<@{w}>")).collect();
        let verb = if reroll {
            "New winner"
        } else {
            "Congratulations"
        };
        CreateMessage::new()
            .content(format!(
                "{verb}: {}! You won **{}**.",
                mentions.join(", "),
                giveaway.prize
            ))
            .allowed_mentions(
                CreateAllowedMentions::new().users(
                    winners
                        .iter()
                        .map(|w| UserId::new(*w as u64))
                        .collect::<Vec<_>>(),
                ),
            )
    };
    let _ = channel.send_message(http, message).await;
}

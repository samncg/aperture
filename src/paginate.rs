use std::time::Duration;

use poise::CreateReply;
use poise::serenity_prelude as serenity;
use serenity::{
    ButtonStyle, ComponentInteractionCollector, CreateActionRow, CreateButton, CreateEmbed,
    CreateInteractionResponse, CreateInteractionResponseMessage,
};

use crate::data::{Context, Error};
use crate::ui;

const IDLE_TIMEOUT: Duration = Duration::from_secs(120);

/// Sends a set of embeds with previous/next buttons. Only the person who ran
/// the command can turn pages; the buttons disappear after two idle minutes.
pub async fn paginate(
    ctx: Context<'_>,
    pages: Vec<CreateEmbed>,
    ephemeral: bool,
) -> Result<(), Error> {
    let total = pages.len();
    if total == 0 {
        return Ok(());
    }
    if total == 1 {
        let page = pages.into_iter().next().unwrap_or_default();
        ctx.send(CreateReply::default().embed(page).ephemeral(ephemeral))
            .await?;
        return Ok(());
    }

    let prefix = ctx.id().to_string();
    let prev_id = format!("{prefix}:prev");
    let next_id = format!("{prefix}:next");
    let buttons = |page: usize| {
        vec![CreateActionRow::Buttons(vec![
            CreateButton::new(&prev_id)
                .label("←")
                .style(ButtonStyle::Secondary)
                .disabled(page == 0),
            CreateButton::new(format!("{prefix}:count"))
                .label(format!("{} / {}", page + 1, total))
                .style(ButtonStyle::Secondary)
                .disabled(true),
            CreateButton::new(&next_id)
                .label("→")
                .style(ButtonStyle::Secondary)
                .disabled(page + 1 == total),
        ])]
    };

    let mut page = 0;
    let handle = ctx
        .send(
            CreateReply::default()
                .embed(pages[0].clone())
                .components(buttons(0))
                .ephemeral(ephemeral),
        )
        .await?;

    let author = ctx.author().id;
    while let Some(press) = ComponentInteractionCollector::new(ctx)
        .filter({
            let prefix = prefix.clone();
            move |press| press.data.custom_id.starts_with(&prefix)
        })
        .timeout(IDLE_TIMEOUT)
        .await
    {
        if press.user.id != author {
            press
                .create_response(
                    ctx,
                    CreateInteractionResponse::Message(
                        CreateInteractionResponseMessage::new()
                            .embed(ui::error(
                                "Only the person who ran this command can turn pages.",
                            ))
                            .ephemeral(true),
                    ),
                )
                .await?;
            continue;
        }

        if press.data.custom_id == next_id {
            page = (page + 1).min(total - 1);
        } else if press.data.custom_id == prev_id {
            page = page.saturating_sub(1);
        }

        press
            .create_response(
                ctx,
                CreateInteractionResponse::UpdateMessage(
                    CreateInteractionResponseMessage::new()
                        .embed(pages[page].clone())
                        .components(buttons(page)),
                ),
            )
            .await?;
    }

    // Timed out: keep the current page, drop the buttons.
    handle
        .edit(
            ctx,
            CreateReply::default()
                .embed(pages[page].clone())
                .components(Vec::new()),
        )
        .await?;
    Ok(())
}

/// Splits lines into embed pages of `per_page` lines each, using `build` to
/// wrap each page's text. `build` receives (text, page_index, page_count).
pub fn pages_from_lines(
    lines: &[String],
    per_page: usize,
    build: impl Fn(String, usize, usize) -> CreateEmbed,
) -> Vec<CreateEmbed> {
    let chunks: Vec<&[String]> = lines.chunks(per_page.max(1)).collect();
    let count = chunks.len();
    chunks
        .into_iter()
        .enumerate()
        .map(|(i, chunk)| build(chunk.join("\n"), i, count))
        .collect()
}

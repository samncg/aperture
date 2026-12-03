//! Counting and word chain channels.
//!
//! Counting: post the next number. Word chain: post one word that starts with
//! the last letter of the previous word. Nobody may go twice in a row, and a
//! wrong turn resets the run.

use poise::serenity_prelude as serenity;
use serenity::{CreateMessage, Message, ReactionType};

use crate::data::{Data, Error};
use crate::db::engagement::{self, ChannelGame};
use crate::ui;

fn react(emoji: &str) -> ReactionType {
    ReactionType::Unicode(emoji.to_string())
}

/// Handles a message in a game channel. Returns true if it was a game turn.
pub async fn on_message(
    ctx: &serenity::Context,
    data: &Data,
    msg: &Message,
) -> Result<bool, Error> {
    let Some(guild_id) = msg.guild_id else {
        return Ok(false);
    };
    let config = data.config(guild_id).await?;
    if !config
        .game_channels
        .contains(&(msg.channel_id.get() as i64))
    {
        return Ok(false);
    }

    let _turn = data.game_lock().lock().await;
    let Some(game) = engagement::game_in(&data.db, msg.channel_id).await? else {
        return Ok(false);
    };
    let content = msg.content.trim();
    let same_user = game.last_user == Some(msg.author.id.get() as i64);

    let outcome = match game.kind.as_str() {
        "counting" => {
            // Ordinary chat is allowed; only plain numbers count as turns.
            let Ok(number) = content.replace(',', "").parse::<i64>() else {
                return Ok(false);
            };
            if same_user {
                Err("You can't count twice in a row.".to_string())
            } else if number != game.count + 1 {
                Err(format!("The next number was **{}**.", game.count + 1))
            } else {
                Ok(None)
            }
        }
        "wordchain" => {
            let word = content.to_lowercase();
            let is_word = word.chars().count() >= 2
                && word
                    .chars()
                    .all(|c| c.is_alphabetic() || c == '-' || c == '\'');
            if !is_word {
                return Ok(false);
            }
            let first = word.chars().next().unwrap_or_default();
            let needed = game
                .last_word
                .as_deref()
                .and_then(|w| w.chars().rev().find(|c| c.is_alphabetic()));
            if same_user {
                Err("You can't go twice in a row.".to_string())
            } else if needed.is_some_and(|c| c != first) {
                Err(format!(
                    "The word had to start with **{}**.",
                    needed.unwrap_or_default().to_uppercase()
                ))
            } else if engagement::word_used(&data.db, msg.channel_id, &word).await? {
                Err(format!("**{word}** was already used in this chain."))
            } else {
                Ok(Some(word))
            }
        }
        _ => return Ok(false),
    };

    match outcome {
        Ok(word) => {
            if engagement::advance_game(
                &data.db,
                msg.channel_id,
                game.count,
                msg.author.id,
                word.as_deref(),
            )
            .await?
            {
                let mark = if (game.count + 1) % 100 == 0 {
                    "💯"
                } else {
                    "✅"
                };
                let _ = msg.react(&ctx.http, react(mark)).await;
            }
        }
        Err(reason) => {
            engagement::reset_game(&data.db, msg.channel_id).await?;
            let _ = msg.react(&ctx.http, react("❌")).await;
            announce_reset(ctx, msg, &game, &reason).await;
        }
    }
    Ok(true)
}

async fn announce_reset(ctx: &serenity::Context, msg: &Message, game: &ChannelGame, reason: &str) {
    let (score_noun, restart) = if game.kind == "counting" {
        ("the count", "Start again from **1**.")
    } else {
        ("the chain", "Start a new chain with any word.")
    };
    let best = game.high_score.max(game.count);
    let text = format!(
        "<@{}> broke {score_noun} at **{}**. {reason}\n{restart}\n-# Best so far: {}",
        msg.author.id,
        ui::num(game.count),
        ui::num(best)
    );
    let _ = msg
        .channel_id
        .send_message(&ctx.http, CreateMessage::new().embed(ui::error(text)))
        .await;
}

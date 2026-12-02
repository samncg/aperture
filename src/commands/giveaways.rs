use poise::serenity_prelude as serenity;
use serenity::{AutocompleteChoice, CreateAutocompleteResponse, CreateMessage, GuildChannel};

use super::{autocomplete_duration, guild_id};
use crate::components::giveaways::{enter_button, finish, giveaway_embed, reroll};
use crate::data::{Context, Error};
use crate::db::community::{self, Giveaway, NewGiveaway};
use crate::error::{bail, user_error};
use crate::{ui, util};

async fn autocomplete_giveaway(ctx: Context<'_>, partial: &str) -> CreateAutocompleteResponse {
    let giveaways = match ctx.guild_id() {
        Some(guild_id) => community::guild_giveaways(&ctx.data().db, guild_id)
            .await
            .unwrap_or_default(),
        None => Vec::new(),
    };
    let partial = partial.to_lowercase();
    let choices = giveaways
        .into_iter()
        .filter(|g| g.prize.to_lowercase().contains(&partial))
        .map(|g| {
            let state = if g.ended { "ended" } else { "running" };
            AutocompleteChoice::new(
                ui::truncate(&format!("{} · {} · {state}", g.giveaway_id, g.prize), 100),
                g.giveaway_id,
            )
        })
        .collect();
    CreateAutocompleteResponse::new().set_choices(choices)
}

/// Loads a giveaway, making sure it belongs to this server.
async fn load(ctx: Context<'_>, id: i64) -> Result<Giveaway, Error> {
    let guild_id = guild_id(ctx)?;
    community::get_giveaway(&ctx.data().db, id)
        .await?
        .filter(|g| g.guild_id == guild_id.get() as i64)
        .ok_or_else(|| user_error(format!("There's no giveaway {id}.")))
}

/// Run giveaways with an Enter button
#[poise::command(
    slash_command,
    guild_only,
    category = "Community",
    default_member_permissions = "MANAGE_GUILD",
    subcommands("giveaway_start", "giveaway_end", "giveaway_reroll", "giveaway_list"),
    subcommand_required
)]
pub async fn giveaway(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Start a giveaway
#[poise::command(slash_command, guild_only, rename = "start")]
async fn giveaway_start(
    ctx: Context<'_>,
    #[description = "What's being given away"]
    #[max_length = 200]
    prize: String,
    #[description = "How long it runs, e.g. 1h, 2d or 1w"]
    #[autocomplete = "autocomplete_duration"]
    duration: String,
    #[description = "Number of winners (default 1)"]
    #[min = 1]
    #[max = 20]
    winners: Option<i64>,
    #[description = "Channel to post in (defaults to this one)"]
    #[channel_types("Text", "News")]
    channel: Option<GuildChannel>,
    #[description = "Extra details shown in the giveaway"]
    #[max_length = 1000]
    description: Option<String>,
) -> Result<(), Error> {
    let Some(secs) = util::parse_duration(&duration) else {
        bail!("I couldn't read **{duration}** as a duration. Try `1h`, `2d` or `1w`.");
    };
    if !(60..=60 * util::DAY).contains(&secs) {
        bail!("Giveaways can run from 1 minute to 60 days.");
    }
    let guild_id = guild_id(ctx)?;
    let channel_id = channel.map_or(ctx.channel_id(), |c| c.id);
    let description = description
        .map(|d| d.trim().replace("\\n", "\n"))
        .filter(|d| !d.is_empty());
    let db = &ctx.data().db;

    let id = community::create_giveaway(
        db,
        NewGiveaway {
            guild_id,
            channel_id,
            host_id: ctx.author().id,
            prize: prize.trim(),
            description: description.as_deref(),
            winners: winners.unwrap_or(1),
            ends_at: util::now() + secs as i64,
        },
    )
    .await?;
    let giveaway = load(ctx, id).await?;
    let posted = channel_id
        .send_message(
            ctx,
            CreateMessage::new()
                .embed(giveaway_embed(&giveaway, None))
                .components(enter_button(id, false)),
        )
        .await;
    let message = match posted {
        Ok(message) => message,
        Err(_) => {
            community::finish_giveaway(db, id).await?;
            bail!("I can't post in <#{channel_id}>. Check my permissions there.");
        }
    };
    community::set_giveaway_message(db, id, message.id).await?;
    ui::send_private(
        ctx,
        ui::success(format!(
            "Giveaway **{id}** for **{}** is running in <#{channel_id}>. Winners are drawn {}.",
            giveaway.prize,
            ui::timestamp(giveaway.ends_at, 'R')
        )),
    )
    .await
}

/// End a giveaway now and draw the winners
#[poise::command(slash_command, guild_only, rename = "end")]
async fn giveaway_end(
    ctx: Context<'_>,
    #[description = "Which giveaway"]
    #[autocomplete = "autocomplete_giveaway"]
    giveaway: i64,
) -> Result<(), Error> {
    let mut found = load(ctx, giveaway).await?;
    if found.ended {
        bail!("That giveaway already ended. Use `/giveaway reroll` to draw again.");
    }
    community::end_giveaway_now(&ctx.data().db, giveaway).await?;
    found.ends_at = util::now();
    let winners = finish(ctx.http(), ctx.data(), &found).await?;
    ui::send_private(
        ctx,
        ui::success(format!(
            "Ended giveaway {giveaway} with {}.",
            ui::plural(winners.len() as i64, "winner")
        )),
    )
    .await
}

/// Draw new winners for an ended giveaway
#[poise::command(slash_command, guild_only, rename = "reroll")]
async fn giveaway_reroll(
    ctx: Context<'_>,
    #[description = "Which giveaway"]
    #[autocomplete = "autocomplete_giveaway"]
    giveaway: i64,
    #[description = "How many new winners (defaults to the original number)"]
    #[min = 1]
    #[max = 20]
    winners: Option<i64>,
) -> Result<(), Error> {
    let found = load(ctx, giveaway).await?;
    if !found.ended {
        bail!("That giveaway is still running. End it first with `/giveaway end`.");
    }
    let drawn = reroll(
        ctx.http(),
        ctx.data(),
        &found,
        winners.unwrap_or(found.winners),
    )
    .await?;
    ui::send_private(
        ctx,
        ui::success(format!(
            "Drew {} for giveaway {giveaway}.",
            ui::plural(drawn.len() as i64, "new winner")
        )),
    )
    .await
}

/// List recent giveaways
#[poise::command(slash_command, guild_only, rename = "list")]
async fn giveaway_list(ctx: Context<'_>) -> Result<(), Error> {
    let giveaways = community::guild_giveaways(&ctx.data().db, guild_id(ctx)?).await?;
    let text = if giveaways.is_empty() {
        "No giveaways yet. Start one with `/giveaway start`.".to_string()
    } else {
        giveaways
            .iter()
            .map(|g| {
                let state = if g.ended {
                    "ended".to_string()
                } else {
                    format!("ends {}", ui::timestamp(g.ends_at, 'R'))
                };
                format!(
                    "`{}` **{}** · <#{}> · {state}",
                    g.giveaway_id,
                    ui::truncate(&g.prize, 60),
                    g.channel_id
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    ui::send_private(ctx, ui::info(text).title("Giveaways")).await
}

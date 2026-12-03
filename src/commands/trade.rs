use std::time::Duration;

use poise::CreateReply;
use poise::serenity_prelude as serenity;
use serenity::{
    ButtonStyle, ComponentInteractionCollector, CreateActionRow, CreateAllowedMentions,
    CreateButton, CreateInteractionResponse, CreateInteractionResponseMessage, User,
};

use super::economy::currency;
use super::guild_id;
use super::shop::{autocomplete_item, autocomplete_owned};
use crate::data::{Context, Error};
use crate::db::shop::{self, Offer, TradeResult};
use crate::error::bail;
use crate::ui;

/// How long the other member has to answer.
const TRADE_TIMEOUT: Duration = Duration::from_secs(5 * 60);

async fn build_offer(
    ctx: Context<'_>,
    coins: Option<i64>,
    item: Option<String>,
    amount: Option<i64>,
) -> Result<(Offer, Option<String>), Error> {
    let item = match item.as_deref().map(str::trim).filter(|i| !i.is_empty()) {
        Some(name) => {
            let Some(found) = shop::find(&ctx.data().db, guild_id(ctx)?, name).await? else {
                bail!("There's no item called **{name}**.");
            };
            Some((found.item_id, amount.unwrap_or(1), found.name))
        }
        None => None,
    };
    let label = item
        .as_ref()
        .map(|(_, n, name)| format!("**{name}** × {n}"));
    Ok((
        Offer {
            coins: coins.unwrap_or(0),
            item: item.map(|(id, n, _)| (id, n)),
        },
        label,
    ))
}

fn describe(offer: &Offer, item: &Option<String>, currency: &str) -> String {
    let mut parts = Vec::new();
    if offer.coins > 0 {
        parts.push(format!("**{}**", ui::money(offer.coins, currency)));
    }
    if let Some(item) = item {
        parts.push(item.clone());
    }
    if parts.is_empty() {
        "Nothing".to_string()
    } else {
        parts.join(" + ")
    }
}

/// Offer coins or items to another member in exchange for theirs
#[poise::command(slash_command, guild_only, category = "Economy")]
#[allow(clippy::too_many_arguments)] // each argument is a slash command option
pub async fn trade(
    ctx: Context<'_>,
    #[description = "Who to trade with"] member: User,
    #[description = "Coins you give"]
    #[min = 1]
    give_coins: Option<i64>,
    #[description = "Item you give"]
    #[autocomplete = "autocomplete_owned"]
    give_item: Option<String>,
    #[description = "How many of that item (default 1)"]
    #[min = 1]
    give_amount: Option<i64>,
    #[description = "Coins you want"]
    #[min = 1]
    want_coins: Option<i64>,
    #[description = "Item you want"]
    #[autocomplete = "autocomplete_item"]
    want_item: Option<String>,
    #[description = "How many of that item (default 1)"]
    #[min = 1]
    want_amount: Option<i64>,
) -> Result<(), Error> {
    if member.id == ctx.author().id {
        bail!("You can't trade with yourself.");
    }
    if member.bot {
        bail!("Bots can't trade.");
    }
    let (give, give_label) = build_offer(ctx, give_coins, give_item, give_amount).await?;
    let (want, want_label) = build_offer(ctx, want_coins, want_item, want_amount).await?;
    if give.coins == 0 && give.item.is_none() && want.coins == 0 && want.item.is_none() {
        bail!("Add something to give or ask for.");
    }
    let currency = currency(ctx).await?;
    let author = ctx.author().clone();

    let summary = |status: &str| {
        ui::info(format!(
            "**{} gives** {}\n**{} gives** {}\n\n{status}",
            author.display_name(),
            describe(&give, &give_label, &currency),
            member.display_name(),
            describe(&want, &want_label, &currency)
        ))
        .title("Trade offer")
    };

    let prefix = format!("{}:trade", ctx.id());
    let buttons = vec![CreateActionRow::Buttons(vec![
        CreateButton::new(format!("{prefix}:accept"))
            .label("Accept")
            .style(ButtonStyle::Success),
        CreateButton::new(format!("{prefix}:decline"))
            .label("Decline")
            .style(ButtonStyle::Secondary),
    ])];
    let handle = ctx
        .send(
            CreateReply::default()
                .content(format!("<@{}>", member.id))
                .allowed_mentions(CreateAllowedMentions::new().users(vec![member.id]))
                .embed(summary(&format!(
                    "<@{}>, accept or decline below. The offer expires in 5 minutes. {} can cancel by pressing Decline.",
                    member.id,
                    author.display_name()
                )))
                .components(buttons),
        )
        .await?;

    let (author_id, member_id) = (author.id, member.id);
    loop {
        let Some(press) = ComponentInteractionCollector::new(ctx)
            .filter({
                let prefix = prefix.clone();
                move |p| p.data.custom_id.starts_with(&prefix)
            })
            .timeout(TRADE_TIMEOUT)
            .await
        else {
            handle
                .edit(
                    ctx,
                    CreateReply::default()
                        .embed(summary("The offer expired."))
                        .components(Vec::new()),
                )
                .await?;
            return Ok(());
        };

        let accept = press.data.custom_id.ends_with(":accept");
        let allowed = if accept {
            press.user.id == member_id
        } else {
            press.user.id == member_id || press.user.id == author_id
        };
        if !allowed {
            press
                .create_response(
                    ctx,
                    CreateInteractionResponse::Message(
                        CreateInteractionResponseMessage::new()
                            .embed(ui::error("This trade isn't for you."))
                            .ephemeral(true),
                    ),
                )
                .await?;
            continue;
        }

        let result = if accept {
            match shop::trade(
                &ctx.data().db,
                guild_id(ctx)?,
                (author_id, &give),
                (member_id, &want),
            )
            .await?
            {
                TradeResult::Done => ui::success("Trade complete. Both sides have been swapped.")
                    .title("Trade offer")
                    .description(format!(
                        "**{} got** {}\n**{} got** {}\n\nTrade complete.",
                        member.display_name(),
                        describe(&give, &give_label, &currency),
                        author.display_name(),
                        describe(&want, &want_label, &currency)
                    )),
                TradeResult::Short(who) => summary(&format!(
                    "The trade failed: <@{who}> doesn't have everything they offered."
                ))
                .colour(ui::DANGER),
            }
        } else if press.user.id == author_id {
            summary("Cancelled.")
        } else {
            summary("Declined.")
        };
        press
            .create_response(
                ctx,
                CreateInteractionResponse::UpdateMessage(
                    CreateInteractionResponseMessage::new()
                        .embed(result)
                        .components(Vec::new()),
                ),
            )
            .await?;
        return Ok(());
    }
}

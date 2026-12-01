use poise::serenity_prelude as serenity;
use serenity::{AutocompleteChoice, CreateAutocompleteResponse, Role, User};

use super::{ensure_assignable, guild_id};
use crate::data::{Context, Error};
use crate::db::shop::{self, NewItem, Purchase};
use crate::db::{self, SqlId};
use crate::error::bail;
use crate::paginate::{pages_from_lines, paginate};
use crate::ui;

async fn autocomplete_item(ctx: Context<'_>, partial: &str) -> CreateAutocompleteResponse {
    let items = match ctx.guild_id() {
        Some(guild_id) => shop::search(&ctx.data().db, guild_id, partial)
            .await
            .unwrap_or_default(),
        None => Vec::new(),
    };
    let choices = items
        .into_iter()
        .map(|item| {
            AutocompleteChoice::new(
                format!("{} · {}", item.name, ui::num(item.price)),
                item.name,
            )
        })
        .collect();
    CreateAutocompleteResponse::new().set_choices(choices)
}

/// Browse the items for sale
#[poise::command(slash_command, guild_only, category = "Shop")]
pub async fn shop(ctx: Context<'_>) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let currency = ctx.data().config(guild_id).await?.currency_name.clone();
    let items = shop::list(&ctx.data().db, guild_id).await?;
    if items.is_empty() {
        return ui::send(
            ctx,
            ui::info("Nothing's for sale yet. Admins can add items with `/manageshop add`.")
                .title("Shop"),
        )
        .await;
    }

    let blocks: Vec<String> = items
        .iter()
        .map(|item| {
            let mut block = format!("**{}** · {}", item.name, ui::money(item.price, &currency));
            if let Some(description) = &item.description {
                block.push_str(&format!("\n{description}"));
            }
            let mut details = Vec::new();
            if let Some(role) = item.role_id {
                details.push(format!("Gives <@&{role}>"));
            }
            match item.stock {
                Some(0) => details.push("Sold out".to_string()),
                Some(n) => details.push(format!("{} left", ui::num(n))),
                None => {}
            }
            if !details.is_empty() {
                block.push_str(&format!("\n-# {}", details.join(" · ")));
            }
            block
        })
        .collect();

    let pages: Vec<_> = blocks
        .chunks(5)
        .map(|chunk| {
            ui::info(chunk.join("\n\n"))
                .title("Shop")
                .footer(ui::footer("Buy something with /buy"))
        })
        .collect();
    paginate(ctx, pages, false).await
}

/// Buy an item from the shop
#[poise::command(slash_command, guild_only, category = "Shop")]
pub async fn buy(
    ctx: Context<'_>,
    #[description = "What to buy"]
    #[autocomplete = "autocomplete_item"]
    item: String,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let user_id = ctx.author().id;
    let data = ctx.data();
    let currency = data.config(guild_id).await?.currency_name.clone();

    let Some(item) = shop::find(&data.db, guild_id, &item).await? else {
        bail!("There's no item called **{}**. Check `/shop`.", item.trim());
    };

    if let Some(role) = item.role_id.map(db::role_id) {
        let has_role = ctx
            .author_member()
            .await
            .is_some_and(|m| m.roles.contains(&role));
        if has_role {
            bail!("You already have <@&{role}>.");
        }
    }

    let balance = match shop::purchase(&data.db, guild_id, user_id, &item).await? {
        Purchase::Bought { balance } => balance,
        Purchase::SoldOut => bail!("**{}** is sold out.", item.name),
        Purchase::NotEnough => {
            let balance = db::members::get(&data.db, guild_id, user_id).await?.balance;
            bail!(
                "**{}** costs **{}**, but you have **{}**.",
                item.name,
                ui::money(item.price, &currency),
                ui::money(balance, &currency)
            );
        }
    };

    let delivered = match item.role_id.map(db::role_id) {
        Some(role) => {
            if ctx
                .http()
                .add_member_role(guild_id, user_id, role, Some("Shop purchase"))
                .await
                .is_err()
            {
                shop::refund(&data.db, guild_id, user_id, &item).await?;
                bail!(
                    "I couldn't give you <@&{role}>, so you weren't charged. Ask an admin to check my role permissions."
                );
            }
            format!("You now have <@&{role}>.")
        }
        None => "It's in your `/inventory`.".to_string(),
    };

    let embed = ui::success(format!(
        "You bought **{}** for **{}**.\n{delivered}",
        item.name,
        ui::money(item.price, &currency)
    ))
    .footer(ui::footer(format!(
        "Balance {}",
        ui::money(balance, &currency)
    )));
    ui::send(ctx, embed).await
}

/// See what you or another member owns
#[poise::command(slash_command, guild_only, category = "Shop")]
pub async fn inventory(
    ctx: Context<'_>,
    #[description = "Member to look at"] member: Option<User>,
) -> Result<(), Error> {
    let user = member.as_ref().unwrap_or_else(|| ctx.author());
    let items = shop::inventory(&ctx.data().db, guild_id(ctx)?, user.id).await?;
    if items.is_empty() {
        let text = if user.id == ctx.author().id {
            "You don't own anything yet. Browse `/shop`.".to_string()
        } else {
            format!("**{}** doesn't own anything yet.", user.display_name())
        };
        return ui::send(ctx, ui::profile(user).description(text)).await;
    }

    let lines: Vec<String> = items
        .iter()
        .map(|(name, quantity)| format!("**{name}** × {}", ui::num(*quantity)))
        .collect();
    let pages = pages_from_lines(&lines, 15, |text, _, _| ui::profile(user).description(text));
    paginate(ctx, pages, false).await
}

/// Add or remove shop items
#[poise::command(
    slash_command,
    guild_only,
    category = "Shop",
    default_member_permissions = "MANAGE_GUILD",
    subcommands("shop_add", "shop_remove"),
    subcommand_required
)]
pub async fn manageshop(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Put a new item up for sale
#[poise::command(slash_command, guild_only, rename = "add")]
async fn shop_add(
    ctx: Context<'_>,
    #[description = "Item name"]
    #[max_length = 50]
    name: String,
    #[description = "Price"]
    #[min = 0]
    price: i64,
    #[description = "Short description shown in the shop"]
    #[max_length = 200]
    description: Option<String>,
    #[description = "Role given to buyers"] role: Option<Role>,
    #[description = "How many can be sold. Leave empty for unlimited."]
    #[min = 1]
    stock: Option<i64>,
) -> Result<(), Error> {
    let name = name.trim();
    if name.is_empty() {
        bail!("Give the item a name.");
    }
    if let Some(role) = &role {
        ensure_assignable(ctx, role).await?;
    }
    let guild_id = guild_id(ctx)?;
    let currency = ctx.data().config(guild_id).await?.currency_name.clone();

    let added = shop::add(
        &ctx.data().db,
        guild_id,
        NewItem {
            name,
            description: description
                .as_deref()
                .map(str::trim)
                .filter(|d| !d.is_empty()),
            price,
            role_id: role.as_ref().map(|r| r.id.sql()),
            stock,
        },
    )
    .await?;
    if !added {
        bail!("There's already an item called **{name}**.");
    }

    ui::send_private(
        ctx,
        ui::success(format!(
            "Added **{name}** to the shop for **{}**.",
            ui::money(price, &currency)
        )),
    )
    .await
}

/// Take an item out of the shop
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn shop_remove(
    ctx: Context<'_>,
    #[description = "Item to remove"]
    #[autocomplete = "autocomplete_item"]
    item: String,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let Some(item) = shop::find(&ctx.data().db, guild_id, &item).await? else {
        bail!("There's no item called **{}**.", item.trim());
    };
    shop::remove(&ctx.data().db, guild_id, item.item_id).await?;
    ui::send_private(
        ctx,
        ui::success(format!(
            "Removed **{}** from the shop and from members' inventories.",
            item.name
        )),
    )
    .await
}

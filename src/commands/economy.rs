use poise::serenity_prelude::{CreateEmbed, User};

use super::guild_id;
use crate::data::{Context, Error};
use crate::db::members::{self, Board};
use crate::error::bail;
use crate::levels::level_for_points;
use crate::paginate::{pages_from_lines, paginate};
use crate::{ui, util};

const DAILY_BASE: i64 = 100;
const DAILY_STREAK_BONUS: i64 = 20;
/// The streak bonus stops growing after this many extra days.
const DAILY_MAX_BONUS_DAYS: i64 = 10;
const DAILY_COOLDOWN: i64 = util::DAY as i64;
/// Claim again within this long to keep the streak going.
const DAILY_STREAK_WINDOW: i64 = 2 * util::DAY as i64;

const WORK_COOLDOWN: i64 = util::HOUR as i64;
const WORK_PAY: std::ops::RangeInclusive<i64> = 40..=120;
const JOBS: [&str; 12] = [
    "brewing coffee",
    "fixing bugs",
    "delivering packages",
    "walking dogs",
    "tutoring students",
    "designing logos",
    "restocking shelves",
    "editing videos",
    "repairing bikes",
    "baking bread",
    "tending a garden",
    "moderating a forum",
];

fn daily_reward(streak: i64) -> i64 {
    DAILY_BASE + DAILY_STREAK_BONUS * (streak - 1).clamp(0, DAILY_MAX_BONUS_DAYS)
}

async fn currency(ctx: Context<'_>) -> Result<String, Error> {
    Ok(ctx
        .data()
        .config(guild_id(ctx)?)
        .await?
        .currency_name
        .clone())
}

/// Check your balance, or someone else's
#[poise::command(slash_command, guild_only, category = "Economy")]
pub async fn balance(
    ctx: Context<'_>,
    #[description = "Member to check"] member: Option<User>,
) -> Result<(), Error> {
    let user = member.as_ref().unwrap_or_else(|| ctx.author());
    let guild_id = guild_id(ctx)?;
    let currency = currency(ctx).await?;
    let row = members::get(&ctx.data().db, guild_id, user.id).await?;

    let mut embed =
        ui::profile(user).description(format!("**{}**", ui::money(row.balance, &currency)));
    if row.balance > 0 {
        let rank = members::rank(&ctx.data().db, guild_id, user.id, Board::Coins).await?;
        let mut footer = format!("Rank #{rank}");
        if row.daily_streak > 1 {
            footer.push_str(&format!(" · {}-day streak", row.daily_streak));
        }
        embed = embed.footer(ui::footer(footer));
    }
    ui::send(ctx, embed).await
}

/// Claim your daily reward. Come back every day to build a streak.
#[poise::command(slash_command, guild_only, category = "Economy")]
pub async fn daily(ctx: Context<'_>) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let user_id = ctx.author().id;
    let currency = currency(ctx).await?;
    let now = util::now();
    let row = members::get(&ctx.data().db, guild_id, user_id).await?;

    if let Some(last) = row.last_daily
        && now - last < DAILY_COOLDOWN
    {
        bail!(
            "You've already claimed today's reward. Come back {}.",
            ui::timestamp(last + DAILY_COOLDOWN, 'R')
        );
    }

    let streak = match row.last_daily {
        Some(last) if now - last < DAILY_STREAK_WINDOW => row.daily_streak + 1,
        _ => 1,
    };
    let reward = daily_reward(streak);
    let Some(balance) = members::claim_daily(
        &ctx.data().db,
        guild_id,
        user_id,
        reward,
        streak,
        now,
        row.last_daily,
    )
    .await?
    else {
        bail!("You've already claimed today's reward.");
    };

    let streak_line = if streak == 1 {
        "Day 1 of your streak.".to_string()
    } else {
        format!("**{streak}-day streak.**")
    };
    let embed = ui::success(format!(
        "You claimed **{}**.\n{streak_line} Come back {} for {}.",
        ui::money(reward, &currency),
        ui::timestamp(now + DAILY_COOLDOWN, 'R'),
        ui::money(daily_reward(streak + 1), &currency)
    ))
    .footer(ui::footer(format!(
        "Balance {}",
        ui::money(balance, &currency)
    )));
    ui::send(ctx, embed).await
}

/// Work a shift for some coins, once an hour
#[poise::command(slash_command, guild_only, category = "Economy")]
pub async fn work(ctx: Context<'_>) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let user_id = ctx.author().id;
    let currency = currency(ctx).await?;
    let now = util::now();
    let row = members::get(&ctx.data().db, guild_id, user_id).await?;

    if let Some(last) = row.last_work
        && now - last < WORK_COOLDOWN
    {
        bail!(
            "You're still resting from your last shift. You can work again {}.",
            ui::timestamp(last + WORK_COOLDOWN, 'R')
        );
    }

    let pay = fastrand::i64(WORK_PAY);
    let job = JOBS[fastrand::usize(..JOBS.len())];
    let Some(balance) =
        members::claim_work(&ctx.data().db, guild_id, user_id, pay, now, row.last_work).await?
    else {
        bail!("You're already working a shift.");
    };

    let embed = ui::success(format!(
        "You spent an hour {job} and earned **{}**.",
        ui::money(pay, &currency)
    ))
    .footer(ui::footer(format!(
        "Balance {} · Work again in 1 hour",
        ui::money(balance, &currency)
    )));
    ui::send(ctx, embed).await
}

/// Send coins to another member
#[poise::command(slash_command, guild_only, category = "Economy")]
pub async fn pay(
    ctx: Context<'_>,
    #[description = "Who to pay"] member: User,
    #[description = "How much to send"]
    #[min = 1]
    amount: i64,
) -> Result<(), Error> {
    if member.id == ctx.author().id {
        bail!("You can't pay yourself.");
    }
    if member.bot {
        bail!("Bots can't hold {}.", currency(ctx).await?);
    }
    let guild_id = guild_id(ctx)?;
    let currency = currency(ctx).await?;
    let db = &ctx.data().db;

    let Some(remaining) =
        members::transfer(db, guild_id, ctx.author().id, member.id, amount).await?
    else {
        let balance = members::get(db, guild_id, ctx.author().id).await?.balance;
        bail!(
            "You don't have enough. Your balance is **{}**.",
            ui::money(balance, &currency)
        );
    };

    let embed = ui::success(format!(
        "You sent **{}** to **{}**.",
        ui::money(amount, &currency),
        member.display_name()
    ))
    .footer(ui::footer(format!(
        "Your balance {}",
        ui::money(remaining, &currency)
    )));
    ui::send(ctx, embed).await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, poise::ChoiceParameter)]
pub enum Side {
    Heads,
    Tails,
}

impl Side {
    fn word(self) -> &'static str {
        match self {
            Self::Heads => "heads",
            Self::Tails => "tails",
        }
    }
}

/// Bet coins on a coin flip. Win and you double your bet.
#[poise::command(slash_command, guild_only, category = "Economy")]
pub async fn coinflip(
    ctx: Context<'_>,
    #[description = "Heads or tails?"] call: Side,
    #[description = "How much to bet"]
    #[min = 1]
    bet: i64,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let currency = currency(ctx).await?;
    let db = &ctx.data().db;

    let landed = if fastrand::bool() {
        Side::Heads
    } else {
        Side::Tails
    };
    let won = landed == call;
    let Some(balance) = members::settle_bet(db, guild_id, ctx.author().id, bet, won).await? else {
        let balance = members::get(db, guild_id, ctx.author().id).await?.balance;
        bail!(
            "You can't cover that bet. Your balance is **{}**.",
            ui::money(balance, &currency)
        );
    };

    let text = format!(
        "The coin landed on **{}**. You {} **{}**.",
        landed.word(),
        if won { "won" } else { "lost" },
        ui::money(bet, &currency)
    );
    let embed = if won {
        ui::success(text)
    } else {
        ui::error(text)
    };
    let embed = embed.footer(ui::footer(format!(
        "Balance {}",
        ui::money(balance, &currency)
    )));
    ui::send(ctx, embed).await
}

#[derive(Debug, Clone, Copy, poise::ChoiceParameter)]
pub enum BoardChoice {
    Coins,
    Points,
}

/// See the top members by coins or activity points
#[poise::command(slash_command, guild_only, category = "Economy")]
pub async fn leaderboard(
    ctx: Context<'_>,
    #[description = "Which leaderboard (default: coins)"] board: Option<BoardChoice>,
) -> Result<(), Error> {
    let board = match board {
        Some(BoardChoice::Points) => Board::Points,
        _ => Board::Coins,
    };
    let guild_id = guild_id(ctx)?;
    let currency = currency(ctx).await?;
    let db = &ctx.data().db;

    let rows = members::top(db, guild_id, board, 100).await?;
    let title = match board {
        Board::Coins => "Leaderboard · Coins",
        Board::Points => "Leaderboard · Points",
    };
    if rows.is_empty() {
        let hint = match board {
            Board::Coins => "Nobody has any yet. Try `/daily` or `/work`.",
            Board::Points => "Nobody has any yet. Points come from chatting.",
        };
        return ui::send(ctx, ui::info(hint).title(title)).await;
    }

    let lines: Vec<String> = rows
        .iter()
        .enumerate()
        .map(|(i, (user_id, value))| {
            let value = match board {
                Board::Coins => ui::money(*value, &currency),
                Board::Points => format!(
                    "Level {} · {} points",
                    level_for_points(*value),
                    ui::num(*value)
                ),
            };
            format!("`{:>2}` <@{user_id}> · {value}", i + 1)
        })
        .collect();

    let my_rank = members::rank(db, guild_id, ctx.author().id, board).await?;
    let pages = pages_from_lines(&lines, 10, |text, _, _| {
        ui::info(text)
            .title(title)
            .footer(ui::footer(format!("Your rank #{my_rank}")))
    });
    paginate(ctx, pages, false).await
}

/// Adjust members' balances
#[poise::command(
    slash_command,
    guild_only,
    category = "Economy",
    default_member_permissions = "MANAGE_GUILD",
    subcommands("eco_give", "eco_take", "eco_set"),
    subcommand_required
)]
pub async fn eco(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

fn balance_changed(text: String, member: &User, balance: i64, currency: &str) -> CreateEmbed {
    ui::success(text).footer(ui::footer(format!(
        "{} now has {}",
        member.display_name(),
        ui::money(balance, currency)
    )))
}

/// Give coins to a member
#[poise::command(slash_command, guild_only, rename = "give")]
async fn eco_give(
    ctx: Context<'_>,
    #[description = "Member"] member: User,
    #[description = "How many coins"]
    #[min = 1]
    amount: i64,
) -> Result<(), Error> {
    let currency = currency(ctx).await?;
    let balance = members::add_balance(&ctx.data().db, guild_id(ctx)?, member.id, amount).await?;
    let text = format!(
        "Gave **{}** to **{}**.",
        ui::money(amount, &currency),
        member.display_name()
    );
    ui::send(ctx, balance_changed(text, &member, balance, &currency)).await
}

/// Take coins from a member
#[poise::command(slash_command, guild_only, rename = "take")]
async fn eco_take(
    ctx: Context<'_>,
    #[description = "Member"] member: User,
    #[description = "How many coins"]
    #[min = 1]
    amount: i64,
) -> Result<(), Error> {
    let currency = currency(ctx).await?;
    let balance = members::add_balance(&ctx.data().db, guild_id(ctx)?, member.id, -amount).await?;
    let text = format!(
        "Took **{}** from **{}**.",
        ui::money(amount, &currency),
        member.display_name()
    );
    ui::send(ctx, balance_changed(text, &member, balance, &currency)).await
}

/// Set a member's balance to an exact amount
#[poise::command(slash_command, guild_only, rename = "set")]
async fn eco_set(
    ctx: Context<'_>,
    #[description = "Member"] member: User,
    #[description = "New balance"]
    #[min = 0]
    amount: i64,
) -> Result<(), Error> {
    let currency = currency(ctx).await?;
    members::set_balance(&ctx.data().db, guild_id(ctx)?, member.id, amount).await?;
    let text = format!("Set **{}**'s balance.", member.display_name());
    ui::send(ctx, balance_changed(text, &member, amount, &currency)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daily_rewards_grow_then_cap() {
        assert_eq!(daily_reward(1), 100);
        assert_eq!(daily_reward(2), 120);
        assert_eq!(daily_reward(11), 300);
        assert_eq!(daily_reward(50), 300);
    }
}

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

fn daily_reward(streak: i64) -> i64 {
    DAILY_BASE + DAILY_STREAK_BONUS * (streak - 1).clamp(0, DAILY_MAX_BONUS_DAYS)
}

pub async fn currency(ctx: Context<'_>) -> Result<String, Error> {
    Ok(ctx
        .data()
        .config(guild_id(ctx)?)
        .await?
        .currency_name
        .clone())
}

/// Check your wallet and bank, or someone else's
#[poise::command(slash_command, guild_only, category = "Economy")]
pub async fn balance(
    ctx: Context<'_>,
    #[description = "Member to check"] member: Option<User>,
) -> Result<(), Error> {
    let user = member.as_ref().unwrap_or_else(|| ctx.author());
    let guild_id = guild_id(ctx)?;
    let currency = currency(ctx).await?;
    let db = &ctx.data().db;
    let interest = members::accrue_interest(db, guild_id, user.id, util::now()).await?;
    let row = members::get(db, guild_id, user.id).await?;

    let mut lines = vec![
        format!("**Wallet** {}", ui::money(row.balance, &currency)),
        format!("**Bank** {}", ui::money(row.bank, &currency)),
    ];
    if interest > 0 {
        lines.push(format!(
            "+{} interest since last time",
            ui::money(interest, &currency)
        ));
    }
    let mut embed = ui::profile(user).description(lines.join(
        "
",
    ));
    let mut footer = Vec::new();
    if row.balance + row.bank > 0 {
        let rank = members::rank(db, guild_id, user.id, Board::Coins).await?;
        footer.push(format!("Rank #{rank}"));
    }
    if row.daily_streak > 1 {
        footer.push(format!("{}-day streak", row.daily_streak));
    }
    footer.push(format!(
        "Bank earns {}% a day",
        members::INTEREST_BPS as f64 / 100.0
    ));
    embed = embed.footer(ui::footer(footer.join(" · ")));
    ui::send(ctx, embed).await
}

/// Reads an amount like `250`, `1,000`, `all` or `half` against what's available.
fn parse_amount(input: &str, available: i64) -> Result<i64, Error> {
    let input = input.trim().to_lowercase().replace([',', '_'], "");
    let amount = match input.as_str() {
        "all" | "max" => available,
        "half" => available / 2,
        _ => input.parse::<i64>().map_err(|_| {
            crate::error::user_error(format!(
                "**{input}** isn't an amount. Use a number, `half` or `all`."
            ))
        })?,
    };
    if amount <= 0 {
        bail!("There's nothing to move.");
    }
    Ok(amount)
}

/// Move coins from your wallet into the bank, where they earn interest
#[poise::command(slash_command, guild_only, category = "Economy")]
pub async fn deposit(
    ctx: Context<'_>,
    #[description = "How much: a number, half or all"] amount: String,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let user_id = ctx.author().id;
    let currency = currency(ctx).await?;
    let db = &ctx.data().db;
    let now = util::now();
    members::accrue_interest(db, guild_id, user_id, now).await?;
    let row = members::get(db, guild_id, user_id).await?;
    let amount = parse_amount(&amount, row.balance)?;
    let Some((wallet, bank)) = members::deposit(db, guild_id, user_id, amount, now).await? else {
        bail!(
            "Your wallet only has **{}**.",
            ui::money(row.balance, &currency)
        );
    };
    let embed =
        ui::success(format!("Deposited **{}**.", ui::money(amount, &currency))).footer(ui::footer(
            format!("Wallet {} · Bank {}", ui::num(wallet), ui::num(bank)),
        ));
    ui::send(ctx, embed).await
}

/// Take coins out of the bank
#[poise::command(slash_command, guild_only, category = "Economy")]
pub async fn withdraw(
    ctx: Context<'_>,
    #[description = "How much: a number, half or all"] amount: String,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let user_id = ctx.author().id;
    let currency = currency(ctx).await?;
    let db = &ctx.data().db;
    members::accrue_interest(db, guild_id, user_id, util::now()).await?;
    let row = members::get(db, guild_id, user_id).await?;
    let amount = parse_amount(&amount, row.bank)?;
    let Some((wallet, bank)) = members::withdraw(db, guild_id, user_id, amount).await? else {
        bail!("Your bank only has **{}**.", ui::money(row.bank, &currency));
    };
    let embed =
        ui::success(format!("Withdrew **{}**.", ui::money(amount, &currency))).footer(ui::footer(
            format!("Wallet {} · Bank {}", ui::num(wallet), ui::num(bank)),
        ));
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

/// Work a shift at your job, once an hour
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

    let job = super::jobs::job_for(row.job.as_deref());
    let pay = fastrand::i64(job.pay.0..=job.pay.1);
    let task = job.tasks[fastrand::usize(..job.tasks.len())];
    let Some(balance) =
        members::claim_work(&ctx.data().db, guild_id, user_id, pay, now, row.last_work).await?
    else {
        bail!("You're already working a shift.");
    };

    let shifts = row.shifts + 1;
    let mut text = format!(
        "You spent an hour {task} as a **{}** and earned **{}**.",
        job.name,
        ui::money(pay, &currency)
    );
    if let Some(unlocked) = super::jobs::JOBS
        .iter()
        .find(|j| j.shifts_required == shifts && j.shifts_required > job.shifts_required)
    {
        text.push_str(&format!(
            "
You unlocked **{}**. Switch with `/job apply`.",
            unlocked.name
        ));
    }
    let footer = match super::jobs::next_unlock(shifts, job) {
        Some(next) => format!(
            "Wallet {} · Shift {} · {} unlocks at {}",
            ui::money(balance, &currency),
            ui::num(shifts),
            next.name,
            ui::num(next.shifts_required)
        ),
        None => format!(
            "Wallet {} · Shift {}",
            ui::money(balance, &currency),
            ui::num(shifts)
        ),
    };
    let embed = ui::success(text).footer(ui::footer(footer));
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

#[cfg(test)]
mod amount_tests {
    use super::parse_amount;

    #[test]
    fn parses_amounts() {
        assert_eq!(parse_amount("250", 1000).unwrap(), 250);
        assert_eq!(parse_amount("1,000", 5000).unwrap(), 1000);
        assert_eq!(parse_amount("all", 700).unwrap(), 700);
        assert_eq!(parse_amount("half", 700).unwrap(), 350);
        assert!(parse_amount("lots", 700).is_err());
        assert!(parse_amount("all", 0).is_err());
    }
}

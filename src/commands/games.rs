use std::time::Duration;

use poise::serenity_prelude as serenity;
use serenity::{ButtonStyle, CreateActionRow, CreateButton, CreateEmbed, GuildId, UserId};
use sqlx::SqlitePool;
use tracing::warn;

use super::economy::currency;
use super::guild_id;
use crate::data::{Context, Error};
use crate::db::{members, stakes};
use crate::error::bail;
use crate::live;
use crate::{ui, util};

/// The largest single bet. Keeps the biggest payout (20× on slots) far from overflowing.
pub const MAX_BET: i64 = 1_000_000_000_000;

/// Takes the bet from the wallet, or explains why it can't.
pub(super) async fn take_bet(ctx: Context<'_>, bet: i64, currency: &str) -> Result<(), Error> {
    if bet > MAX_BET {
        bail!(
            "The most you can bet at once is **{}**.",
            ui::money(MAX_BET, currency)
        );
    }
    let guild_id = guild_id(ctx)?;
    let db = &ctx.data().db;
    if members::try_spend(db, guild_id, ctx.author().id, bet)
        .await?
        .is_none()
    {
        let balance = members::get(db, guild_id, ctx.author().id).await?.balance;
        bail!(
            "You can't cover that bet. Your wallet has **{}**.",
            ui::money(balance, currency)
        );
    }
    Ok(())
}

/// Pays out winnings (the full return, including the stake) and returns the new balance.
pub(super) async fn pay_out(ctx: Context<'_>, amount: i64) -> Result<i64, Error> {
    let guild_id = guild_id(ctx)?;
    let db = &ctx.data().db;
    if amount > 0 {
        Ok(members::add_balance(db, guild_id, ctx.author().id, amount).await?)
    } else {
        Ok(members::get(db, guild_id, ctx.author().id).await?.balance)
    }
}

/// Coins held for a game that takes more than one step. They're kept in the
/// database while the game runs; whatever hasn't been paid out when this is
/// dropped (an error, a panic) goes back to the players, and anything still
/// held when the bot restarts is returned at startup.
pub(super) struct Stakes {
    db: SqlitePool,
    guild_id: GuildId,
    held: Vec<i64>,
}

impl Stakes {
    pub fn new(ctx: Context<'_>) -> Result<Stakes, Error> {
        Ok(Stakes {
            db: ctx.data().db.clone(),
            guild_id: guild_id(ctx)?,
            held: Vec::new(),
        })
    }

    /// Moves coins from a member's wallet into the pot. False if they can't cover it.
    pub async fn take(&mut self, user_id: UserId, amount: i64) -> Result<bool, Error> {
        match stakes::hold(&self.db, self.guild_id, user_id, amount, util::now()).await? {
            Some(id) => {
                self.held.push(id);
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// Ends the game: empties the pot and pays these amounts, all at once.
    pub async fn pay(&mut self, payouts: &[(UserId, i64)]) -> Result<(), Error> {
        if !stakes::settle(&self.db, self.guild_id, &self.held, payouts).await? {
            return Err("a game's stakes were already settled".into());
        }
        self.held.clear();
        Ok(())
    }

    /// Gives everything in the pot back.
    pub async fn refund(&mut self) -> Result<(), Error> {
        stakes::refund(&self.db, &self.held).await?;
        self.held.clear();
        Ok(())
    }
}

impl Drop for Stakes {
    fn drop(&mut self) {
        if self.held.is_empty() {
            return;
        }
        let (db, held) = (self.db.clone(), std::mem::take(&mut self.held));
        // If the runtime is gone the bot is stopping; startup returns them instead.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                if let Err(e) = stakes::refund(&db, &held).await {
                    warn!("Couldn't return the coins of an unfinished game: {e}");
                }
            });
        }
    }
}

/// "You won 50 coins." / "You lost 50 coins." / "It's a tie. Your bet is back."
fn result_line(bet: i64, payout: i64, currency: &str) -> (String, serenity::Colour) {
    match payout - bet {
        0 => ("It's a tie. Your bet is back.".to_string(), ui::NEUTRAL),
        net if net > 0 => (
            format!("You won **{}**.", ui::money(net, currency)),
            ui::SUCCESS,
        ),
        _ => (
            format!("You lost **{}**.", ui::money(bet, currency)),
            ui::DANGER,
        ),
    }
}

pub(super) fn finish_embed(
    text: String,
    bet: i64,
    payout: i64,
    balance: i64,
    currency: &str,
) -> CreateEmbed {
    let (line, colour) = result_line(bet, payout, currency);
    CreateEmbed::new()
        .colour(colour)
        .description(format!("{text}\n\n{line}"))
        .footer(ui::footer(format!(
            "Wallet {}",
            ui::money(balance, currency)
        )))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, poise::ChoiceParameter)]
pub enum Side {
    Heads,
    Tails,
}

/// Call heads or tails. Win and you double your bet.
#[poise::command(slash_command, guild_only, category = "Games")]
pub async fn coinflip(
    ctx: Context<'_>,
    #[description = "Heads or tails?"] call: Side,
    #[description = "How much to bet"]
    #[min = 1]
    bet: i64,
) -> Result<(), Error> {
    let currency = currency(ctx).await?;
    take_bet(ctx, bet, &currency).await?;
    let landed = if fastrand::bool() {
        Side::Heads
    } else {
        Side::Tails
    };
    let payout = if landed == call { bet * 2 } else { 0 };
    let balance = pay_out(ctx, payout).await?;
    let word = match landed {
        Side::Heads => "heads",
        Side::Tails => "tails",
    };
    let text = format!("The coin landed on **{word}**.");
    ui::send(ctx, finish_embed(text, bet, payout, balance, &currency)).await
}

/// Roll two dice against the bot. Higher total doubles your bet.
#[poise::command(slash_command, guild_only, category = "Games")]
pub async fn dice(
    ctx: Context<'_>,
    #[description = "How much to bet"]
    #[min = 1]
    bet: i64,
) -> Result<(), Error> {
    let currency = currency(ctx).await?;
    take_bet(ctx, bet, &currency).await?;
    let roll = || (fastrand::u8(1..=6), fastrand::u8(1..=6));
    let (you, bot) = (roll(), roll());
    let (you_total, bot_total) = (you.0 + you.1, bot.0 + bot.1);
    let payout = match you_total.cmp(&bot_total) {
        std::cmp::Ordering::Greater => bet * 2,
        std::cmp::Ordering::Equal => bet,
        std::cmp::Ordering::Less => 0,
    };
    let balance = pay_out(ctx, payout).await?;
    let text = format!(
        "**You** rolled `{}` `{}` · {you_total}\n**Aperture** rolled `{}` `{}` · {bot_total}",
        you.0, you.1, bot.0, bot.1
    );
    ui::send(ctx, finish_embed(text, bet, payout, balance, &currency)).await
}

const SLOT_SYMBOLS: [&str; 6] = ["◆", "●", "▲", "■", "♣", "7"];

/// Total return (including the stake) for a slots spin.
fn slots_payout(reels: [usize; 3], bet: i64) -> i64 {
    let [a, b, c] = reels;
    let seven = SLOT_SYMBOLS.len() - 1;
    if a == b && b == c {
        if a == seven { bet * 20 } else { bet * 8 }
    } else if a == b || b == c || a == c {
        bet * 3 / 2
    } else {
        0
    }
}

/// Spin three reels. Two of a kind pays 1.5×, three pays 8×, three 7s pay 20×.
#[poise::command(slash_command, guild_only, category = "Games")]
pub async fn slots(
    ctx: Context<'_>,
    #[description = "How much to bet"]
    #[min = 1]
    bet: i64,
) -> Result<(), Error> {
    let currency = currency(ctx).await?;
    take_bet(ctx, bet, &currency).await?;
    let reels = [
        fastrand::usize(..SLOT_SYMBOLS.len()),
        fastrand::usize(..SLOT_SYMBOLS.len()),
        fastrand::usize(..SLOT_SYMBOLS.len()),
    ];
    let payout = slots_payout(reels, bet);
    let balance = pay_out(ctx, payout).await?;
    let text = format!(
        "## `{}`  `{}`  `{}`",
        SLOT_SYMBOLS[reels[0]], SLOT_SYMBOLS[reels[1]], SLOT_SYMBOLS[reels[2]]
    );
    ui::send(ctx, finish_embed(text, bet, payout, balance, &currency)).await
}

// --- Blackjack ------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct Card {
    rank: u8,
    suit: u8,
}

impl Card {
    fn label(self) -> String {
        let rank = match self.rank {
            1 => "A".to_string(),
            11 => "J".to_string(),
            12 => "Q".to_string(),
            13 => "K".to_string(),
            n => n.to_string(),
        };
        let suit = ["♠", "♥", "♦", "♣"][self.suit as usize % 4];
        format!("`{rank}{suit}`")
    }
}

fn new_deck() -> Vec<Card> {
    let mut deck: Vec<Card> = (0..4)
        .flat_map(|suit| (1..=13).map(move |rank| Card { rank, suit }))
        .collect();
    fastrand::shuffle(&mut deck);
    deck
}

/// Best total for a hand, counting aces as 11 when that doesn't bust.
fn hand_value(hand: &[Card]) -> u8 {
    let mut total: u8 = hand.iter().map(|c| c.rank.min(10)).sum();
    if hand.iter().any(|c| c.rank == 1) && total + 10 <= 21 {
        total += 10;
    }
    total
}

fn show(hand: &[Card]) -> String {
    hand.iter().map(|c| c.label()).collect::<Vec<_>>().join(" ")
}

struct Table {
    deck: Vec<Card>,
    player: Vec<Card>,
    dealer: Vec<Card>,
    bet: i64,
}

impl Table {
    fn draw(&mut self) -> Card {
        self.deck.pop().unwrap_or(Card { rank: 10, suit: 0 })
    }

    fn embed(&self, reveal: bool, currency: &str) -> CreateEmbed {
        let dealer = if reveal {
            format!(
                "**Dealer** · {}\n{}",
                hand_value(&self.dealer),
                show(&self.dealer)
            )
        } else {
            format!("**Dealer** · ?\n{} `??`", self.dealer[0].label())
        };
        ui::info(format!(
            "**You** · {}\n{}\n\n{dealer}",
            hand_value(&self.player),
            show(&self.player)
        ))
        .title("Blackjack")
        .footer(ui::footer(format!("Bet {}", ui::money(self.bet, currency))))
    }

    /// Plays out the dealer's hand and returns the payout (including the stake).
    fn settle(&mut self) -> i64 {
        let player = hand_value(&self.player);
        if player > 21 {
            return 0;
        }
        let natural = player == 21 && self.player.len() == 2;
        let dealer_natural = hand_value(&self.dealer) == 21 && self.dealer.len() == 2;
        if natural && !dealer_natural {
            return self.bet * 5 / 2;
        }
        while hand_value(&self.dealer) < 17 {
            let card = self.draw();
            self.dealer.push(card);
        }
        let dealer = hand_value(&self.dealer);
        if dealer > 21 || player > dealer {
            self.bet * 2
        } else if player == dealer {
            self.bet
        } else {
            0
        }
    }
}

fn blackjack_buttons(prefix: &str, can_double: bool) -> Vec<CreateActionRow> {
    vec![CreateActionRow::Buttons(vec![
        CreateButton::new(format!("{prefix}:hit"))
            .label("Hit")
            .style(ButtonStyle::Primary),
        CreateButton::new(format!("{prefix}:stand"))
            .label("Stand")
            .style(ButtonStyle::Secondary),
        CreateButton::new(format!("{prefix}:double"))
            .label("Double")
            .style(ButtonStyle::Secondary)
            .disabled(!can_double),
    ])]
}

/// Play blackjack against the dealer. Blackjack pays 3:2.
#[poise::command(slash_command, guild_only, category = "Games")]
pub async fn blackjack(
    ctx: Context<'_>,
    #[description = "How much to bet"]
    #[min = 1]
    bet: i64,
) -> Result<(), Error> {
    let currency = currency(ctx).await?;
    if bet > MAX_BET {
        bail!(
            "The most you can bet at once is **{}**.",
            ui::money(MAX_BET, &currency)
        );
    }
    let author = ctx.author().id;
    let guild_id = guild_id(ctx)?;
    let db = &ctx.data().db;
    let mut stakes = Stakes::new(ctx)?;
    if !stakes.take(author, bet).await? {
        let balance = members::get(db, guild_id, author).await?.balance;
        bail!(
            "You can't cover that bet. Your wallet has **{}**.",
            ui::money(balance, &currency)
        );
    }

    let mut table = Table {
        deck: new_deck(),
        player: Vec::new(),
        dealer: Vec::new(),
        bet,
    };
    for _ in 0..2 {
        let card = table.draw();
        table.player.push(card);
        let card = table.draw();
        table.dealer.push(card);
    }

    let prefix = format!("{}:bj", ctx.id());
    let mut presses = live::Presses::new(ctx, &prefix);
    let mut message = live::LiveMessage::new(ctx);
    let mut last_press = None;

    // A natural (or the dealer's) ends the hand straight away.
    if hand_value(&table.player) != 21 && hand_value(&table.dealer) != 21 {
        let wallet = members::get(db, guild_id, author).await?.balance;
        message
            .show(
                None,
                table.embed(false, &currency),
                blackjack_buttons(&prefix, wallet >= bet),
            )
            .await?;
        while let Some(press) = presses.within(Duration::from_secs(60)).await {
            if press.user.id != author {
                live::whisper(
                    ctx,
                    &press,
                    ui::error("This isn't your hand. Start your own with `/blackjack`."),
                )
                .await;
                continue;
            }
            match live::action(&press) {
                "hit" => {
                    let card = table.draw();
                    table.player.push(card);
                    if hand_value(&table.player) >= 21 {
                        last_press = Some(press);
                        break;
                    }
                    let rows = blackjack_buttons(&prefix, false);
                    message
                        .show(Some(press), table.embed(false, &currency), rows)
                        .await?;
                }
                "double" if table.player.len() == 2 => {
                    if !stakes.take(author, bet).await? {
                        let wallet = members::get(db, guild_id, author).await?.balance;
                        live::whisper(
                            ctx,
                            &press,
                            ui::error(format!(
                                "Doubling costs another **{}**, and your wallet has **{}**. Hit or stand instead.",
                                ui::money(bet, &currency),
                                ui::money(wallet, &currency)
                            )),
                        )
                        .await;
                        continue;
                    }
                    table.bet *= 2;
                    let card = table.draw();
                    table.player.push(card);
                    last_press = Some(press);
                    break;
                }
                "double" => live::acknowledge(ctx, &press).await,
                _ => {
                    last_press = Some(press);
                    break;
                }
            }
        }
    }

    let payout = table.settle();
    stakes.pay(&[(author, payout)]).await?;
    let balance = members::get(db, guild_id, author).await?.balance;
    let (line, colour) = result_line(table.bet, payout, &currency);
    let embed = table
        .embed(true, &currency)
        .colour(colour)
        .description(format!("{}\n\n{line}", embed_text(&table)))
        .footer(ui::footer(format!(
            "Wallet {}",
            ui::money(balance, &currency)
        )));
    message.show(last_press, embed, Vec::new()).await
}

fn embed_text(table: &Table) -> String {
    format!(
        "**You** · {}\n{}\n\n**Dealer** · {}\n{}",
        hand_value(&table.player),
        show(&table.player),
        hand_value(&table.dealer),
        show(&table.dealer)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(rank: u8) -> Card {
        Card { rank, suit: 0 }
    }

    #[test]
    fn counts_hands() {
        assert_eq!(hand_value(&[card(1), card(13)]), 21);
        assert_eq!(hand_value(&[card(1), card(1), card(9)]), 21);
        assert_eq!(hand_value(&[card(1), card(5), card(10)]), 16);
        assert_eq!(hand_value(&[card(10), card(12), card(2)]), 22);
    }

    #[test]
    fn pays_slots() {
        assert_eq!(slots_payout([5, 5, 5], 10), 200);
        assert_eq!(slots_payout([0, 0, 0], 10), 80);
        assert_eq!(slots_payout([0, 1, 0], 10), 15);
        assert_eq!(slots_payout([0, 1, 2], 10), 0);
    }
}

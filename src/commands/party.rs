//! Quick fun commands: /8ball, /rps, /roll and /choose.

use super::economy::currency;
use super::games::{finish_embed, pay_out, take_bet};
use crate::data::{Context, Error};
use crate::error::bail;
use crate::ui;

const EIGHT_BALL: [&str; 20] = [
    "It is certain.",
    "Without a doubt.",
    "Yes, definitely.",
    "You may rely on it.",
    "As I see it, yes.",
    "Most likely.",
    "Outlook good.",
    "Yes.",
    "Signs point to yes.",
    "It is decidedly so.",
    "Reply hazy, try again.",
    "Ask again later.",
    "Better not tell you now.",
    "Cannot predict now.",
    "Concentrate and ask again.",
    "Don't count on it.",
    "My reply is no.",
    "My sources say no.",
    "Outlook not so good.",
    "Very doubtful.",
];

/// Ask the magic 8-ball a yes-or-no question
#[poise::command(slash_command, rename = "8ball", category = "Fun")]
pub async fn eight_ball(
    ctx: Context<'_>,
    #[description = "Your yes-or-no question"]
    #[max_length = 250]
    question: String,
) -> Result<(), Error> {
    let answer = EIGHT_BALL[fastrand::usize(..EIGHT_BALL.len())];
    let embed = ui::info(format!("> {}\n\n🎱 **{answer}**", question.trim())).footer(ui::footer(
        format!("Asked by {}", ctx.author().display_name()),
    ));
    ui::send(ctx, embed).await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, poise::ChoiceParameter)]
pub enum Hand {
    #[name = "Rock"]
    Rock,
    #[name = "Paper"]
    Paper,
    #[name = "Scissors"]
    Scissors,
}

impl Hand {
    pub(super) const ALL: [Hand; 3] = [Hand::Rock, Hand::Paper, Hand::Scissors];

    pub(super) fn emoji(self) -> &'static str {
        match self {
            Hand::Rock => "🪨",
            Hand::Paper => "📄",
            Hand::Scissors => "✂️",
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Hand::Rock => "rock",
            Hand::Paper => "paper",
            Hand::Scissors => "scissors",
        }
    }

    pub(super) fn beats(self, other: Hand) -> bool {
        matches!(
            (self, other),
            (Hand::Rock, Hand::Scissors)
                | (Hand::Paper, Hand::Rock)
                | (Hand::Scissors, Hand::Paper)
        )
    }
}

/// Play rock, paper, scissors against the bot, with an optional bet
#[poise::command(slash_command, guild_only, category = "Fun")]
pub async fn rps(
    ctx: Context<'_>,
    #[description = "Your move"] hand: Hand,
    #[description = "Coins to bet. A win doubles it, a tie gives it back."]
    #[min = 1]
    bet: Option<i64>,
) -> Result<(), Error> {
    let bot = Hand::ALL[fastrand::usize(..3)];
    let text = format!(
        "**You** {} {}\n**Aperture** {} {}",
        hand.emoji(),
        hand.name(),
        bot.emoji(),
        bot.name()
    );

    let Some(bet) = bet else {
        let (line, colour) = if hand == bot {
            ("It's a tie.", ui::NEUTRAL)
        } else if hand.beats(bot) {
            ("You win.", ui::SUCCESS)
        } else {
            ("You lose.", ui::DANGER)
        };
        let embed = ui::info(format!("{text}\n\n{line}")).colour(colour);
        return ui::send(ctx, embed).await;
    };

    let currency = currency(ctx).await?;
    take_bet(ctx, bet, &currency).await?;
    let payout = if hand == bot {
        bet
    } else if hand.beats(bot) {
        bet * 2
    } else {
        0
    };
    let balance = pay_out(ctx, payout).await?;
    ui::send(ctx, finish_embed(text, bet, payout, balance, &currency)).await
}

/// A parsed dice expression such as `2d6+3`.
#[derive(Debug, PartialEq, Eq)]
pub struct Dice {
    pub count: u32,
    pub sides: u32,
    pub modifier: i64,
}

/// Parses `d20`, `2d6`, `4d8+2` or `1d100-5`. Allows up to 100 dice of up to 1000 sides.
pub fn parse_dice(input: &str) -> Option<Dice> {
    let input: String = input
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_lowercase();
    let (count, rest) = input.split_once('d')?;
    let count = if count.is_empty() {
        1
    } else {
        count.parse().ok()?
    };
    let (sides, modifier) = match rest.find(['+', '-']) {
        Some(at) => {
            let (sides, modifier) = rest.split_at(at);
            (sides, modifier.parse::<i64>().ok()?)
        }
        None => (rest, 0),
    };
    let sides: u32 = sides.parse().ok()?;
    let valid =
        (1..=100).contains(&count) && (2..=1000).contains(&sides) && modifier.abs() <= 10_000;
    valid.then_some(Dice {
        count,
        sides,
        modifier,
    })
}

/// Roll dice, e.g. d20, 2d6 or 4d8+2
#[poise::command(slash_command, category = "Fun")]
pub async fn roll(
    ctx: Context<'_>,
    #[description = "Dice to roll, like d20, 2d6 or 4d8+2 (default 1d6)"]
    #[max_length = 20]
    dice: Option<String>,
) -> Result<(), Error> {
    let expression = dice.unwrap_or_else(|| "1d6".to_string());
    let Some(parsed) = parse_dice(&expression) else {
        bail!(
            "I couldn't read `{expression}`. Try something like `d20`, `2d6` or `4d8+2` (up to 100 dice with up to 1000 sides)."
        );
    };
    let rolls: Vec<u32> = (0..parsed.count)
        .map(|_| fastrand::u32(1..=parsed.sides))
        .collect();
    let total = rolls.iter().map(|r| i64::from(*r)).sum::<i64>() + parsed.modifier;

    let mut shown: Vec<String> = rolls.iter().take(30).map(|r| format!("`{r}`")).collect();
    if rolls.len() > 30 {
        shown.push(format!("and {} more", rolls.len() - 30));
    }
    let modifier = match parsed.modifier {
        0 => String::new(),
        m if m > 0 => format!(" + {m}"),
        m => format!(" − {}", m.abs()),
    };
    let label = format!(
        "{}d{}{}",
        parsed.count,
        parsed.sides,
        match parsed.modifier {
            0 => String::new(),
            m if m > 0 => format!("+{m}"),
            m => m.to_string(),
        }
    );
    let embed = ui::info(format!(
        "🎲 {}{modifier}\n\n**Total {}**",
        shown.join(" "),
        ui::num(total)
    ))
    .footer(ui::footer(label));
    ui::send(ctx, embed).await
}

/// Let the bot pick between options
#[poise::command(slash_command, category = "Fun")]
pub async fn choose(
    ctx: Context<'_>,
    #[description = "Options separated by | or commas, e.g. pizza | tacos | sushi"]
    #[max_length = 1000]
    options: String,
) -> Result<(), Error> {
    let separator = if options.contains('|') { '|' } else { ',' };
    let choices: Vec<&str> = options
        .split(separator)
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .collect();
    if choices.len() < 2 {
        bail!("Give me at least two options, separated by `|` or commas.");
    }
    let pick = choices[fastrand::usize(..choices.len())];
    let embed = ui::info(format!("I pick **{}**.", ui::truncate(pick, 200))).footer(ui::footer(
        format!("Chose from {}", ui::plural(choices.len() as i64, "option")),
    ));
    ui::send(ctx, embed).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dice() {
        assert_eq!(
            parse_dice("d20"),
            Some(Dice {
                count: 1,
                sides: 20,
                modifier: 0
            })
        );
        assert_eq!(
            parse_dice("2D6 + 3"),
            Some(Dice {
                count: 2,
                sides: 6,
                modifier: 3
            })
        );
        assert_eq!(
            parse_dice("4d8-2"),
            Some(Dice {
                count: 4,
                sides: 8,
                modifier: -2
            })
        );
        assert_eq!(parse_dice("0d6"), None);
        assert_eq!(parse_dice("101d6"), None);
        assert_eq!(parse_dice("2d1"), None);
        assert_eq!(parse_dice("hello"), None);
        assert_eq!(parse_dice("2d6+"), None);
    }

    #[test]
    fn hands_beat_each_other() {
        assert!(Hand::Rock.beats(Hand::Scissors));
        assert!(Hand::Paper.beats(Hand::Rock));
        assert!(Hand::Scissors.beats(Hand::Paper));
        assert!(!Hand::Rock.beats(Hand::Rock));
        assert!(!Hand::Rock.beats(Hand::Paper));
    }
}

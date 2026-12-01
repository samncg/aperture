//! The bot's visual language. Every message goes through these helpers so the
//! look stays consistent: a quiet neutral stripe for information, and colour
//! only when it carries meaning (success, caution, danger).

use poise::serenity_prelude as serenity;
use serenity::{Colour, CreateEmbed, CreateEmbedAuthor, CreateEmbedFooter, User};

use crate::data::{Context, Error};

/// Matches Discord's dark embed background, so informational embeds look borderless.
pub const NEUTRAL: Colour = Colour::new(0x2B2D31);
pub const SUCCESS: Colour = Colour::new(0x3BA55D);
pub const CAUTION: Colour = Colour::new(0xF0B232);
pub const DANGER: Colour = Colour::new(0xED4245);

pub fn info(text: impl Into<String>) -> CreateEmbed {
    CreateEmbed::new().colour(NEUTRAL).description(text)
}

pub fn success(text: impl Into<String>) -> CreateEmbed {
    CreateEmbed::new().colour(SUCCESS).description(text)
}

pub fn caution(text: impl Into<String>) -> CreateEmbed {
    CreateEmbed::new().colour(CAUTION).description(text)
}

pub fn error(text: impl Into<String>) -> CreateEmbed {
    CreateEmbed::new().colour(DANGER).description(text)
}

/// A neutral embed headed by a user's name and avatar.
pub fn profile(user: &User) -> CreateEmbed {
    CreateEmbed::new()
        .colour(NEUTRAL)
        .author(CreateEmbedAuthor::new(user.display_name()).icon_url(user.face()))
}

pub fn footer(text: impl Into<String>) -> CreateEmbedFooter {
    CreateEmbedFooter::new(text)
}

pub async fn send(ctx: Context<'_>, embed: CreateEmbed) -> Result<(), Error> {
    ctx.send(poise::CreateReply::default().embed(embed)).await?;
    Ok(())
}

/// Sends a reply only the person who ran the command can see.
pub async fn send_private(ctx: Context<'_>, embed: CreateEmbed) -> Result<(), Error> {
    ctx.send(poise::CreateReply::default().embed(embed).ephemeral(true))
        .await?;
    Ok(())
}

/// Formats a number with thousands separators: 12450 -> "12,450".
pub fn num(value: i64) -> String {
    let digits = value.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if value < 0 {
        out.push('-');
    }
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// "1,250 coins"
pub fn money(amount: i64, currency: &str) -> String {
    format!("{} {}", num(amount), currency)
}

/// A slim text progress bar, e.g. "▰▰▰▰▱▱▱▱▱▱".
pub fn progress_bar(current: i64, total: i64, width: usize) -> String {
    let filled = if total <= 0 {
        0
    } else {
        ((current.clamp(0, total) as f64 / total as f64) * width as f64).round() as usize
    };
    format!("{}{}", "▰".repeat(filled), "▱".repeat(width - filled))
}

/// A Discord timestamp that renders in each reader's own timezone.
/// Styles: 'R' relative ("in 3 hours"), 'f' short date-time, 'D' long date.
pub fn timestamp(unix: i64, style: char) -> String {
    format!("<t:{unix}:{style}>")
}

/// Shortens text to `max` characters, adding an ellipsis when cut.
pub fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

/// "1 warning" / "3 warnings"
pub fn plural(count: i64, word: &str) -> String {
    if count == 1 {
        format!("{} {word}", num(count))
    } else {
        format!("{} {word}s", num(count))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_numbers() {
        assert_eq!(num(0), "0");
        assert_eq!(num(999), "999");
        assert_eq!(num(1000), "1,000");
        assert_eq!(num(1234567), "1,234,567");
        assert_eq!(num(-45000), "-45,000");
    }

    #[test]
    fn draws_progress() {
        assert_eq!(progress_bar(0, 100, 4), "▱▱▱▱");
        assert_eq!(progress_bar(50, 100, 4), "▰▰▱▱");
        assert_eq!(progress_bar(150, 100, 4), "▰▰▰▰");
    }

    #[test]
    fn truncates() {
        assert_eq!(truncate("hello", 10), "hello");
        assert_eq!(truncate("hello world", 6), "hello…");
    }
}

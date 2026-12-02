//! Customisable messages: placeholders, colours, and turning a saved template
//! into something the bot can send.

use poise::serenity_prelude as serenity;
use serenity::{Colour, CreateEmbed, CreateEmbedFooter, CreateMessage, User};

use crate::db::utility::Template;
use crate::{ui, util};

/// Values available to placeholders.
#[derive(Default)]
pub struct Vars<'a> {
    pub user: Option<&'a User>,
    pub server: &'a str,
    pub member_count: u64,
}

pub const PLACEHOLDER_HELP: &str = "{user} {username} {server} {membercount} {date} {time}";

/// Fills in placeholders and turns a typed `\n` into a line break.
pub fn render(text: &str, vars: &Vars<'_>) -> String {
    let now = util::now();
    let mut out = text
        .replace("\\n", "\n")
        .replace("{server}", vars.server)
        .replace("{membercount}", &ui::num(vars.member_count as i64))
        .replace("{date}", &ui::timestamp(now, 'D'))
        .replace("{time}", &ui::timestamp(now, 't'));
    if let Some(user) = vars.user {
        out = out
            .replace("{user}", &format!("<@{}>", user.id))
            .replace("{username}", user.display_name());
    }
    out
}

/// Accepts `#5865F2`, `5865F2` or a colour name.
pub fn parse_colour(input: &str) -> Option<Colour> {
    let input = input.trim().to_lowercase();
    let named = match input.as_str() {
        "neutral" | "default" => Some(ui::NEUTRAL),
        "green" => Some(ui::SUCCESS),
        "red" => Some(ui::DANGER),
        "yellow" | "gold" | "amber" => Some(ui::CAUTION),
        "blue" => Some(Colour::new(0x3B82F6)),
        "blurple" => Some(Colour::new(0x5865F2)),
        "purple" => Some(Colour::new(0x8B5CF6)),
        "pink" => Some(Colour::new(0xEC4899)),
        "orange" => Some(Colour::new(0xF97316)),
        "white" => Some(Colour::new(0xF2F3F5)),
        "black" => Some(Colour::new(0x111214)),
        "grey" | "gray" => Some(Colour::new(0x80848E)),
        _ => None,
    };
    named.or_else(|| {
        let hex = input.trim_start_matches('#');
        (hex.len() == 6)
            .then(|| u32::from_str_radix(hex, 16).ok())
            .flatten()
            .map(Colour::new)
    })
}

/// Checks a template's fields before saving, returning a readable problem.
pub fn validate(template: &Template) -> Result<(), String> {
    if let Some(colour) = &template.colour
        && parse_colour(colour).is_none()
    {
        return Err(format!(
            "I don't recognise the colour **{colour}**. Use a hex code like `#5865F2` or a name like `blue`."
        ));
    }
    if let Some(image) = &template.image
        && !(image.starts_with("https://") || image.starts_with("http://"))
    {
        return Err("The image needs to be a full link starting with `https://`.".to_string());
    }
    if template.plain && template.body.chars().count() > 2000 {
        return Err("Plain messages can be at most 2,000 characters.".to_string());
    }
    Ok(())
}

pub fn embed(template: &Template, vars: &Vars<'_>) -> CreateEmbed {
    let colour = template
        .colour
        .as_deref()
        .and_then(parse_colour)
        .unwrap_or(ui::NEUTRAL);
    let mut embed = CreateEmbed::new()
        .colour(colour)
        .description(render(&template.body, vars));
    if let Some(title) = &template.title {
        embed = embed.title(render(title, vars));
    }
    if let Some(image) = &template.image {
        embed = embed.image(image);
    }
    if let Some(footer) = &template.footer {
        embed = embed.footer(CreateEmbedFooter::new(render(footer, vars)));
    }
    embed
}

pub fn message(template: &Template, vars: &Vars<'_>) -> CreateMessage {
    if template.plain {
        CreateMessage::new().content(render(&template.body, vars))
    } else {
        CreateMessage::new().embed(embed(template, vars))
    }
}

/// The countdown card. While running, Discord's relative timestamp ticks down
/// live for every reader.
pub fn countdown_embed(title: &str, ends_at: i64, ended: bool) -> CreateEmbed {
    let description = if ended {
        format!("Ended {}", ui::timestamp(ends_at, 'f'))
    } else {
        format!(
            "## {}
{}",
            ui::timestamp(ends_at, 'R'),
            ui::timestamp(ends_at, 'F')
        )
    };
    let colour = if ended { ui::SUCCESS } else { ui::NEUTRAL };
    CreateEmbed::new()
        .colour(colour)
        .title(title)
        .description(description)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_placeholders() {
        let vars = Vars {
            user: None,
            server: "Aperture",
            member_count: 1234,
        };
        assert_eq!(
            render("Hi {server}\\nWe're {membercount}", &vars),
            "Hi Aperture\nWe're 1,234"
        );
    }

    #[test]
    fn parses_colours() {
        assert_eq!(parse_colour("#5865F2"), Some(Colour::new(0x5865F2)));
        assert_eq!(parse_colour("5865f2"), Some(Colour::new(0x5865F2)));
        assert_eq!(parse_colour("red"), Some(ui::DANGER));
        assert_eq!(parse_colour("#12345"), None);
        assert_eq!(parse_colour("sparkly"), None);
    }
}

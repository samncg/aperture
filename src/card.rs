//! Rank cards: a minimal dark card drawn as SVG and rendered to PNG with resvg.
//! Text uses the system's fonts (Segoe UI on Windows, the usual sans-serif on Linux).

use std::sync::{Arc, OnceLock};

use base64::Engine;
use poise::serenity_prelude::User;
use resvg::{tiny_skia, usvg};

use crate::data::Error;
use crate::ui;

const WIDTH: u32 = 900;
const HEIGHT: u32 = 260;
/// Rendered at 2× for sharp text on high-density screens.
const SCALE: f32 = 2.0;
const FONT: &str = "Inter, 'Segoe UI', 'Helvetica Neue', Roboto, Arial, sans-serif";

pub struct RankCard {
    pub user: User,
    pub avatar_png: Option<Vec<u8>>,
    pub level: i64,
    pub rank: i64,
    pub into_level: i64,
    pub level_span: i64,
    pub total_points: i64,
    pub boosted: bool,
}

fn fonts() -> Arc<usvg::fontdb::Database> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_system_fonts();
            Arc::new(db)
        })
        .clone()
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Downloads a member's avatar as a 256px PNG.
pub async fn fetch_avatar(client: &reqwest::Client, user: &User) -> Option<Vec<u8>> {
    let url = user.face();
    let base = url.split('?').next().unwrap_or(&url);
    let png = if base.ends_with(".gif") || base.ends_with(".webp") {
        format!(
            "{}.png",
            base.rsplit_once('.').map_or(base, |(stem, _)| stem)
        )
    } else {
        base.to_string()
    };
    let response = client.get(format!("{png}?size=256")).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    response.bytes().await.ok().map(|b| b.to_vec())
}

fn svg(card: &RankCard) -> String {
    let name = escape(&ui::truncate(card.user.display_name(), 22));
    let handle = escape(&card.user.name);
    let initial = escape(
        &card
            .user
            .display_name()
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .to_string(),
    );

    let (bar_x, bar_y, bar_w, bar_h) = (250.0_f64, 166.0, 600.0, 16.0);
    let fraction = if card.level_span > 0 {
        (card.into_level as f64 / card.level_span as f64).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let fill_w = (bar_w * fraction).max(bar_h);

    let avatar = match &card.avatar_png {
        Some(bytes) => format!(
            r#"<image href="data:image/png;base64,{}" x="54" y="50" width="160" height="160" clip-path="url(#avatar)" preserveAspectRatio="xMidYMid slice"/>"#,
            base64::engine::general_purpose::STANDARD.encode(bytes)
        ),
        None => format!(
            r##"<circle cx="134" cy="130" r="80" fill="#3A3C42"/><text x="134" y="148" text-anchor="middle" font-family="{FONT}" font-size="56" font-weight="600" fill="#DBDEE1">{initial}</text>"##
        ),
    };
    let boost = if card.boosted {
        format!(
            r##"<rect x="250" y="112" width="118" height="26" rx="13" fill="#FFFFFF" fill-opacity="0.08"/><text x="309" y="130" text-anchor="middle" font-family="{FONT}" font-size="14" font-weight="600" fill="#DBDEE1">2× BOOST</text>"##
        )
    } else {
        String::new()
    };
    let handle_x = if card.boosted { 380 } else { 250 };

    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{WIDTH}" height="{HEIGHT}" viewBox="0 0 {WIDTH} {HEIGHT}">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0" stop-color="#26272B"/>
      <stop offset="1" stop-color="#18191C"/>
    </linearGradient>
    <linearGradient id="bar" x1="0" y1="0" x2="1" y2="0">
      <stop offset="0" stop-color="#FFFFFF"/>
      <stop offset="1" stop-color="#C4C9D2"/>
    </linearGradient>
    <radialGradient id="glow" cx="0.15" cy="0.5" r="0.6">
      <stop offset="0" stop-color="#FFFFFF" stop-opacity="0.05"/>
      <stop offset="1" stop-color="#FFFFFF" stop-opacity="0"/>
    </radialGradient>
    <clipPath id="avatar"><circle cx="134" cy="130" r="80"/></clipPath>
  </defs>
  <rect width="{WIDTH}" height="{HEIGHT}" rx="28" fill="url(#bg)"/>
  <rect width="{WIDTH}" height="{HEIGHT}" rx="28" fill="url(#glow)"/>
  <rect x="1" y="1" width="{w1}" height="{h1}" rx="27" fill="none" stroke="#FFFFFF" stroke-opacity="0.07" stroke-width="2"/>
  <circle cx="134" cy="130" r="88" fill="none" stroke="#FFFFFF" stroke-opacity="0.12" stroke-width="2"/>
  {avatar}
  <text x="250" y="92" font-family="{FONT}" font-size="36" font-weight="600" fill="#F2F3F5">{name}</text>
  {boost}
  <text x="{handle_x}" y="131" font-family="{FONT}" font-size="18" fill="#949BA4">@{handle}</text>
  <text x="850" y="92" text-anchor="end" font-family="{FONT}">
    <tspan font-size="16" font-weight="600" fill="#80848E" letter-spacing="1.5">RANK </tspan><tspan font-size="36" font-weight="700" fill="#F2F3F5">#{rank}</tspan><tspan dx="22" font-size="16" font-weight="600" fill="#80848E" letter-spacing="1.5">LEVEL </tspan><tspan font-size="36" font-weight="700" fill="#F2F3F5">{level}</tspan>
  </text>
  <rect x="{bar_x}" y="{bar_y}" width="{bar_w}" height="{bar_h}" rx="8" fill="#FFFFFF" fill-opacity="0.08"/>
  <rect x="{bar_x}" y="{bar_y}" width="{fill_w:.1}" height="{bar_h}" rx="8" fill="url(#bar)"/>
  <text x="250" y="214" font-family="{FONT}" font-size="17" fill="#B5BAC1"><tspan font-weight="600" fill="#F2F3F5">{into}</tspan> / {span} points to level {next}</text>
  <text x="850" y="214" text-anchor="end" font-family="{FONT}" font-size="17" fill="#80848E">{total} total</text>
</svg>"##,
        w1 = WIDTH - 2,
        h1 = HEIGHT - 2,
        rank = ui::num(card.rank),
        level = ui::num(card.level),
        into = ui::num(card.into_level),
        span = ui::num(card.level_span),
        next = ui::num(card.level + 1),
        total = ui::num(card.total_points),
    )
}

/// Renders the card to PNG bytes. CPU-bound: call it on a blocking thread.
pub fn render(card: &RankCard) -> Result<Vec<u8>, Error> {
    let options = usvg::Options {
        fontdb: fonts(),
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_str(&svg(card), &options)?;
    let (w, h) = (
        (WIDTH as f32 * SCALE) as u32,
        (HEIGHT as f32 * SCALE) as u32,
    );
    let mut pixmap = tiny_skia::Pixmap::new(w, h).ok_or("couldn't allocate the card image")?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(SCALE, SCALE),
        &mut pixmap.as_mut(),
    );
    Ok(pixmap.encode_png()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> RankCard {
        let mut user = User::default();
        user.name = "aperture_fan".to_string();
        user.global_name = Some("Aperture Fan".to_string());
        RankCard {
            user,
            avatar_png: None,
            level: 12,
            rank: 3,
            into_level: 840,
            level_span: 1300,
            total_points: 8_640,
            boosted: true,
        }
    }

    #[test]
    fn renders_a_png() {
        let png = render(&sample()).unwrap();
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G']));
    }

    /// Writes a preview to target/rank-card-preview.png: `cargo test card -- --ignored`.
    #[test]
    #[ignore]
    fn write_preview() {
        std::fs::write("target/rank-card-preview.png", render(&sample()).unwrap()).unwrap();
    }
}

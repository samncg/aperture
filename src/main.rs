mod card;
mod commands;
mod components;
mod dashboard;
mod data;
mod db;
mod error;
mod events;
mod levels;
mod live;
mod modal;
mod moderation;
mod music;
mod paginate;
mod rpg;
mod tasks;
mod template;
mod ui;
mod util;

use poise::serenity_prelude as serenity;
use serenity::{CreateAllowedMentions, GatewayIntents, GuildId, User};
use songbird::SerenityInit;
use tracing::{error, info};
use tracing_subscriber::EnvFilter;

use crate::data::Data;

#[tokio::main]
async fn main() {
    // A line .env can't read stops loading there, so every setting after it
    // would be silently ignored. Say so once logging is up.
    let env_file = dotenvy::dotenv();

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,serenity=warn")),
        )
        .init();

    match env_file {
        // Name only the setting: the value may be a secret.
        Err(dotenvy::Error::LineParse(line, _)) => error!(
            "Couldn't read the {} line in .env, so it and every line after it were skipped. \
             Put values with backslashes, like Windows paths, in single quotes: NAME='C:\\folder\\file.exe'",
            line.split('=').next().unwrap_or_default().trim()
        ),
        Err(e) if !e.not_found() => error!("Couldn't read .env: {e}"),
        _ => {}
    }

    let Some(token) = util::env_var("DISCORD_TOKEN") else {
        error!("DISCORD_TOKEN is not set. Copy .env.example to .env and paste your bot token.");
        std::process::exit(1);
    };

    let database_url = util::env_var("DATABASE_URL").unwrap_or_else(|| "sqlite:bot.db".to_string());
    let pool = match db::connect(&database_url).await {
        Ok(pool) => pool,
        Err(e) => {
            error!("Couldn't open the database at {database_url}: {e}");
            std::process::exit(1);
        }
    };
    // Games hold bets in the database while they run; any still held now were
    // cut short when the bot last stopped, so give them back.
    match db::stakes::refund_all(&pool).await {
        Ok((0, _)) => {}
        Ok((count, coins)) => info!("Returned {coins} coins from {count} unfinished game bets"),
        Err(e) => error!("Couldn't return bets from unfinished games: {e}"),
    }
    let db_for_shutdown = pool.clone();
    let data = Data::new(pool);
    let dev_guild = dev_guild_id();
    let dashboard = match dashboard::Config::from_env() {
        Ok(config) => config,
        Err(e) => {
            error!("The dashboard is off: {e}");
            None
        }
    };

    let framework = poise::Framework::builder()
        .options(poise::FrameworkOptions {
            commands: commands::all(),
            on_error: |error| Box::pin(error::on_error(error)),
            event_handler: |framework, event| Box::pin(events::handle(framework, event)),
            // Never ping anyone from bot replies.
            allowed_mentions: Some(CreateAllowedMentions::new()),
            ..Default::default()
        })
        .setup(move |ctx, ready, framework| {
            Box::pin(async move {
                let commands = &framework.options().commands;
                match dev_guild {
                    Some(guild_id) => {
                        poise::builtins::register_in_guild(ctx, commands, guild_id).await?;
                        info!("Registered {} commands in guild {guild_id}", commands.len());
                    }
                    None => {
                        poise::builtins::register_globally(ctx, commands).await?;
                        info!("Registered {} commands globally", commands.len());
                    }
                }

                data.load_afk(db::presence::all_afk(&data.db).await?);
                data.load_sticky(db::presence::sticky_channels(&data.db).await?);

                let bot = User::clone(&ready.user);
                tasks::spawn(ctx.clone(), data.clone(), bot);
                if let Some(config) = dashboard {
                    let client_id = ready.application.id.get();
                    dashboard::spawn(config, ctx.clone(), data.clone(), client_id);
                }
                Ok(data)
            })
        })
        .build();

    // MESSAGE_CONTENT and GUILD_MEMBERS are privileged: turn them on in the
    // Developer Portal (Bot page → Privileged Gateway Intents).
    let intents = GatewayIntents::GUILDS
        | GatewayIntents::GUILD_MEMBERS
        | GatewayIntents::GUILD_MESSAGES
        | GatewayIntents::MESSAGE_CONTENT
        | GatewayIntents::GUILD_MODERATION
        | GatewayIntents::GUILD_VOICE_STATES
        | GatewayIntents::GUILD_MESSAGE_REACTIONS;

    // Keep recent messages so deleted and edited messages can be shown in the log.
    let mut cache_settings = serenity::cache::Settings::default();
    cache_settings.max_messages = 200;

    let mut client = match serenity::ClientBuilder::new(token, intents)
        .framework(framework)
        .register_songbird()
        .cache_settings(cache_settings)
        .await
    {
        Ok(client) => client,
        Err(e) => {
            error!("Error creating client: {e}");
            std::process::exit(1);
        }
    };

    let shard_manager = client.shard_manager.clone();
    tokio::spawn(async move {
        shutdown_signal().await;
        info!("Shutting down");
        shard_manager.shutdown_all().await;
    });

    if let Err(e) = client.start().await {
        if matches!(
            e,
            serenity::Error::Gateway(serenity::GatewayError::DisallowedGatewayIntents)
        ) {
            error!(
                "Discord rejected the gateway intents. Open the Developer Portal → your app → Bot, \
                 and turn on \"Server Members Intent\" and \"Message Content Intent\"."
            );
        } else {
            error!("Client error: {e}");
        }
        std::process::exit(1);
    }
    // Flush the write-ahead log so the database file is complete on disk.
    db_for_shutdown.close().await;
    info!("Stopped");
}

/// Waits for Ctrl+C, or SIGTERM from Docker, systemd and other service managers.
async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut terminate) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = terminate.recv() => {}
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// With GUILD_ID set, commands register to that one server and update instantly.
fn dev_guild_id() -> Option<GuildId> {
    util::env_var("GUILD_ID")
        .and_then(|id| id.parse::<u64>().ok())
        .filter(|id| *id != 0)
        .map(GuildId::new)
}

#[cfg(test)]
mod tests {
    /// Every line of the example config must load, and a quoted Windows path
    /// must come through unchanged.
    #[test]
    fn env_example_loads() {
        let example = include_str!("../.env.example");
        for item in dotenvy::from_read_iter(example.as_bytes()) {
            item.expect(".env.example has a line dotenvy can't read");
        }
        let quoted = r"YTDLP_PATH='C:\Users\you\yt-dlp.exe'";
        let (_, value) = dotenvy::from_read_iter(quoted.as_bytes())
            .next()
            .unwrap()
            .unwrap();
        assert_eq!(value, r"C:\Users\you\yt-dlp.exe");
        let unquoted = r"YTDLP_PATH=C:\Users\you\yt-dlp.exe";
        assert!(
            dotenvy::from_read_iter(unquoted.as_bytes())
                .next()
                .unwrap()
                .is_err()
        );
    }
}

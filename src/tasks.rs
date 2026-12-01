use std::sync::Arc;
use std::time::Duration;

use poise::serenity_prelude as serenity;
use serenity::{GuildId, Http, User};
use tracing::{error, warn};

use crate::data::{Data, Error};
use crate::db::{self, moderation as cases_db};
use crate::moderation::{self, Action, Request};
use crate::util;

const CHECK_INTERVAL: Duration = Duration::from_secs(30);

/// Starts the background loop that lifts temporary bans when they expire.
pub fn spawn_temp_ban_expiry(http: Arc<Http>, data: Data, bot: User) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(CHECK_INTERVAL);
        loop {
            interval.tick().await;
            if let Err(e) = lift_expired_bans(&http, &data, &bot).await {
                error!("Temporary ban check failed: {e:?}");
            }
        }
    });
}

async fn lift_expired_bans(http: &Http, data: &Data, bot: &User) -> Result<(), Error> {
    for (guild_id, user_id) in cases_db::expired_temp_bans(&data.db, util::now()).await? {
        let guild_id = GuildId::new(guild_id as u64);
        let user_id = db::user_id(user_id);

        let target = match user_id.to_user(http).await {
            Ok(user) => user,
            Err(e) => {
                warn!("Couldn't look up {user_id} to lift their ban: {e}");
                cases_db::remove_temp_ban(&data.db, guild_id, user_id).await?;
                continue;
            }
        };

        let result = moderation::execute(
            http,
            data,
            Request {
                guild_id,
                guild_name: "",
                target: &target,
                moderator: bot,
                action: Action::Unban,
                reason: Some("Temporary ban expired".to_string()),
                duration_secs: None,
                delete_message_days: 0,
            },
        )
        .await;

        if let Err(e) = result {
            // Already unbanned by hand, or the bot lost access: stop retrying either way.
            warn!("Couldn't lift temporary ban for {user_id} in {guild_id}: {e}");
            cases_db::remove_temp_ban(&data.db, guild_id, user_id).await?;
        }
    }
    Ok(())
}

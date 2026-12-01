use std::fmt;

use poise::serenity_prelude as serenity;
use poise::{CreateReply, FrameworkError};
use tracing::error;

use crate::data::{Context, Data, Error};
use crate::{ui, util};

/// An error meant for the person using the command, shown as-is.
#[derive(Debug)]
pub struct UserError(pub String);

impl fmt::Display for UserError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UserError {}

pub fn user_error(message: impl Into<String>) -> Error {
    Box::new(UserError(message.into()))
}

/// Stops the command and shows the message to the user as a clean error.
macro_rules! bail {
    ($($arg:tt)*) => {
        return Err($crate::error::user_error(format!($($arg)*)))
    };
}
pub(crate) use bail;

pub async fn on_error(error: FrameworkError<'_, Data, Error>) {
    match error {
        FrameworkError::Command { error, ctx, .. } => {
            if let Some(user_error) = error.downcast_ref::<UserError>() {
                reply_error(ctx, &user_error.0).await;
            } else if error
                .downcast_ref::<serenity::Error>()
                .and_then(util::discord_error_code)
                == Some(util::MISSING_PERMISSIONS)
            {
                reply_error(
                    ctx,
                    "I don't have permission to do that. Check my role's permissions and that it sits high enough in the role list.",
                )
                .await;
            } else {
                error!(
                    command = %ctx.command().qualified_name,
                    "Command failed: {error:?}"
                );
                reply_error(
                    ctx,
                    "Something went wrong running that command. Please try again.",
                )
                .await;
            }
        }
        FrameworkError::MissingUserPermissions {
            missing_permissions,
            ctx,
            ..
        } => {
            let message = match missing_permissions {
                Some(perms) => format!(
                    "You need **{}** to use this.",
                    perms.get_permission_names().join(", ")
                ),
                None => "You don't have permission to use this.".to_string(),
            };
            reply_error(ctx, &message).await;
        }
        FrameworkError::MissingBotPermissions {
            missing_permissions,
            ctx,
            ..
        } => {
            reply_error(
                ctx,
                &format!(
                    "I need **{}** to do that.",
                    missing_permissions.get_permission_names().join(", ")
                ),
            )
            .await;
        }
        FrameworkError::CooldownHit {
            remaining_cooldown,
            ctx,
            ..
        } => {
            reply_error(
                ctx,
                &format!(
                    "Slow down. Try again in {}.",
                    util::format_duration(remaining_cooldown.as_secs().max(1))
                ),
            )
            .await;
        }
        FrameworkError::GuildOnly { ctx, .. } => {
            reply_error(ctx, "This command only works inside a server.").await;
        }
        FrameworkError::ArgumentParse { error, ctx, .. } => {
            reply_error(ctx, &format!("That input doesn't look right: {error}")).await;
        }
        FrameworkError::EventHandler { error, .. } => {
            error!("Event handler failed: {error:?}");
        }
        other => {
            if let Err(e) = poise::builtins::on_error(other).await {
                error!("Error while handling an error: {e}");
            }
        }
    }
}

async fn reply_error(ctx: Context<'_>, message: &str) {
    let reply = CreateReply::default()
        .embed(ui::error(message))
        .ephemeral(true);
    if let Err(e) = ctx.send(reply).await {
        error!("Couldn't send error reply: {e}");
    }
}

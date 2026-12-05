//! Messages that change as a game is played: collecting button presses without
//! missing any, and updating the message for as long as the game lasts.

use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use poise::serenity_prelude as serenity;
use poise::{CreateReply, ReplyHandle};
use serenity::futures::{Stream, StreamExt};
use serenity::{
    ChannelId, ComponentInteraction, ComponentInteractionCollector, CreateActionRow, CreateEmbed,
    CreateInteractionResponse, CreateInteractionResponseMessage, EditMessage, Http, MessageId,
};
use tokio::time::Instant;
use tracing::debug;

use crate::data::{Context, Error};

/// Discord lets a command edit its reply for 15 minutes. Past this, edit the
/// message directly instead.
const TOKEN_LIFETIME: Duration = Duration::from_secs(14 * 60);

/// Button presses on one command's buttons, collected from the moment this is
/// created. Presses that arrive while the bot is busy with an earlier one wait
/// their turn instead of being lost.
pub struct Presses {
    stream: PressStream,
    http: Arc<Http>,
}

type PressStream = Pin<Box<dyn Stream<Item = ComponentInteraction> + Send>>;

/// How long presses that were already on their way are answered after a game ends.
const LINGER: Duration = Duration::from_secs(3);

impl Presses {
    /// Collects presses on buttons whose ids start with `prefix`.
    pub fn new(ctx: Context<'_>, prefix: &str) -> Presses {
        let prefix = prefix.to_string();
        let stream = ComponentInteractionCollector::new(ctx)
            .filter(move |press| press.data.custom_id.starts_with(&prefix))
            .stream();
        Presses {
            stream: Box::pin(stream),
            http: ctx.serenity_context().http.clone(),
        }
    }

    /// The next press, or None once `deadline` passes.
    pub async fn until(&mut self, deadline: Instant) -> Option<ComponentInteraction> {
        tokio::time::timeout_at(deadline, self.stream.next())
            .await
            .ok()
            .flatten()
    }

    /// The next press, or None if nobody presses anything for `timeout`.
    pub async fn within(&mut self, timeout: Duration) -> Option<ComponentInteraction> {
        self.until(Instant::now() + timeout).await
    }
}

impl Drop for Presses {
    /// A press made just as the game ended would show as failed. Answer those
    /// quietly for a few more seconds.
    fn drop(&mut self) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let mut stream: PressStream = std::mem::replace(
            &mut self.stream,
            Box::pin(serenity::futures::stream::empty()),
        );
        let http = self.http.clone();
        runtime.spawn(async move {
            let deadline = Instant::now() + LINGER;
            while let Ok(Some(press)) = tokio::time::timeout_at(deadline, stream.next()).await {
                let answer = CreateInteractionResponse::Acknowledge;
                if let Err(e) = press.create_response(http.as_ref(), answer).await {
                    debug!("Couldn't acknowledge a late button press: {e}");
                }
            }
        });
    }
}

/// The last part of a button id: "123:duel:m:4" -> "4".
pub fn action(press: &ComponentInteraction) -> &str {
    press.data.custom_id.rsplit(':').next().unwrap_or_default()
}

/// Answers a press with a message only the presser sees. A failure here only
/// loses the note, so it's logged rather than ending the game.
pub async fn whisper(ctx: Context<'_>, press: &ComponentInteraction, embed: CreateEmbed) {
    let response = CreateInteractionResponse::Message(
        CreateInteractionResponseMessage::new()
            .embed(embed)
            .ephemeral(true),
    );
    if let Err(e) = press.create_response(ctx, response).await {
        debug!("Couldn't answer a button press: {e}");
    }
}

/// Answers a press without changing anything, so it doesn't show as failed.
pub async fn acknowledge(ctx: Context<'_>, press: &ComponentInteraction) {
    if let Err(e) = press
        .create_response(ctx, CreateInteractionResponse::Acknowledge)
        .await
    {
        debug!("Couldn't acknowledge a button press: {e}");
    }
}

/// Takes the buttons off a menu nobody is using anymore. Past 15 minutes
/// Discord no longer allows it, which only leaves idle buttons behind, so a
/// failure is logged rather than reported.
pub async fn close(ctx: Context<'_>, handle: &ReplyHandle<'_>, reply: CreateReply) {
    if let Err(e) = handle.edit(ctx, reply).await {
        debug!("Couldn't close a finished menu: {e}");
    }
}

/// A command's message that is updated as a game goes on.
pub struct LiveMessage<'a> {
    ctx: Context<'a>,
    handle: Option<ReplyHandle<'a>>,
    /// Where the message is, learned from the first press on it.
    message: Option<(ChannelId, MessageId)>,
    started: Instant,
}

impl<'a> LiveMessage<'a> {
    /// A message not sent yet: the first `show` sends it.
    pub fn new(ctx: Context<'a>) -> LiveMessage<'a> {
        LiveMessage {
            ctx,
            handle: None,
            message: None,
            started: Instant::now(),
        }
    }

    /// A message the command has already sent.
    pub fn sent(ctx: Context<'a>, handle: ReplyHandle<'a>) -> LiveMessage<'a> {
        LiveMessage {
            handle: Some(handle),
            ..LiveMessage::new(ctx)
        }
    }

    /// Shows new content: as the answer to a button press if there is one,
    /// otherwise by editing (or first sending) the message.
    pub async fn show(
        &mut self,
        press: Option<ComponentInteraction>,
        embed: CreateEmbed,
        components: Vec<CreateActionRow>,
    ) -> Result<(), Error> {
        if let Some(press) = press {
            self.message = Some((press.channel_id, press.message.id));
            let response = CreateInteractionResponse::UpdateMessage(
                CreateInteractionResponseMessage::new()
                    .content("")
                    .embed(embed.clone())
                    .components(components.clone()),
            );
            match press.create_response(self.ctx, response).await {
                Ok(()) => return Ok(()),
                // Usually a press answered too late; editing the message still works.
                Err(e) => debug!("Couldn't answer a button press, editing instead: {e}"),
            }
        }
        if let Some((channel, message)) = self.message
            && self.started.elapsed() >= TOKEN_LIFETIME
        {
            return self
                .edit_directly(channel, message, embed, components)
                .await;
        }
        let reply = CreateReply::default()
            .content("")
            .embed(embed.clone())
            .components(components.clone());
        let Some(handle) = &self.handle else {
            self.handle = Some(self.ctx.send(reply).await?);
            return Ok(());
        };
        match (handle.edit(self.ctx, reply).await, self.message) {
            (Ok(()), _) => Ok(()),
            (Err(_), Some((channel, message))) => {
                self.edit_directly(channel, message, embed, components)
                    .await
            }
            (Err(e), None) => Err(e.into()),
        }
    }

    async fn edit_directly(
        &self,
        channel: ChannelId,
        message: MessageId,
        embed: CreateEmbed,
        components: Vec<CreateActionRow>,
    ) -> Result<(), Error> {
        let edit = EditMessage::new()
            .content("")
            .embed(embed)
            .components(components);
        channel.edit_message(self.ctx, message, edit).await?;
        Ok(())
    }
}

//! Pop-up forms. Opens a modal from a slash command or a button, waits for the
//! answers, and hands back the submission so the caller can reply to it.

use std::collections::HashMap;
use std::time::Duration;

use poise::serenity_prelude as serenity;
use serenity::{
    ActionRowComponent, CommandInteraction, ComponentInteraction, CreateActionRow, CreateEmbed,
    CreateInputText, CreateInteractionResponse, CreateInteractionResponseMessage, CreateModal,
    InputTextStyle, ModalInteraction, ModalInteractionCollector,
};

use crate::data::{Context, Error};

/// How long someone has to fill in a form.
const FORM_TIMEOUT: Duration = Duration::from_secs(15 * 60);

pub struct Field {
    id: &'static str,
    label: String,
    style: InputTextStyle,
    required: bool,
    max: u16,
    value: Option<String>,
    placeholder: Option<&'static str>,
}

impl Field {
    pub fn short(id: &'static str, label: impl Into<String>) -> Self {
        Self {
            id,
            label: crate::ui::truncate(&label.into(), 45),
            style: InputTextStyle::Short,
            required: true,
            max: 256,
            value: None,
            placeholder: None,
        }
    }

    pub fn paragraph(id: &'static str, label: impl Into<String>) -> Self {
        Self {
            style: InputTextStyle::Paragraph,
            max: 4000,
            ..Self::short(id, label)
        }
    }

    pub fn optional(mut self) -> Self {
        self.required = false;
        self
    }

    pub fn max(mut self, max: u16) -> Self {
        self.max = max;
        self
    }

    pub fn value(mut self, value: Option<String>) -> Self {
        self.value = value.filter(|v| !v.is_empty());
        self
    }

    pub fn placeholder(mut self, placeholder: &'static str) -> Self {
        self.placeholder = Some(placeholder);
        self
    }

    fn build(self) -> CreateActionRow {
        let mut input = CreateInputText::new(self.style, self.label, self.id)
            .required(self.required)
            .max_length(self.max);
        if let Some(value) = self.value {
            input = input.value(value);
        }
        if let Some(placeholder) = self.placeholder {
            input = input.placeholder(placeholder);
        }
        CreateActionRow::InputText(input)
    }
}

/// Where the form is opened from.
pub enum Opener<'a> {
    Command(&'a CommandInteraction),
    Component(&'a ComponentInteraction),
}

pub struct Submission {
    pub interaction: ModalInteraction,
    values: HashMap<String, String>,
}

impl Submission {
    /// The trimmed answer for a field, or None if it was left empty.
    pub fn get(&self, id: &str) -> Option<&str> {
        self.values
            .get(id)
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
    }

    pub async fn reply(
        &self,
        http: &serenity::Http,
        embed: CreateEmbed,
        ephemeral: bool,
    ) -> Result<(), Error> {
        self.interaction
            .create_response(
                http,
                CreateInteractionResponse::Message(
                    CreateInteractionResponseMessage::new()
                        .embed(embed)
                        .ephemeral(ephemeral),
                ),
            )
            .await?;
        Ok(())
    }
}

/// Opens a form and waits for it to be submitted. Returns None if the person
/// closed it or ran out of time.
pub async fn ask(
    ctx: &serenity::Context,
    opener: Opener<'_>,
    title: &str,
    fields: Vec<Field>,
) -> Result<Option<Submission>, Error> {
    let custom_id = match &opener {
        Opener::Command(i) => format!("form:{}", i.id),
        Opener::Component(i) => format!("form:{}", i.id),
    };
    let modal = CreateModal::new(&custom_id, crate::ui::truncate(title, 45))
        .components(fields.into_iter().map(Field::build).collect());
    let response = CreateInteractionResponse::Modal(modal);
    match opener {
        Opener::Command(i) => i.create_response(&ctx.http, response).await?,
        Opener::Component(i) => i.create_response(&ctx.http, response).await?,
    }

    let Some(interaction) = ModalInteractionCollector::new(&ctx.shard)
        .filter(move |m| m.data.custom_id == custom_id)
        .timeout(FORM_TIMEOUT)
        .await
    else {
        return Ok(None);
    };

    let mut values = HashMap::new();
    for row in &interaction.data.components {
        for component in &row.components {
            if let ActionRowComponent::InputText(input) = component {
                values.insert(
                    input.custom_id.clone(),
                    input.value.clone().unwrap_or_default(),
                );
            }
        }
    }
    Ok(Some(Submission {
        interaction,
        values,
    }))
}

/// Opens a form from a slash or context-menu command.
pub async fn ask_from_command(
    ctx: Context<'_>,
    title: &str,
    fields: Vec<Field>,
) -> Result<Option<Submission>, Error> {
    let poise::Context::Application(app) = ctx else {
        crate::error::bail!("This only works as a slash command.");
    };
    ask(
        ctx.serenity_context(),
        Opener::Command(app.interaction),
        title,
        fields,
    )
    .await
}

/// Replies to a submitted form with an error. Errors after a form opens can't
/// go through the normal command error handler, because the command's own
/// response was the form.
pub async fn reply_error(ctx: &serenity::Context, submission: &Submission, error: Error) {
    let message = match error.downcast_ref::<crate::error::UserError>() {
        Some(user_error) => user_error.0.clone(),
        None => {
            tracing::error!("Form handling failed: {error:?}");
            "Something went wrong. Please try again.".to_string()
        }
    };
    let _ = submission
        .reply(&ctx.http, crate::ui::error(message), true)
        .await;
}

use poise::serenity_prelude::{AutocompleteChoice, CreateAutocompleteResponse};

use super::economy::currency;
use super::guild_id;
use crate::data::{Context, Error};
use crate::db::members;
use crate::error::bail;
use crate::ui;

pub struct Job {
    pub key: &'static str,
    pub name: &'static str,
    /// Shifts worked (in any job) before this job unlocks.
    pub shifts_required: i64,
    pub pay: (i64, i64),
    pub tasks: &'static [&'static str],
}

pub const JOBS: [Job; 6] = [
    Job {
        key: "intern",
        name: "Intern",
        shifts_required: 0,
        pay: (30, 60),
        tasks: &["fetching coffee", "filing paperwork", "shadowing a mentor"],
    },
    Job {
        key: "barista",
        name: "Barista",
        shifts_required: 10,
        pay: (50, 90),
        tasks: &[
            "pulling espresso shots",
            "perfecting latte art",
            "running the morning rush",
        ],
    },
    Job {
        key: "courier",
        name: "Courier",
        shifts_required: 25,
        pay: (70, 120),
        tasks: &[
            "delivering packages",
            "racing across town",
            "handling a rush order",
        ],
    },
    Job {
        key: "designer",
        name: "Designer",
        shifts_required: 50,
        pay: (100, 160),
        tasks: &[
            "designing a logo",
            "polishing a landing page",
            "building a type system",
        ],
    },
    Job {
        key: "developer",
        name: "Developer",
        shifts_required: 100,
        pay: (140, 220),
        tasks: &[
            "fixing a tricky bug",
            "shipping a feature",
            "reviewing pull requests",
        ],
    },
    Job {
        key: "manager",
        name: "Manager",
        shifts_required: 200,
        pay: (200, 300),
        tasks: &[
            "running the weekly meeting",
            "closing a big deal",
            "planning the roadmap",
        ],
    },
];

/// The member's job, falling back to Intern.
pub fn job_for(key: Option<&str>) -> &'static Job {
    key.and_then(|k| JOBS.iter().find(|j| j.key == k))
        .unwrap_or(&JOBS[0])
}

/// The best job a member has unlocked but hasn't taken, if any.
pub fn next_unlock(shifts: i64, current: &Job) -> Option<&'static Job> {
    JOBS.iter()
        .find(|j| j.shifts_required > current.shifts_required && j.shifts_required > shifts)
}

async fn autocomplete_job(_ctx: Context<'_>, partial: &str) -> CreateAutocompleteResponse {
    let partial = partial.to_lowercase();
    let choices = JOBS
        .iter()
        .filter(|j| j.name.to_lowercase().contains(&partial))
        .map(|j| AutocompleteChoice::new(j.name, j.key))
        .collect();
    CreateAutocompleteResponse::new().set_choices(choices)
}

/// Pick a job for /work and see what's unlocked
#[poise::command(
    slash_command,
    guild_only,
    category = "Economy",
    subcommands("job_list", "job_apply"),
    subcommand_required
)]
pub async fn job(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// See every job, its pay and what unlocks it
#[poise::command(slash_command, guild_only, rename = "list")]
async fn job_list(ctx: Context<'_>) -> Result<(), Error> {
    let row = members::get(&ctx.data().db, guild_id(ctx)?, ctx.author().id).await?;
    let current = job_for(row.job.as_deref());
    let currency = currency(ctx).await?;
    let lines: Vec<String> = JOBS
        .iter()
        .map(|job| {
            let status = if job.key == current.key {
                "Your job".to_string()
            } else if row.shifts >= job.shifts_required {
                "Unlocked".to_string()
            } else {
                format!("Unlocks at {} shifts", ui::num(job.shifts_required))
            };
            format!(
                "**{}** · {}–{} {currency} a shift\n-# {status}",
                job.name,
                ui::num(job.pay.0),
                ui::num(job.pay.1)
            )
        })
        .collect();
    let embed = ui::info(lines.join("\n"))
        .title("Jobs")
        .footer(ui::footer(format!(
            "You've worked {} · Switch with /job apply",
            ui::plural(row.shifts, "shift")
        )));
    ui::send(ctx, embed).await
}

/// Switch to a job you've unlocked
#[poise::command(slash_command, guild_only, rename = "apply")]
async fn job_apply(
    ctx: Context<'_>,
    #[description = "Which job"]
    #[autocomplete = "autocomplete_job"]
    job: String,
) -> Result<(), Error> {
    let Some(chosen) = JOBS
        .iter()
        .find(|j| j.key == job || j.name.eq_ignore_ascii_case(job.trim()))
    else {
        bail!("There's no job called **{}**. See `/job list`.", job.trim());
    };
    let guild_id = guild_id(ctx)?;
    let row = members::get(&ctx.data().db, guild_id, ctx.author().id).await?;
    if row.shifts < chosen.shifts_required {
        bail!(
            "**{}** unlocks after {}. You've worked {}.",
            chosen.name,
            ui::plural(chosen.shifts_required, "shift"),
            ui::num(row.shifts)
        );
    }
    members::set_job(&ctx.data().db, guild_id, ctx.author().id, chosen.key).await?;
    let currency = currency(ctx).await?;
    ui::send(
        ctx,
        ui::success(format!(
            "You're now a **{}**, earning {}–{} {currency} a shift.",
            chosen.name,
            ui::num(chosen.pay.0),
            ui::num(chosen.pay.1)
        )),
    )
    .await
}

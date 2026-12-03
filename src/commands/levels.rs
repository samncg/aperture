use poise::serenity_prelude as serenity;
use serenity::{Role, User};

use super::{ensure_assignable, guild_id};
use crate::card::{self, RankCard};
use crate::data::{Context, Error};
use crate::db::{self, members::Board};
use crate::error::bail;
use crate::levels::{self, level_for_points, progress};
use crate::{ui, util};

/// See your level and activity points, or someone else's
#[poise::command(slash_command, guild_only, category = "Levels")]
pub async fn rank(
    ctx: Context<'_>,
    #[description = "Member to check"] member: Option<User>,
) -> Result<(), Error> {
    let user = member.as_ref().unwrap_or_else(|| ctx.author());
    let guild_id = guild_id(ctx)?;
    let row = db::members::get(&ctx.data().db, guild_id, user.id).await?;

    if row.points == 0 {
        let text = if user.id == ctx.author().id {
            "No points yet. Chat in the server to start earning them."
        } else {
            "No points yet."
        };
        return ui::send(ctx, ui::profile(user).description(text)).await;
    }

    ctx.defer().await?;
    let (level, into, span) = progress(row.points);
    let position = db::members::rank(&ctx.data().db, guild_id, user.id, Board::Points).await?;
    let card = RankCard {
        user: user.clone(),
        avatar_png: card::fetch_avatar(&ctx.data().http_client, user).await,
        level,
        rank: position,
        into_level: into,
        level_span: span,
        total_points: row.points,
        boosted: row.boost_until.is_some_and(|until| until > util::now()),
    };
    let png = tokio::task::spawn_blocking(move || card::render(&card)).await??;
    ctx.send(
        poise::CreateReply::default()
            .attachment(serenity::CreateAttachment::bytes(png, "rank.png")),
    )
    .await?;
    Ok(())
}

/// Adjust members' activity points
#[poise::command(
    slash_command,
    guild_only,
    category = "Levels",
    default_member_permissions = "MANAGE_GUILD",
    subcommands("points_give", "points_take", "points_set"),
    subcommand_required
)]
pub async fn points(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Saves the new total, hands out any level roles reached, and confirms.
async fn finish_points_change(
    ctx: Context<'_>,
    member: &User,
    before: i64,
    after: i64,
    text: String,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let (old_level, new_level) = (level_for_points(before), level_for_points(after));
    if new_level > old_level
        && let Ok(target) = guild_id.member(ctx, member.id).await
    {
        levels::sync_level_roles(
            ctx.http(),
            ctx.data(),
            guild_id,
            member.id,
            new_level,
            &target.roles,
        )
        .await?;
    }
    let embed = ui::success(text).footer(ui::footer(format!(
        "{} is now level {new_level} with {} points",
        member.display_name(),
        ui::num(after)
    )));
    ui::send(ctx, embed).await
}

/// Give points to a member
#[poise::command(slash_command, guild_only, rename = "give")]
async fn points_give(
    ctx: Context<'_>,
    #[description = "Member"] member: User,
    #[description = "How many points"]
    #[min = 1]
    amount: i64,
) -> Result<(), Error> {
    let total = db::members::add_points(&ctx.data().db, guild_id(ctx)?, member.id, amount).await?;
    let text = format!(
        "Gave **{} points** to **{}**.",
        ui::num(amount),
        member.display_name()
    );
    finish_points_change(ctx, &member, total - amount, total, text).await
}

/// Take points from a member
#[poise::command(slash_command, guild_only, rename = "take")]
async fn points_take(
    ctx: Context<'_>,
    #[description = "Member"] member: User,
    #[description = "How many points"]
    #[min = 1]
    amount: i64,
) -> Result<(), Error> {
    let total = db::members::add_points(&ctx.data().db, guild_id(ctx)?, member.id, -amount).await?;
    let text = format!(
        "Took **{} points** from **{}**.",
        ui::num(amount),
        member.display_name()
    );
    finish_points_change(ctx, &member, total, total, text).await
}

/// Set a member's points to an exact amount
#[poise::command(slash_command, guild_only, rename = "set")]
async fn points_set(
    ctx: Context<'_>,
    #[description = "Member"] member: User,
    #[description = "New points total"]
    #[min = 0]
    amount: i64,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let before = db::members::get(&ctx.data().db, guild_id, member.id)
        .await?
        .points;
    db::members::set_points(&ctx.data().db, guild_id, member.id, amount).await?;
    let text = format!("Set **{}**'s points.", member.display_name());
    finish_points_change(ctx, &member, before, amount, text).await
}

/// Reward members with roles when they reach a level
#[poise::command(
    slash_command,
    guild_only,
    category = "Levels",
    default_member_permissions = "MANAGE_ROLES",
    subcommands("levelroles_add", "levelroles_remove", "levelroles_list"),
    subcommand_required
)]
pub async fn levelroles(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Give a role to members who reach a level
#[poise::command(slash_command, guild_only, rename = "add")]
async fn levelroles_add(
    ctx: Context<'_>,
    #[description = "Level that unlocks the role"]
    #[min = 1]
    #[max = 500]
    level: i64,
    #[description = "Role to give"] role: Role,
) -> Result<(), Error> {
    ensure_assignable(ctx, &role).await?;
    db::levels::set_level_role(&ctx.data().db, guild_id(ctx)?, level, role.id).await?;
    ui::send_private(
        ctx,
        ui::success(format!(
            "Members who reach **level {level}** will get <@&{}>.\nMembers already past it get it the next time they level up.",
            role.id
        )),
    )
    .await
}

/// Stop giving a role at a level
#[poise::command(slash_command, guild_only, rename = "remove")]
async fn levelroles_remove(
    ctx: Context<'_>,
    #[description = "Level to clear"]
    #[min = 1]
    #[max = 500]
    level: i64,
) -> Result<(), Error> {
    if !db::levels::remove_level_role(&ctx.data().db, guild_id(ctx)?, level).await? {
        bail!("There's no role reward at level {level}.");
    }
    ui::send_private(
        ctx,
        ui::success(format!(
            "Removed the level {level} reward. Members keep roles they already have."
        )),
    )
    .await
}

/// List the role rewards for each level
#[poise::command(slash_command, guild_only, rename = "list")]
async fn levelroles_list(ctx: Context<'_>) -> Result<(), Error> {
    let rewards = db::levels::level_roles(&ctx.data().db, guild_id(ctx)?).await?;
    let text = if rewards.is_empty() {
        "No level rewards yet. Add one with `/levelroles add`.".to_string()
    } else {
        rewards
            .iter()
            .map(|(level, role)| format!("**Level {level}** · <@&{role}>"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    ui::send(ctx, ui::info(text).title("Level rewards")).await
}

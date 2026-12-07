//! The JSON API behind the dashboard. Every server route checks, on each
//! request, that the signed-in member is still in the server and still has
//! Manage Server there, using the bot's own view of the server.

use std::collections::HashMap;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, patch, post, put};
use axum::{Json, Router};
use poise::serenity_prelude as serenity;
use serde_json::{Map, Value, json};
use serenity::{
    ChannelType, CreateEmbed, CreateEmbedAuthor, CreateMessage, GuildId, RoleId, UserId,
};

use super::auth::{self, Auth, OAuthGuild};
use super::rules::{self, ChannelInfo, GuildView, Kind, RoleInfo};
use super::{ApiError, Dash};
use crate::db;
use crate::events::autorespond::TEMPLATE_PREFIX;
use crate::moderation::Action;
use crate::{levels, ui, util};

type Body = Json<Map<String, Value>>;
type Reply = Result<Json<Value>, ApiError>;

pub fn router() -> Router<Dash> {
    Router::new()
        .route("/me", get(me))
        .route("/me/refresh", post(refresh))
        .route("/guilds/{id}", get(guild))
        .route("/guilds/{id}/settings", patch(update_settings))
        .route(
            "/guilds/{id}/blocked-words",
            post(add_blocked_word).delete(remove_blocked_word),
        )
        .route(
            "/guilds/{id}/autoresponders",
            put(set_autoresponder).delete(remove_autoresponder),
        )
        .route(
            "/guilds/{id}/escalations",
            put(set_escalation).delete(remove_escalation),
        )
        .route(
            "/guilds/{id}/level-roles",
            put(set_level_role).delete(remove_level_role),
        )
        .route("/guilds/{id}/cases", get(cases))
}

// --- Who's signed in ---------------------------------------------------------

fn avatar_url(user_id: &str, avatar: Option<&str>) -> String {
    match avatar {
        Some(hash) => format!("https://cdn.discordapp.com/avatars/{user_id}/{hash}.png?size=128"),
        None => {
            let index = user_id.parse::<u64>().unwrap_or(0) >> 22;
            format!("https://cdn.discordapp.com/embed/avatars/{}.png", index % 6)
        }
    }
}

fn icon_url(guild_id: &str, icon: Option<&str>) -> Option<String> {
    icon.map(|hash| format!("https://cdn.discordapp.com/icons/{guild_id}/{hash}.png?size=128"))
}

fn me_json(dash: &Dash, auth: &Auth, guilds: &[OAuthGuild]) -> Value {
    let user = &auth.session.user;
    let (bot_name, bot_avatar) = {
        let bot = dash.ctx.cache.current_user();
        (bot.name.clone(), bot.face())
    };
    let mut list: Vec<(bool, &OAuthGuild)> = guilds
        .iter()
        .filter(|g| g.manageable())
        .map(|g| {
            let added =
                g.id.parse::<u64>()
                    .ok()
                    .filter(|id| *id > 0)
                    .is_some_and(|id| dash.ctx.cache.guild(GuildId::new(id)).is_some());
            (added, g)
        })
        .collect();
    list.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase()))
    });
    let invite = |guild_id: &str| {
        format!(
            "https://discord.com/oauth2/authorize?client_id={}&scope=bot%20applications.commands&permissions={}&guild_id={guild_id}&disable_guild_select=true",
            dash.client_id,
            crate::commands::general::INVITE_PERMISSIONS
        )
    };
    json!({
        "user": {
            "id": user.id,
            "name": user.display_name(),
            "avatar": avatar_url(&user.id, user.avatar.as_deref()),
        },
        "bot": { "name": bot_name, "avatar": bot_avatar },
        "guilds": list.iter().map(|(added, g)| json!({
            "id": g.id,
            "name": g.name,
            "icon": icon_url(&g.id, g.icon.as_deref()),
            "added": added,
            "invite": (!added).then(|| invite(&g.id)),
        })).collect::<Vec<_>>(),
    })
}

async fn me(State(dash): State<Dash>, auth: Auth) -> Json<Value> {
    Json(me_json(&dash, &auth, &auth.session.guilds))
}

async fn refresh(State(dash): State<Dash>, auth: Auth) -> Reply {
    let guilds = auth::refresh_guilds(&dash, &auth).await?;
    Ok(Json(me_json(&dash, &auth, &guilds)))
}

// --- Access to one server ----------------------------------------------------

struct Access {
    guild_id: GuildId,
    view: GuildView,
    name: String,
    icon: Option<String>,
    members: u64,
}

fn forbidden(message: &str) -> ApiError {
    ApiError::new(StatusCode::FORBIDDEN, message)
}

fn missing() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "Aperture isn't in that server, or it doesn't exist.",
    )
}

/// Checks the member can manage this server right now, and snapshots it.
async fn access(dash: &Dash, auth: &Auth, id: &str) -> Result<Access, ApiError> {
    let guild_id = id
        .parse::<u64>()
        .ok()
        .filter(|id| *id > 0)
        .map(GuildId::new)
        .ok_or_else(missing)?;
    if dash.ctx.cache.guild(guild_id).is_none() {
        return Err(missing());
    }
    let user_id = match auth.user_id() {
        0 => return Err(forbidden("Sign in again.")),
        id => UserId::new(id),
    };
    let member = guild_id
        .member(&dash.ctx, user_id)
        .await
        .map_err(|_| forbidden("You're not a member of that server."))?;
    let bot_id = dash.ctx.cache.current_user().id;
    let bot = guild_id.member(&dash.ctx, bot_id).await.map_err(|_| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "I couldn't load my own roles in that server. Try again in a moment.",
        )
    })?;

    let guild = dash.ctx.cache.guild(guild_id).ok_or_else(missing)?;
    let owner = guild.owner_id == user_id;
    let permissions = guild.member_permissions(&member);
    if !(owner || permissions.administrator() || permissions.manage_guild()) {
        return Err(forbidden(
            "You need the Manage Server permission in that server to change its settings.",
        ));
    }
    let top = |roles: &[RoleId]| {
        roles
            .iter()
            .filter_map(|id| guild.roles.get(id))
            .map(|role| role.position)
            .max()
            .unwrap_or(0)
    };

    let channels = guild
        .channels
        .values()
        .filter_map(|channel| {
            let kind = match channel.kind {
                ChannelType::Text | ChannelType::News => Kind::Text,
                ChannelType::Voice | ChannelType::Stage => Kind::Voice,
                ChannelType::Category => Kind::Category,
                _ => return None,
            };
            let perms = guild.user_permissions_in(channel, &bot);
            let info = ChannelInfo {
                name: channel.name.clone(),
                kind,
                parent: channel.parent_id.map(|p| p.get()),
                position: channel.position,
                bot_can_post: perms.view_channel() && perms.send_messages() && perms.embed_links(),
            };
            Some((channel.id.get(), info))
        })
        .collect();
    let roles = guild
        .roles
        .values()
        .map(|role| {
            let info = RoleInfo {
                name: role.name.clone(),
                colour: role.colour.0,
                position: role.position,
                managed: role.managed,
            };
            (role.id.get(), info)
        })
        .collect();

    Ok(Access {
        guild_id,
        view: GuildView {
            everyone: guild_id.get(),
            channels,
            roles,
            bot_top: top(&bot.roles),
            user_top: top(&member.roles),
            user_is_owner: owner,
            user_manages_roles: permissions.administrator() || permissions.manage_roles(),
        },
        name: guild.name.clone(),
        icon: guild.icon_url(),
        members: guild.member_count,
    })
}

/// A member's name and avatar, if the bot has seen them.
fn person(dash: &Dash, guild_id: GuildId, id: i64) -> Value {
    let user_id = db::user_id(id);
    let cached = dash.ctx.cache.guild(guild_id).and_then(|guild| {
        guild.members.get(&user_id).map(|m| {
            (
                m.nick
                    .clone()
                    .unwrap_or_else(|| m.user.display_name().to_string()),
                m.user.face(),
            )
        })
    });
    let cached = cached.or_else(|| {
        dash.ctx
            .cache
            .user(user_id)
            .map(|u| (u.display_name().to_string(), u.face()))
    });
    let (name, avatar) = cached.unzip();
    json!({
        "id": id.to_string(),
        "name": name,
        "avatar": avatar.unwrap_or_else(|| avatar_url(&id.to_string(), None)),
    })
}

/// The most members one request looks up from Discord when the bot hasn't
/// seen them, so a long list can't run into rate limits.
const MAX_LOOKUPS: usize = 20;

/// Names and avatars for several members: from the cache where possible,
/// otherwise looked up from Discord (this also finds people who have left).
async fn people(dash: &Dash, guild_id: GuildId, ids: Vec<i64>) -> HashMap<i64, Value> {
    let mut found = HashMap::new();
    let mut lookups = 0;
    for id in ids {
        if id <= 0 || found.contains_key(&id) {
            continue;
        }
        let mut entry = person(dash, guild_id, id);
        if entry["name"].is_null() && lookups < MAX_LOOKUPS {
            lookups += 1;
            if let Ok(user) = db::user_id(id).to_user(&dash.ctx).await {
                entry["name"] = json!(user.display_name());
                entry["avatar"] = json!(user.face());
            }
        }
        found.insert(id, entry);
    }
    found
}

/// Everything the dashboard shows for one server.
async fn guild_json(dash: &Dash, access: &Access) -> Reply {
    let guild_id = access.guild_id;
    let pool = &dash.data.db;
    let config = dash.data.config(guild_id).await?;
    let view = &access.view;

    // Text and voice channels in Discord's order: by category, then position.
    let category_of = |info: &ChannelInfo| match info.kind {
        Kind::Category => None,
        _ => info.parent,
    };
    let sort_key = |id: &u64, info: &ChannelInfo| {
        let category =
            category_of(info).and_then(|p| view.channels.get(&p).map(|c| (c.position, p)));
        (category, info.kind == Kind::Voice, info.position, *id)
    };
    let mut channels: Vec<(&u64, &ChannelInfo)> = view
        .channels
        .iter()
        .filter(|(_, c)| c.kind != Kind::Category)
        .collect();
    channels.sort_by_key(|(id, info)| sort_key(id, info));
    let channels: Vec<Value> = channels
        .into_iter()
        .map(|(id, c)| {
            json!({
                "id": id.to_string(),
                "name": c.name,
                "kind": c.kind.key(),
                "category": category_of(c).and_then(|p| view.channels.get(&p)).map(|p| p.name.clone()),
                "postable": c.bot_can_post,
            })
        })
        .collect();

    let mut roles: Vec<(&u64, &RoleInfo)> = view
        .roles
        .iter()
        .filter(|(id, _)| **id != view.everyone)
        .collect();
    roles.sort_by(|a, b| b.1.position.cmp(&a.1.position).then(a.0.cmp(b.0)));
    let roles: Vec<Value> = roles
        .into_iter()
        .map(|(id, r)| {
            json!({
                "id": id.to_string(),
                "name": r.name,
                "colour": (r.colour != 0).then(|| format!("#{:06x}", r.colour)),
                "problem": view.role_problem(*id),
            })
        })
        .collect();

    let templates: Vec<String> = db::utility::list_templates(pool, guild_id)
        .await?
        .into_iter()
        .map(|t| t.name)
        .collect();
    let responders: Vec<Value> = config
        .autoresponders
        .iter()
        .map(|r| {
            let template = r.response.strip_prefix(TEMPLATE_PREFIX);
            json!({
                "trigger": r.trigger,
                "mode": r.mode,
                "response": if template.is_some() { None } else { Some(&r.response) },
                "template": template,
            })
        })
        .collect();
    let escalations: Vec<Value> = db::moderation::escalations(pool, guild_id)
        .await?
        .into_iter()
        .map(|e| {
            let action = Action::from_key(&e.action).unwrap_or(Action::Warn);
            json!({
                "warnings": e.warnings,
                "action": e.action,
                "label": action.label(),
                "duration": e.duration_secs.map(|s| util::format_duration(s as u64)),
            })
        })
        .collect();
    let level_roles: Vec<Value> = db::levels::level_roles(pool, guild_id)
        .await?
        .into_iter()
        .map(|(level, role)| json!({ "level": level, "role": role.to_string() }))
        .collect();

    let week_ago = util::now() - 7 * util::DAY as i64;
    let (cases, cases_week) = db::moderation::count_cases(pool, guild_id, week_ago).await?;
    let top = db::members::top(pool, guild_id, db::members::Board::Points, 5).await?;
    let names = people(dash, guild_id, top.iter().map(|(id, _)| *id).collect()).await;
    let top: Vec<Value> = top
        .into_iter()
        .map(|(id, points)| {
            let mut entry = names
                .get(&id)
                .cloned()
                .unwrap_or_else(|| person(dash, guild_id, id));
            entry["points"] = json!(points);
            entry["level"] = json!(levels::level_for_points(points));
            entry
        })
        .collect();

    Ok(Json(json!({
        "guild": {
            "id": guild_id.to_string(),
            "name": access.name,
            "icon": access.icon,
            "members": access.members,
        },
        "you": {
            "owner": view.user_is_owner,
            "manage_roles": view.user_is_owner || view.user_manages_roles,
        },
        "channels": channels,
        "roles": roles,
        "settings": rules::settings_json(&config),
        "blocked_words": config.blocked_words,
        "autoresponders": responders,
        "templates": templates,
        "escalations": escalations,
        "level_roles": level_roles,
        "status": {
            "tickets": config.ticket_category.is_some(),
            "tempvoice": config.tempvoice_hub.map(|id| id.to_string()),
            "game_channels": config.game_channels.len(),
        },
        "stats": { "cases": cases, "cases_week": cases_week, "top": top },
    })))
}

/// Notes a dashboard change in the server's mod log, if it has one.
async fn audit(dash: &Dash, guild_id: GuildId, auth: &Auth, what: &str) {
    let Ok(config) = dash.data.config(guild_id).await else {
        return;
    };
    let Some(channel) = config.mod_log_channel else {
        return;
    };
    let user = &auth.session.user;
    let embed = CreateEmbed::new()
        .colour(ui::NEUTRAL)
        .author(
            CreateEmbedAuthor::new(user.display_name())
                .icon_url(avatar_url(&user.id, user.avatar.as_deref())),
        )
        .description(format!("<@{}> {what} on the dashboard.", user.id))
        .footer(ui::footer(format!("User ID {}", user.id)));
    if let Err(e) = db::channel_id(channel)
        .send_message(&dash.ctx.http, CreateMessage::new().embed(embed))
        .await
    {
        tracing::debug!("Couldn't log a dashboard change in channel {channel}: {e}");
    }
}

fn list(labels: &[&str]) -> String {
    match labels {
        [] => String::new(),
        [one] => format!("**{one}**"),
        [rest @ .., last] => format!(
            "{} and **{last}**",
            rest.iter()
                .map(|l| format!("**{l}**"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

// --- Routes ------------------------------------------------------------------

async fn guild(State(dash): State<Dash>, auth: Auth, Path(id): Path<String>) -> Reply {
    let access = access(&dash, &auth, &id).await?;
    guild_json(&dash, &access).await
}

async fn update_settings(
    State(dash): State<Dash>,
    auth: Auth,
    Path(id): Path<String>,
    Json(body): Body,
) -> Reply {
    if body.is_empty() {
        return Err(ApiError::bad_request("There's nothing to save."));
    }
    let access = access(&dash, &auth, &id).await?;
    let config = dash.data.config(access.guild_id).await?;
    let changes = rules::plan(&body, &access.view, &config)?;
    let mut labels = Vec::with_capacity(changes.len());
    for change in changes {
        db::config::set(&dash.data.db, access.guild_id, change.setting).await?;
        if !labels.contains(&change.label) {
            labels.push(change.label);
        }
    }
    dash.data.invalidate_config(access.guild_id);
    audit(
        &dash,
        access.guild_id,
        &auth,
        &format!("changed {}", list(&labels)),
    )
    .await;
    guild_json(&dash, &access).await
}

async fn add_blocked_word(
    State(dash): State<Dash>,
    auth: Auth,
    Path(id): Path<String>,
    Json(body): Body,
) -> Reply {
    let access = access(&dash, &auth, &id).await?;
    let word = rules::blocked_word(&body)?;
    if !db::config::add_blocked_word(&dash.data.db, access.guild_id, &word).await? {
        return Err(ApiError::bad_request(format!(
            "\"{word}\" is already blocked."
        )));
    }
    dash.data.invalidate_config(access.guild_id);
    audit(&dash, access.guild_id, &auth, "blocked a word").await;
    guild_json(&dash, &access).await
}

async fn remove_blocked_word(
    State(dash): State<Dash>,
    auth: Auth,
    Path(id): Path<String>,
    Json(body): Body,
) -> Reply {
    let access = access(&dash, &auth, &id).await?;
    let word = rules::blocked_word(&body)?;
    db::config::remove_blocked_word(&dash.data.db, access.guild_id, &word).await?;
    dash.data.invalidate_config(access.guild_id);
    audit(&dash, access.guild_id, &auth, "unblocked a word").await;
    guild_json(&dash, &access).await
}

async fn set_autoresponder(
    State(dash): State<Dash>,
    auth: Auth,
    Path(id): Path<String>,
    Json(body): Body,
) -> Reply {
    let access = access(&dash, &auth, &id).await?;
    let templates: Vec<String> = db::utility::list_templates(&dash.data.db, access.guild_id)
        .await?
        .into_iter()
        .map(|t| t.name)
        .collect();
    let responder = rules::autoresponder(&body, &templates)?;
    db::config::set_autoresponder(&dash.data.db, access.guild_id, &responder).await?;
    dash.data.invalidate_config(access.guild_id);
    let what = format!(
        "saved the auto-response for **{}**",
        ui::truncate(&responder.trigger, 100)
    );
    audit(&dash, access.guild_id, &auth, &what).await;
    guild_json(&dash, &access).await
}

async fn remove_autoresponder(
    State(dash): State<Dash>,
    auth: Auth,
    Path(id): Path<String>,
    Json(body): Body,
) -> Reply {
    let access = access(&dash, &auth, &id).await?;
    let trigger = rules::trigger(&body)?;
    db::config::remove_autoresponder(&dash.data.db, access.guild_id, &trigger).await?;
    dash.data.invalidate_config(access.guild_id);
    let what = format!(
        "removed the auto-response for **{}**",
        ui::truncate(&trigger, 100)
    );
    audit(&dash, access.guild_id, &auth, &what).await;
    guild_json(&dash, &access).await
}

async fn set_escalation(
    State(dash): State<Dash>,
    auth: Auth,
    Path(id): Path<String>,
    Json(body): Body,
) -> Reply {
    let access = access(&dash, &auth, &id).await?;
    let rule = rules::escalation(&body)?;
    db::moderation::set_escalation(&dash.data.db, access.guild_id, &rule).await?;
    let what = format!(
        "set the escalation at **{}**",
        ui::plural(rule.warnings, "warning")
    );
    audit(&dash, access.guild_id, &auth, &what).await;
    guild_json(&dash, &access).await
}

async fn remove_escalation(
    State(dash): State<Dash>,
    auth: Auth,
    Path(id): Path<String>,
    Json(body): Body,
) -> Reply {
    let access = access(&dash, &auth, &id).await?;
    let warnings = rules::warnings(&body)?;
    db::moderation::remove_escalation(&dash.data.db, access.guild_id, warnings).await?;
    let what = format!(
        "removed the escalation at **{}**",
        ui::plural(warnings, "warning")
    );
    audit(&dash, access.guild_id, &auth, &what).await;
    guild_json(&dash, &access).await
}

async fn set_level_role(
    State(dash): State<Dash>,
    auth: Auth,
    Path(id): Path<String>,
    Json(body): Body,
) -> Reply {
    let access = access(&dash, &auth, &id).await?;
    let (level, role) = rules::level_role(&body, &access.view)?;
    db::levels::set_level_role(&dash.data.db, access.guild_id, level, RoleId::new(role)).await?;
    audit(
        &dash,
        access.guild_id,
        &auth,
        &format!("set the reward for **level {level}** to <@&{role}>"),
    )
    .await;
    guild_json(&dash, &access).await
}

async fn remove_level_role(
    State(dash): State<Dash>,
    auth: Auth,
    Path(id): Path<String>,
    Json(body): Body,
) -> Reply {
    let access = access(&dash, &auth, &id).await?;
    let level = rules::level(&body)?;
    db::levels::remove_level_role(&dash.data.db, access.guild_id, level).await?;
    audit(
        &dash,
        access.guild_id,
        &auth,
        &format!("removed the reward for **level {level}**"),
    )
    .await;
    guild_json(&dash, &access).await
}

async fn cases(State(dash): State<Dash>, auth: Auth, Path(id): Path<String>) -> Reply {
    let access = access(&dash, &auth, &id).await?;
    let guild_id = access.guild_id;
    let cases = db::moderation::recent_cases(&dash.data.db, guild_id, 50).await?;
    let names = people(
        &dash,
        guild_id,
        cases
            .iter()
            .flat_map(|c| [c.user_id, c.moderator_id])
            .collect(),
    )
    .await;
    let name = |id: i64| {
        names
            .get(&id)
            .cloned()
            .unwrap_or_else(|| person(&dash, guild_id, id))
    };
    let cases: Vec<Value> = cases
        .into_iter()
        .map(|case| {
            let action = Action::from_key(&case.action).unwrap_or(Action::Note);
            json!({
                "id": case.case_id,
                "action": case.action,
                "label": action.label(),
                "user": name(case.user_id),
                "moderator": name(case.moderator_id),
                "reason": case.reason,
                "duration": case.duration_secs.map(|s| util::format_duration(s as u64)),
                "active": case.active,
                "created_at": case.created_at,
            })
        })
        .collect();
    Ok(Json(json!({ "cases": cases })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_read_naturally() {
        assert_eq!(list(&["A"]), "**A**");
        assert_eq!(list(&["A", "B"]), "**A** and **B**");
        assert_eq!(list(&["A", "B", "C"]), "**A**, **B** and **C**");
    }

    #[test]
    fn builds_avatar_urls() {
        assert_eq!(
            avatar_url("80351110224678912", Some("abc")),
            "https://cdn.discordapp.com/avatars/80351110224678912/abc.png?size=128"
        );
        assert!(
            avatar_url("80351110224678912", None)
                .starts_with("https://cdn.discordapp.com/embed/avatars/")
        );
        assert_eq!(icon_url("1", None), None);
    }
}

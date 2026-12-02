//! Self-assignable roles through buttons on a panel message.

use poise::serenity_prelude as serenity;
use serenity::{
    ButtonStyle, ComponentInteraction, CreateActionRow, CreateButton, CreateEmbed, ReactionType,
    RoleId,
};

use crate::data::{Data, Error};
use crate::db::community::{self, PanelRole, RolePanel};
use crate::db::{self, SqlId};
use crate::error::bail;
use crate::{components, ui, util};

/// Discord allows 25 buttons per message (5 rows of 5).
pub const MAX_ROLES: usize = 25;

pub fn panel_embed(panel: &RolePanel, roles: &[PanelRole]) -> CreateEmbed {
    let mut description = panel
        .description
        .clone()
        .unwrap_or_else(|| "Pick a role below. Press it again to remove it.".to_string());
    if roles.is_empty() {
        description.push_str("\n\n*No roles yet.*");
    }
    let mut footer = format!("Panel {}", panel.panel_id);
    if panel.exclusive {
        footer.push_str(" · You can have one of these roles at a time");
    }
    ui::info(description)
        .title(&panel.title)
        .footer(ui::footer(footer))
}

pub fn panel_buttons(panel: &RolePanel, roles: &[PanelRole]) -> Vec<CreateActionRow> {
    roles
        .chunks(5)
        .map(|chunk| {
            CreateActionRow::Buttons(
                chunk
                    .iter()
                    .map(|role| {
                        let mut button = CreateButton::new(format!(
                            "ap:role:{}:{}",
                            panel.panel_id, role.role_id
                        ))
                        .label(&role.label)
                        .style(ButtonStyle::Secondary);
                        if let Some(emoji) = role
                            .emoji
                            .as_deref()
                            .and_then(|e| e.parse::<ReactionType>().ok())
                        {
                            button = button.emoji(emoji);
                        }
                        button
                    })
                    .collect(),
            )
        })
        .collect()
}

pub async fn toggle(
    ctx: &serenity::Context,
    data: &Data,
    press: &ComponentInteraction,
    panel_id: i64,
    role_id: RoleId,
) -> Result<(), Error> {
    let Some(guild_id) = press.guild_id else {
        return Ok(());
    };
    let Some(panel) = community::get_panel(&data.db, guild_id, panel_id).await? else {
        bail!("This role panel no longer exists.");
    };
    let roles = community::panel_roles(&data.db, panel_id).await?;
    if !roles.iter().any(|r| r.role_id == role_id.sql()) {
        bail!("That role was removed from this panel.");
    }
    let Some(member) = press.member.as_ref() else {
        return Ok(());
    };

    let cant_manage = "I can't manage that role. Ask an admin to move my role above it in Server Settings → Roles.";
    let user_id = press.user.id;
    let message = if member.roles.contains(&role_id) {
        if let Err(e) = ctx
            .http
            .remove_member_role(guild_id, user_id, role_id, Some("Role panel"))
            .await
        {
            if util::discord_error_code(&e) == Some(util::MISSING_PERMISSIONS) {
                bail!("{cant_manage}");
            }
            return Err(e.into());
        }
        format!("Removed <@&{role_id}>.")
    } else {
        let mut removed = Vec::new();
        if panel.exclusive {
            for other in roles.iter().map(|r| db::role_id(r.role_id)) {
                if other != role_id && member.roles.contains(&other) {
                    let _ = ctx
                        .http
                        .remove_member_role(guild_id, user_id, other, Some("Role panel"))
                        .await;
                    removed.push(format!("<@&{other}>"));
                }
            }
        }
        if let Err(e) = ctx
            .http
            .add_member_role(guild_id, user_id, role_id, Some("Role panel"))
            .await
        {
            if util::discord_error_code(&e) == Some(util::MISSING_PERMISSIONS) {
                bail!("{cant_manage}");
            }
            return Err(e.into());
        }
        if removed.is_empty() {
            format!("You now have <@&{role_id}>.")
        } else {
            format!(
                "You now have <@&{role_id}>. Removed {}.",
                removed.join(", ")
            )
        }
    };

    components::reply(ctx, press, ui::success(message)).await;
    Ok(())
}

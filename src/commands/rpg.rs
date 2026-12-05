//! A long-running RPG played with buttons and emoji. Members create a character,
//! explore zones and fight monsters turn by turn, collect loot, buy gear with the
//! server's coins, take a daily quest, and team up against zone bosses to unlock
//! the next zone. Health and stamina refill over time between sessions.

use std::time::Duration;

use poise::CreateReply;
use poise::serenity_prelude as serenity;
use serenity::{
    AutocompleteChoice, ButtonStyle, ComponentInteraction, ComponentInteractionCollector,
    CreateActionRow, CreateAutocompleteResponse, CreateButton, CreateEmbed,
    CreateInteractionResponse, CreateInteractionResponseMessage, GuildId, ReactionType, User,
    UserId,
};
use tokio::time::Instant;

use super::economy::currency;
use super::guild_id;
use crate::data::{Context, Data, Error};
use crate::db::members;
use crate::db::rpg::{self as store, Character};
use crate::error::bail;
use crate::live::{self, LiveMessage, Presses};
use crate::rpg::{self, Class, Kind, Monster, Stats, Zone};
use crate::{ui, util};

/// How long a player has to pick their next move in a fight.
const TURN_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a boss lobby stays open.
const LOBBY_TIME: Duration = Duration::from_secs(60);
/// How long heroes have to pick their moves each boss round.
const ROUND_TIME: Duration = Duration::from_secs(30);
/// Health needed to head out, as a share of the maximum.
const MIN_HP_PERCENT: i64 = 25;
/// Health characters wake up with after being knocked out, in percent.
const REVIVE_PERCENT: i64 = 30;

/// Explore, fight, loot and raid bosses with friends
#[poise::command(
    slash_command,
    guild_only,
    category = "RPG",
    subcommands(
        "rpg_start",
        "rpg_profile",
        "rpg_explore",
        "rpg_boss",
        "rpg_quest",
        "rpg_inventory",
        "rpg_use",
        "rpg_equip",
        "rpg_shop",
        "rpg_buy",
        "rpg_sell",
        "rpg_travel",
        "rpg_top",
        "rpg_retire"
    ),
    subcommand_required
)]
pub async fn rpg(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

// --- Characters --------------------------------------------------------------------

fn class_of(c: &Character) -> Class {
    Class::from_key(&c.class).unwrap_or(Class::Warrior)
}

fn stats_of(c: &Character) -> Stats {
    rpg::stats(
        class_of(c),
        c.level,
        c.weapon.as_deref(),
        c.armor.as_deref(),
    )
}

/// Applies the health and stamina regained since the character was last saved.
fn refresh(c: &mut Character, now: i64) {
    let max_hp = stats_of(c).max_hp;
    (c.hp, c.hp_at) = rpg::hp_now(c.hp, c.hp_at, max_hp, now);
    (c.stamina, c.stamina_at) = rpg::stamina_now(c.stamina, c.stamina_at, now);
}

/// Loads a character with health and stamina brought up to date.
async fn load(data: &Data, guild_id: GuildId, user_id: UserId) -> Result<Option<Character>, Error> {
    let Some(mut c) = store::get(&data.db, guild_id, user_id).await? else {
        return Ok(None);
    };
    refresh(&mut c, util::now());
    Ok(Some(c))
}

async fn load_own(ctx: Context<'_>) -> Result<Character, Error> {
    match load(ctx.data(), guild_id(ctx)?, ctx.author().id).await? {
        Some(c) => Ok(c),
        None => bail!("You don't have a character yet. Create one with `/rpg start`."),
    }
}

/// Marks a character as in a fight until dropped.
struct Busy {
    data: Data,
    guild_id: GuildId,
    user_id: UserId,
}

impl Busy {
    fn claim(data: &Data, guild_id: GuildId, user_id: UserId) -> Option<Busy> {
        data.rpg_claim(guild_id, user_id).then(|| Busy {
            data: data.clone(),
            guild_id,
            user_id,
        })
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        self.data.rpg_release(self.guild_id, self.user_id);
    }
}

fn claim(ctx: Context<'_>) -> Result<Busy, Error> {
    match Busy::claim(ctx.data(), guild_id(ctx)?, ctx.author().id) {
        Some(busy) => Ok(busy),
        None => bail!("You're in the middle of a fight. Finish it first."),
    }
}

fn not_busy(ctx: Context<'_>) -> Result<(), Error> {
    if ctx.data().rpg_is_busy(guild_id(ctx)?, ctx.author().id) {
        bail!("You're in the middle of a fight. Finish it first.");
    }
    Ok(())
}

fn hp_bar(hp: i64, max: i64) -> String {
    format!(
        "❤️ {} {}/{}",
        ui::progress_bar(hp, max, 10),
        ui::num(hp.max(0)),
        ui::num(max)
    )
}

fn ready_to_fight(c: &Character, cost: i64) -> Result<(), Error> {
    let max_hp = stats_of(c).max_hp;
    if c.hp * 100 < max_hp * MIN_HP_PERCENT {
        let back =
            c.hp_at + (max_hp * MIN_HP_PERCENT / 100 - c.hp) * rpg::FULL_HEAL_SECS / max_hp + 1;
        bail!(
            "You're too hurt to fight ({}/{} ❤️). You'll be ready {}, or drink a potion with `/rpg use`.",
            c.hp,
            max_hp,
            ui::timestamp(back, 'R')
        );
    }
    if c.stamina < cost {
        let next = rpg::next_stamina_in(c.stamina, c.stamina_at, util::now()).unwrap_or(0);
        let wait = util::now() + next + (cost - c.stamina - 1) * rpg::STAMINA_EVERY;
        bail!(
            "You need **{cost}** ⚡ stamina and have **{}**. You'll have enough {}, or drink a 🍵 Stamina Tonic.",
            c.stamina,
            ui::timestamp(wait, 'R')
        );
    }
    Ok(())
}

/// Starts today's quest if the character doesn't have one yet. The quest is
/// picked from the member and the day, so looking at it mid-fight (when it
/// can't be saved yet) shows the same quest they'll get.
fn refresh_quest(c: &mut Character, user_id: UserId, now: i64) -> bool {
    let today = rpg::day(now);
    if c.quest_day == today {
        return false;
    }
    let mut rng = fastrand::Rng::with_seed(
        user_id
            .get()
            .wrapping_add((today as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)),
    );
    let zone = rpg::zone(c.zone);
    let target = zone.monsters[rng.usize(..zone.monsters.len())];
    c.quest_target = Some(target.key.to_string());
    c.quest_goal = rng.i64(3..=6);
    c.quest_progress = 0;
    c.quest_day = today;
    true
}

/// (xp, coins) for finishing a quest.
fn quest_reward(target: &str, goal: i64) -> (i64, i64) {
    let zone = rpg::find_monster(target).map_or(0, |(z, _)| z);
    let level = rpg::ZONES[zone].min_level + 2;
    (
        goal * rpg::monster_xp(level) * 2,
        goal * rpg::monster_coins(level) * 3,
    )
}

/// What a fight, chest or quest hands out.
#[derive(Default)]
struct Rewards {
    xp: i64,
    coins: i64,
    items: Vec<(&'static str, i64)>,
}

/// Gives rewards and returns lines describing them, including any level-ups.
async fn grant(
    data: &Data,
    guild_id: GuildId,
    user_id: UserId,
    c: &mut Character,
    rewards: &Rewards,
    currency: &str,
) -> Result<Vec<String>, Error> {
    let mut lines = Vec::new();
    let mut gains = Vec::new();
    if rewards.xp > 0 {
        gains.push(format!("**+{} XP**", ui::num(rewards.xp)));
    }
    if rewards.coins > 0 {
        members::add_balance(&data.db, guild_id, user_id, rewards.coins).await?;
        gains.push(format!("**+{}**", ui::money(rewards.coins, currency)));
    }
    for (key, amount) in &rewards.items {
        store::add_item(&data.db, guild_id, user_id, key, *amount).await?;
        if let Some(item) = rpg::item(key) {
            gains.push(format!("{} ×{amount}", item.label()));
        }
    }
    if !gains.is_empty() {
        lines.push(gains.join(" · "));
    }
    let (level, xp, gained) = rpg::gain_xp(c.level, c.xp, rewards.xp);
    c.level = level;
    c.xp = xp;
    if gained > 0 {
        let stats = stats_of(c);
        c.hp = stats.max_hp;
        lines.push(format!(
            "⬆️ **Level {level}!** Health refilled. ❤️ {} · ⚔️ {} · 🛡️ {}",
            stats.max_hp, stats.attack, stats.defense
        ));
    }
    Ok(lines)
}

/// Counts a kill toward stats and today's quest. Returns the quest reward if it
/// was just completed.
fn count_kill(c: &mut Character, monster: &str) -> Option<(i64, i64)> {
    c.kills += 1;
    if c.quest_target.as_deref() != Some(monster) || c.quest_progress >= c.quest_goal {
        return None;
    }
    c.quest_progress += 1;
    (c.quest_progress == c.quest_goal).then(|| quest_reward(monster, c.quest_goal))
}

/// Being knocked out: wake at camp with some health, losing a tenth of this
/// level's progress. Returns the XP lost.
fn knock_out(c: &mut Character) -> i64 {
    let lost = c.xp / 10;
    c.xp -= lost;
    c.deaths += 1;
    c.hp = (stats_of(c).max_hp * REVIVE_PERCENT / 100).max(1);
    lost
}

async fn update(
    ctx: Context<'_>,
    press: &ComponentInteraction,
    embed: CreateEmbed,
    components: Vec<CreateActionRow>,
) -> Result<(), Error> {
    press
        .create_response(
            ctx,
            CreateInteractionResponse::UpdateMessage(
                CreateInteractionResponseMessage::new()
                    .embed(embed)
                    .components(components),
            ),
        )
        .await?;
    Ok(())
}

/// Answers a press with a message only the presser sees.
async fn whisper(ctx: Context<'_>, press: &ComponentInteraction, embed: CreateEmbed) {
    live::whisper(ctx, press, embed).await;
}

fn button(id: String, label: &str, emoji: &str, style: ButtonStyle) -> CreateButton {
    CreateButton::new(id)
        .label(label)
        .emoji(ReactionType::Unicode(emoji.to_string()))
        .style(style)
}

// --- Start, profile and retire --------------------------------------------------------

/// Create your character and pick a class
#[poise::command(slash_command, guild_only, rename = "start")]
async fn rpg_start(
    ctx: Context<'_>,
    #[description = "Your class. Each has its own strengths and a special skill."] class: Class,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let now = util::now();
    let stats = rpg::stats(class, 1, Some("rusty_blade"), Some("padded_vest"));
    let db = &ctx.data().db;
    if !store::create(
        db,
        guild_id,
        ctx.author().id,
        class.key(),
        stats.max_hp,
        rpg::MAX_STAMINA,
        now,
        &[("potion", 3)],
    )
    .await?
    {
        bail!(
            "You already have a character. See it with `/rpg profile`, or start over with `/rpg retire`."
        );
    }
    if let Some(mut c) = store::get(db, guild_id, ctx.author().id).await? {
        c.weapon = Some("rusty_blade".into());
        c.armor = Some("padded_vest".into());
        refresh_quest(&mut c, ctx.author().id, now);
        store::save(db, guild_id, ctx.author().id, &c).await?;
    }
    let skill = class.skill();
    let zone = rpg::zone(0);
    let embed = ui::success(format!(
        "**{} {}** · Level 1\n❤️ {} · ⚔️ {} · 🛡️ {}\n\n**Skill · {} {}**\n{}\n\n**Starter kit** 🔪 Rusty Blade · 🧥 Padded Vest · 🧪 Potion ×3\n\nYour journey starts in {} **{}**. {}\n\n**Next steps**\n`/rpg explore` · find monsters, treasure and trouble\n`/rpg quest` · today's quest\n`/rpg boss` · fight the zone boss with friends to unlock the next zone",
        class.emoji(),
        class.name(),
        stats.max_hp,
        stats.attack,
        stats.defense,
        skill.emoji,
        skill.name,
        skill.about,
        zone.emoji,
        zone.name,
        zone.about
    ))
    .author(serenity::CreateEmbedAuthor::new(ctx.author().display_name()).icon_url(ctx.author().face()))
    .title("Your adventure begins");
    ui::send(ctx, embed).await
}

/// Show a character's level, health, gear and progress
#[poise::command(slash_command, guild_only, rename = "profile")]
async fn rpg_profile(
    ctx: Context<'_>,
    #[description = "Whose character (default: yours)"] member: Option<User>,
) -> Result<(), Error> {
    let user = member.unwrap_or_else(|| ctx.author().clone());
    let guild_id = guild_id(ctx)?;
    let Some(c) = load(ctx.data(), guild_id, user.id).await? else {
        if user.id == ctx.author().id {
            bail!("You don't have a character yet. Create one with `/rpg start`.");
        }
        bail!(
            "**{}** hasn't started an adventure yet.",
            user.display_name()
        );
    };
    let class = class_of(&c);
    let stats = stats_of(&c);
    let zone = rpg::zone(c.zone);
    let now = util::now();
    let gear = |key: &Option<String>| {
        key.as_deref()
            .and_then(rpg::item)
            .map_or("Nothing".to_string(), |i| {
                format!("{} ({})", i.label(), i.effect())
            })
    };
    let stamina = match rpg::next_stamina_in(c.stamina, c.stamina_at, now) {
        Some(secs) => format!(
            "⚡ {}/{} · +1 {}",
            c.stamina,
            rpg::MAX_STAMINA,
            ui::timestamp(now + secs, 'R')
        ),
        None => format!("⚡ {}/{} · full", c.stamina, rpg::MAX_STAMINA),
    };
    let xp = if c.level >= rpg::MAX_LEVEL {
        "✨ Max level".to_string()
    } else {
        let need = rpg::xp_to_next(c.level);
        format!(
            "✨ {} {}/{} XP",
            ui::progress_bar(c.xp, need, 10),
            ui::num(c.xp),
            ui::num(need)
        )
    };
    let skill = class.skill();
    let embed = ui::profile(&user)
        .title(format!(
            "{} {} · Level {}",
            class.emoji(),
            class.name(),
            c.level
        ))
        .description(format!("{}\n{stamina}\n{xp}", hp_bar(c.hp, stats.max_hp)))
        .field("⚔️ Attack", stats.attack.to_string(), true)
        .field("🛡️ Defense", stats.defense.to_string(), true)
        .field("📍 Zone", format!("{} {}", zone.emoji, zone.name), true)
        .field("Weapon", gear(&c.weapon), true)
        .field("Armor", gear(&c.armor), true)
        .field("Skill", format!("{} {}", skill.emoji, skill.name), true)
        .footer(ui::footer(format!(
            "{} defeated · {} · {} · adventuring since",
            ui::plural(c.kills, "monster"),
            if c.bosses == 1 {
                "1 boss".to_string()
            } else {
                format!("{} bosses", ui::num(c.bosses))
            },
            ui::plural(c.deaths, "knockout")
        )))
        .timestamp(serenity::Timestamp::from_unix_timestamp(c.created_at).unwrap_or_default());
    ui::send(ctx, embed).await
}

/// Delete your character and start over
#[poise::command(slash_command, guild_only, rename = "retire")]
async fn rpg_retire(ctx: Context<'_>) -> Result<(), Error> {
    not_busy(ctx)?;
    let c = load_own(ctx).await?;
    let class = class_of(&c);
    let prefix = format!("{}:retire", ctx.id());
    let reply = CreateReply::default()
        .embed(ui::caution(format!(
            "Retire your level {} {} {}? Your character, gear and items are deleted for good. Your coins stay.",
            c.level,
            class.emoji(),
            class.name()
        )))
        .components(vec![CreateActionRow::Buttons(vec![
            CreateButton::new(format!("{prefix}:yes"))
                .label("Delete my character")
                .style(ButtonStyle::Danger),
            CreateButton::new(format!("{prefix}:no"))
                .label("Keep it")
                .style(ButtonStyle::Secondary),
        ])])
        .ephemeral(true);
    let handle = ctx.send(reply).await?;
    let author = ctx.author().id;
    let Some(press) = ComponentInteractionCollector::new(ctx)
        .filter(move |p| p.data.custom_id.starts_with(&prefix) && p.user.id == author)
        .timeout(Duration::from_secs(60))
        .await
    else {
        handle
            .edit(
                ctx,
                CreateReply::default()
                    .embed(ui::info("Nothing changed."))
                    .components(Vec::new()),
            )
            .await?;
        return Ok(());
    };
    let embed = if press.data.custom_id.ends_with(":yes") {
        let guild_id = guild_id(ctx)?;
        // Hold the character while deleting it, so a fight can't start in between.
        let Some(_busy) = Busy::claim(ctx.data(), guild_id, author) else {
            let embed = ui::error("You're in the middle of a fight. Finish it first, then retire.");
            return update(ctx, &press, embed, Vec::new()).await;
        };
        store::delete(&ctx.data().db, guild_id, author).await?;
        ui::success("Your character has retired. Start a new one with `/rpg start`.")
    } else {
        ui::info("Your character stays.")
    };
    update(ctx, &press, embed, Vec::new()).await
}

/// The strongest adventurers in the server
#[poise::command(slash_command, guild_only, rename = "top")]
async fn rpg_top(ctx: Context<'_>) -> Result<(), Error> {
    let rows = store::top(&ctx.data().db, guild_id(ctx)?, 10).await?;
    if rows.is_empty() {
        bail!("Nobody has started an adventure yet. Be the first with `/rpg start`.");
    }
    let lines: Vec<String> = rows
        .iter()
        .enumerate()
        .map(|(i, (user, class, level, _))| {
            let class = Class::from_key(class).unwrap_or(Class::Warrior);
            format!("`{:>2}` {} <@{user}> · Level {level}", i + 1, class.emoji())
        })
        .collect();
    ui::send(ctx, ui::info(lines.join("\n")).title("🏆 Top adventurers")).await
}

// --- Quests and travel ---------------------------------------------------------------

/// See today's quest and your progress
#[poise::command(slash_command, guild_only, rename = "quest")]
async fn rpg_quest(ctx: Context<'_>) -> Result<(), Error> {
    let mut c = load_own(ctx).await?;
    let now = util::now();
    let guild_id = guild_id(ctx)?;
    if refresh_quest(&mut c, ctx.author().id, now)
        && !ctx.data().rpg_is_busy(guild_id, ctx.author().id)
    {
        store::save(&ctx.data().db, guild_id, ctx.author().id, &c).await?;
    }
    let Some((zone, monster)) = c.quest_target.as_deref().and_then(rpg::find_monster) else {
        bail!("There's no quest right now. Try again in a moment.");
    };
    let zone = &rpg::ZONES[zone];
    let (xp, coins) = quest_reward(monster.key, c.quest_goal);
    let currency = currency(ctx).await?;
    let tomorrow = (rpg::day(now) + 1) * 86_400;
    let text = if c.quest_progress >= c.quest_goal {
        format!(
            "✅ Done for today: you defeated {} {} **{}**.\nA new quest arrives {}.",
            c.quest_goal,
            monster.emoji,
            monster.name,
            ui::timestamp(tomorrow, 'R')
        )
    } else {
        format!(
            "Defeat **{}** {} **{}** in {} {}.\n{} {}/{}\n\n**Reward** {} XP · {}\nA new quest arrives {}.",
            c.quest_goal,
            monster.emoji,
            monster.name,
            zone.emoji,
            zone.name,
            ui::progress_bar(c.quest_progress, c.quest_goal, 10),
            c.quest_progress,
            c.quest_goal,
            ui::num(xp),
            ui::money(coins, &currency),
            ui::timestamp(tomorrow, 'R')
        )
    };
    ui::send(ctx, ui::info(text).title("📜 Today's quest")).await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, poise::ChoiceParameter)]
pub enum ZonePick {
    #[name = "🌾 Sunlit Meadow (level 1+)"]
    Meadow,
    #[name = "🌲 Whispering Woods (level 5+)"]
    Woods,
    #[name = "💎 Crystal Caves (level 10+)"]
    Caves,
    #[name = "🏛️ Sunken Ruins (level 15+)"]
    Ruins,
    #[name = "🌋 Ember Peaks (level 20+)"]
    Peaks,
    #[name = "🌌 The Abyss (level 25+)"]
    Abyss,
}

/// Travel to another zone you've unlocked
#[poise::command(slash_command, guild_only, rename = "travel")]
async fn rpg_travel(
    ctx: Context<'_>,
    #[description = "Where to go"] zone: ZonePick,
) -> Result<(), Error> {
    not_busy(ctx)?;
    let mut c = load_own(ctx).await?;
    let index = zone as i64;
    let target = rpg::zone(index);
    if index == c.zone {
        bail!("You're already in {} {}.", target.emoji, target.name);
    }
    if index > c.cleared {
        let gate = rpg::zone(c.cleared);
        bail!(
            "🔒 {} **{}** is still locked. Beat {} **{}** in {} {} with `/rpg boss` to open the way.",
            target.emoji,
            target.name,
            gate.boss.emoji,
            gate.boss.name,
            gate.emoji,
            gate.name
        );
    }
    if c.level < target.min_level {
        bail!(
            "{} **{}** is for level {} and up. You're level {}.",
            target.emoji,
            target.name,
            target.min_level,
            c.level
        );
    }
    c.zone = index;
    store::save(&ctx.data().db, guild_id(ctx)?, ctx.author().id, &c).await?;
    ui::send(
        ctx,
        ui::success(format!(
            "You travel to {} **{}**.\n{}\n\nMonsters here are level {}–{}: {}. Its boss is {} **{}**.",
            target.emoji,
            target.name,
            target.about,
            target.min_level,
            target.min_level + 4,
            target
                .monsters
                .iter()
                .map(|m| format!("{} {}", m.emoji, m.name))
                .collect::<Vec<_>>()
                .join(", "),
            target.boss.emoji,
            target.boss.name
        )),
    )
    .await
}

// --- Items -------------------------------------------------------------------------

async fn autocomplete_buyable(ctx: Context<'_>, partial: &str) -> CreateAutocompleteResponse {
    let partial = partial.to_lowercase();
    let level = match ctx.guild_id() {
        Some(g) => store::get(&ctx.data().db, g, ctx.author().id)
            .await
            .ok()
            .flatten()
            .map_or(1, |c| c.level),
        None => 1,
    };
    let choices = rpg::ITEMS
        .iter()
        .filter(|i| i.price > 0 && i.name.to_lowercase().contains(&partial))
        .map(|i| {
            let lock = if level < i.level {
                format!(" · level {}", i.level)
            } else {
                String::new()
            };
            AutocompleteChoice::new(
                format!("{} · {} · {}{lock}", i.name, i.effect(), ui::num(i.price)),
                i.key,
            )
        })
        .take(25)
        .collect();
    CreateAutocompleteResponse::new().set_choices(choices)
}

/// Items the member owns, filtered to some kinds.
async fn owned_choices(ctx: Context<'_>, partial: &str, kinds: &[Kind]) -> Vec<AutocompleteChoice> {
    let Some(guild_id) = ctx.guild_id() else {
        return Vec::new();
    };
    let partial = partial.to_lowercase();
    store::items(&ctx.data().db, guild_id, ctx.author().id)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(key, amount)| {
            let item = rpg::item(&key)?;
            (kinds.contains(&item.kind) && item.name.to_lowercase().contains(&partial)).then(|| {
                AutocompleteChoice::new(
                    format!("{} ×{amount} · {}", item.name, item.effect()),
                    item.key,
                )
            })
        })
        .take(25)
        .collect()
}

async fn autocomplete_usable(ctx: Context<'_>, partial: &str) -> CreateAutocompleteResponse {
    CreateAutocompleteResponse::new()
        .set_choices(owned_choices(ctx, partial, &[Kind::Potion, Kind::Tonic]).await)
}

async fn autocomplete_gear(ctx: Context<'_>, partial: &str) -> CreateAutocompleteResponse {
    CreateAutocompleteResponse::new()
        .set_choices(owned_choices(ctx, partial, &[Kind::Weapon, Kind::Armor]).await)
}

async fn autocomplete_sellable(ctx: Context<'_>, partial: &str) -> CreateAutocompleteResponse {
    let mut choices = Vec::new();
    if "all loot".contains(&partial.to_lowercase()) {
        choices.push(AutocompleteChoice::new(
            "All loot · sell every monster drop",
            "loot",
        ));
    }
    choices.extend(
        owned_choices(
            ctx,
            partial,
            &[
                Kind::Loot,
                Kind::Potion,
                Kind::Tonic,
                Kind::Weapon,
                Kind::Armor,
            ],
        )
        .await,
    );
    choices.truncate(25);
    CreateAutocompleteResponse::new().set_choices(choices)
}

fn find_item(query: &str) -> Result<&'static rpg::Item, Error> {
    match rpg::find_item(query) {
        Some(item) => Ok(item),
        None => bail!(
            "There's no item called **{}**. Check `/rpg shop` or `/rpg inventory`.",
            query.trim()
        ),
    }
}

/// Your bag and what you're wearing
#[poise::command(slash_command, guild_only, rename = "inventory")]
async fn rpg_inventory(ctx: Context<'_>) -> Result<(), Error> {
    let c = load_own(ctx).await?;
    let items = store::items(&ctx.data().db, guild_id(ctx)?, ctx.author().id).await?;
    let currency = currency(ctx).await?;
    let equipped = |key: &Option<String>| {
        key.as_deref()
            .and_then(rpg::item)
            .map_or("Nothing".to_string(), |i| {
                format!("{} ({})", i.label(), i.effect())
            })
    };
    let mut text = format!(
        "**Weapon** {}\n**Armor** {}\n\n",
        equipped(&c.weapon),
        equipped(&c.armor)
    );
    let mut worth = 0;
    let lines: Vec<String> = items
        .iter()
        .filter_map(|(key, amount)| {
            let item = rpg::item(key)?;
            worth += item.sell * amount;
            Some(format!("{} ×{amount} · {}", item.label(), item.effect()))
        })
        .collect();
    if lines.is_empty() {
        text.push_str("Your bag is empty.");
    } else {
        text.push_str(&lines.join("\n"));
    }
    let embed = ui::profile(ctx.author())
        .title("🎒 Inventory")
        .description(text)
        .footer(ui::footer(format!(
            "Sells for {} · /rpg use, /rpg equip, /rpg sell",
            ui::money(worth, &currency)
        )));
    ui::send(ctx, embed).await
}

/// Drink a potion or tonic
#[poise::command(slash_command, guild_only, rename = "use")]
async fn rpg_use(
    ctx: Context<'_>,
    #[description = "What to use"]
    #[autocomplete = "autocomplete_usable"]
    item: String,
) -> Result<(), Error> {
    not_busy(ctx)?;
    let item = find_item(&item)?;
    let mut c = load_own(ctx).await?;
    let stats = stats_of(&c);
    let text = match item.kind {
        Kind::Potion => {
            if c.hp >= stats.max_hp {
                bail!("You're already at full health.");
            }
            let before = c.hp;
            c.hp = (c.hp + stats.max_hp * item.power / 100).min(stats.max_hp);
            format!("You drink the {}. ❤️ {} → {}", item.label(), before, c.hp)
        }
        Kind::Tonic => {
            if c.stamina >= rpg::MAX_STAMINA {
                bail!("Your stamina is already full.");
            }
            let before = c.stamina;
            c.stamina = (c.stamina + item.power).min(rpg::MAX_STAMINA);
            if c.stamina >= rpg::MAX_STAMINA {
                c.stamina_at = util::now();
            }
            format!(
                "You drink the {}. ⚡ {} → {}",
                item.label(),
                before,
                c.stamina
            )
        }
        _ => bail!(
            "You can't use {}. Gear goes on with `/rpg equip`.",
            item.label()
        ),
    };
    let guild_id = guild_id(ctx)?;
    if !store::take_item(&ctx.data().db, guild_id, ctx.author().id, item.key, 1).await? {
        bail!(
            "You don't have a {}. Buy one with `/rpg buy`.",
            item.label()
        );
    }
    store::save(&ctx.data().db, guild_id, ctx.author().id, &c).await?;
    ui::send(ctx, ui::success(text)).await
}

/// Put on a weapon or armor from your bag
#[poise::command(slash_command, guild_only, rename = "equip")]
async fn rpg_equip(
    ctx: Context<'_>,
    #[description = "The weapon or armor"]
    #[autocomplete = "autocomplete_gear"]
    item: String,
) -> Result<(), Error> {
    not_busy(ctx)?;
    let item = find_item(&item)?;
    let mut c = load_own(ctx).await?;
    if !matches!(item.kind, Kind::Weapon | Kind::Armor) {
        bail!("{} isn't something you can wear.", item.label());
    }
    if c.level < item.level {
        bail!("You need level {} to equip {}.", item.level, item.label());
    }
    let before = stats_of(&c);
    let slot = if item.kind == Kind::Weapon {
        &mut c.weapon
    } else {
        &mut c.armor
    };
    if slot.as_deref() == Some(item.key) {
        bail!("You're already wearing {}.", item.label());
    }
    let old = slot.clone();
    let guild_id = guild_id(ctx)?;
    if !store::swap_gear(
        &ctx.data().db,
        guild_id,
        ctx.author().id,
        item.key,
        old.as_deref(),
    )
    .await?
    {
        bail!("You don't have {}. Buy it with `/rpg buy`.", item.label());
    }
    *slot = Some(item.key.to_string());
    let after = stats_of(&c);
    c.hp = c.hp.min(after.max_hp);
    store::save(&ctx.data().db, guild_id, ctx.author().id, &c).await?;
    let change = if item.kind == Kind::Weapon {
        format!("⚔️ Attack {} → {}", before.attack, after.attack)
    } else {
        format!("🛡️ Defense {} → {}", before.defense, after.defense)
    };
    let back = old
        .as_deref()
        .and_then(rpg::item)
        .map(|i| format!("\n{} went back in your bag.", i.label()))
        .unwrap_or_default();
    ui::send(
        ctx,
        ui::success(format!("You equip {}. {change}{back}", item.label())),
    )
    .await
}

/// See what the traveling merchant sells
#[poise::command(slash_command, guild_only, rename = "shop")]
async fn rpg_shop(ctx: Context<'_>) -> Result<(), Error> {
    let currency = currency(ctx).await?;
    let level = store::get(&ctx.data().db, guild_id(ctx)?, ctx.author().id)
        .await?
        .map_or(1, |c| c.level);
    let section = |kinds: &[Kind]| {
        rpg::ITEMS
            .iter()
            .filter(|i| i.price > 0 && kinds.contains(&i.kind))
            .map(|i| {
                let lock = if level < i.level {
                    format!(" · 🔒 level {}", i.level)
                } else {
                    String::new()
                };
                format!(
                    "{} **{}** · {} · {}{lock}",
                    i.emoji,
                    i.name,
                    i.effect(),
                    ui::money(i.price, &currency)
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let wallet = members::get(&ctx.data().db, guild_id(ctx)?, ctx.author().id)
        .await?
        .balance;
    let embed = ui::info(format!(
        "**Supplies**\n{}\n\n**Weapons**\n{}\n\n**Armor**\n{}",
        section(&[Kind::Potion, Kind::Tonic]),
        section(&[Kind::Weapon]),
        section(&[Kind::Armor])
    ))
    .title("🛒 Traveling merchant")
    .footer(ui::footer(format!(
        "Buy with /rpg buy · Wallet {}",
        ui::money(wallet, &currency)
    )));
    ui::send(ctx, embed).await
}

/// Buy supplies or gear with your coins
#[poise::command(slash_command, guild_only, rename = "buy")]
async fn rpg_buy(
    ctx: Context<'_>,
    #[description = "What to buy"]
    #[autocomplete = "autocomplete_buyable"]
    item: String,
    #[description = "How many (default 1)"]
    #[min = 1]
    #[max = 99]
    amount: Option<i64>,
) -> Result<(), Error> {
    let item = find_item(&item)?;
    let c = load_own(ctx).await?;
    if item.price <= 0 {
        bail!(
            "The merchant doesn't sell {}. Monsters drop it.",
            item.label()
        );
    }
    if c.level < item.level {
        bail!("You need level {} to buy {}.", item.level, item.label());
    }
    let amount = amount.unwrap_or(1);
    let cost = item.price * amount;
    let currency = currency(ctx).await?;
    let guild_id = guild_id(ctx)?;
    let db = &ctx.data().db;
    let Some(balance) = store::buy(db, guild_id, ctx.author().id, item.key, amount, cost).await?
    else {
        let wallet = members::get(db, guild_id, ctx.author().id).await?.balance;
        bail!(
            "That costs **{}**, and your wallet has **{}**.",
            ui::money(cost, &currency),
            ui::money(wallet, &currency)
        );
    };
    let hint = match item.kind {
        Kind::Weapon | Kind::Armor => format!("\nPut it on with `/rpg equip item:{}`.", item.name),
        Kind::Potion | Kind::Tonic => {
            "\nDrink it with `/rpg use`, or press 🧪 in a fight.".to_string()
        }
        Kind::Loot => String::new(),
    };
    ui::send(
        ctx,
        ui::success(format!(
            "You bought {} ×{amount} for **{}**.{hint}",
            item.label(),
            ui::money(cost, &currency)
        ))
        .footer(ui::footer(format!(
            "Wallet {}",
            ui::money(balance, &currency)
        ))),
    )
    .await
}

/// Sell items or monster loot for coins
#[poise::command(slash_command, guild_only, rename = "sell")]
async fn rpg_sell(
    ctx: Context<'_>,
    #[description = "What to sell (pick \"All loot\" to sell every monster drop)"]
    #[autocomplete = "autocomplete_sellable"]
    item: String,
    #[description = "How many (default 1)"]
    #[min = 1]
    #[max = 10000]
    amount: Option<i64>,
) -> Result<(), Error> {
    let currency = currency(ctx).await?;
    let guild_id = guild_id(ctx)?;
    let db = &ctx.data().db;
    load_own(ctx).await?;

    if item.trim().eq_ignore_ascii_case("loot") || item.trim().eq_ignore_ascii_case("all loot") {
        let mut sold = Vec::new();
        let mut total = 0;
        let mut balance = None;
        for (key, count) in store::items(db, guild_id, ctx.author().id).await? {
            let Some(found) = rpg::item(&key).filter(|i| i.kind == Kind::Loot) else {
                continue;
            };
            let value = found.sell * count;
            if let Some(b) =
                store::sell(db, guild_id, ctx.author().id, found.key, count, value).await?
            {
                total += value;
                balance = Some(b);
                sold.push(format!("{} ×{count}", found.label()));
            }
        }
        let Some(balance) = balance else {
            bail!("You don't have any loot to sell. Monsters drop it while you `/rpg explore`.");
        };
        return ui::send(
            ctx,
            ui::success(format!(
                "You sold {} for **{}**.",
                sold.join(", "),
                ui::money(total, &currency)
            ))
            .footer(ui::footer(format!(
                "Wallet {}",
                ui::money(balance, &currency)
            ))),
        )
        .await;
    }

    let item = find_item(&item)?;
    let amount = amount.unwrap_or(1);
    let value = item.sell * amount;
    let Some(balance) = store::sell(db, guild_id, ctx.author().id, item.key, amount, value).await?
    else {
        let have = store::count(db, guild_id, ctx.author().id, item.key).await?;
        bail!("You have {} ×{have} in your bag.", item.label());
    };
    ui::send(
        ctx,
        ui::success(format!(
            "You sold {} ×{amount} for **{}**.",
            item.label(),
            ui::money(value, &currency)
        ))
        .footer(ui::footer(format!(
            "Wallet {}",
            ui::money(balance, &currency)
        ))),
    )
    .await
}

// --- Exploring and solo fights ------------------------------------------------------------

const TREASURE: [&str; 4] = [
    "You spot a mossy chest half-buried under a tree root.",
    "A glint catches your eye: someone's lost purse.",
    "Behind a loose rock, a small stash of coins.",
    "You find a battered chest. The lock gives way with a kick.",
];
const SUPPLIES: [&str; 3] = [
    "An abandoned camp. Its owner left supplies behind.",
    "A friendly traveler shares what they can spare.",
    "You find a satchel snagged on a branch.",
];
const TRAPS: [&str; 3] = [
    "A hidden snare yanks you off your feet.",
    "The ground gives way and you tumble into a pit.",
    "A swarm of something small and bitey finds you first.",
];
const SHRINES: [&str; 2] = [
    "You find a quiet shrine. Resting there, your wounds close.",
    "A warm spring bubbles up from the rocks. You soak for a while.",
];

/// Explore your zone: fight monsters, find treasure, avoid traps
#[poise::command(slash_command, guild_only, rename = "explore")]
async fn rpg_explore(ctx: Context<'_>) -> Result<(), Error> {
    let _busy = claim(ctx)?;
    let mut c = load_own(ctx).await?;
    ready_to_fight(&c, rpg::EXPLORE_COST)?;
    let guild_id = guild_id(ctx)?;
    let now = util::now();
    c.stamina -= rpg::EXPLORE_COST;
    refresh_quest(&mut c, ctx.author().id, now);
    let currency = currency(ctx).await?;
    let zone = rpg::zone(c.zone);
    let stats = stats_of(&c);
    let level = rpg::spawn_level(zone, c.level, fastrand::i64(-1..=1));
    let title = format!("{} {}", zone.emoji, zone.name);
    let data = ctx.data();
    let user_id = ctx.author().id;

    let embed = match rpg::roll_event(fastrand::u32(..)) {
        rpg::Event::Monster => {
            let monster = zone.monsters[fastrand::usize(..zone.monsters.len())];
            return solo_fight(ctx, c, zone, monster, level, &currency).await;
        }
        rpg::Event::Treasure => {
            let mut rewards = Rewards {
                xp: rpg::monster_xp(level) / 2,
                coins: rpg::monster_coins(level) * 3 + fastrand::i64(0..=level * 2),
                items: Vec::new(),
            };
            if fastrand::f64() < 0.3 {
                rewards.items.push(("potion", 1));
            }
            let lines = grant(data, guild_id, user_id, &mut c, &rewards, &currency).await?;
            ui::success(format!(
                "💰 {}\n\n{}",
                TREASURE[fastrand::usize(..TREASURE.len())],
                lines.join("\n")
            ))
        }
        rpg::Event::Supplies => {
            let found = if fastrand::f64() < 0.2 {
                "elixir"
            } else {
                "potion"
            };
            let rewards = Rewards {
                xp: rpg::monster_xp(level) / 3,
                items: vec![(found, 1)],
                ..Default::default()
            };
            let lines = grant(data, guild_id, user_id, &mut c, &rewards, &currency).await?;
            ui::success(format!(
                "🎒 {}\n\n{}",
                SUPPLIES[fastrand::usize(..SUPPLIES.len())],
                lines.join("\n")
            ))
        }
        rpg::Event::Trap => {
            let hurt = (stats.max_hp * fastrand::i64(10..=20) / 100)
                .min(c.hp - 1)
                .max(0);
            c.hp -= hurt;
            ui::caution(format!(
                "🪤 {}\n\nYou lose **{hurt}** health.\n{}",
                TRAPS[fastrand::usize(..TRAPS.len())],
                hp_bar(c.hp, stats.max_hp)
            ))
        }
        rpg::Event::Shrine => {
            c.hp = (c.hp + stats.max_hp * 30 / 100).min(stats.max_hp);
            let rewards = Rewards {
                xp: rpg::monster_xp(level) / 2,
                ..Default::default()
            };
            let lines = grant(data, guild_id, user_id, &mut c, &rewards, &currency).await?;
            ui::success(format!(
                "⛩️ {}\n\n{}\n{}",
                SHRINES[fastrand::usize(..SHRINES.len())],
                hp_bar(c.hp, stats_of(&c).max_hp),
                lines.join("\n")
            ))
        }
    };
    store::save(&data.db, guild_id, user_id, &c).await?;
    let embed = embed.title(title).footer(ui::footer(format!(
        "⚡ {}/{} stamina",
        c.stamina,
        rpg::MAX_STAMINA
    )));
    ui::send(ctx, embed).await
}

/// A monster in a fight.
struct Foe {
    monster: Monster,
    level: i64,
    hp: i64,
    stats: Stats,
}

impl Foe {
    fn new(monster: Monster, level: i64, heroes: usize) -> Foe {
        let stats = rpg::monster_stats(&monster, level, heroes);
        Foe {
            monster,
            level,
            hp: stats.max_hp,
            stats,
        }
    }

    fn header(&self) -> String {
        format!(
            "{} **{}** · Lv {}\n{}",
            self.monster.emoji,
            self.monster.name,
            self.level,
            hp_bar(self.hp, self.stats.max_hp)
        )
    }
}

/// A class skill's effect on a foe. Returns the log line.
fn use_skill(
    class: Class,
    name: &str,
    me: &Stats,
    hp: &mut i64,
    foe: &mut Foe,
    stunned: &mut bool,
) -> String {
    let skill = class.skill();
    match class {
        Class::Warrior => {
            let dmg = rpg::damage(me.attack, foe.stats.defense, 1.5, fastrand::f64());
            foe.hp -= dmg;
            *stunned = true;
            format!(
                "{} {name} uses **{}** for **{dmg}**. The {} is stunned!",
                skill.emoji, skill.name, foe.monster.name
            )
        }
        Class::Mage => {
            let dmg = rpg::damage(me.attack, 0, 2.2, fastrand::f64());
            foe.hp -= dmg;
            format!(
                "{} {name} casts **{}** for **{dmg}**!",
                skill.emoji, skill.name
            )
        }
        Class::Rogue => {
            let dmg = rpg::damage(me.attack, foe.stats.defense, 2.2, fastrand::f64());
            foe.hp -= dmg;
            format!(
                "{} {name} lands a **{}** for **{dmg}**. Critical!",
                skill.emoji, skill.name
            )
        }
        Class::Cleric => {
            let healed = (me.max_hp * 35 / 100).min(me.max_hp - *hp);
            *hp += healed;
            format!(
                "{} {name} casts **{}** and heals **{healed}**.",
                skill.emoji, skill.name
            )
        }
    }
}

/// Which potion a fight button would use: the weakest that's available.
async fn best_potion(
    data: &Data,
    guild_id: GuildId,
    user_id: UserId,
) -> Result<Option<(&'static rpg::Item, i64)>, Error> {
    for key in ["potion", "elixir"] {
        let count = store::count(&data.db, guild_id, user_id, key).await?;
        if count > 0 {
            return Ok(rpg::item(key).map(|i| (i, count)));
        }
    }
    Ok(None)
}

fn fight_buttons(
    prefix: &str,
    class: Class,
    cooldown: u8,
    potion: Option<(&'static rpg::Item, i64)>,
    hurt: bool,
) -> Vec<CreateActionRow> {
    let skill = class.skill();
    let skill_label = if cooldown > 0 {
        format!("{} ({cooldown})", skill.name)
    } else {
        skill.name.to_string()
    };
    let buttons = vec![
        button(
            format!("{prefix}:attack"),
            "Attack",
            "⚔️",
            ButtonStyle::Primary,
        ),
        button(
            format!("{prefix}:skill"),
            &skill_label,
            skill.emoji,
            ButtonStyle::Success,
        )
        .disabled(cooldown > 0),
        match potion {
            Some((item, count)) => button(
                format!("{prefix}:potion"),
                &format!("{} ×{count}", item.name),
                item.emoji,
                ButtonStyle::Secondary,
            )
            .disabled(!hurt),
            None => button(
                format!("{prefix}:potion"),
                "No potions",
                "🧪",
                ButtonStyle::Secondary,
            )
            .disabled(true),
        },
        button(
            format!("{prefix}:flee"),
            "Flee",
            "🏃",
            ButtonStyle::Secondary,
        ),
    ];
    vec![CreateActionRow::Buttons(buttons)]
}

fn log_text(log: &[String], keep: usize) -> String {
    let start = log.len().saturating_sub(keep);
    log[start..]
        .iter()
        .map(|line| format!("> {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

async fn solo_fight(
    ctx: Context<'_>,
    mut c: Character,
    zone: &'static Zone,
    monster: Monster,
    level: i64,
    currency: &str,
) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let user = ctx.author().clone();
    let data = ctx.data();
    let class = class_of(&c);
    let me = stats_of(&c);
    let mut hp = c.hp;
    let mut foe = Foe::new(monster, level, 1);
    let mut cooldown = 0u8;
    let mut log = vec![format!(
        "A wild {} **{}** appears!",
        monster.emoji, monster.name
    )];
    let prefix = format!("{}:fight", ctx.id());
    let title = format!("{} {}", zone.emoji, zone.name);
    let render = |foe: &Foe, hp: i64, log: &[String]| {
        ui::info(format!(
            "{}\n\n{} **{}** · Lv {}\n{}\n\n{}",
            foe.header(),
            class.emoji(),
            user.display_name(),
            c.level,
            hp_bar(hp, me.max_hp),
            log_text(log, 4)
        ))
        .title(title.clone())
        .footer(ui::footer(format!(
            "⚡ {}/{} stamina · {} seconds per turn",
            c.stamina,
            rpg::MAX_STAMINA,
            TURN_TIMEOUT.as_secs()
        )))
    };

    let mut message = LiveMessage::new(ctx);
    let mut presses = Presses::new(ctx, &format!("{prefix}:"));
    let mut press: Option<ComponentInteraction> = None;
    // Some(true) won, Some(false) lost, None got away.
    let outcome = loop {
        let potion = best_potion(data, guild_id, user.id).await?;
        let rows = fight_buttons(&prefix, class, cooldown, potion, hp < me.max_hp);
        message
            .show(press.take(), render(&foe, hp, &log), rows)
            .await?;

        let deadline = Instant::now() + TURN_TIMEOUT;
        let p = loop {
            let Some(p) = presses.until(deadline).await else {
                break None;
            };
            if p.user.id == user.id {
                break Some(p);
            }
            let embed = ui::error("This isn't your fight. Find your own with `/rpg explore`.");
            whisper(ctx, &p, embed).await;
        };
        let Some(p) = p else {
            // Walking away isn't free: the monster gets a parting blow.
            let (dmg, _) = rpg::roll_hit(foe.stats.attack, me.defense, 1.0, 0.0);
            hp -= dmg;
            log.push(format!(
                "⏳ You hesitate, and the {} lands a parting blow for **{dmg}**.",
                monster.name
            ));
            if hp <= 0 {
                break Some(false);
            }
            log.push(format!(
                "The {} loses interest and wanders off.",
                monster.name
            ));
            break None;
        };
        let action = live::action(&p).to_string();
        press = Some(p);
        let mut stunned = false;
        match action.as_str() {
            "skill" if cooldown == 0 => {
                log.push(use_skill(
                    class,
                    "You",
                    &me,
                    &mut hp,
                    &mut foe,
                    &mut stunned,
                ));
                cooldown = rpg::SKILL_COOLDOWN;
            }
            "potion" => match potion {
                Some((item, _))
                    if store::take_item(&data.db, guild_id, user.id, item.key, 1).await? =>
                {
                    let healed = (me.max_hp * item.power / 100).min(me.max_hp - hp);
                    hp += healed;
                    log.push(format!(
                        "{} You drink a {} and heal **{healed}**.",
                        item.emoji, item.name
                    ));
                }
                _ => log.push("You reach for a potion, but your bag is empty.".to_string()),
            },
            "flee" => {
                if fastrand::f64() < rpg::FLEE_CHANCE {
                    log.push("🏃 You get away safely.".to_string());
                    break None;
                }
                log.push("🏃 You try to run, but can't get away!".to_string());
            }
            _ => {
                let (dmg, crit) =
                    rpg::roll_hit(me.attack, foe.stats.defense, 1.0, class.crit_chance());
                foe.hp -= dmg;
                log.push(format!(
                    "⚔️ You hit the {} for **{dmg}**.{}",
                    monster.name,
                    if crit { " Critical!" } else { "" }
                ));
            }
        }
        if foe.hp <= 0 {
            foe.hp = 0;
            break Some(true);
        }
        if stunned {
            log.push(format!("💫 The {} is too dazed to attack.", monster.name));
        } else {
            let (dmg, crit) = rpg::roll_hit(foe.stats.attack, me.defense, 1.0, 0.05);
            hp -= dmg;
            log.push(format!(
                "{} The {} hits you for **{dmg}**.{}",
                monster.emoji,
                monster.name,
                if crit { " Ouch, a critical!" } else { "" }
            ));
        }
        cooldown = cooldown.saturating_sub(1);
        if hp <= 0 {
            break Some(false);
        }
    };

    let now = util::now();
    c.hp = hp.max(0);
    c.hp_at = now;
    let embed = match outcome {
        Some(true) => {
            let mut rewards = Rewards {
                xp: rpg::monster_xp(level),
                coins: rpg::monster_coins(level) + fastrand::i64(0..=level),
                items: Vec::new(),
            };
            if fastrand::f64() < 0.45 {
                rewards.items.push((zone.loot, fastrand::i64(1..=2)));
            }
            let mut extra = Vec::new();
            if let Some((xp, coins)) = count_kill(&mut c, monster.key) {
                rewards.xp += xp;
                rewards.coins += coins;
                extra.push(format!(
                    "📜 **Quest complete!** Bonus {} XP and {} included.",
                    ui::num(xp),
                    ui::money(coins, currency)
                ));
            } else if c.quest_target.as_deref() == Some(monster.key) && c.quest_progress < c.quest_goal
            {
                extra.push(format!("📜 Quest {}/{}", c.quest_progress, c.quest_goal));
            }
            let lines = grant(data, guild_id, user.id, &mut c, &rewards, currency).await?;
            log.push(format!("🏆 The {} is defeated!", monster.name));
            ui::success(format!(
                "{}\n\n{} **{}**\n{}\n\n{}\n\n{}{}",
                foe.header(),
                class.emoji(),
                user.display_name(),
                hp_bar(c.hp, stats_of(&c).max_hp),
                log_text(&log, 3),
                lines.join("\n"),
                extra.iter().map(|l| format!("\n{l}")).collect::<String>()
            ))
        }
        Some(false) => {
            let lost = knock_out(&mut c);
            ui::error(format!(
                "{}\n\n{}\n\n💀 The {} knocked you out. You wake up back at camp with {}% health{}.",
                foe.header(),
                log_text(&log, 3),
                monster.name,
                REVIVE_PERCENT,
                if lost > 0 {
                    format!(" and {} XP fewer", ui::num(lost))
                } else {
                    String::new()
                }
            ))
        }
        None => ui::info(format!(
            "{}\n\n{} **{}**\n{}\n\n{}",
            foe.header(),
            class.emoji(),
            user.display_name(),
            hp_bar(c.hp, me.max_hp),
            log_text(&log, 3)
        )),
    }
    .title(title.clone())
    .footer(ui::footer(format!("⚡ {}/{} stamina", c.stamina, rpg::MAX_STAMINA)));
    store::save(&data.db, guild_id, user.id, &c).await?;
    message.show(press, embed, Vec::new()).await
}

// --- Boss raids ------------------------------------------------------------------------

/// A hero in a boss fight.
struct Hero {
    user: User,
    c: Character,
    class: Class,
    stats: Stats,
    cooldown: u8,
    choice: Option<String>,
    _busy: Busy,
}

impl Hero {
    fn down(&self) -> bool {
        self.c.hp <= 0
    }

    fn line(&self) -> String {
        let status = if self.down() {
            " · 💀 knocked out".to_string()
        } else if self.choice.is_some() {
            " · ✅ ready".to_string()
        } else {
            String::new()
        };
        format!(
            "{} **{}** · Lv {}{status}\n{}",
            self.class.emoji(),
            self.user.display_name(),
            self.c.level,
            hp_bar(self.c.hp, self.stats.max_hp)
        )
    }
}

/// Checks someone can join a boss fight. Returns why not, if they can't.
fn boss_entry_problem(c: &Character, zone_index: i64) -> Option<String> {
    if c.cleared < zone_index {
        return Some(
            "You haven't unlocked this zone yet. Beat the bosses before it first.".to_string(),
        );
    }
    ready_to_fight(c, rpg::BOSS_COST)
        .err()
        .map(|e| e.to_string())
}

/// Fight your zone's boss, alone or with up to four friends
#[poise::command(slash_command, guild_only, rename = "boss")]
async fn rpg_boss(ctx: Context<'_>) -> Result<(), Error> {
    let guild_id = guild_id(ctx)?;
    let data = ctx.data();
    let busy = claim(ctx)?;
    let c = load_own(ctx).await?;
    ready_to_fight(&c, rpg::BOSS_COST)?;
    let zone_index = c.zone;
    let zone = rpg::zone(zone_index);
    let boss = zone.boss;
    let level = rpg::boss_level(zone);
    let currency = currency(ctx).await?;
    let host = ctx.author().clone();
    let prefix = format!("{}:boss", ctx.id());
    // The boss's name and level are in its health line, so title the fight by zone.
    let title = format!("{} {} · Boss", zone.emoji, zone.name);

    let mut heroes = vec![Hero {
        user: host.clone(),
        class: class_of(&c),
        stats: stats_of(&c),
        c,
        cooldown: 0,
        choice: None,
        _busy: busy,
    }];

    // The lobby: friends join for a minute, or until the host starts.
    let lobby = |heroes: &[Hero], status: &str| {
        let party: Vec<String> = heroes
            .iter()
            .map(|h| {
                format!(
                    "{} **{}** · Lv {}",
                    h.class.emoji(),
                    h.user.display_name(),
                    h.c.level
                )
            })
            .collect();
        ui::info(format!(
            "**{}** is gathering a party to fight the {} **{}** in {} {}.\n\nPress **Join** to fight alongside them. Up to {} heroes; each spends {} ⚡ stamina. The boss gets tougher with every hero.\n\n**Party**\n{}\n\n{status}",
            host.display_name(),
            boss.emoji,
            boss.name,
            zone.emoji,
            zone.name,
            rpg::MAX_PARTY,
            rpg::BOSS_COST,
            party.join("\n")
        ))
        .title(title.clone())
    };
    let lobby_buttons = vec![CreateActionRow::Buttons(vec![
        button(format!("{prefix}:join"), "Join", "⚔️", ButtonStyle::Success),
        button(
            format!("{prefix}:leave"),
            "Leave",
            "🚪",
            ButtonStyle::Secondary,
        ),
        button(
            format!("{prefix}:start"),
            "Start",
            "▶️",
            ButtonStyle::Primary,
        ),
    ])];
    let starts = util::now() + LOBBY_TIME.as_secs() as i64;
    let lobby_status = format!(
        "The fight starts {}, or when {} presses **Start**.",
        ui::timestamp(starts, 'R'),
        host.display_name()
    );
    let mut message = LiveMessage::new(ctx);
    let mut presses = Presses::new(ctx, &format!("{prefix}:"));
    message
        .show(None, lobby(&heroes, &lobby_status), lobby_buttons.clone())
        .await?;

    let deadline = Instant::now() + LOBBY_TIME;
    let mut press: Option<ComponentInteraction> = None;
    loop {
        let Some(p) = presses.until(deadline).await else {
            break;
        };
        let action = live::action(&p).to_string();
        let in_party = heroes.iter().position(|h| h.user.id == p.user.id);
        match action.as_str() {
            "start" if p.user.id == host.id => {
                press = Some(p);
                break;
            }
            "start" => {
                whisper(
                    ctx,
                    &p,
                    ui::error(format!("Only {} can start the fight.", host.display_name())),
                )
                .await;
            }
            "leave" => match in_party {
                Some(0) => {
                    whisper(ctx, &p, ui::error("You're leading this fight. Wait for it to start, or let the lobby run out.")).await;
                }
                Some(i) => {
                    heroes.remove(i);
                    let embed = lobby(&heroes, &lobby_status);
                    message.show(Some(p), embed, lobby_buttons.clone()).await?;
                }
                None => whisper(ctx, &p, ui::error("You're not in this party.")).await,
            },
            "join" => {
                if in_party.is_some() {
                    whisper(ctx, &p, ui::info("You're already in the party.")).await;
                    continue;
                }
                if heroes.len() >= rpg::MAX_PARTY {
                    whisper(ctx, &p, ui::error("The party is full.")).await;
                    continue;
                }
                let Some(c) = load(data, guild_id, p.user.id).await? else {
                    whisper(
                        ctx,
                        &p,
                        ui::error("You need a character first. Create one with `/rpg start`."),
                    )
                    .await;
                    continue;
                };
                if let Some(problem) = boss_entry_problem(&c, zone_index) {
                    whisper(ctx, &p, ui::error(problem)).await;
                    continue;
                }
                let Some(busy) = Busy::claim(data, guild_id, p.user.id) else {
                    whisper(
                        ctx,
                        &p,
                        ui::error("You're in the middle of a fight. Finish it first."),
                    )
                    .await;
                    continue;
                };
                heroes.push(Hero {
                    user: p.user.clone(),
                    class: class_of(&c),
                    stats: stats_of(&c),
                    c,
                    cooldown: 0,
                    choice: None,
                    _busy: busy,
                });
                let embed = lobby(&heroes, &lobby_status);
                message.show(Some(p), embed, lobby_buttons.clone()).await?;
            }
            _ => live::acknowledge(ctx, &p).await,
        }
    }

    // Everyone pays stamina as the fight begins.
    for hero in &mut heroes {
        refresh(&mut hero.c, util::now());
        hero.c.stamina = (hero.c.stamina - rpg::BOSS_COST).max(0);
    }
    let mut foe = Foe::new(boss, level, heroes.len());
    let mut log = vec![format!(
        "The {} **{}** rises to meet {}!",
        boss.emoji,
        boss.name,
        if heroes.len() == 1 {
            "you".to_string()
        } else {
            format!("{} heroes", heroes.len())
        }
    )];
    let mut round: u32 = 1;
    let render = |foe: &Foe, heroes: &[Hero], log: &[String], status: &str, round: u32| {
        let party: Vec<String> = heroes.iter().map(Hero::line).collect();
        ui::info(format!(
            "{}\n\n{}\n\n{}\n\n{status}",
            foe.header(),
            party.join("\n"),
            log_text(log, 6)
        ))
        .title(title.clone())
        .footer(ui::footer(format!(
            "Round {round} of {} · {} seconds to choose · unchosen heroes guard",
            rpg::BOSS_ROUNDS,
            ROUND_TIME.as_secs()
        )))
    };

    let won = 'fight: loop {
        for hero in &mut heroes {
            hero.choice = None;
        }
        let rows = boss_buttons(&prefix);
        let status = "Everyone, choose your move.";
        message
            .show(
                press.take(),
                render(&foe, &heroes, &log, status, round),
                rows.clone(),
            )
            .await?;

        // Collect a move from every standing hero, or until time runs out.
        let deadline = Instant::now() + ROUND_TIME;
        while heroes.iter().any(|h| !h.down() && h.choice.is_none()) {
            let Some(p) = presses.until(deadline).await else {
                break;
            };
            if !p.data.custom_id.starts_with(&format!("{prefix}:act:")) {
                // A late press on the lobby.
                if live::action(&p) == "join" {
                    let embed = ui::error(
                        "This fight has already started. Gather your own party with `/rpg boss`.",
                    );
                    whisper(ctx, &p, embed).await;
                } else {
                    live::acknowledge(ctx, &p).await;
                }
                continue;
            }
            let Some(hero) = heroes.iter_mut().find(|h| h.user.id == p.user.id) else {
                whisper(
                    ctx,
                    &p,
                    ui::error("You're not in this fight. Start your own with `/rpg boss`."),
                )
                .await;
                continue;
            };
            if hero.down() {
                whisper(
                    ctx,
                    &p,
                    ui::error("You're knocked out. Your friends will have to finish this."),
                )
                .await;
                continue;
            }
            let action = live::action(&p).to_string();
            if action == "skill" && hero.cooldown > 0 {
                whisper(
                    ctx,
                    &p,
                    ui::error(format!(
                        "{} is ready in {}.",
                        hero.class.skill().name,
                        ui::plural(hero.cooldown as i64, "round")
                    )),
                )
                .await;
                continue;
            }
            if action == "potion" {
                if hero.c.hp >= hero.stats.max_hp {
                    whisper(ctx, &p, ui::error("You're already at full health.")).await;
                    continue;
                }
                if best_potion(data, guild_id, hero.user.id).await?.is_none() {
                    whisper(ctx, &p, ui::error("You don't have any potions.")).await;
                    continue;
                }
            }
            hero.choice = Some(action);
            let status = "Everyone, choose your move.";
            let embed = render(&foe, &heroes, &log, status, round);
            message.show(Some(p), embed, rows.clone()).await?;
        }

        // Heroes act in order, then the boss answers.
        let mut stunned = false;
        let mut guarding = vec![false; heroes.len()];
        for (i, hero) in heroes.iter_mut().enumerate() {
            if hero.down() {
                continue;
            }
            let name = format!("**{}**", hero.user.display_name());
            match hero.choice.as_deref().unwrap_or("guard") {
                "attack" => {
                    let (dmg, crit) = rpg::roll_hit(
                        hero.stats.attack,
                        foe.stats.defense,
                        1.0,
                        hero.class.crit_chance(),
                    );
                    foe.hp -= dmg;
                    log.push(format!(
                        "⚔️ {name} hits for **{dmg}**.{}",
                        if crit { " Critical!" } else { "" }
                    ));
                }
                "skill" => {
                    hero.cooldown = rpg::SKILL_COOLDOWN;
                    if hero.class == Class::Cleric {
                        // Mend heals the whole party in a boss fight.
                        log.push(format!(
                            "{} {name} casts **Mend** on the party.",
                            hero.class.skill().emoji
                        ));
                        guarding[i] = false;
                        continue;
                    }
                    let mut hp = hero.c.hp;
                    let line = use_skill(
                        hero.class,
                        &name,
                        &hero.stats,
                        &mut hp,
                        &mut foe,
                        &mut stunned,
                    );
                    hero.c.hp = hp;
                    log.push(line);
                }
                "potion" => {
                    if let Some((item, _)) = best_potion(data, guild_id, hero.user.id).await?
                        && store::take_item(&data.db, guild_id, hero.user.id, item.key, 1).await?
                    {
                        let healed = (hero.stats.max_hp * item.power / 100)
                            .min(hero.stats.max_hp - hero.c.hp);
                        hero.c.hp += healed;
                        log.push(format!(
                            "{} {name} drinks a {} (+{healed}).",
                            item.emoji, item.name
                        ));
                    }
                }
                _ => {
                    guarding[i] = true;
                    log.push(format!("🛡️ {name} guards."));
                }
            }
        }
        // Mend: each cleric who used it heals everyone standing by 20%.
        let menders = heroes
            .iter()
            .filter(|h| {
                !h.down() && h.class == Class::Cleric && h.choice.as_deref() == Some("skill")
            })
            .count() as i64;
        if menders > 0 {
            for hero in heroes.iter_mut().filter(|h| !h.down()) {
                hero.c.hp =
                    (hero.c.hp + hero.stats.max_hp * 20 * menders / 100).min(hero.stats.max_hp);
            }
        }
        if foe.hp <= 0 {
            foe.hp = 0;
            break 'fight Some(true);
        }

        if stunned {
            log.push(format!("💫 The {} is stunned and can't attack!", boss.name));
        } else if round.is_multiple_of(4) {
            log.push(format!("💥 The {} unleashes a sweeping attack!", boss.name));
            for (i, hero) in heroes.iter_mut().enumerate() {
                if hero.down() {
                    continue;
                }
                let guard = if guarding[i] { 0.5 } else { 1.0 };
                let (dmg, _) =
                    rpg::roll_hit(foe.stats.attack, hero.stats.defense, 0.6 * guard, 0.0);
                hero.c.hp -= dmg;
                log.push(format!(
                    "{} **{}** takes **{dmg}**.",
                    boss.emoji,
                    hero.user.display_name()
                ));
            }
        } else {
            let standing: Vec<usize> = (0..heroes.len()).filter(|&i| !heroes[i].down()).collect();
            let target = standing[fastrand::usize(..standing.len())];
            let guard = if guarding[target] { 0.5 } else { 1.0 };
            let hero = &mut heroes[target];
            let (dmg, crit) = rpg::roll_hit(foe.stats.attack, hero.stats.defense, guard, 0.08);
            hero.c.hp -= dmg;
            log.push(format!(
                "{} The {} strikes **{}** for **{dmg}**.{}",
                boss.emoji,
                boss.name,
                hero.user.display_name(),
                if crit { " Critical!" } else { "" }
            ));
        }
        for hero in heroes.iter_mut() {
            hero.c.hp = hero.c.hp.max(0);
            hero.cooldown = hero.cooldown.saturating_sub(1);
        }
        for hero in heroes.iter().filter(|h| h.down()) {
            let line = format!("💀 **{}** is knocked out!", hero.user.display_name());
            if !log.contains(&line) {
                log.push(line);
            }
        }
        if heroes.iter().all(Hero::down) {
            break 'fight Some(false);
        }
        if round >= rpg::BOSS_ROUNDS {
            break 'fight None;
        }
        round += 1;
    };

    // Results for everyone.
    let now = util::now();
    let mut lines = Vec::new();
    let embed = match won {
        Some(true) => {
            let shared = Rewards {
                xp: rpg::monster_xp(level) * 8,
                coins: rpg::monster_coins(level) * 10,
                items: vec![(zone.loot, 3)],
            };
            for hero in &mut heroes {
                let mut rewards = Rewards {
                    xp: shared.xp,
                    coins: shared.coins + fastrand::i64(0..=level * 3),
                    items: shared.items.clone(),
                };
                let drop = (fastrand::f64() < 0.25)
                    .then(|| zone.boss_drops[fastrand::usize(..zone.boss_drops.len())]);
                if let Some(drop) = drop {
                    rewards.items.push((drop, 1));
                }
                if hero.down() {
                    hero.c.hp = (hero.stats.max_hp * REVIVE_PERCENT / 100).max(1);
                }
                hero.c.bosses += 1;
                hero.c.kills += 1;
                let name = hero.user.display_name().to_string();
                let gained = grant(data, guild_id, hero.user.id, &mut hero.c, &rewards, &currency).await?;
                if let Some(level_up) = gained.iter().find(|l| l.starts_with("⬆️")) {
                    lines.push(format!("**{name}** {}", level_up.trim_start_matches("⬆️ ")));
                }
                if let Some(item) = drop.and_then(rpg::item) {
                    lines.push(format!("🎁 **{name}** found {}!", item.label()));
                }
                if hero.c.cleared <= zone_index {
                    hero.c.cleared = zone_index + 1;
                    if let Some(next) = rpg::ZONES.get(zone_index as usize + 1) {
                        lines.push(format!(
                            "🗺️ **{name}** unlocked {} **{}** (level {}+). Go there with `/rpg travel`.",
                            next.emoji, next.name, next.min_level
                        ));
                    }
                }
            }
            ui::success(format!(
                "{}\n\n{}\n\n🏆 **Victory!** Every hero gets **+{} XP**, about **{}** and {} ×3.{}",
                foe.header(),
                log_text(&log, 4),
                ui::num(shared.xp),
                ui::money(shared.coins, &currency),
                rpg::item(zone.loot).map_or(String::new(), |i| i.label()),
                lines.iter().map(|l| format!("\n{l}")).collect::<String>()
            ))
        }
        Some(false) => {
            for hero in &mut heroes {
                knock_out(&mut hero.c);
            }
            ui::error(format!(
                "{}\n\n{}\n\n💀 **Defeat.** The {} was too strong this time. Everyone wakes up at camp with {}% health and a little less XP. Bring friends, potions or better gear.",
                foe.header(),
                log_text(&log, 4),
                boss.name,
                REVIVE_PERCENT
            ))
        }
        None => {
            for hero in &mut heroes {
                if hero.down() {
                    hero.c.hp = (hero.stats.max_hp * REVIVE_PERCENT / 100).max(1);
                }
            }
            ui::caution(format!(
                "{}\n\n{}\n\n⏳ After {} rounds the {} retreats into the shadows. Try again with a stronger party.",
                foe.header(),
                log_text(&log, 4),
                rpg::BOSS_ROUNDS,
                boss.name
            ))
        }
    }
    .title(title.clone());
    for hero in &mut heroes {
        hero.c.hp_at = now;
        store::save(&data.db, guild_id, hero.user.id, &hero.c).await?;
    }
    message.show(press, embed, Vec::new()).await
}

fn boss_buttons(prefix: &str) -> Vec<CreateActionRow> {
    let id = |a: &str| format!("{prefix}:act:{a}");
    vec![CreateActionRow::Buttons(vec![
        button(id("attack"), "Attack", "⚔️", ButtonStyle::Primary),
        button(id("skill"), "Skill", "✨", ButtonStyle::Success),
        button(id("potion"), "Potion", "🧪", ButtonStyle::Secondary),
        button(id("guard"), "Guard", "🛡️", ButtonStyle::Secondary),
    ])]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn character() -> Character {
        Character {
            class: "warrior".into(),
            level: 3,
            xp: 50,
            hp: 40,
            hp_at: 0,
            stamina: 5,
            stamina_at: 0,
            zone: 0,
            cleared: 0,
            weapon: None,
            armor: None,
            kills: 0,
            bosses: 0,
            deaths: 0,
            quest_target: None,
            quest_goal: 0,
            quest_progress: 0,
            quest_day: 0,
            created_at: 0,
        }
    }

    #[test]
    fn daily_quest_is_stable() {
        let user = UserId::new(42);
        let now = 400 * 86_400 + 100;
        let (mut a, mut b) = (character(), character());
        assert!(refresh_quest(&mut a, user, now));
        assert!(refresh_quest(&mut b, user, now + 3_600));
        assert_eq!(
            (&a.quest_target, a.quest_goal),
            (&b.quest_target, b.quest_goal)
        );
        assert!((3..=6).contains(&a.quest_goal));
        // Same day: nothing changes, progress is kept.
        a.quest_progress = 2;
        assert!(!refresh_quest(&mut a, user, now + 60));
        assert_eq!(a.quest_progress, 2);
        // A new day brings a fresh quest.
        assert!(refresh_quest(&mut a, user, now + 86_400));
        assert_eq!(a.quest_progress, 0);
    }

    #[test]
    fn kills_count_toward_the_quest_once() {
        let mut c = character();
        c.quest_target = Some("slime".into());
        c.quest_goal = 2;
        assert_eq!(count_kill(&mut c, "wolf"), None);
        assert_eq!(count_kill(&mut c, "slime"), None);
        assert!(count_kill(&mut c, "slime").is_some());
        // Finished quests pay out only once.
        assert_eq!(count_kill(&mut c, "slime"), None);
        assert_eq!((c.kills, c.quest_progress), (4, 2));
    }

    #[test]
    fn knockouts_cost_a_tenth_of_progress() {
        let mut c = character();
        let lost = knock_out(&mut c);
        assert_eq!((lost, c.xp, c.deaths), (5, 45, 1));
        assert_eq!(c.hp, stats_of(&c).max_hp * REVIVE_PERCENT / 100);
    }
}

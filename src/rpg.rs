//! The RPG's rules: classes, zones, monsters, items, levelling and combat maths.
//! Everything here is plain data and pure functions so it's easy to test and tune;
//! `commands::rpg` handles Discord and the database.

/// Highest level a character can reach.
pub const MAX_LEVEL: i64 = 50;
pub const MAX_STAMINA: i64 = 12;
/// Seconds to regain one stamina point.
pub const STAMINA_EVERY: i64 = 300;
/// Seconds for health to refill completely outside a fight.
pub const FULL_HEAL_SECS: i64 = 100 * 60;
/// Stamina each exploration costs.
pub const EXPLORE_COST: i64 = 1;
/// Stamina each hero spends to join a boss fight.
pub const BOSS_COST: i64 = 3;
/// Most heroes in one boss fight.
pub const MAX_PARTY: usize = 5;
/// Rounds before a boss gives up and leaves.
pub const BOSS_ROUNDS: u32 = 20;
/// Turns between uses of a class skill.
pub const SKILL_COOLDOWN: u8 = 3;

// --- Classes -----------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, poise::ChoiceParameter)]
pub enum Class {
    #[name = "Warrior: tough, stuns with Shield Bash"]
    Warrior,
    #[name = "Mage: fragile, huge Fireball damage"]
    Mage,
    #[name = "Rogue: fast, frequent critical hits"]
    Rogue,
    #[name = "Cleric: steady, heals with Mend"]
    Cleric,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub max_hp: i64,
    pub attack: i64,
    pub defense: i64,
}

impl Class {
    pub const ALL: [Class; 4] = [Class::Warrior, Class::Mage, Class::Rogue, Class::Cleric];

    pub fn key(self) -> &'static str {
        match self {
            Class::Warrior => "warrior",
            Class::Mage => "mage",
            Class::Rogue => "rogue",
            Class::Cleric => "cleric",
        }
    }

    pub fn from_key(key: &str) -> Option<Class> {
        Class::ALL.into_iter().find(|c| c.key() == key)
    }

    pub fn name(self) -> &'static str {
        match self {
            Class::Warrior => "Warrior",
            Class::Mage => "Mage",
            Class::Rogue => "Rogue",
            Class::Cleric => "Cleric",
        }
    }

    pub fn emoji(self) -> &'static str {
        match self {
            Class::Warrior => "🛡️",
            Class::Mage => "🔮",
            Class::Rogue => "🗡️",
            Class::Cleric => "✨",
        }
    }

    /// Stats at level 1, and what each level adds (in tenths).
    fn curve(self) -> ([i64; 3], [i64; 3]) {
        match self {
            Class::Warrior => ([130, 10, 7], [140, 20, 14]),
            Class::Mage => ([90, 14, 3], [100, 28, 8]),
            Class::Rogue => ([105, 12, 5], [120, 24, 10]),
            Class::Cleric => ([115, 10, 6], [130, 20, 12]),
        }
    }

    /// Chance of a critical hit (1.75× damage).
    pub fn crit_chance(self) -> f64 {
        match self {
            Class::Rogue => 0.25,
            _ => 0.10,
        }
    }

    pub fn skill(self) -> Skill {
        match self {
            Class::Warrior => Skill {
                name: "Shield Bash",
                emoji: "🛡️",
                about: "1.5× damage, and the enemy loses its next attack",
            },
            Class::Mage => Skill {
                name: "Fireball",
                emoji: "🔥",
                about: "2.2× damage that ignores defense",
            },
            Class::Rogue => Skill {
                name: "Backstab",
                emoji: "🗡️",
                about: "A guaranteed critical hit at 2.2×",
            },
            Class::Cleric => Skill {
                name: "Mend",
                emoji: "💚",
                about: "Heal 35% of your health (20% for every hero in a boss fight)",
            },
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Skill {
    pub name: &'static str,
    pub emoji: &'static str,
    pub about: &'static str,
}

/// A character's stats at a level, with gear bonuses.
pub fn stats(class: Class, level: i64, weapon: Option<&str>, armor: Option<&str>) -> Stats {
    let (base, growth) = class.curve();
    let grown = |i: usize| base[i] + growth[i] * (level - 1) / 10;
    let bonus = |key: Option<&str>| key.and_then(item).map_or(0, |i| i.power);
    Stats {
        max_hp: grown(0),
        attack: grown(1) + bonus(weapon),
        defense: grown(2) + bonus(armor),
    }
}

/// Experience needed to go from `level` to the next one.
pub fn xp_to_next(level: i64) -> i64 {
    20 * level * level + 80 * level
}

/// Adds experience, levelling up as many times as it covers.
/// Returns the new (level, xp) and how many levels were gained.
pub fn gain_xp(level: i64, xp: i64, gained: i64) -> (i64, i64, i64) {
    let (mut level, mut xp) = (level, xp + gained.max(0));
    let start = level;
    while level < MAX_LEVEL && xp >= xp_to_next(level) {
        xp -= xp_to_next(level);
        level += 1;
    }
    if level >= MAX_LEVEL {
        xp = xp.min(xp_to_next(MAX_LEVEL) - 1);
    }
    (level, xp, level - start)
}

// --- Health and stamina over time ----------------------------------------------

/// Health after resting since `since`, capped at `max_hp`, and the timestamp to
/// store so progress toward the next point isn't lost.
pub fn hp_now(hp: i64, since: i64, max_hp: i64, now: i64) -> (i64, i64) {
    let max_hp = max_hp.max(1);
    let rested = (now - since).max(0);
    let gained = rested * max_hp / FULL_HEAL_SECS;
    if hp + gained >= max_hp {
        return (max_hp, now);
    }
    // Move the clock forward only by the time those points took, rounded up so
    // the same seconds are never counted twice.
    let used = (gained * FULL_HEAL_SECS + max_hp - 1) / max_hp;
    ((hp + gained).max(0), since + used)
}

/// Stamina after resting, and the timestamp to store so partial progress isn't lost.
pub fn stamina_now(stamina: i64, since: i64, now: i64) -> (i64, i64) {
    if stamina >= MAX_STAMINA {
        return (stamina, now);
    }
    let gained = (now - since).max(0) / STAMINA_EVERY;
    let total = stamina + gained;
    if total >= MAX_STAMINA {
        (MAX_STAMINA, now)
    } else {
        (total, since + gained * STAMINA_EVERY)
    }
}

/// Seconds until the next stamina point, or None when full.
pub fn next_stamina_in(stamina: i64, since: i64, now: i64) -> Option<i64> {
    (stamina < MAX_STAMINA).then(|| STAMINA_EVERY - (now - since).max(0) % STAMINA_EVERY)
}

// --- Zones and monsters ----------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct Monster {
    pub key: &'static str,
    pub name: &'static str,
    pub emoji: &'static str,
    /// Multipliers on the level's base health and attack, in percent.
    pub hp: i64,
    pub attack: i64,
}

#[derive(Debug, Clone, Copy)]
pub struct Zone {
    pub name: &'static str,
    pub emoji: &'static str,
    pub min_level: i64,
    pub about: &'static str,
    pub monsters: [Monster; 3],
    pub boss: Monster,
    /// What monsters here drop, to sell.
    pub loot: &'static str,
    /// Gear the boss can drop.
    pub boss_drops: [&'static str; 2],
}

const fn monster(
    key: &'static str,
    name: &'static str,
    emoji: &'static str,
    hp: i64,
    attack: i64,
) -> Monster {
    Monster {
        key,
        name,
        emoji,
        hp,
        attack,
    }
}

pub const ZONES: [Zone; 6] = [
    Zone {
        name: "Sunlit Meadow",
        emoji: "🌾",
        min_level: 1,
        about: "Rolling grass and the odd angry critter. A good place to start.",
        monsters: [
            monster("rat", "Giant Rat", "🐀", 80, 90),
            monster("snake", "Grass Snake", "🐍", 100, 100),
            monster("hornets", "Hornet Swarm", "🐝", 70, 125),
        ],
        boss: monster("boar_king", "Boar King", "🐗", 260, 125),
        loot: "tattered_hide",
        boss_drops: ["iron_sword", "leather_armor"],
    },
    Zone {
        name: "Whispering Woods",
        emoji: "🌲",
        min_level: 5,
        about: "Old trees that remember everything. Wolves hunt in packs here.",
        monsters: [
            monster("wolf", "Wolf", "🐺", 95, 110),
            monster("spider", "Giant Spider", "🕷️", 90, 115),
            monster("myconid", "Myconid", "🍄", 130, 85),
        ],
        boss: monster("elder_bear", "Elder Bear", "🐻", 270, 125),
        loot: "ancient_bark",
        boss_drops: ["steel_saber", "chainmail"],
    },
    Zone {
        name: "Crystal Caves",
        emoji: "💎",
        min_level: 10,
        about: "Glittering tunnels deep underground. Mind the echoes.",
        monsters: [
            monster("bat", "Cave Bat", "🦇", 75, 120),
            monster("golem", "Rock Golem", "🪨", 150, 90),
            monster("scorpion", "Crystal Scorpion", "🦂", 100, 110),
        ],
        boss: monster("crystal_wyrm", "Crystal Wyrm", "🪱", 280, 125),
        loot: "raw_crystal",
        boss_drops: ["runed_glaive", "plate_armor"],
    },
    Zone {
        name: "Sunken Ruins",
        emoji: "🏛️",
        min_level: 15,
        about: "A drowned kingdom. Its soldiers never stopped guarding it.",
        monsters: [
            monster("skeleton", "Skeleton", "💀", 95, 105),
            monster("wraith", "Wraith", "👻", 80, 125),
            monster("ghoul", "Ghoul", "🧟", 120, 100),
        ],
        boss: monster("lich", "Lich Queen", "👑", 280, 130),
        loot: "old_relic",
        boss_drops: ["dragonbone_axe", "dragonscale_mail"],
    },
    Zone {
        name: "Ember Peaks",
        emoji: "🌋",
        min_level: 20,
        about: "Rivers of fire and creatures born from them.",
        monsters: [
            monster("imp", "Fire Imp", "😈", 80, 125),
            monster("salamander", "Salamander", "🦎", 110, 105),
            monster("drake", "Drake", "🐉", 130, 110),
        ],
        boss: monster("ancient_dragon", "Ancient Dragon", "🐲", 300, 130),
        loot: "ember_core",
        boss_drops: ["starforged_edge", "celestial_aegis"],
    },
    Zone {
        name: "The Abyss",
        emoji: "🌌",
        min_level: 25,
        about: "Nothing grows here. Things only get stronger.",
        monsters: [
            monster("watcher", "Watcher", "👁️", 100, 115),
            monster("kraken", "Abyssal Kraken", "🦑", 140, 105),
            monster("shade", "Shade", "👤", 85, 130),
        ],
        boss: monster("void_titan", "Void Titan", "🌑", 320, 135),
        loot: "void_shard",
        boss_drops: ["starforged_edge", "celestial_aegis"],
    },
];

pub fn zone(index: i64) -> &'static Zone {
    &ZONES[index.clamp(0, ZONES.len() as i64 - 1) as usize]
}

/// Finds a monster (or boss) by key, with the zone it lives in.
pub fn find_monster(key: &str) -> Option<(usize, &'static Monster)> {
    ZONES.iter().enumerate().find_map(|(i, z)| {
        z.monsters
            .iter()
            .chain(std::iter::once(&z.boss))
            .find(|m| m.key == key)
            .map(|m| (i, m))
    })
}

/// The level a monster spawns at: near the player's, within the zone's range.
pub fn spawn_level(zone: &Zone, player_level: i64, roll: i64) -> i64 {
    (player_level + roll).clamp(zone.min_level, zone.min_level + 4)
}

pub fn boss_level(zone: &Zone) -> i64 {
    zone.min_level + 5
}

/// A monster's stats at a level. Bosses get more health for each extra hero.
pub fn monster_stats(monster: &Monster, level: i64, heroes: usize) -> Stats {
    let party = 100 + 85 * (heroes.max(1) as i64 - 1);
    Stats {
        max_hp: (26 + 10 * level) * monster.hp / 100 * party / 100,
        attack: (70 + 22 * level) * monster.attack / 1000,
        defense: 1 + level,
    }
}

/// Experience for defeating a regular monster of this level.
pub fn monster_xp(level: i64) -> i64 {
    15 + 3 * level + level * level
}

/// Coins for defeating a regular monster, before the random bonus.
pub fn monster_coins(level: i64) -> i64 {
    4 + 2 * level
}

// --- Items ---------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Restores this percentage of health.
    Potion,
    /// Restores this much stamina.
    Tonic,
    Weapon,
    Armor,
    /// Only good for selling.
    Loot,
}

#[derive(Debug, Clone, Copy)]
pub struct Item {
    pub key: &'static str,
    pub name: &'static str,
    pub emoji: &'static str,
    pub kind: Kind,
    /// Healing percent, stamina, attack or defense, depending on the kind.
    pub power: i64,
    /// Shop price, or 0 when it can't be bought.
    pub price: i64,
    pub sell: i64,
    /// Level needed to buy or equip it.
    pub level: i64,
}

#[allow(clippy::too_many_arguments)]
const fn it(
    key: &'static str,
    name: &'static str,
    emoji: &'static str,
    kind: Kind,
    power: i64,
    price: i64,
    sell: i64,
    level: i64,
) -> Item {
    Item {
        key,
        name,
        emoji,
        kind,
        power,
        price,
        sell,
        level,
    }
}

pub const ITEMS: [Item; 21] = [
    it("potion", "Potion", "🧪", Kind::Potion, 40, 40, 10, 1),
    it("elixir", "Elixir", "⚗️", Kind::Potion, 100, 150, 40, 1),
    it("tonic", "Stamina Tonic", "🍵", Kind::Tonic, 4, 120, 30, 1),
    it(
        "rusty_blade",
        "Rusty Blade",
        "🔪",
        Kind::Weapon,
        3,
        60,
        15,
        1,
    ),
    it(
        "iron_sword",
        "Iron Sword",
        "🗡️",
        Kind::Weapon,
        7,
        400,
        100,
        5,
    ),
    it(
        "steel_saber",
        "Steel Saber",
        "⚔️",
        Kind::Weapon,
        13,
        1_500,
        375,
        10,
    ),
    it(
        "runed_glaive",
        "Runed Glaive",
        "🔱",
        Kind::Weapon,
        20,
        4_000,
        1_000,
        15,
    ),
    it(
        "dragonbone_axe",
        "Dragonbone Axe",
        "🪓",
        Kind::Weapon,
        28,
        9_000,
        2_250,
        20,
    ),
    it(
        "starforged_edge",
        "Starforged Edge",
        "🌠",
        Kind::Weapon,
        38,
        20_000,
        5_000,
        25,
    ),
    it(
        "padded_vest",
        "Padded Vest",
        "🧥",
        Kind::Armor,
        2,
        60,
        15,
        1,
    ),
    it(
        "leather_armor",
        "Leather Armor",
        "🦺",
        Kind::Armor,
        5,
        400,
        100,
        5,
    ),
    it(
        "chainmail",
        "Chainmail",
        "⛓️",
        Kind::Armor,
        9,
        1_500,
        375,
        10,
    ),
    it(
        "plate_armor",
        "Plate Armor",
        "🛡️",
        Kind::Armor,
        14,
        4_000,
        1_000,
        15,
    ),
    it(
        "dragonscale_mail",
        "Dragonscale Mail",
        "🐉",
        Kind::Armor,
        20,
        9_000,
        2_250,
        20,
    ),
    it(
        "celestial_aegis",
        "Celestial Aegis",
        "🌟",
        Kind::Armor,
        27,
        20_000,
        5_000,
        25,
    ),
    it(
        "tattered_hide",
        "Tattered Hide",
        "🧶",
        Kind::Loot,
        0,
        0,
        8,
        1,
    ),
    it(
        "ancient_bark",
        "Ancient Bark",
        "🪵",
        Kind::Loot,
        0,
        0,
        18,
        1,
    ),
    it("raw_crystal", "Raw Crystal", "💎", Kind::Loot, 0, 0, 35, 1),
    it("old_relic", "Old Relic", "🏺", Kind::Loot, 0, 0, 60, 1),
    it("ember_core", "Ember Core", "🔥", Kind::Loot, 0, 0, 100, 1),
    it("void_shard", "Void Shard", "🌑", Kind::Loot, 0, 0, 160, 1),
];

pub fn item(key: &str) -> Option<&'static Item> {
    ITEMS.iter().find(|i| i.key == key)
}

/// Finds an item by key or by name, ignoring case.
pub fn find_item(query: &str) -> Option<&'static Item> {
    let query = query.trim().to_lowercase();
    ITEMS
        .iter()
        .find(|i| i.key == query || i.name.to_lowercase() == query)
}

impl Item {
    pub fn label(&self) -> String {
        format!("{} {}", self.emoji, self.name)
    }

    /// What it does, for shop and inventory listings.
    pub fn effect(&self) -> String {
        match self.kind {
            Kind::Potion if self.power >= 100 => "Restores all health".to_string(),
            Kind::Potion => format!("Restores {}% health", self.power),
            Kind::Tonic => format!("Restores {} stamina", self.power),
            Kind::Weapon => format!("+{} attack", self.power),
            Kind::Armor => format!("+{} defense", self.power),
            Kind::Loot => "Sell it for coins".to_string(),
        }
    }
}

// --- Combat --------------------------------------------------------------------

/// Damage from one hit: attack squared over attack plus defense, so neither
/// side ever does nothing, varied by ±15%.
pub fn damage(attack: i64, defense: i64, multiplier: f64, variance: f64) -> i64 {
    let attack = attack.max(1) as f64;
    let defense = defense.max(0) as f64;
    let base = attack * attack / (attack + defense);
    ((base * multiplier * (0.85 + 0.3 * variance)).round() as i64).max(1)
}

/// Rolls a hit: (damage, was it a critical).
pub fn roll_hit(attack: i64, defense: i64, multiplier: f64, crit_chance: f64) -> (i64, bool) {
    let crit = fastrand::f64() < crit_chance;
    let multiplier = if crit { multiplier * 1.75 } else { multiplier };
    (damage(attack, defense, multiplier, fastrand::f64()), crit)
}

/// Chance to get away from a fight.
pub const FLEE_CHANCE: f64 = 0.6;

/// What exploring turns up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Monster,
    Treasure,
    Supplies,
    Trap,
    Shrine,
}

pub fn roll_event(roll: u32) -> Event {
    match roll % 100 {
        0..=61 => Event::Monster,
        62..=75 => Event::Treasure,
        76..=85 => Event::Supplies,
        86..=93 => Event::Trap,
        _ => Event::Shrine,
    }
}

/// The UTC day number, for daily quests.
pub fn day(now: i64) -> i64 {
    now.div_euclid(86_400)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_up() {
        assert_eq!(xp_to_next(1), 100);
        assert_eq!(gain_xp(1, 0, 99), (1, 99, 0));
        assert_eq!(gain_xp(1, 50, 60), (2, 10, 1));
        // Enough for several levels at once.
        let (level, _, gained) = gain_xp(1, 0, 100 + 240 + 420);
        assert_eq!((level, gained), (4, 3));
        // Never past the cap.
        let (level, xp, _) = gain_xp(MAX_LEVEL, 0, i64::MAX / 4);
        assert_eq!(level, MAX_LEVEL);
        assert!(xp < xp_to_next(MAX_LEVEL));
    }

    #[test]
    fn rests_over_time() {
        assert_eq!(hp_now(10, 0, 100, 0), (10, 0));
        assert_eq!(
            hp_now(10, 0, 100, FULL_HEAL_SECS / 2),
            (60, FULL_HEAL_SECS / 2)
        );
        assert_eq!(
            hp_now(10, 0, 100, FULL_HEAL_SECS * 3),
            (100, FULL_HEAL_SECS * 3)
        );
        // Checking often (and saving each time) heals as fast as checking once.
        let per_point = FULL_HEAL_SECS / 100;
        let (mut hp, mut since) = (10, 0);
        for now in (0..=per_point * 40).step_by(7) {
            (hp, since) = hp_now(hp, since, 100, now);
        }
        assert_eq!(hp_now(hp, since, 100, per_point * 40).0, 50);
        // With odd maximums, checking every second never heals faster than the
        // rate, and loses less than a second per point.
        let (mut hp, mut since) = (0, 0);
        for now in 0..=FULL_HEAL_SECS / 2 {
            (hp, since) = hp_now(hp, since, 337, now);
        }
        assert!((337 / 2 - 3..=337 / 2).contains(&hp), "{hp}");

        assert_eq!(
            stamina_now(0, 0, STAMINA_EVERY * 2 + 10),
            (2, STAMINA_EVERY * 2)
        );
        assert_eq!(
            stamina_now(11, 0, STAMINA_EVERY * 5),
            (MAX_STAMINA, STAMINA_EVERY * 5)
        );
        assert_eq!(next_stamina_in(3, 0, 100), Some(STAMINA_EVERY - 100));
        assert_eq!(next_stamina_in(MAX_STAMINA, 0, 100), None);
    }

    #[test]
    fn data_is_consistent() {
        for zone in &ZONES {
            assert!(
                item(zone.loot).is_some_and(|i| i.kind == Kind::Loot),
                "{}",
                zone.name
            );
            for drop in zone.boss_drops {
                assert!(item(drop).is_some(), "{drop}");
            }
            for m in zone.monsters.iter().chain(std::iter::once(&zone.boss)) {
                assert_eq!(find_monster(m.key).map(|(_, f)| f.key), Some(m.key));
            }
        }
        let mut keys: Vec<_> = ITEMS.iter().map(|i| i.key).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), ITEMS.len(), "duplicate item keys");
        for class in Class::ALL {
            assert_eq!(Class::from_key(class.key()), Some(class));
        }
        assert_eq!(find_item("iron sword").map(|i| i.key), Some("iron_sword"));
    }

    #[test]
    fn damage_is_sane() {
        assert_eq!(damage(10, 0, 1.0, 0.5), 10);
        assert!(damage(1, 1000, 1.0, 0.0) >= 1);
        assert!(damage(100, 10, 2.0, 0.5) > damage(100, 10, 1.0, 0.5));
    }

    /// A character a little into a zone, wearing that zone's shop gear, should
    /// beat any of its monsters with at least 40% of their health left.
    #[test]
    fn zones_are_winnable() {
        let gear = [
            ("rusty_blade", "padded_vest"),
            ("iron_sword", "leather_armor"),
            ("steel_saber", "chainmail"),
            ("runed_glaive", "plate_armor"),
            ("dragonbone_axe", "dragonscale_mail"),
            ("starforged_edge", "celestial_aegis"),
        ];
        for (zone, (weapon, armor)) in ZONES.iter().zip(gear) {
            for class in Class::ALL {
                let me = stats(class, zone.min_level + 2, Some(weapon), Some(armor));
                for m in &zone.monsters {
                    let foe = monster_stats(m, zone.min_level + 2, 1);
                    let hit = damage(me.attack, foe.defense, 1.0, 0.5);
                    let to_kill = (foe.max_hp + hit - 1) / hit;
                    let taken = damage(foe.attack, me.defense, 1.0, 0.5) * (to_kill - 1);
                    assert!(
                        taken < me.max_hp * 3 / 5,
                        "{} vs {} in {}: takes {taken} of {}",
                        class.name(),
                        m.name,
                        zone.name,
                        me.max_hp
                    );
                }
            }
        }
    }
}

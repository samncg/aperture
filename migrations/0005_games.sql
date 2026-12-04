-- Duel records: wins, losses and draws against other members, per game
CREATE TABLE duel_stats (
    guild_id INTEGER NOT NULL,
    user_id  INTEGER NOT NULL,
    game     TEXT    NOT NULL,
    wins     INTEGER NOT NULL DEFAULT 0,
    losses   INTEGER NOT NULL DEFAULT 0,
    draws    INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (guild_id, user_id, game)
);

-- RPG characters, one per member per server
CREATE TABLE rpg_characters (
    guild_id       INTEGER NOT NULL,
    user_id        INTEGER NOT NULL,
    class          TEXT    NOT NULL,
    level          INTEGER NOT NULL DEFAULT 1,
    xp             INTEGER NOT NULL DEFAULT 0,
    -- Health and stamina refill over time, counted from these timestamps
    hp             INTEGER NOT NULL,
    hp_at          INTEGER NOT NULL,
    stamina        INTEGER NOT NULL,
    stamina_at     INTEGER NOT NULL,
    zone           INTEGER NOT NULL DEFAULT 0,
    -- How many zone bosses this character has beaten; zones up to this one are open
    cleared        INTEGER NOT NULL DEFAULT 0,
    weapon         TEXT,
    armor          TEXT,
    kills          INTEGER NOT NULL DEFAULT 0,
    bosses         INTEGER NOT NULL DEFAULT 0,
    deaths         INTEGER NOT NULL DEFAULT 0,
    -- Today's quest: defeat quest_goal of the monster quest_target
    quest_target   TEXT,
    quest_goal     INTEGER NOT NULL DEFAULT 0,
    quest_progress INTEGER NOT NULL DEFAULT 0,
    quest_day      INTEGER NOT NULL DEFAULT 0,
    created_at     INTEGER NOT NULL,
    PRIMARY KEY (guild_id, user_id)
);
CREATE INDEX rpg_characters_by_rank ON rpg_characters (guild_id, level DESC, xp DESC);

-- RPG inventories. Equipped gear lives on the character, not here.
CREATE TABLE rpg_items (
    guild_id INTEGER NOT NULL,
    user_id  INTEGER NOT NULL,
    item     TEXT    NOT NULL,
    amount   INTEGER NOT NULL CHECK (amount > 0),
    PRIMARY KEY (guild_id, user_id, item),
    FOREIGN KEY (guild_id, user_id) REFERENCES rpg_characters (guild_id, user_id) ON DELETE CASCADE
);

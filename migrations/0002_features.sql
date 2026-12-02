-- Welcome, goodbye and auto-role
ALTER TABLE guild_config ADD COLUMN welcome_channel INTEGER;
ALTER TABLE guild_config ADD COLUMN welcome_message TEXT;
ALTER TABLE guild_config ADD COLUMN goodbye_channel INTEGER;
ALTER TABLE guild_config ADD COLUMN goodbye_message TEXT;
ALTER TABLE guild_config ADD COLUMN autorole INTEGER;

-- Moderation extras
ALTER TABLE guild_config ADD COLUMN warn_expiry_days INTEGER NOT NULL DEFAULT 0;
ALTER TABLE guild_config ADD COLUMN raid_level INTEGER NOT NULL DEFAULT 0;
ALTER TABLE guild_config ADD COLUMN appeals_channel INTEGER;

-- Tickets
ALTER TABLE guild_config ADD COLUMN ticket_category INTEGER;
ALTER TABLE guild_config ADD COLUMN ticket_staff_role INTEGER;
ALTER TABLE guild_config ADD COLUMN ticket_log_channel INTEGER;

-- Starboard
ALTER TABLE guild_config ADD COLUMN starboard_channel INTEGER;
ALTER TABLE guild_config ADD COLUMN starboard_threshold INTEGER NOT NULL DEFAULT 3;
ALTER TABLE guild_config ADD COLUMN starboard_emoji TEXT NOT NULL DEFAULT '⭐';

-- Voice activity points
ALTER TABLE guild_config ADD COLUMN voice_points INTEGER NOT NULL DEFAULT 1;

-- Bank and item effects
ALTER TABLE members ADD COLUMN bank INTEGER NOT NULL DEFAULT 0;
ALTER TABLE members ADD COLUMN last_interest INTEGER;
ALTER TABLE members ADD COLUMN boost_until INTEGER;

ALTER TABLE shop_items ADD COLUMN effect TEXT;
ALTER TABLE shop_items ADD COLUMN effect_value INTEGER;

-- One appeal per banned member; the latest one wins.
CREATE TABLE appeals (
    guild_id   INTEGER NOT NULL,
    user_id    INTEGER NOT NULL,
    status     TEXT    NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (guild_id, user_id)
);

CREATE TABLE tickets (
    channel_id INTEGER PRIMARY KEY,
    guild_id   INTEGER NOT NULL,
    number     INTEGER NOT NULL,
    user_id    INTEGER NOT NULL,
    open       INTEGER NOT NULL DEFAULT 1,
    created_at INTEGER NOT NULL
);
CREATE INDEX idx_tickets_user ON tickets (guild_id, user_id, open);

CREATE TABLE role_panels (
    panel_id    INTEGER PRIMARY KEY AUTOINCREMENT,
    guild_id    INTEGER NOT NULL,
    channel_id  INTEGER NOT NULL,
    message_id  INTEGER NOT NULL DEFAULT 0,
    title       TEXT    NOT NULL,
    description TEXT,
    exclusive   INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE role_panel_roles (
    panel_id INTEGER NOT NULL REFERENCES role_panels (panel_id) ON DELETE CASCADE,
    role_id  INTEGER NOT NULL,
    label    TEXT    NOT NULL,
    emoji    TEXT,
    position INTEGER NOT NULL,
    PRIMARY KEY (panel_id, role_id)
);

CREATE TABLE giveaways (
    giveaway_id INTEGER PRIMARY KEY AUTOINCREMENT,
    guild_id    INTEGER NOT NULL,
    channel_id  INTEGER NOT NULL,
    message_id  INTEGER NOT NULL DEFAULT 0,
    host_id     INTEGER NOT NULL,
    prize       TEXT    NOT NULL,
    description TEXT,
    winners     INTEGER NOT NULL,
    ends_at     INTEGER NOT NULL,
    ended       INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX idx_giveaways_due ON giveaways (ended, ends_at);

CREATE TABLE giveaway_entries (
    giveaway_id INTEGER NOT NULL REFERENCES giveaways (giveaway_id) ON DELETE CASCADE,
    user_id     INTEGER NOT NULL,
    PRIMARY KEY (giveaway_id, user_id)
);

CREATE TABLE reminders (
    reminder_id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id     INTEGER NOT NULL,
    channel_id  INTEGER NOT NULL,
    text        TEXT    NOT NULL,
    dm          INTEGER NOT NULL DEFAULT 0,
    created_at  INTEGER NOT NULL,
    due_at      INTEGER NOT NULL
);
CREATE INDEX idx_reminders_due ON reminders (due_at);

CREATE TABLE message_templates (
    guild_id INTEGER NOT NULL,
    name     TEXT    NOT NULL COLLATE NOCASE,
    title    TEXT,
    body     TEXT    NOT NULL,
    colour   TEXT,
    image    TEXT,
    footer   TEXT,
    plain    INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (guild_id, name)
);

CREATE TABLE countdowns (
    countdown_id INTEGER PRIMARY KEY AUTOINCREMENT,
    guild_id     INTEGER NOT NULL,
    channel_id   INTEGER NOT NULL,
    message_id   INTEGER NOT NULL DEFAULT 0,
    title        TEXT    NOT NULL,
    end_message  TEXT,
    ends_at      INTEGER NOT NULL,
    done         INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX idx_countdowns_due ON countdowns (done, ends_at);

CREATE TABLE starboard (
    guild_id          INTEGER NOT NULL,
    source_message_id INTEGER NOT NULL,
    star_message_id   INTEGER NOT NULL,
    PRIMARY KEY (guild_id, source_message_id)
);

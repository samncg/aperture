-- Per-server settings. A row is created lazily the first time a setting changes.
CREATE TABLE guild_config (
    guild_id             INTEGER PRIMARY KEY,
    mod_log_channel      INTEGER,
    message_log_channel  INTEGER,
    levelup_channel      INTEGER,
    levelup_messages     INTEGER NOT NULL DEFAULT 1,
    currency_name        TEXT    NOT NULL DEFAULT 'coins',
    dm_on_action         INTEGER NOT NULL DEFAULT 1,
    automod_invites      INTEGER NOT NULL DEFAULT 0,
    automod_links        INTEGER NOT NULL DEFAULT 0,
    automod_spam         INTEGER NOT NULL DEFAULT 0,
    automod_max_mentions INTEGER NOT NULL DEFAULT 0,
    case_counter         INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE blocked_words (
    guild_id INTEGER NOT NULL,
    word     TEXT    NOT NULL,
    PRIMARY KEY (guild_id, word)
);

-- Every moderation action gets a case with a per-server number.
CREATE TABLE cases (
    guild_id      INTEGER NOT NULL,
    case_id       INTEGER NOT NULL,
    action        TEXT    NOT NULL,
    user_id       INTEGER NOT NULL,
    moderator_id  INTEGER NOT NULL,
    reason        TEXT,
    duration_secs INTEGER,
    active        INTEGER NOT NULL DEFAULT 1,
    created_at    INTEGER NOT NULL,
    PRIMARY KEY (guild_id, case_id)
);
CREATE INDEX idx_cases_user ON cases (guild_id, user_id);

CREATE TABLE temp_bans (
    guild_id   INTEGER NOT NULL,
    user_id    INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    PRIMARY KEY (guild_id, user_id)
);
CREATE INDEX idx_temp_bans_expiry ON temp_bans (expires_at);

-- Automatic punishments applied when a member reaches a number of active warnings.
CREATE TABLE escalations (
    guild_id      INTEGER NOT NULL,
    warnings      INTEGER NOT NULL,
    action        TEXT    NOT NULL,
    duration_secs INTEGER,
    PRIMARY KEY (guild_id, warnings)
);

-- Economy and activity points per member.
CREATE TABLE members (
    guild_id     INTEGER NOT NULL,
    user_id      INTEGER NOT NULL,
    balance      INTEGER NOT NULL DEFAULT 0,
    points       INTEGER NOT NULL DEFAULT 0,
    daily_streak INTEGER NOT NULL DEFAULT 0,
    last_daily   INTEGER,
    last_work    INTEGER,
    PRIMARY KEY (guild_id, user_id)
);
CREATE INDEX idx_members_balance ON members (guild_id, balance DESC);
CREATE INDEX idx_members_points ON members (guild_id, points DESC);

CREATE TABLE shop_items (
    item_id     INTEGER PRIMARY KEY AUTOINCREMENT,
    guild_id    INTEGER NOT NULL,
    name        TEXT    NOT NULL COLLATE NOCASE,
    description TEXT,
    price       INTEGER NOT NULL,
    role_id     INTEGER,
    stock       INTEGER,
    UNIQUE (guild_id, name)
);

CREATE TABLE inventory (
    guild_id INTEGER NOT NULL,
    user_id  INTEGER NOT NULL,
    item_id  INTEGER NOT NULL REFERENCES shop_items (item_id) ON DELETE CASCADE,
    quantity INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (guild_id, user_id, item_id)
);

CREATE TABLE level_roles (
    guild_id INTEGER NOT NULL,
    level    INTEGER NOT NULL,
    role_id  INTEGER NOT NULL,
    PRIMARY KEY (guild_id, level)
);

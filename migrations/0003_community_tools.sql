-- Verification gate and alt-account check
ALTER TABLE guild_config ADD COLUMN verify_role INTEGER;
ALTER TABLE guild_config ADD COLUMN verify_question INTEGER NOT NULL DEFAULT 0;
ALTER TABLE guild_config ADD COLUMN verify_min_age_days INTEGER NOT NULL DEFAULT 0;
ALTER TABLE guild_config ADD COLUMN alt_age_days INTEGER NOT NULL DEFAULT 0;

-- Birthdays
ALTER TABLE guild_config ADD COLUMN birthday_channel INTEGER;
ALTER TABLE guild_config ADD COLUMN birthday_role INTEGER;
ALTER TABLE guild_config ADD COLUMN birthday_last_date TEXT;

-- Suggestions and temporary voice
ALTER TABLE guild_config ADD COLUMN suggestions_channel INTEGER;
ALTER TABLE guild_config ADD COLUMN tempvoice_hub INTEGER;
ALTER TABLE guild_config ADD COLUMN tempvoice_category INTEGER;

-- Jobs
ALTER TABLE members ADD COLUMN job TEXT;
ALTER TABLE members ADD COLUMN shifts INTEGER NOT NULL DEFAULT 0;

-- Counting and word chain channels
CREATE TABLE channel_games (
    channel_id INTEGER PRIMARY KEY,
    guild_id   INTEGER NOT NULL,
    kind       TEXT    NOT NULL,
    count      INTEGER NOT NULL DEFAULT 0,
    last_user  INTEGER,
    last_word  TEXT,
    high_score INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE chain_words (
    channel_id INTEGER NOT NULL,
    word       TEXT    NOT NULL,
    PRIMARY KEY (channel_id, word)
);

CREATE TABLE birthdays (
    guild_id INTEGER NOT NULL,
    user_id  INTEGER NOT NULL,
    month    INTEGER NOT NULL,
    day      INTEGER NOT NULL,
    PRIMARY KEY (guild_id, user_id)
);

CREATE TABLE polls (
    poll_id    INTEGER PRIMARY KEY AUTOINCREMENT,
    guild_id   INTEGER NOT NULL,
    channel_id INTEGER NOT NULL,
    message_id INTEGER NOT NULL DEFAULT 0,
    author_id  INTEGER NOT NULL,
    question   TEXT    NOT NULL,
    -- One option per line.
    options    TEXT    NOT NULL,
    ends_at    INTEGER NOT NULL,
    ended      INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX idx_polls_due ON polls (ended, ends_at);

CREATE TABLE poll_votes (
    poll_id INTEGER NOT NULL REFERENCES polls (poll_id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL,
    option  INTEGER NOT NULL,
    PRIMARY KEY (poll_id, user_id)
);

CREATE TABLE suggestions (
    suggestion_id INTEGER PRIMARY KEY AUTOINCREMENT,
    guild_id      INTEGER NOT NULL,
    channel_id    INTEGER NOT NULL,
    message_id    INTEGER NOT NULL DEFAULT 0,
    author_id     INTEGER NOT NULL,
    text          TEXT    NOT NULL,
    status        TEXT    NOT NULL DEFAULT 'open',
    response      TEXT,
    created_at    INTEGER NOT NULL
);

CREATE TABLE suggestion_votes (
    suggestion_id INTEGER NOT NULL REFERENCES suggestions (suggestion_id) ON DELETE CASCADE,
    user_id       INTEGER NOT NULL,
    up            INTEGER NOT NULL,
    PRIMARY KEY (suggestion_id, user_id)
);

CREATE TABLE autoresponders (
    guild_id INTEGER NOT NULL,
    trigger  TEXT    NOT NULL COLLATE NOCASE,
    mode     TEXT    NOT NULL,
    response TEXT    NOT NULL,
    PRIMARY KEY (guild_id, trigger)
);

CREATE TABLE scheduled_messages (
    schedule_id   INTEGER PRIMARY KEY AUTOINCREMENT,
    guild_id      INTEGER NOT NULL,
    channel_id    INTEGER NOT NULL,
    template      TEXT    NOT NULL,
    interval_secs INTEGER NOT NULL,
    next_run      INTEGER NOT NULL
);
CREATE INDEX idx_schedules_due ON scheduled_messages (next_run);

CREATE TABLE temp_voice (
    channel_id INTEGER PRIMARY KEY,
    guild_id   INTEGER NOT NULL,
    owner_id   INTEGER NOT NULL
);

CREATE TABLE stat_channels (
    channel_id INTEGER PRIMARY KEY,
    guild_id   INTEGER NOT NULL,
    kind       TEXT    NOT NULL,
    label      TEXT    NOT NULL,
    last_value TEXT
);

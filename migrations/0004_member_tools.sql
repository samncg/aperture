-- Member log: joins, leaves, nickname and role changes
ALTER TABLE guild_config ADD COLUMN member_log_channel INTEGER;

-- Custom level-up message
ALTER TABLE guild_config ADD COLUMN levelup_message TEXT;

-- AFK statuses
CREATE TABLE afk (
    guild_id INTEGER NOT NULL,
    user_id  INTEGER NOT NULL,
    reason   TEXT    NOT NULL,
    since    INTEGER NOT NULL,
    PRIMARY KEY (guild_id, user_id)
);

-- Sticky messages: kept as the last message in a channel
CREATE TABLE sticky_messages (
    channel_id   INTEGER PRIMARY KEY,
    guild_id     INTEGER NOT NULL,
    content      TEXT    NOT NULL,
    last_message INTEGER
);

-- Keyword highlights: members are DMed when a word they follow is said
CREATE TABLE highlights (
    guild_id INTEGER NOT NULL,
    user_id  INTEGER NOT NULL,
    word     TEXT    NOT NULL,
    PRIMARY KEY (guild_id, user_id, word)
);
CREATE INDEX highlights_by_guild ON highlights (guild_id);

-- Coins put on a game that is still being played. They leave the wallet when
-- the game starts and come back if it never finishes, for example when the bot
-- restarts mid-game.
CREATE TABLE held_stakes (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    guild_id INTEGER NOT NULL,
    user_id  INTEGER NOT NULL,
    amount   INTEGER NOT NULL CHECK (amount > 0),
    held_at  INTEGER NOT NULL
);

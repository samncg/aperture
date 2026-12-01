<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo.png">
    <img src="assets/logo-dark.png" alt="Aperture logo" width="128">
  </picture>
</p>

<h1 align="center">Aperture</h1>

Aperture is a Discord bot for moderation, an economy and activity points, written in Rust with
[Serenity](https://github.com/serenity-rs/serenity) and [Poise](https://github.com/serenity-rs/poise).
Data is stored in SQLite, so there's no database server to run.

Every reply uses the same plain style. Information embeds have a neutral stripe that blends into Discord's dark theme. Colour appears only when it means something: green for success, amber for caution, red for errors and removals. The bot never pings anyone in its replies.

## Features

**Moderation**
- `/warn`, `/timeout`, `/untimeout`, `/kick`, `/ban` (permanent or temporary), `/unban`
- `/purge` deletes up to 100 recent messages, optionally from one member only.
- `/slowmode`, `/lock` and `/unlock` control channels.
- Every action gets a numbered **case**, is posted to the mod log, and can DM the member.
- Role hierarchy is checked first, so moderators can't act on people above them.
- **Escalations** punish members automatically when warnings pile up. For example, 3 warnings → 1 hour timeout and 5 → ban.
- Temporary bans lift themselves when they expire.

**Cases**
- `/history` shows a member's full record, with pages.
- `/warnings` and `/clearwarnings` list and clear active warnings.
- `/case view`, `/case reason` and `/case delete` manage single cases.

**Automod** (members with Manage Messages are exempt)
- Invite filter, link filter and a mass-mention limit
- Spam protection: 5 messages in 5 seconds earns a 5 minute timeout.
- A blocked word list. Single words only match whole words, so a short blocked word doesn't catch longer words that contain it.

**Logs**
- Mod log: cases and automod removals
- Message log: deleted and edited messages (with before/after) and bulk deletions

**Economy**
- `/balance`, `/pay` and `/leaderboard`
- `/daily` grows with a streak, from 100 up to 300 a day. `/work` pays out once an hour.
- `/coinflip` lets members bet coins.
- `/eco give|take|set` lets admins adjust balances.
- The currency name can be changed per server.

**Shop**
- `/shop`, `/buy` (with autocomplete) and `/inventory`
- Items can grant a role and can have limited stock. If the role can't be given, the purchase is refunded.

**Points and levels**
- Members earn 15–25 points per message, at most once a minute.
- Each level costs 100 more points than the last. Levelling up pays 50 coins × the new level.
- `/rank` shows a progress bar, and `/leaderboard points` ranks the server.
- `/levelroles` sets roles awarded at chosen levels. Members who were already past a level get its role the next time they level up.

**General**
- `/help` lets you browse commands by category.
- `/userinfo`, `/serverinfo`, `/avatar` and `/ping`

## Setup

### 1. Create the bot

1. In the [Developer Portal](https://discord.com/developers/applications), click **New Application**.
2. On the **Bot** page, click **Reset Token** and copy the token.
3. On the same page, turn on **Message Content Intent**. Automod and message logs need it, and the bot won't connect without it.
4. Open **OAuth2 → URL Generator**:
   - Scopes: `bot`, `applications.commands`
   - Bot permissions: View Channels, Send Messages, Embed Links, Read Message History, Manage Messages,
     Manage Channels, Manage Roles, Kick Members, Ban Members, Moderate Members.
     This is the permission integer `1099780156438`.
5. Open the generated link to invite the bot.
6. In **Server Settings → Roles**, drag the bot's role above the roles it should moderate or hand out.

### 2. Configure

```powershell
Copy-Item .env.example .env
```

Paste your token into `DISCORD_TOKEN`. While developing, also set `GUILD_ID` to your test server's ID so commands show up instantly.
Global registration (no `GUILD_ID`) can take a while to appear.

### 3. Run

```powershell
cargo run
```

The database (`bot.db`) is created on first run. Stop the bot with Ctrl+C.

### 4. Set up your server

Run these in Discord (they need Manage Server):

```
/config modlog channel:#mod-log
/config messagelog channel:#message-log
/automod invites enabled:True
/automod spam enabled:True
/escalation set warnings:3 action:Timeout duration:1h
/escalation set warnings:5 action:Ban
/manageshop add name:VIP price:5000 role:@VIP
/levelroles add level:5 role:@Regular
```

`/config view` shows everything at a glance.

## Who can use what

Moderation, case, automod and settings commands use Discord's own permission system. Members without the needed permission (Moderate Members, Ban Members, Manage Server and so on) don't see those commands at all.
Server admins can change who sees them in **Server Settings → Integrations → your bot**.

## Project layout

```
migrations/            SQLite schema (applied automatically at startup)
src/
  main.rs              startup, framework, intents, command registration
  data.rs              shared state: database pool, settings cache, rate trackers
  ui.rs                the theme: colours, embed helpers, number and time formatting
  moderation.rs        the action engine: perform, record case, DM, log, escalate
  levels.rs            points, level curve, level-up rewards
  paginate.rs          button-driven pages for long lists
  tasks.rs             background job that lifts expired temporary bans
  error.rs             friendly error replies
  util.rs              duration parsing, Discord error codes
  db/                  queries, one file per area
  events/              automod and message logging
  commands/            slash commands, one file per category
```

To add a command, write it in the right `commands/` file with a `category`, then list it in
`commands::all()` in `src/commands/mod.rs`. `/help` picks it up automatically.

## Development

| Command | What it does |
| --- | --- |
| `cargo run` | Build and start the bot |
| `cargo test` | Run the unit tests |
| `cargo clippy` | Lint |
| `cargo fmt` | Format |
| `cargo build --release` | Optimized build in `target/release/` |

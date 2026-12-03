<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo.png">
    <img src="assets/logo-dark.png" alt="Aperture logo" width="128">
  </picture>
</p>

<h1 align="center">Aperture</h1>

Aperture is an all-in-one Discord bot: moderation, raid protection, tickets, an economy with games, activity levels, music and community tools. It's written in Rust with
[Serenity](https://github.com/serenity-rs/serenity) and [Poise](https://github.com/serenity-rs/poise).
Data is stored in SQLite, so there's no database server to run.

Every reply uses the same plain style. Information embeds have a neutral stripe that blends into Discord's dark theme. Colour appears only when it means something: green for success, amber for caution, red for errors and removals. The bot only pings people when that's the point, such as reminders, giveaway winners and ticket openers.

## Features

**Moderation**
- `/warn`, `/timeout`, `/untimeout`, `/kick`, `/ban` (permanent or temporary), `/unban`
- `/purge` deletes up to 100 recent messages, optionally from one member only.
- `/slowmode`, `/lock` and `/unlock` control channels.
- Right-click actions: **Warn author** and **Delete and warn** on messages.
- Every action gets a numbered **case**, is posted to the mod log, and can DM the member.
- Bans, kicks and timeouts done through Discord's own menus are recorded as cases too.
- Role hierarchy is checked first, so moderators can't act on people above them.
- **Escalations** punish members automatically when warnings pile up. For example, 3 warnings → 1 hour timeout and 5 → ban.
- **Warnings can expire** after a set number of days (`/config warnexpiry`).
- Temporary bans lift themselves when they expire.
- `/modstats` shows how many actions each moderator has taken.
- `/mass ban`, `/mass ban-recent` and `/mass kick-recent` handle many members at once, such as raid clean-up. They show a preview and ask for confirmation, and they skip anyone above you or the bot.

**Cases**
- `/history` shows a member's full record, with pages.
- `/note` adds private moderator notes to that record.
- `/warnings` and `/clearwarnings` list and clear active warnings.
- `/case view`, `/case reason` and `/case delete` manage single cases.
- Right-click a member for **Moderation history** or **Add note**.

**Protection**
- **Raid protection** (`/raid level`) spots join spikes and responds at the level you choose:
  - **Alert:** staff are notified.
  - **Guard:** also kicks accounts younger than 7 days during a raid.
  - **Lockdown:** also kicks everyone who joins during a raid, and accounts younger than a day at any time.
- **Verification** (`/verification setup`): new members press **Verify**, with an optional math question and minimum account age, to get the role that unlocks the server.
- **Alt check** (`/altcheck`): accounts younger than a set number of days are flagged in the mod log with Kick, Ban and Looks fine buttons.
- **Ban appeals** (`/config appeals`): banned members get an **Appeal** button in their ban DM. Their answer reaches staff with Accept and Deny buttons, and the decision is sent back by DM.

**Automod** (members with Manage Messages are exempt)
- Invite filter, link filter and a mass-mention limit
- Spam protection: 5 messages in 5 seconds earns a 5 minute timeout.
- A blocked word list. Single words only match whole words, so a short blocked word doesn't catch longer words that contain it.

**Logs**
- Mod log: cases, automod removals and raid alerts
- Message log: deleted and edited messages (with before/after) and bulk deletions

**Economy**
- `/balance` shows your wallet and bank. `/pay` and `/leaderboard` rank by wallet plus bank.
- `/deposit` and `/withdraw` accept a number, `half` or `all`. The bank earns 1% a day, up to 500 coins a day.
- `/daily` grows with a streak, from 100 up to 300 a day. `/work` pays out once an hour.
- **Jobs:** `/work` pays according to your job. Working unlocks better jobs: Intern, Barista, Courier, Designer, Developer and Manager. See `/job list`, and switch with `/job apply`.
- `/trade` swaps coins and items with another member. They accept or decline with buttons, and both sides move together or not at all.
- `/eco give|take|set` lets admins adjust balances.
- The currency name can be changed per server.

**Games**
- `/coinflip` and `/dice` double your bet if you win.
- `/slots` pays 1.5× for a pair, 8× for three of a kind and 20× for three 7s.
- `/blackjack` is played with buttons: Hit, Stand and Double. Blackjack pays 3:2.
- `/gamechannel` turns a channel into **counting** or **word chain**. A wrong turn resets the run, and the best run is remembered.

**Shop**
- `/shop`, `/buy` (with autocomplete), `/inventory` and `/use`
- Items can give a role, or be usable:
  - **Points boosts** double your activity points for a while.
  - **Lootboxes** hold a random number of coins.
- Items can have limited stock. If a role can't be given, the purchase is refunded.

**Points and levels**
- Members earn 15–25 points per message (at most once a minute) and 5 points per minute in voice. Voice doesn't count while deafened or in the AFK channel.
- Each level costs 100 more points than the last. Levelling up pays 50 coins × the new level.
- `/rank` shows a rendered **rank card** with your avatar, rank, level and a progress bar. `/leaderboard points` ranks the server.
- `/levelroles` sets roles awarded at chosen levels.

**Community**
- `/welcome` and `/goodbye` post messages with placeholders, and `/autorole` gives new members a role.
- `/rolepanel` lets members pick their own roles with buttons. Panels can be exclusive, so a member holds only one role from the panel at a time.
- `/tickets` posts an "Open a ticket" button that creates a private channel with staff. When the ticket is closed, the transcript goes to the log channel and to the member.
- `/giveaway start|end|reroll|list` runs giveaways with an Enter button, and winners are drawn automatically.
- `/starboard` reposts messages that collect enough ⭐ reactions (or any emoji you choose).
- `/poll` takes 2–10 answers. Votes are buttons, results update live as bars, and the final result is shown when time runs out.
- `/suggest` posts ideas with ▲ and ▼ voting and a discussion thread. Staff respond with `/suggestion`, and the author is told by DM.
- `/birthday set` saves your birthday. The server announces it at midnight UTC and can give a birthday role for the day.

**Music** (needs yt-dlp; see Setup)
- `/play` takes a YouTube link, a YouTube playlist, a Spotify track, album or playlist, or just a search.
- `/skip`, `/stop`, `/pause`, `/resume`, `/nowplaying`, `/queue`, `/volume`, `/loop`, `/shuffle` and `/unqueue`
- Spotify doesn't allow streaming its audio, so Aperture reads Spotify track names and plays each one from YouTube. Albums and playlists need Spotify API keys in `.env`.
- The bot leaves after 3 minutes with nothing playing, or when everyone else leaves the channel.

**Utility**
- `/remind` sends a reminder in the channel or by DM. `/reminders` lists or cancels them.
- `/announce` opens a form for an embed (title, text, colour, image and footer) and can ping a role.
- `/message create|edit|send|preview|list|delete` saves reusable messages as embeds or plain text.
- `/countdown` posts a live countdown to a duration or a UTC date, with an optional message when it ends.
- `/schedule` posts a saved message repeatedly, for example daily rules or weekly events.
- `/autoresponder` replies automatically to trigger words or phrases, with text or a saved message.
- `/tempvoice setup` makes a **join to create** voice channel. Each member gets their own room, which they manage with `/room` (name, limit, lock, unlock, claim). Rooms are deleted when they empty.
- `/serverstats` adds channels that show live numbers: members, boosts, channels, roles or coins in circulation.
- Messages support Markdown and placeholders: `{user}` `{username}` `{server}` `{membercount}` `{date}` `{time}`. In slash command options, type `\n` for a new line.

**General**
- `/help` lets you browse commands by category.
- `/userinfo`, `/serverinfo`, `/avatar` and `/ping`, plus the **User info** right-click action

## Setup

### 1. Create the bot

1. In the [Developer Portal](https://discord.com/developers/applications), click **New Application**.
2. On the **Bot** page, click **Reset Token** and copy the token.
3. On the same page, under **Privileged Gateway Intents**, turn on **Server Members Intent** and **Message Content Intent**. The bot won't connect without them.
4. Open **OAuth2 → URL Generator**:
   - Scopes: `bot`, `applications.commands`
   - Bot permissions: View Channels, Send Messages, Embed Links, Attach Files, Read Message History,
     Add Reactions, Mention Everyone, Manage Messages, Manage Channels, Manage Roles, Create Public Threads,
     Kick Members, Ban Members, Moderate Members, View Audit Log, Connect, Speak, Move Members.
     This is the permission integer `1134159981782`.
5. Open the generated link to invite the bot.
6. In **Server Settings → Roles**, drag the bot's role above the roles it should moderate or hand out.

### 2. Configure

```powershell
Copy-Item .env.example .env
```

Paste your token into `DISCORD_TOKEN`. For music, download [yt-dlp](https://github.com/yt-dlp/yt-dlp/releases) and set `YTDLP_PATH` to the file, or put yt-dlp on your PATH. Spotify albums and playlists also need `SPOTIFY_CLIENT_ID` and `SPOTIFY_CLIENT_SECRET` from the [Spotify developer dashboard](https://developer.spotify.com/dashboard). While developing, also set `GUILD_ID` to your test server's ID so commands show up instantly.
Global registration (no `GUILD_ID`) can take a while to appear.

### 3. Run

```powershell
cargo run
```

The database (`bot.db`) is created on first run, and new tables are added automatically on later versions. Stop the bot with Ctrl+C.

### 4. Set up your server

Run these in Discord (they need Manage Server). Pick the ones you want:

```
/config modlog channel:#mod-log
/config messagelog channel:#message-log
/config appeals channel:#appeals
/config warnexpiry days:30
/raid level level:Guard
/automod invites enabled:True
/automod spam enabled:True
/escalation set warnings:3 action:Timeout duration:1h
/welcome set channel:#welcome
/autorole role:@Member
/tickets setup category:Support staff_role:@Staff log_channel:#ticket-logs
/tickets panel channel:#support
/rolepanel create channel:#roles title:Pick your colours exclusive:True
/starboard set channel:#highlights threshold:5
/manageshop add name:VIP price:5000 role:@VIP
/manageshop add name:XP Boost price:1500 effect:Points boost effect_value:60
/levelroles add level:5 role:@Regular
/verification setup channel:#verify role:@Member question:True
/altcheck days:7
/config birthdays channel:#general role:@Birthday
/config suggestions channel:#suggestions
/gamechannel set game:Counting channel:#counting
/tempvoice setup hub:Join to create
/serverstats add stat:Members
```

`/config view` shows everything at a glance.

## Who can use what

Staff commands use Discord's own permission system. Members without the needed permission (Moderate Members, Ban Members, Manage Server and so on) don't see those commands at all.
Server admins can change who sees them in **Server Settings → Integrations → Aperture**.

## Project layout

```
migrations/            SQLite schema (applied automatically at startup)
src/
  main.rs              startup, framework, intents, command registration
  data.rs              shared state: database pool, settings cache, raid and voice trackers
  ui.rs                the theme: colours, embed helpers, number and time formatting
  template.rs          placeholders, colours and custom message rendering
  card.rs              rank card rendering (SVG to PNG)
  music.rs             music engine: YouTube and Spotify resolving, queue, announcements
  modal.rs             pop-up forms
  moderation.rs        the action engine: perform, record case, DM, log, escalate
  levels.rs            points, level curve, level-up rewards
  paginate.rs          button-driven pages for long lists
  tasks.rs             scheduler: temp bans, reminders, giveaways, polls, schedules,
                       birthdays, countdowns, stats channels, voice and music idle
  error.rs             friendly error replies
  util.rs              duration and date parsing, Discord error codes
  db/                  queries, one file per area (with tests)
  events/              automod, logs, audit log, joins, raids and alts, voice and temp rooms,
                       starboard, counting and word chain, auto-responders
  components/          persistent buttons: appeals, tickets, role panels, giveaways,
                       verification, alt flags, polls, suggestions
  commands/            slash and right-click commands, one file per area
```

To add a command, write it in the right `commands/` file with a `category`, then list it in
`commands::all()` in `src/commands/mod.rs`. `/help` picks it up automatically.

## Development

| Command | What it does |
| --- | --- |
| `cargo run` | Build and start the bot |
| `cargo test` | Run the tests, including every database query against an in-memory SQLite |
| `cargo clippy` | Lint |
| `cargo fmt` | Format |
| `cargo build --release` | Optimized build in `target/release/` |

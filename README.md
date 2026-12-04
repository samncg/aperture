<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo.png">
    <img src="assets/logo-dark.png" alt="Aperture logo" width="128">
  </picture>
</p>

<h1 align="center">Aperture</h1>

<p align="center">
  <b>One Discord bot for moderation, protection, tickets, economy, levels, music and community tools.</b>
</p>

<p align="center">
  <img alt="Rust 2024" src="https://img.shields.io/badge/Rust-2024_edition-b7410e?logo=rust&logoColor=white">
  <img alt="Serenity and Poise" src="https://img.shields.io/badge/built_with-Serenity_%2B_Poise-5865F2?logo=discord&logoColor=white">
  <img alt="SQLite" src="https://img.shields.io/badge/storage-SQLite-003B57?logo=sqlite&logoColor=white">
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="#features">Features</a> ·
  <a href="#using-aperture">Using Aperture</a> ·
  <a href="#examples">Examples</a> ·
  <a href="#troubleshooting">Troubleshooting</a> ·
  <a href="#development">Development</a>
</p>

---

Aperture replaces a handful of single-purpose bots with one that shares a single look and a single database. It's written in Rust with [Serenity](https://github.com/serenity-rs/serenity) and [Poise](https://github.com/serenity-rs/poise), and stores everything in SQLite, so there's no database server to run.

- **Calm by default.** Information embeds use a neutral stripe that blends into Discord's dark theme. Colour shows up only when it means something: 🟢 success, 🟡 caution, 🔴 errors and removals.
- **Pings only when they matter.** The bot mentions people for reminders, giveaway winners and ticket openers, and nothing else.
- **Slash commands throughout.** Every feature is a `/command` or a right-click action, and staff commands are hidden from members who can't use them.

## Quick start

> **You need:** [Rust](https://rustup.rs) (stable) and a Discord account. For music, you also need [yt-dlp](https://github.com/yt-dlp/yt-dlp/releases).

```powershell
git clone https://github.com/samncg/Aperture.git
cd Aperture
Copy-Item .env.example .env   # then paste your bot token into .env
cargo run
```

That's the short version. The steps below cover creating the bot account and inviting it.

### 1. Create the bot

1. In the [Developer Portal](https://discord.com/developers/applications), click **New Application**.
2. On the **Bot** page, click **Reset Token** and copy the token.
3. On the same page, under **Privileged Gateway Intents**, turn on **Server Members Intent** and **Message Content Intent**. The bot won't connect without them.
4. Open **OAuth2 → URL Generator**:
   - **Scopes:** `bot`, `applications.commands`
   - **Bot permissions:** View Channels, Send Messages, Embed Links, Attach Files, Read Message History, Add Reactions, Mention Everyone, Manage Messages, Manage Channels, Manage Roles, Create Public Threads, Kick Members, Ban Members, Moderate Members, View Audit Log, Connect, Speak, Move Members. This is the permission integer `1134159981782`.
5. Open the generated link to invite the bot.
6. In **Server Settings → Roles**, drag the bot's role **above** the roles it should moderate or hand out.

### 2. Configure `.env`

```powershell
Copy-Item .env.example .env
```

| Variable | Required | What it's for |
| --- | :---: | --- |
| `DISCORD_TOKEN` | ✅ | The bot token from step 1. |
| `GUILD_ID` | | Your test server's ID. Commands register there instantly instead of globally, which can take a while to appear. Handy while developing. |
| `DATABASE_URL` | | Where the SQLite file lives. Defaults to `sqlite:bot.db`. |
| `YTDLP_PATH` | | Path to `yt-dlp.exe`. Leave empty if yt-dlp is on your PATH. Needed for music. |
| `SPOTIFY_CLIENT_ID`<br>`SPOTIFY_CLIENT_SECRET` | | From the [Spotify developer dashboard](https://developer.spotify.com/dashboard). Needed only for Spotify albums and playlists; single tracks work without them. |
| `RUST_LOG` | | Log level, e.g. `info,serenity=warn`. |

> [!WARNING]
> Never commit `.env`. It holds your bot token. It's already listed in `.gitignore`.

### 3. Run

```powershell
cargo run                 # development build
cargo run --release       # faster, for running the bot full-time
```

The database (`bot.db`) is created on first run, and new tables are added automatically when you update. Stop the bot with <kbd>Ctrl</kbd>+<kbd>C</kbd>.

### 4. Set up your server

Run `/config view` in Discord to see every setting at a glance, then turn on what you want. The [server setup recipes](#server-setup-recipes) below give ready-to-paste examples.

## Features

<table>
<tr>
<td width="50%" valign="top">

**🛡️ Moderation and cases**
Warnings, timeouts, kicks, temporary bans, purges, slowmode and channel locks. Every action becomes a numbered case with history, notes and automatic escalation.

**🚨 Protection**
Raid detection with three response levels, button verification with an optional math question, alt-account flagging and ban appeals by DM.

**🤖 Automod**
Invite and link filters, mention limits, spam timeouts and a whole-word blocklist.

**📜 Logs**
A mod log for cases, automod and raids, and a message log for edits and deletions.

**🎫 Tickets**
A button opens a private staff channel. Closed tickets send a transcript to the log channel and to the member.

</td>
<td width="50%" valign="top">

**💰 Economy and games**
Wallet and bank with interest, daily streaks, jobs, trading, coinflip, dice, slots and blackjack.

**🛒 Shop**
Role rewards, points boosts and lootboxes, with optional limited stock.

**📈 Levels**
Points for chatting and voice, rendered rank cards, leaderboards and level roles.

**🎵 Music**
YouTube links, playlists and searches, plus Spotify tracks, albums and playlists.

**🎉 Community and utility**
Welcomes, role panels, giveaways, polls, suggestions, starboard, birthdays, counting games, reminders, saved messages, schedules, countdowns, auto-responders, temp voice rooms and live stat channels.

</td>
</tr>
</table>

<details>
<summary><b>Full command list</b></summary>

**Moderation**
- `/warn`, `/timeout`, `/untimeout`, `/kick`, `/ban` (permanent or temporary), `/unban`
- `/purge` deletes up to 100 recent messages, optionally from one member only.
- `/slowmode`, `/lock` and `/unlock` control channels.
- Right-click a message for **Warn author** or **Delete and warn**.
- Every action gets a numbered **case**, is posted to the mod log, and can DM the member.
- Bans, kicks and timeouts done through Discord's own menus are recorded as cases too.
- Role hierarchy is checked first, so moderators can't act on people above them.
- **Escalations** punish members automatically when warnings pile up, for example 3 warnings → 1 hour timeout and 5 → ban.
- **Warnings can expire** after a set number of days (`/config warnexpiry`).
- Temporary bans lift themselves when they expire.
- `/modstats` shows how many actions each moderator has taken.
- `/mass ban`, `/mass ban-recent` and `/mass kick-recent` handle many members at once, such as after a raid. They show a preview and ask for confirmation, and skip anyone above you or the bot.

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
- `/raid status`, `/raid start` and `/raid end` check or control raid mode by hand.
- **Verification** (`/verification setup`): new members press **Verify**, with an optional math question and minimum account age, to get the role that unlocks the server.
- **Alt check** (`/altcheck`): accounts younger than a set number of days are flagged in the mod log with Kick, Ban and Looks fine buttons.
- **Ban appeals** (`/config appeals`): banned members get an **Appeal** button in their ban DM. Their answer reaches staff with Accept and Deny buttons, and the decision is sent back by DM.

**Automod** (members with Manage Messages are exempt)
- Invite filter, link filter and a mass-mention limit
- Spam protection: 5 messages in 5 seconds earns a 5 minute timeout.
- A blocked word list (`/automod block`, `/automod unblock`). Single words only match whole words, so a short blocked word doesn't catch longer words that contain it.
- `/automod status` shows what's on.

**Logs**
- Mod log: cases, automod removals and raid alerts
- Message log: deleted and edited messages (with before and after) and bulk deletions

**Economy**
- `/balance` shows your wallet and bank. `/pay` sends coins, and `/leaderboard` ranks by wallet plus bank.
- `/deposit` and `/withdraw` accept a number, `half` or `all`. The bank earns 1% a day, up to 500 coins a day.
- `/daily` grows with a streak, from 100 up to 300 a day. `/work` pays out once an hour.
- **Jobs:** `/work` pays according to your job. Working unlocks better jobs: Intern, Barista, Courier, Designer, Developer and Manager. See `/job list`, and switch with `/job apply`.
- `/trade` swaps coins and items with another member. They accept or decline with buttons, and both sides move together or not at all.
- `/eco give|take|set` lets admins adjust balances.
- The currency name can be changed per server (`/config currency`).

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
- Admins manage items with `/manageshop add` and `/manageshop remove`.

**Points and levels**
- Members earn 15–25 points per message (at most once a minute) and 5 points per minute in voice. Voice doesn't count while deafened or in the AFK channel.
- Each level costs 100 more points than the last. Levelling up pays 50 coins × the new level.
- `/rank` shows a rendered **rank card** with your avatar, rank, level and a progress bar. `/leaderboard board:Points` ranks the server.
- `/levelroles` sets roles awarded at chosen levels, and `/points give|take|set` adjusts points.

**Community**
- `/welcome` and `/goodbye` post messages with placeholders, and `/autorole` gives new members a role.
- `/rolepanel` lets members pick their own roles with buttons. Panels can be exclusive, so a member holds only one role from the panel at a time.
- `/tickets` posts an "Open a ticket" button that creates a private channel with staff. Inside a ticket, `/ticket add`, `/ticket remove` and `/ticket close` manage it.
- `/giveaway start|end|reroll|list` runs giveaways with an Enter button, and winners are drawn automatically.
- `/starboard` reposts messages that collect enough ⭐ reactions (or any emoji you choose).
- `/poll` takes 2–10 answers. Votes are buttons, results update live as bars, and the final result is shown when time runs out.
- `/suggest` posts ideas with ▲ and ▼ voting and a discussion thread. Staff respond with `/suggestion`, and the author is told by DM.
- `/birthday set` saves your birthday. The server announces it at midnight UTC and can give a birthday role for the day.

**Music** (needs yt-dlp)
- `/play` takes a YouTube link, a YouTube playlist, a Spotify track, album or playlist, or just a search.
- `/skip`, `/stop`, `/pause`, `/resume`, `/nowplaying`, `/queue`, `/volume`, `/loop`, `/shuffle` and `/unqueue`
- Spotify doesn't allow streaming its audio, so Aperture reads Spotify track names and plays each one from YouTube.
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

**General**
- `/help` lets you browse commands by category.
- `/userinfo`, `/serverinfo`, `/avatar` and `/ping`, plus the **User info** right-click action

</details>

## Using Aperture

### Typing commands

Type `/` in any channel and pick a command. Discord shows each option with a short description, and options with a list of choices (like `level` in `/raid level`) give you a menu. In this README, options are written the way Discord shows them once filled in, for example `/timeout member:@Sam duration:1h`.

### Durations and dates

Anywhere a command asks for a length of time, you can write:

| You type | Means |
| --- | --- |
| `30s` | 30 seconds |
| `10m` | 10 minutes |
| `2h` | 2 hours |
| `3d` | 3 days |
| `1w` | 1 week |
| `1h30m` or `3d 4h` | Combined units |
| `2 days`, `1 week` | Words work too |
| `15` | A bare number means minutes (in `/slowmode` it means seconds) |

`/countdown` and `/schedule` also accept a UTC date and time such as `2026-12-31 23:59`.

### Placeholders and formatting

Welcome and goodbye messages, saved messages, auto-responders and announcements all support Markdown and these placeholders:

| Placeholder | Becomes |
| --- | --- |
| `{user}` | A mention of the member, e.g. @Sam |
| `{username}` | Their name without a ping |
| `{server}` | The server's name |
| `{membercount}` | How many members the server has |
| `{date}` | Today's date |
| `{time}` | The current time |

In slash command options, type `\n` for a new line.

### Who can use what

Staff commands use Discord's own permission system. Members without the needed permission (Moderate Members, Ban Members, Manage Server and so on) don't see those commands at all. Server admins can change who sees them in **Server Settings → Integrations → Aperture**.

## Examples

### Moderating a member

```
/warn member:@Sam reason:Spamming links in #general
/timeout member:@Sam duration:1h reason:Kept spamming after a warning
/ban member:@Sam duration:7d reason:Third strike delete_messages:Previous 24 hours
```

Each command creates a case, posts it to the mod log and (if `/config dms` is on) DMs Sam. Look up their record any time:

```
/history member:@Sam
/note member:@Sam text:Said they'd read the rules. Watch for a week.
/case reason number:42 reason:Spam, confirmed by two moderators
```

### Cleaning up a channel

```
/purge amount:50
/purge amount:100 from:@Spammer
/slowmode delay:30s
/lock reason:Cooling off for 10 minutes
/unlock
```

The first purge clears the last 50 messages, and the second clears only that member's messages. Slowmode then allows one message every 30 seconds.

### Automatic punishment for repeat offenders

```
/config warnexpiry days:30
/escalation set warnings:3 action:Timeout duration:1h
/escalation set warnings:5 action:Ban
/escalation list
```

Warnings now expire after 30 days. A third active warning times the member out for an hour, and a fifth bans them permanently.

### Earning and spending coins

```
/daily
/work
/deposit amount:all
/coinflip call:Heads bet:250
/blackjack bet:500
/buy item:VIP
/trade member:@Alex give_coins:1000 want_item:XP Boost
```

### Listening to music

Join a voice channel first, then:

```
/play query:https://www.youtube.com/watch?v=dQw4w9WgXcQ
/play query:lofi hip hop mix
/play query:https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M
/queue
/volume level:60
/unqueue position:3
/loop
```

### Running community events

```
/giveaway start prize:Discord Nitro duration:2d winners:2 channel:#giveaways
/poll question:Where should we go next? options:Pizza | Tacos | Sushi duration:1h
/countdown title:New Year until:2026-12-31 23:59 end_message:Happy New Year, {server}! 🎉
/remind when:2h what:Start the movie night stream dm:True
```

### Saved messages that post on a schedule

```
/message create name:rules
/message preview name:rules
/schedule add message:rules channel:#general every:1w start:2026-12-07 09:00
/autoresponder add trigger:rules saved_message:rules match_mode:Message is exactly it
```

`/message create` opens a form for the embed. Now the rules post every Monday morning, and anyone who types exactly `rules` gets them as a reply.

### Server setup recipes

Pick the parts you want. These need **Manage Server**.

<details open>
<summary><b>Logs and moderation basics</b></summary>

```
/config modlog channel:#mod-log
/config messagelog channel:#message-log
/config appeals channel:#appeals
/config warnexpiry days:30
/escalation set warnings:3 action:Timeout duration:1h
```

</details>

<details>
<summary><b>Raid protection and verification</b></summary>

```
/raid level level:Guard
/verification setup channel:#verify role:@Member question:True min_account_age:3
/altcheck days:7
/automod invites enabled:True
/automod spam enabled:True
/automod block word:badword
```

</details>

<details>
<summary><b>Welcomes and roles</b></summary>

```
/welcome set channel:#welcome message:Welcome {user} to **{server}**! You're member #{membercount}.
/goodbye set channel:#welcome message:{username} has left.
/welcome test
/autorole role:@Member
/rolepanel create channel:#roles title:Pick your colour exclusive:True
/rolepanel add panel:1 role:@Red emoji:🔴
/rolepanel add panel:1 role:@Blue emoji:🔵
```

</details>

<details>
<summary><b>Tickets</b></summary>

```
/tickets setup category:Support staff_role:@Staff log_channel:#ticket-logs
/tickets panel channel:#support title:Need help? description:Press the button and a moderator will be with you shortly.
```

</details>

<details>
<summary><b>Economy, shop and levels</b></summary>

```
/config currency name:gems
/config levelups enabled:True channel:#level-ups
/manageshop add name:VIP price:5000 role:@VIP description:A shiny name colour
/manageshop add name:XP Boost price:1500 effect:Points boost (double points) effect_value:60
/manageshop add name:Mystery Box price:800 effect:Lootbox (random coins) effect_value:2000 stock:25
/levelroles add level:5 role:@Regular
/levelroles add level:20 role:@Veteran
```

</details>

<details>
<summary><b>Fun channels and extras</b></summary>

```
/starboard set channel:#highlights threshold:5
/config suggestions channel:#suggestions
/config birthdays channel:#general role:@Birthday
/gamechannel set game:Counting channel:#counting
/gamechannel set game:Word chain channel:#word-chain
/tempvoice setup hub:Join to create
/serverstats add stat:Members label:👥 Members: {value}
```

</details>

## Troubleshooting

<details>
<summary><b>The bot starts, then stops with a "disallowed intents" error</b></summary>

Turn on **Server Members Intent** and **Message Content Intent** on the **Bot** page of the Developer Portal, then run it again.
</details>

<details>
<summary><b>Slash commands don't show up</b></summary>

Global commands can take a while to appear. Set `GUILD_ID` in `.env` to your server's ID (turn on Developer Mode in Discord, then right-click the server → **Copy Server ID**) and restart. Commands then register to that server instantly.
</details>

<details>
<summary><b>"Missing permissions" when moderating or giving roles</b></summary>

Discord only lets a bot act on members and roles **below** its own highest role. Drag the Aperture role higher in **Server Settings → Roles**.
</details>

<details>
<summary><b>Music doesn't play</b></summary>

Check that yt-dlp is installed and either on your PATH or set in `YTDLP_PATH`. If YouTube recently changed something, update yt-dlp with `yt-dlp -U`. Spotify albums and playlists also need `SPOTIFY_CLIENT_ID` and `SPOTIFY_CLIENT_SECRET`.
</details>

## Development

| Command | What it does |
| --- | --- |
| `cargo run` | Build and start the bot |
| `cargo test` | Run the tests, including every database query against an in-memory SQLite |
| `cargo clippy` | Lint |
| `cargo fmt` | Format |
| `cargo build --release` | Optimized build in `target/release/` |

### Project layout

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

### Adding a command

1. Write it in the right file under `src/commands/`, with a `category`:

   ```rust
   /// Say hello
   #[poise::command(slash_command, guild_only, category = "General")]
   pub async fn hello(ctx: Context<'_>) -> Result<(), Error> {
       ctx.say("Hello!").await?;
       Ok(())
   }
   ```

2. Add it to `commands::all()` in `src/commands/mod.rs`.

`/help` picks it up automatically.

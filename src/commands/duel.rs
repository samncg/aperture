//! Games against another member, or against Aperture itself: tic-tac-toe,
//! Connect Four, rock paper scissors and quick draw. Members can put coins on a
//! game; the winner takes both stakes.

use std::time::Duration;

use poise::serenity_prelude as serenity;
use poise::{CreateReply, ReplyHandle};
use serenity::{
    ButtonStyle, ComponentInteraction, ComponentInteractionCollector, CreateActionRow,
    CreateAllowedMentions, CreateButton, CreateEmbed, CreateInteractionResponse,
    CreateInteractionResponseMessage, User, UserId,
};
use tokio::time::Instant;

use super::economy::currency;
use super::games::MAX_BET;
use super::guild_id;
use super::party::Hand;
use crate::data::{Context, Error};
use crate::db::duels::{self, Outcome};
use crate::db::members;
use crate::error::bail;
use crate::ui;

/// How long the challenged member has to answer.
const CHALLENGE_TIMEOUT: Duration = Duration::from_secs(120);
/// How long each player has for a move before they forfeit.
const MOVE_TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Game {
    TicTacToe,
    ConnectFour,
    Rps,
    QuickDraw,
}

impl Game {
    const ALL: [Game; 4] = [
        Game::TicTacToe,
        Game::ConnectFour,
        Game::Rps,
        Game::QuickDraw,
    ];

    fn key(self) -> &'static str {
        match self {
            Game::TicTacToe => "tictactoe",
            Game::ConnectFour => "connect4",
            Game::Rps => "rps",
            Game::QuickDraw => "quickdraw",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Game::TicTacToe => "Tic-tac-toe",
            Game::ConnectFour => "Connect Four",
            Game::Rps => "Rock paper scissors",
            Game::QuickDraw => "Quick draw",
        }
    }

    fn emoji(self) -> &'static str {
        match self {
            Game::TicTacToe => "⭕",
            Game::ConnectFour => "🔴",
            Game::Rps => "✂️",
            Game::QuickDraw => "🤠",
        }
    }

    fn title(self) -> String {
        format!("{} {}", self.emoji(), self.name())
    }
}

/// Play games against friends, with optional bets
#[poise::command(
    slash_command,
    guild_only,
    category = "Games",
    subcommands(
        "duel_tictactoe",
        "duel_connect4",
        "duel_rps",
        "duel_quickdraw",
        "duel_stats"
    ),
    subcommand_required
)]
pub async fn duel(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

// --- The match: challenge, stakes, turns and results ----------------------------

struct Match<'a> {
    ctx: Context<'a>,
    game: Game,
    /// The challenger, then the opponent.
    players: [User; 2],
    /// Playing against Aperture: no stakes, no records.
    vs_bot: bool,
    bet: i64,
    currency: String,
    prefix: String,
    handle: Option<ReplyHandle<'a>>,
}

impl<'a> Match<'a> {
    /// Sends the challenge and waits for an answer. Returns the match and the
    /// button press that accepted it, or None if it was declined or expired.
    async fn start(
        ctx: Context<'a>,
        game: Game,
        opponent: User,
        bet: Option<i64>,
        rules: &str,
        bot_can_play: bool,
    ) -> Result<Option<(Match<'a>, Option<ComponentInteraction>)>, Error> {
        let author = ctx.author().clone();
        let vs_bot = opponent.id == ctx.cache().current_user().id;
        if opponent.id == author.id {
            bail!("You can't play against yourself. Pick a friend as the opponent.");
        }
        if vs_bot && !bot_can_play {
            bail!(
                "I can't play {}. Challenge a member instead.",
                game.name().to_lowercase()
            );
        }
        if opponent.bot && !vs_bot {
            bail!("Bots can't play. Challenge a member instead.");
        }
        let bet = bet.unwrap_or(0);
        if bet > 0 && vs_bot {
            bail!("Bets are only for games between members. Play me just for fun.");
        }
        let currency = currency(ctx).await?;
        if bet > MAX_BET {
            bail!(
                "The most you can bet at once is **{}**.",
                ui::money(MAX_BET, &currency)
            );
        }
        let guild_id = guild_id(ctx)?;
        let db = &ctx.data().db;
        if bet > 0 {
            let wallet = members::get(db, guild_id, author.id).await?.balance;
            if wallet < bet {
                bail!(
                    "You can't cover that bet. Your wallet has **{}**.",
                    ui::money(wallet, &currency)
                );
            }
        }

        let mut m = Match {
            ctx,
            game,
            players: [author.clone(), opponent.clone()],
            vs_bot,
            bet,
            currency,
            prefix: format!("{}:duel", ctx.id()),
            handle: None,
        };
        if vs_bot {
            return Ok(Some((m, None)));
        }

        let stakes = if bet > 0 {
            format!(
                " for **{}** each. The winner takes **{}**",
                ui::money(bet, &m.currency),
                ui::money(bet * 2, &m.currency)
            )
        } else {
            String::new()
        };
        let invite = |status: &str| {
            ui::info(format!(
                "**{}** challenges **{}** to a game{stakes}.\n\n{rules}\n\n{status}",
                author.display_name(),
                opponent.display_name()
            ))
            .title(game.title())
        };
        let buttons = vec![CreateActionRow::Buttons(vec![
            CreateButton::new(format!("{}:accept", m.prefix))
                .label("Accept")
                .style(ButtonStyle::Success),
            CreateButton::new(format!("{}:decline", m.prefix))
                .label("Decline")
                .style(ButtonStyle::Secondary),
        ])];
        let handle = ctx
            .send(
                CreateReply::default()
                    .content(format!("<@{}>", opponent.id))
                    .allowed_mentions(CreateAllowedMentions::new().users(vec![opponent.id]))
                    .embed(invite(&format!(
                        "<@{}>, accept or decline within 2 minutes.",
                        opponent.id
                    )))
                    .components(buttons),
            )
            .await?;

        loop {
            let Some(press) = ComponentInteractionCollector::new(ctx)
                .filter({
                    let accept = format!("{}:accept", m.prefix);
                    let decline = format!("{}:decline", m.prefix);
                    move |p| p.data.custom_id == accept || p.data.custom_id == decline
                })
                .timeout(CHALLENGE_TIMEOUT)
                .await
            else {
                handle
                    .edit(
                        ctx,
                        CreateReply::default()
                            .content("")
                            .embed(invite("Nobody answered, so the challenge expired."))
                            .components(Vec::new()),
                    )
                    .await?;
                return Ok(None);
            };
            let accepting = press.data.custom_id.ends_with(":accept");
            let user = press.user.id;
            if user != opponent.id && !(user == author.id && !accepting) {
                let text = if user == author.id {
                    "Waiting for your opponent to accept. Press Decline to cancel."
                } else {
                    "This challenge isn't for you. Start your own with `/duel`."
                };
                deny(ctx, &press, text).await?;
                continue;
            }
            if !accepting {
                let status = if user == opponent.id {
                    format!("**{}** declined.", opponent.display_name())
                } else {
                    format!("**{}** cancelled the challenge.", author.display_name())
                };
                update(ctx, &press, invite(&status), Vec::new()).await?;
                return Ok(None);
            }
            if bet > 0 {
                if members::try_spend(db, guild_id, author.id, bet)
                    .await?
                    .is_none()
                {
                    let status = format!(
                        "Cancelled: **{}** can't cover the bet anymore.",
                        author.display_name()
                    );
                    update(ctx, &press, invite(&status), Vec::new()).await?;
                    return Ok(None);
                }
                if members::try_spend(db, guild_id, opponent.id, bet)
                    .await?
                    .is_none()
                {
                    members::add_balance(db, guild_id, author.id, bet).await?;
                    let wallet = members::get(db, guild_id, opponent.id).await?.balance;
                    deny(
                        ctx,
                        &press,
                        &format!(
                            "You can't cover that bet. Your wallet has **{}**.",
                            ui::money(wallet, &m.currency)
                        ),
                    )
                    .await?;
                    continue;
                }
            }
            m.handle = Some(handle);
            return Ok(Some((m, Some(press))));
        }
    }

    /// Shows the game: as the response to a button press, or by editing (or
    /// first sending) the message.
    async fn show(
        &mut self,
        press: Option<ComponentInteraction>,
        embed: CreateEmbed,
        components: Vec<CreateActionRow>,
    ) -> Result<(), Error> {
        if let Some(press) = press {
            return update(self.ctx, &press, embed, components).await;
        }
        let reply = CreateReply::default()
            .content("")
            .embed(embed)
            .components(components);
        match &self.handle {
            Some(handle) => handle.edit(self.ctx, reply).await?,
            None => self.handle = Some(self.ctx.send(reply).await?),
        }
        Ok(())
    }

    /// Waits for a player to press one of the game's buttons. Anyone else is
    /// told politely that it isn't their game.
    async fn next_press(&self, timeout: Duration) -> Result<Option<ComponentInteraction>, Error> {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            let Some(press) = ComponentInteractionCollector::new(self.ctx)
                .filter({
                    let prefix = format!("{}:m:", self.prefix);
                    move |p| p.data.custom_id.starts_with(&prefix)
                })
                .timeout(left)
                .await
            else {
                return Ok(None);
            };
            if self.seat(press.user.id).is_some() {
                return Ok(Some(press));
            }
            deny(
                self.ctx,
                &press,
                "You're not in this game. Start your own with `/duel`.",
            )
            .await?;
        }
    }

    /// Which player (0 or 1) a user is.
    fn seat(&self, user: UserId) -> Option<usize> {
        self.players.iter().position(|p| p.id == user)
    }

    fn name(&self, seat: usize) -> String {
        self.players[seat].display_name().to_string()
    }

    /// The button id for a move.
    fn id(&self, action: impl std::fmt::Display) -> String {
        format!("{}:m:{action}", self.prefix)
    }

    fn footer(&self) -> serenity::CreateEmbedFooter {
        let mut parts = Vec::new();
        if self.bet > 0 {
            parts.push(format!(
                "{} each · winner takes {}",
                ui::money(self.bet, &self.currency),
                ui::money(self.bet * 2, &self.currency)
            ));
        }
        parts.push(format!("{} seconds per move", MOVE_TIMEOUT.as_secs()));
        ui::footer(parts.join(" · "))
    }

    /// Pays out and records the result. Returns the line announcing it.
    async fn settle(&self, winner: Option<usize>) -> Result<String, Error> {
        let guild_id = guild_id(self.ctx)?;
        let db = &self.ctx.data().db;
        let game = self.game.key();
        match winner {
            Some(w) => {
                if self.bet > 0 {
                    members::add_balance(db, guild_id, self.players[w].id, self.bet * 2).await?;
                }
                if !self.vs_bot {
                    duels::record(db, guild_id, self.players[w].id, game, Outcome::Win).await?;
                    duels::record(db, guild_id, self.players[1 - w].id, game, Outcome::Loss)
                        .await?;
                }
                Ok(if self.bet > 0 {
                    format!(
                        "🏆 **{}** wins and takes **{}**.",
                        self.name(w),
                        ui::money(self.bet * 2, &self.currency)
                    )
                } else {
                    format!("🏆 **{}** wins.", self.name(w))
                })
            }
            None => {
                if self.bet > 0 {
                    for player in &self.players {
                        members::add_balance(db, guild_id, player.id, self.bet).await?;
                    }
                }
                if !self.vs_bot {
                    for player in &self.players {
                        duels::record(db, guild_id, player.id, game, Outcome::Draw).await?;
                    }
                }
                Ok(if self.bet > 0 {
                    "🤝 It's a draw. Both bets are returned.".to_string()
                } else {
                    "🤝 It's a draw.".to_string()
                })
            }
        }
    }
}

async fn update(
    ctx: Context<'_>,
    press: &ComponentInteraction,
    embed: CreateEmbed,
    components: Vec<CreateActionRow>,
) -> Result<(), Error> {
    press
        .create_response(
            ctx,
            CreateInteractionResponse::UpdateMessage(
                CreateInteractionResponseMessage::new()
                    .embed(embed)
                    .components(components),
            ),
        )
        .await?;
    Ok(())
}

async fn deny(ctx: Context<'_>, press: &ComponentInteraction, text: &str) -> Result<(), Error> {
    press
        .create_response(
            ctx,
            CreateInteractionResponse::Message(
                CreateInteractionResponseMessage::new()
                    .embed(ui::error(text))
                    .ephemeral(true),
            ),
        )
        .await?;
    Ok(())
}

async fn note(ctx: Context<'_>, press: &ComponentInteraction, text: &str) -> Result<(), Error> {
    press
        .create_response(
            ctx,
            CreateInteractionResponse::Message(
                CreateInteractionResponseMessage::new()
                    .embed(ui::info(text))
                    .ephemeral(true),
            ),
        )
        .await?;
    Ok(())
}

/// How a board game ended.
enum End {
    Win(usize),
    Draw,
    Resigned(usize),
    TimedOut(usize),
}

impl End {
    fn winner(&self) -> Option<usize> {
        match self {
            End::Win(w) => Some(*w),
            End::Draw => None,
            End::Resigned(loser) | End::TimedOut(loser) => Some(1 - loser),
        }
    }

    fn reason(&self, m: &Match<'_>) -> Option<String> {
        match self {
            End::Resigned(loser) => Some(format!("**{}** resigned.", m.name(*loser))),
            End::TimedOut(loser) => Some(format!("**{}** ran out of time.", m.name(*loser))),
            _ => None,
        }
    }
}

// --- Tic-tac-toe -----------------------------------------------------------------

const LINES: [[usize; 3]; 8] = [
    [0, 1, 2],
    [3, 4, 5],
    [6, 7, 8],
    [0, 3, 6],
    [1, 4, 7],
    [2, 5, 8],
    [0, 4, 8],
    [2, 4, 6],
];

/// The winning mark and line, if there is one.
fn ttt_winner(board: &[u8; 9]) -> Option<(u8, [usize; 3])> {
    LINES.into_iter().find_map(|line| {
        let mark = board[line[0]];
        (mark != 0 && board[line[1]] == mark && board[line[2]] == mark).then_some((mark, line))
    })
}

fn ttt_full(board: &[u8; 9]) -> bool {
    board.iter().all(|&c| c != 0)
}

/// Aperture's move: the best one by minimax, but now and then a casual one so
/// it can be beaten.
fn ttt_move(board: &[u8; 9], me: u8, casual: f64) -> usize {
    fn score(board: &mut [u8; 9], turn: u8, me: u8, depth: i32) -> i32 {
        if let Some((mark, _)) = ttt_winner(board) {
            return if mark == me { 10 - depth } else { depth - 10 };
        }
        if ttt_full(board) {
            return 0;
        }
        let mut best = if turn == me { i32::MIN } else { i32::MAX };
        for i in 0..9 {
            if board[i] == 0 {
                board[i] = turn;
                let s = score(board, 3 - turn, me, depth + 1);
                board[i] = 0;
                best = if turn == me { best.max(s) } else { best.min(s) };
            }
        }
        best
    }

    let empty: Vec<usize> = (0..9).filter(|&i| board[i] == 0).collect();
    if fastrand::f64() < casual {
        return empty[fastrand::usize(..empty.len())];
    }
    let mut board = *board;
    let mut best = i32::MIN;
    let mut moves = Vec::new();
    for i in empty {
        board[i] = me;
        let s = score(&mut board, 3 - me, me, 1);
        board[i] = 0;
        if s > best {
            best = s;
            moves.clear();
        }
        if s == best {
            moves.push(i);
        }
    }
    moves[fastrand::usize(..moves.len())]
}

const MARKS: [char; 2] = ['❌', '⭕'];

fn ttt_rows(
    m: &Match<'_>,
    board: &[u8; 9],
    line: Option<[usize; 3]>,
    live: bool,
) -> Vec<CreateActionRow> {
    let mut rows: Vec<CreateActionRow> = (0..3)
        .map(|r| {
            CreateActionRow::Buttons(
                (0..3)
                    .map(|c| {
                        let i = r * 3 + c;
                        let button = CreateButton::new(m.id(i)).disabled(!live || board[i] != 0);
                        let winning = line.is_some_and(|l| l.contains(&i));
                        match board[i] {
                            0 => button.label("\u{200b}").style(ButtonStyle::Secondary),
                            mark => button.emoji(MARKS[mark as usize - 1]).style(if winning {
                                ButtonStyle::Success
                            } else if mark == 1 {
                                ButtonStyle::Danger
                            } else {
                                ButtonStyle::Primary
                            }),
                        }
                    })
                    .collect(),
            )
        })
        .collect();
    if live {
        rows.push(resign_row(m));
    }
    rows
}

fn resign_row(m: &Match<'_>) -> CreateActionRow {
    CreateActionRow::Buttons(vec![
        CreateButton::new(m.id("resign"))
            .label("Resign")
            .style(ButtonStyle::Secondary),
    ])
}

/// Play tic-tac-toe against a member, or against Aperture
#[poise::command(slash_command, guild_only, rename = "tictactoe")]
async fn duel_tictactoe(
    ctx: Context<'_>,
    #[description = "Who to play. Pick Aperture to play against me."] opponent: User,
    #[description = "Coins each of you puts in. The winner takes both."]
    #[min = 1]
    bet: Option<i64>,
) -> Result<(), Error> {
    let rules = "Get three in a row. Whoever goes first is picked at random.";
    let Some((mut m, mut press)) =
        Match::start(ctx, Game::TicTacToe, opponent, bet, rules, true).await?
    else {
        return Ok(());
    };
    // Mark 1 (❌) always moves first; a coin flip decides who has it.
    let first = fastrand::usize(..2);
    let mark_of = |seat: usize| if seat == first { 1u8 } else { 2u8 };
    let seat_of = |mark: u8| if mark == 1 { first } else { 1 - first };
    let mut board = [0u8; 9];
    let mut turn = first;

    let vs = format!(
        "{} **{}** vs {} **{}**",
        MARKS[mark_of(0) as usize - 1],
        m.name(0),
        MARKS[mark_of(1) as usize - 1],
        m.name(1)
    );
    let embed = |m: &Match<'_>, status: String| {
        ui::info(format!("{vs}\n\n{status}"))
            .title(Game::TicTacToe.title())
            .footer(m.footer())
    };

    let end = loop {
        if m.vs_bot && turn == 1 {
            let mv = ttt_move(&board, mark_of(1), 0.2);
            board[mv] = mark_of(1);
            turn = 0;
            if let Some((mark, _)) = ttt_winner(&board) {
                break End::Win(seat_of(mark));
            }
            if ttt_full(&board) {
                break End::Draw;
            }
        }
        let status = format!(
            "{} **{}**, your move.",
            MARKS[mark_of(turn) as usize - 1],
            m.name(turn)
        );
        let rows = ttt_rows(&m, &board, None, true);
        m.show(press.take(), embed(&m, status), rows).await?;

        let Some(p) = m.next_press(MOVE_TIMEOUT).await? else {
            break End::TimedOut(turn);
        };
        let seat = m.seat(p.user.id).unwrap_or(0);
        let action = p
            .data
            .custom_id
            .rsplit(':')
            .next()
            .unwrap_or_default()
            .to_string();
        if action == "resign" {
            press = Some(p);
            break End::Resigned(seat);
        }
        if seat != turn {
            deny(ctx, &p, "It's not your turn.").await?;
            continue;
        }
        let Ok(cell) = action.parse::<usize>() else {
            continue;
        };
        if cell >= 9 || board[cell] != 0 {
            deny(ctx, &p, "That square is taken.").await?;
            continue;
        }
        board[cell] = mark_of(turn);
        press = Some(p);
        if let Some((mark, _)) = ttt_winner(&board) {
            break End::Win(seat_of(mark));
        }
        if ttt_full(&board) {
            break End::Draw;
        }
        turn = 1 - turn;
    };

    let result = m.settle(end.winner()).await?;
    let status = match end.reason(&m) {
        Some(reason) => format!("{reason}\n{result}"),
        None => result,
    };
    let line = ttt_winner(&board).map(|(_, line)| line);
    let rows = ttt_rows(&m, &board, line, false);
    let embed = embed(&m, status);
    m.show(press, embed, rows).await
}

// --- Connect Four ----------------------------------------------------------------

const ROWS: usize = 6;
const COLS: usize = 7;
type Grid = [[u8; COLS]; ROWS];
const PIECES: [&str; 3] = ["⚫", "🔴", "🟡"];
/// Columns to try first: the middle is usually strongest.
const COLUMN_ORDER: [usize; COLS] = [3, 2, 4, 1, 5, 0, 6];

/// Drops a piece into a column. Returns the row it landed in, or None if the column is full.
fn c4_drop(grid: &mut Grid, col: usize, piece: u8) -> Option<usize> {
    let row = (0..ROWS).rev().find(|&r| grid[r][col] == 0)?;
    grid[row][col] = piece;
    Some(row)
}

fn c4_winner(grid: &Grid) -> Option<u8> {
    const DIRECTIONS: [(isize, isize); 4] = [(0, 1), (1, 0), (1, 1), (1, -1)];
    for r in 0..ROWS {
        for c in 0..COLS {
            let piece = grid[r][c];
            if piece == 0 {
                continue;
            }
            for (dr, dc) in DIRECTIONS {
                let four = (1..4).all(|k| {
                    let (rr, cc) = (r as isize + dr * k, c as isize + dc * k);
                    (0..ROWS as isize).contains(&rr)
                        && (0..COLS as isize).contains(&cc)
                        && grid[rr as usize][cc as usize] == piece
                });
                if four {
                    return Some(piece);
                }
            }
        }
    }
    None
}

fn c4_full(grid: &Grid) -> bool {
    grid[0].iter().all(|&c| c != 0)
}

/// How good a position looks for `me`, counting open lines of four.
fn c4_eval(grid: &Grid, me: u8) -> i32 {
    let them = 3 - me;
    let mut score = 0;
    for row in grid {
        if row[3] == me {
            score += 4;
        }
    }
    let mut window = |cells: [u8; 4]| {
        let mine = cells.iter().filter(|&&c| c == me).count();
        let theirs = cells.iter().filter(|&&c| c == them).count();
        let empty = 4 - mine - theirs;
        score += match (mine, theirs, empty) {
            (3, 0, 1) => 40,
            (2, 0, 2) => 8,
            (0, 3, 1) => -50,
            (0, 2, 2) => -6,
            _ => 0,
        };
    };
    for r in 0..ROWS {
        for c in 0..COLS {
            if c + 3 < COLS {
                window([grid[r][c], grid[r][c + 1], grid[r][c + 2], grid[r][c + 3]]);
            }
            if r + 3 < ROWS {
                window([grid[r][c], grid[r + 1][c], grid[r + 2][c], grid[r + 3][c]]);
            }
            if r + 3 < ROWS && c + 3 < COLS {
                window([
                    grid[r][c],
                    grid[r + 1][c + 1],
                    grid[r + 2][c + 2],
                    grid[r + 3][c + 3],
                ]);
            }
            if r + 3 < ROWS && c >= 3 {
                window([
                    grid[r][c],
                    grid[r + 1][c - 1],
                    grid[r + 2][c - 2],
                    grid[r + 3][c - 3],
                ]);
            }
        }
    }
    score
}

fn c4_search(
    grid: &mut Grid,
    depth: u32,
    my_turn: bool,
    me: u8,
    mut alpha: i32,
    mut beta: i32,
) -> i32 {
    if let Some(winner) = c4_winner(grid) {
        let swing = 100_000 + depth as i32;
        return if winner == me { swing } else { -swing };
    }
    if depth == 0 || c4_full(grid) {
        return c4_eval(grid, me);
    }
    let piece = if my_turn { me } else { 3 - me };
    let mut best = if my_turn { i32::MIN } else { i32::MAX };
    for col in COLUMN_ORDER {
        let Some(row) = c4_drop(grid, col, piece) else {
            continue;
        };
        let s = c4_search(grid, depth - 1, !my_turn, me, alpha, beta);
        grid[row][col] = 0;
        if my_turn {
            best = best.max(s);
            alpha = alpha.max(s);
        } else {
            best = best.min(s);
            beta = beta.min(s);
        }
        if alpha >= beta {
            break;
        }
    }
    best
}

/// Aperture's move: looks a few turns ahead, picking at random among moves
/// that score about the same.
fn c4_move(grid: &Grid, me: u8) -> usize {
    let mut grid = *grid;
    let mut scored = Vec::new();
    for col in COLUMN_ORDER {
        let Some(row) = c4_drop(&mut grid, col, me) else {
            continue;
        };
        let s = c4_search(&mut grid, 4, false, me, i32::MIN, i32::MAX);
        grid[row][col] = 0;
        scored.push((col, s));
    }
    let best = scored.iter().map(|&(_, s)| s).max().unwrap_or(0);
    let close: Vec<usize> = scored
        .iter()
        .filter(|&&(_, s)| s >= best - 6)
        .map(|&(c, _)| c)
        .collect();
    close[fastrand::usize(..close.len())]
}

fn c4_board(grid: &Grid) -> String {
    let mut out = String::from("1️⃣2️⃣3️⃣4️⃣5️⃣6️⃣7️⃣\n");
    for row in grid {
        for &cell in row {
            out.push_str(PIECES[cell as usize]);
        }
        out.push('\n');
    }
    out
}

fn c4_rows(m: &Match<'_>, grid: &Grid, live: bool) -> Vec<CreateActionRow> {
    if !live {
        return Vec::new();
    }
    let column = |c: usize| {
        CreateButton::new(m.id(c))
            .label((c + 1).to_string())
            .style(ButtonStyle::Secondary)
            .disabled(grid[0][c] != 0)
    };
    vec![
        CreateActionRow::Buttons((0..4).map(column).collect()),
        CreateActionRow::Buttons(
            (4..COLS)
                .map(column)
                .chain(std::iter::once(
                    CreateButton::new(m.id("resign"))
                        .label("Resign")
                        .style(ButtonStyle::Secondary),
                ))
                .collect(),
        ),
    ]
}

/// Play Connect Four against a member, or against Aperture
#[poise::command(slash_command, guild_only, rename = "connect4")]
async fn duel_connect4(
    ctx: Context<'_>,
    #[description = "Who to play. Pick Aperture to play against me."] opponent: User,
    #[description = "Coins each of you puts in. The winner takes both."]
    #[min = 1]
    bet: Option<i64>,
) -> Result<(), Error> {
    let rules = "Drop pieces to get four in a row, across, down or diagonally. 🔴 goes first, picked at random.";
    let Some((mut m, mut press)) =
        Match::start(ctx, Game::ConnectFour, opponent, bet, rules, true).await?
    else {
        return Ok(());
    };
    let first = fastrand::usize(..2);
    let piece_of = |seat: usize| if seat == first { 1u8 } else { 2u8 };
    let seat_of = |piece: u8| if piece == 1 { first } else { 1 - first };
    let mut grid: Grid = [[0; COLS]; ROWS];
    let mut turn = first;

    let vs = format!(
        "{} **{}** vs {} **{}**",
        PIECES[piece_of(0) as usize],
        m.name(0),
        PIECES[piece_of(1) as usize],
        m.name(1)
    );
    let embed = |m: &Match<'_>, grid: &Grid, status: String| {
        ui::info(format!("{vs}\n\n{}\n{status}", c4_board(grid)))
            .title(Game::ConnectFour.title())
            .footer(m.footer())
    };

    let end = loop {
        if m.vs_bot && turn == 1 {
            let col = c4_move(&grid, piece_of(1));
            c4_drop(&mut grid, col, piece_of(1));
            turn = 0;
            if let Some(piece) = c4_winner(&grid) {
                break End::Win(seat_of(piece));
            }
            if c4_full(&grid) {
                break End::Draw;
            }
        }
        let status = format!(
            "{} **{}**, pick a column.",
            PIECES[piece_of(turn) as usize],
            m.name(turn)
        );
        let rows = c4_rows(&m, &grid, true);
        m.show(press.take(), embed(&m, &grid, status), rows).await?;

        let Some(p) = m.next_press(MOVE_TIMEOUT).await? else {
            break End::TimedOut(turn);
        };
        let seat = m.seat(p.user.id).unwrap_or(0);
        let action = p
            .data
            .custom_id
            .rsplit(':')
            .next()
            .unwrap_or_default()
            .to_string();
        if action == "resign" {
            press = Some(p);
            break End::Resigned(seat);
        }
        if seat != turn {
            deny(ctx, &p, "It's not your turn.").await?;
            continue;
        }
        let Some(col) = action.parse::<usize>().ok().filter(|&c| c < COLS) else {
            continue;
        };
        if c4_drop(&mut grid, col, piece_of(turn)).is_none() {
            deny(ctx, &p, "That column is full.").await?;
            continue;
        }
        press = Some(p);
        if let Some(piece) = c4_winner(&grid) {
            break End::Win(seat_of(piece));
        }
        if c4_full(&grid) {
            break End::Draw;
        }
        turn = 1 - turn;
    };

    let result = m.settle(end.winner()).await?;
    let status = match end.reason(&m) {
        Some(reason) => format!("{reason}\n{result}"),
        None => result,
    };
    let embed = embed(&m, &grid, status);
    m.show(press, embed, Vec::new()).await
}

// --- Rock paper scissors -----------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, poise::ChoiceParameter)]
pub enum BestOf {
    #[name = "One round"]
    One,
    #[name = "Best of 3"]
    Three,
    #[name = "Best of 5"]
    Five,
}

/// Rock paper scissors against a member, best of 1, 3 or 5
#[poise::command(slash_command, guild_only, rename = "rps")]
async fn duel_rps(
    ctx: Context<'_>,
    #[description = "Who to play"] opponent: User,
    #[description = "How many rounds (default best of 3)"] rounds: Option<BestOf>,
    #[description = "Coins each of you puts in. The winner takes both."]
    #[min = 1]
    bet: Option<i64>,
) -> Result<(), Error> {
    let needed = match rounds.unwrap_or(BestOf::Three) {
        BestOf::One => 1,
        BestOf::Three => 2,
        BestOf::Five => 3,
    };
    let rules = format!(
        "Both pick a move in secret; the picks are revealed together. First to {} wins.",
        ui::plural(needed, "round")
    );
    let Some((mut m, mut press)) =
        Match::start(ctx, Game::Rps, opponent, bet, &rules, false).await?
    else {
        return Ok(());
    };
    let mut score = [0i64; 2];
    let mut history: Vec<String> = Vec::new();
    let mut round = 1;

    let embed = |m: &Match<'_>, score: [i64; 2], history: &[String], status: &str| {
        let mut text = format!(
            "**{}** {} · {} **{}**",
            m.name(0),
            score[0],
            score[1],
            m.name(1)
        );
        if !history.is_empty() {
            text.push_str("\n\n");
            text.push_str(&history.join("\n"));
        }
        text.push_str("\n\n");
        text.push_str(status);
        ui::info(text).title(Game::Rps.title()).footer(m.footer())
    };
    let hands = |m: &Match<'_>| {
        vec![CreateActionRow::Buttons(
            Hand::ALL
                .iter()
                .map(|h| {
                    CreateButton::new(m.id(h.name()))
                        .label(capitalise(h.name()))
                        .emoji(serenity::ReactionType::Unicode(h.emoji().to_string()))
                        .style(ButtonStyle::Secondary)
                })
                .collect(),
        )]
    };

    let winner = 'game: loop {
        let mut picks: [Option<Hand>; 2] = [None, None];
        let status = format!("**Round {round}.** Both of you, pick a move.");
        let rows = hands(&m);
        m.show(press.take(), embed(&m, score, &history, &status), rows)
            .await?;
        loop {
            let Some(p) = m.next_press(MOVE_TIMEOUT).await? else {
                // Whoever didn't pick forfeits; if neither did, it's a draw.
                let result = match (picks[0], picks[1]) {
                    (Some(_), None) => Some(0),
                    (None, Some(_)) => Some(1),
                    _ => None,
                };
                let late = match result {
                    Some(w) => format!("**{}** ran out of time.\n", m.name(1 - w)),
                    None => "Neither of you picked in time.\n".to_string(),
                };
                let line = m.settle(result).await?;
                let embed = embed(&m, score, &history, &format!("{late}{line}"));
                m.show(None, embed, Vec::new()).await?;
                return Ok(());
            };
            let seat = m.seat(p.user.id).unwrap_or(0);
            let Some(hand) = Hand::ALL
                .into_iter()
                .find(|h| p.data.custom_id.ends_with(&format!(":{}", h.name())))
            else {
                continue;
            };
            if picks[seat].is_some() {
                note(
                    ctx,
                    &p,
                    &format!(
                        "You've already picked. Waiting for **{}**…",
                        m.name(1 - seat)
                    ),
                )
                .await?;
                continue;
            }
            picks[seat] = Some(hand);
            let (Some(a), Some(b)) = (picks[0], picks[1]) else {
                note(
                    ctx,
                    &p,
                    &format!(
                        "You picked {} **{}**. Waiting for **{}**…",
                        hand.emoji(),
                        hand.name(),
                        m.name(1 - seat)
                    ),
                )
                .await?;
                let status = format!(
                    "**Round {round}.** ✅ **{}** has picked. Waiting for **{}**…",
                    m.name(seat),
                    m.name(1 - seat)
                );
                let rows = hands(&m);
                m.show(None, embed(&m, score, &history, &status), rows)
                    .await?;
                continue;
            };
            let outcome = if a == b {
                "tie".to_string()
            } else if a.beats(b) {
                score[0] += 1;
                format!("**{}** takes it", m.name(0))
            } else {
                score[1] += 1;
                format!("**{}** takes it", m.name(1))
            };
            history.push(format!(
                "Round {round} · {} vs {} · {outcome}",
                a.emoji(),
                b.emoji()
            ));
            press = Some(p);
            round += 1;
            if let Some(w) = score.iter().position(|&s| s >= needed) {
                break 'game w;
            }
            break;
        }
    };

    let line = m.settle(Some(winner)).await?;
    let embed = embed(&m, score, &history, &line);
    m.show(press, embed, Vec::new()).await
}

fn capitalise(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

// --- Quick draw ------------------------------------------------------------------

/// A reaction duel: the first to draw after the signal wins
#[poise::command(slash_command, guild_only, rename = "quickdraw")]
async fn duel_quickdraw(
    ctx: Context<'_>,
    #[description = "Who to play"] opponent: User,
    #[description = "Coins each of you puts in. The winner takes both."]
    #[min = 1]
    bet: Option<i64>,
) -> Result<(), Error> {
    let rules = "When the signal appears, press **Draw!** first. Press it early and you lose.";
    let Some((mut m, press)) =
        Match::start(ctx, Game::QuickDraw, opponent, bet, rules, false).await?
    else {
        return Ok(());
    };
    let vs = format!("**{}** vs **{}**", m.name(0), m.name(1));
    let embed = |m: &Match<'_>, status: &str| {
        ui::info(format!("{vs}\n\n{status}"))
            .title(Game::QuickDraw.title())
            .footer(m.footer())
    };
    let button = |m: &Match<'_>, style: ButtonStyle| {
        vec![CreateActionRow::Buttons(vec![
            CreateButton::new(m.id("draw")).label("Draw!").style(style),
        ])]
    };

    let rows = button(&m, ButtonStyle::Secondary);
    let waiting = embed(&m, "🌵 Hands on your holsters… wait for it.");
    m.show(press, waiting, rows).await?;

    // Before the signal, any press is a foul.
    let wait = Duration::from_millis(fastrand::u64(2_500..=7_000));
    if let Some(p) = m.next_press(wait).await? {
        let fouled = m.seat(p.user.id).unwrap_or(0);
        let line = m.settle(Some(1 - fouled)).await?;
        let status = format!("💨 **{}** drew too early!\n{line}", m.name(fouled));
        let embed = embed(&m, &status);
        return m.show(Some(p), embed, Vec::new()).await;
    }

    let rows = button(&m, ButtonStyle::Danger);
    let signal = embed(&m, "💥 **DRAW!**");
    m.show(None, signal, rows).await?;
    let fired = Instant::now();
    let Some(p) = m.next_press(Duration::from_secs(10)).await? else {
        let line = m.settle(None).await?;
        let embed = embed(&m, &format!("Nobody drew.\n{line}"));
        return m.show(None, embed, Vec::new()).await;
    };
    let seat = m.seat(p.user.id).unwrap_or(0);
    let seconds = fired.elapsed().as_secs_f64();
    let line = m.settle(Some(seat)).await?;
    let status = format!(
        "🔫 **{}** drew first, in {seconds:.2}s.\n{line}",
        m.name(seat)
    );
    let embed = embed(&m, &status);
    m.show(Some(p), embed, Vec::new()).await
}

// --- Records -------------------------------------------------------------------------

/// Show a member's duel wins, losses and draws
#[poise::command(slash_command, guild_only, rename = "stats")]
async fn duel_stats(
    ctx: Context<'_>,
    #[description = "Whose record (default: yours)"] member: Option<User>,
) -> Result<(), Error> {
    let user = member.unwrap_or_else(|| ctx.author().clone());
    let records = duels::records(&ctx.data().db, guild_id(ctx)?, user.id).await?;
    if records.is_empty() {
        return ui::send(
            ctx,
            ui::profile(&user).description(
                "No duels yet. Challenge someone with `/duel tictactoe`, `/duel connect4`, `/duel rps` or `/duel quickdraw`.",
            ),
        )
        .await;
    }
    let mut lines = Vec::new();
    let (mut wins, mut played) = (0, 0);
    for game in Game::ALL {
        if let Some(r) = records.iter().find(|r| r.game == game.key()) {
            lines.push(format!(
                "{} **{}** · {} W · {} L · {} D",
                game.emoji(),
                game.name(),
                ui::num(r.wins),
                ui::num(r.losses),
                ui::num(r.draws)
            ));
            wins += r.wins;
            played += r.wins + r.losses + r.draws;
        }
    }
    let rate = if played > 0 { wins * 100 / played } else { 0 };
    ui::send(
        ctx,
        ui::profile(&user)
            .description(lines.join("\n"))
            .footer(ui::footer(format!(
                "{} · {rate}% won",
                ui::plural(played, "game")
            ))),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_tic_tac_toe_wins() {
        assert_eq!(
            ttt_winner(&[1, 1, 1, 0, 2, 2, 0, 0, 0]),
            Some((1, [0, 1, 2]))
        );
        assert_eq!(
            ttt_winner(&[2, 1, 0, 1, 2, 0, 0, 1, 2]).map(|w| w.0),
            Some(2)
        );
        assert_eq!(ttt_winner(&[1, 2, 1, 1, 2, 2, 2, 1, 1]), None);
    }

    #[test]
    fn tic_tac_toe_bot_wins_and_blocks() {
        // It takes a win when it can...
        assert_eq!(ttt_move(&[2, 2, 0, 1, 1, 0, 0, 0, 1], 2, 0.0), 2);
        // ...and blocks one otherwise.
        assert_eq!(ttt_move(&[1, 1, 0, 0, 2, 0, 0, 0, 0], 2, 0.0), 2);
    }

    #[test]
    fn finds_connect_four_wins() {
        let mut grid: Grid = [[0; COLS]; ROWS];
        for col in 0..3 {
            c4_drop(&mut grid, col, 1);
        }
        assert_eq!(c4_winner(&grid), None);
        c4_drop(&mut grid, 3, 1);
        assert_eq!(c4_winner(&grid), Some(1));

        // A diagonal.
        let mut grid: Grid = [[0; COLS]; ROWS];
        for (col, under) in [(0, 0), (1, 1), (2, 2), (3, 3)] {
            for _ in 0..under {
                c4_drop(&mut grid, col, 1);
            }
            c4_drop(&mut grid, col, 2);
        }
        assert_eq!(c4_winner(&grid), Some(2));
    }

    #[test]
    fn connect_four_bot_wins_and_blocks() {
        let mut grid: Grid = [[0; COLS]; ROWS];
        for _ in 0..3 {
            c4_drop(&mut grid, 0, 2);
        }
        // Three of its own stacked: it finishes the column.
        assert_eq!(c4_move(&grid, 2), 0);

        let mut grid: Grid = [[0; COLS]; ROWS];
        for col in 0..3 {
            c4_drop(&mut grid, col, 1);
        }
        // Three of the player's in a row: it blocks the open end.
        assert_eq!(c4_move(&grid, 2), 3);
        // A full column takes nothing more.
        let mut grid: Grid = [[0; COLS]; ROWS];
        for i in 0..ROWS {
            c4_drop(&mut grid, 3, 1 + (i % 2) as u8);
        }
        assert_eq!(c4_drop(&mut grid, 3, 1), None);
    }
}

//! Stage 4 tactical motif detectors and versioned aggregation.
//!
//! Every motif detector is pure, deterministic, and independently unit-testable
//! using `shakmaty` positions and UCI moves. Results are heuristic estimates
//! derived from saved engine evaluations and principal variations; they never
//! modify `reviewed_plies` or re-run Stockfish.

use crate::advanced_stats_metrics::{
    move_cp_loss, normalize_score_for_color, win_chance, PlyEvalRecord,
};
use crate::engine::parse_fen_to_position;
use serde::Serialize;
use shakmaty::{
    uci::UciMove, Bitboard, Chess, Color, File, Move, Position, Rank, Role, Square,
};
use specta::Type;
use std::collections::BTreeMap;

/// Bumped whenever tactical motif definitions or thresholds change.
/// Changing this only refreshes derived `tactics_events`; `reviewed_plies` stay valid.
/// v2: adds major motifs (skewer, double_check, weak_back_rank, x_ray, interference)
/// plus specialized sub-motifs for move explanations & learning plans (pawn_fork,
/// absolute_pin, relative_pin, cross_pin, battery, two_rooks_on_7th, f2_f7_weakness,
/// greek_gift, advanced_pawn, underpromotion, clearance).
pub const TACTICS_RULES_VERSION: i64 = 2;

/// Maximum centipawn loss allowed for a played move to still count as "found".
const FOUND_MAX_CP_LOSS: f64 = 60.0;
const FOUND_MAX_WIN_LOSS: f64 = 6.0;

/// Minimum centipawn (or win-chance) swing required for a missed or allowed tactic.
const MISSED_MIN_CP_LOSS: f64 = 120.0;
const MISSED_MIN_WIN_LOSS: f64 = 12.0;

const ALLOWED_MIN_CP_LOSS: f64 = 120.0;
const ALLOWED_MIN_WIN_LOSS: f64 = 12.0;

/// Stricter swing gate for the `other_tactic` catch-all so positional drifts aren't mislabeled.
const OTHER_TACTIC_MIN_CP_LOSS: f64 = 200.0;
const OTHER_TACTIC_MIN_WIN_LOSS: f64 = 18.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum TacticalMotif {
    // Major motifs (shown by default in Tactics tab & summed in KPI totals)
    Checkmate,
    Fork,
    Pin,
    Skewer,
    Discovery,
    DoubleCheck,
    FreePiece,
    RemovesDefender,
    TrappedPiece,
    WeakBackRank,
    XRay,
    Interference,
    OtherTactic,
    // Specialized motifs (cached for move explanations, learning plans & optional toggle;
    // excluded from headline KPI totals to avoid double-counting parent motifs)
    PawnFork,
    AbsolutePin,
    RelativePin,
    CrossPin,
    Battery,
    TwoRooksOn7th,
    F2F7Weakness,
    GreekGift,
    AdvancedPawn,
    Underpromotion,
    Clearance,
}

impl TacticalMotif {
    pub const ALL: [TacticalMotif; 24] = [
        Self::Checkmate,
        Self::Fork,
        Self::Pin,
        Self::Skewer,
        Self::Discovery,
        Self::DoubleCheck,
        Self::FreePiece,
        Self::RemovesDefender,
        Self::TrappedPiece,
        Self::WeakBackRank,
        Self::XRay,
        Self::Interference,
        Self::OtherTactic,
        Self::PawnFork,
        Self::AbsolutePin,
        Self::RelativePin,
        Self::CrossPin,
        Self::Battery,
        Self::TwoRooksOn7th,
        Self::F2F7Weakness,
        Self::GreekGift,
        Self::AdvancedPawn,
        Self::Underpromotion,
        Self::Clearance,
    ];

    pub fn is_major(self) -> bool {
        matches!(
            self,
            Self::Checkmate
                | Self::Fork
                | Self::Pin
                | Self::Skewer
                | Self::Discovery
                | Self::DoubleCheck
                | Self::FreePiece
                | Self::RemovesDefender
                | Self::TrappedPiece
                | Self::WeakBackRank
                | Self::XRay
                | Self::Interference
                | Self::OtherTactic
        )
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Checkmate => "checkmate",
            Self::Fork => "fork",
            Self::Pin => "pin",
            Self::Skewer => "skewer",
            Self::Discovery => "discovery",
            Self::DoubleCheck => "double_check",
            Self::FreePiece => "free_piece",
            Self::RemovesDefender => "removes_defender",
            Self::TrappedPiece => "trapped_piece",
            Self::WeakBackRank => "weak_back_rank",
            Self::XRay => "x_ray",
            Self::Interference => "interference",
            Self::OtherTactic => "other_tactic",
            Self::PawnFork => "pawn_fork",
            Self::AbsolutePin => "absolute_pin",
            Self::RelativePin => "relative_pin",
            Self::CrossPin => "cross_pin",
            Self::Battery => "battery",
            Self::TwoRooksOn7th => "two_rooks_on_7th",
            Self::F2F7Weakness => "f2_f7_weakness",
            Self::GreekGift => "greek_gift",
            Self::AdvancedPawn => "advanced_pawn",
            Self::Underpromotion => "underpromotion",
            Self::Clearance => "clearance",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "checkmate" => Some(Self::Checkmate),
            "fork" => Some(Self::Fork),
            "pin" => Some(Self::Pin),
            "skewer" => Some(Self::Skewer),
            "discovery" => Some(Self::Discovery),
            "double_check" => Some(Self::DoubleCheck),
            "free_piece" => Some(Self::FreePiece),
            "removes_defender" => Some(Self::RemovesDefender),
            "trapped_piece" => Some(Self::TrappedPiece),
            "weak_back_rank" => Some(Self::WeakBackRank),
            "x_ray" => Some(Self::XRay),
            "interference" => Some(Self::Interference),
            "other_tactic" => Some(Self::OtherTactic),
            "pawn_fork" => Some(Self::PawnFork),
            "absolute_pin" => Some(Self::AbsolutePin),
            "relative_pin" => Some(Self::RelativePin),
            "cross_pin" => Some(Self::CrossPin),
            "battery" => Some(Self::Battery),
            "two_rooks_on_7th" => Some(Self::TwoRooksOn7th),
            "f2_f7_weakness" => Some(Self::F2F7Weakness),
            "greek_gift" => Some(Self::GreekGift),
            "advanced_pawn" => Some(Self::AdvancedPawn),
            "underpromotion" => Some(Self::Underpromotion),
            "clearance" => Some(Self::Clearance),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum TacticOutcome {
    Found,
    Missed,
    Allowed,
}

impl TacticOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Found => "found",
            Self::Missed => "missed",
            Self::Allowed => "allowed",
        }
    }
}

#[derive(Debug, Clone)]
pub struct TacticEvent {
    pub ply: u32,
    pub mover: Color,
    pub motif: TacticalMotif,
    pub outcome: TacticOutcome,
    pub cp_swing: Option<i32>,
    pub uci: String,
}

#[derive(Debug, Clone)]
pub struct TacticsPlyInput {
    pub ply: u32,
    pub fen: String,
    pub played_uci: Option<String>,
    pub best_uci: Option<String>,
    pub eval_cp: Option<i32>,
    pub mate_in: Option<i32>,
}

impl From<&TacticsPlyInput> for PlyEvalRecord {
    fn from(value: &TacticsPlyInput) -> Self {
        Self {
            ply: value.ply,
            fen: value.fen.clone(),
            eval_cp: value.eval_cp,
            mate_in: value.mate_in,
        }
    }
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MotifStatsRow {
    pub motif: TacticalMotif,
    pub is_major: bool,
    pub found: u32,
    pub missed: u32,
    pub allowed: u32,
    pub opportunities: u32,
    pub conversion_pct: Option<f64>,
    pub white_found: u32,
    pub white_missed: u32,
    pub white_allowed: u32,
    pub black_found: u32,
    pub black_missed: u32,
    pub black_allowed: u32,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TacticsSummary {
    pub source_database: String,
    pub stats_path: String,
    pub tactics_rules_version: i64,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub analyzed_games: u32,
    pub total_reviewed_games: u32,
    pub pending_games: u32,
    pub total_found: u32,
    pub total_missed: u32,
    pub total_allowed: u32,
    pub overall_conversion_pct: Option<f64>,
    pub motifs: Vec<MotifStatsRow>,
}

fn role_value(role: Role) -> i32 {
    match role {
        Role::Pawn => 1,
        Role::Knight => 3,
        Role::Bishop => 3,
        Role::Rook => 5,
        Role::Queen => 9,
        Role::King => 100,
    }
}

fn is_slider(role: Role) -> bool {
    matches!(role, Role::Bishop | Role::Rook | Role::Queen)
}

fn parse_uci_move(pos: &Chess, uci_str: &str) -> Option<Move> {
    let uci = UciMove::from_ascii(uci_str.as_bytes()).ok()?;
    uci.to_move(pos).ok()
}

fn attackers_of(pos: &Chess, square: Square, by_color: Color) -> Bitboard {
    pos.board()
        .attacks_to(square, by_color, pos.board().occupied())
}

fn lowest_attacker_value(pos: &Chess, square: Square, by_color: Color) -> Option<i32> {
    let board = pos.board();
    attackers_of(pos, square, by_color)
        .into_iter()
        .filter_map(|sq| board.piece_at(sq).map(|p| role_value(p.role)))
        .min()
}

/// True if `piece_sq` (occupied by `mover`) is NOT trivially hanging to a cheaper piece
/// or left undefended while attacked by `mover.other()`.
fn is_piece_safe(pos: &Chess, piece_sq: Square, mover: Color) -> bool {
    let Some(piece) = pos.board().piece_at(piece_sq) else {
        return true;
    };
    let enemy = mover.other();
    let enemy_attackers = attackers_of(pos, piece_sq, enemy);
    if enemy_attackers.is_empty() {
        return true;
    }
    let my_val = role_value(piece.role);
    if let Some(min_enemy) = lowest_attacker_value(pos, piece_sq, enemy) {
        if min_enemy < my_val {
            return false;
        }
    }
    // Attacked by equal or higher-value enemy: safe only if defended.
    !attackers_of(pos, piece_sq, mover).is_empty()
}

/// Check if a square is currently hanging for `defender`: attacked by `defender.other()`
/// and either undefended or attacked by a strictly lower-value piece.
fn is_square_hanging_or_losing(pos: &Chess, sq: Square, defender: Color) -> bool {
    let Some(piece) = pos.board().piece_at(sq) else {
        return false;
    };
    if piece.color != defender || piece.role == Role::King {
        return false;
    }
    let attacker = defender.other();
    let atk = attackers_of(pos, sq, attacker);
    if atk.is_empty() {
        return false;
    }
    let def = attackers_of(pos, sq, defender);
    if def.is_empty() {
        return true;
    }
    if let Some(min_atk) = lowest_attacker_value(pos, sq, attacker) {
        return min_atk < role_value(piece.role);
    }
    false
}

/// Unit step `(df, dr)` between two squares if they share a rank, file, or diagonal.
fn ray_direction(from: Square, to: Square) -> Option<(i32, i32)> {
    let df = to.file() as i32 - from.file() as i32;
    let dr = to.rank() as i32 - from.rank() as i32;
    if df == 0 && dr == 0 {
        return None;
    }
    if df == 0 {
        return Some((0, dr.signum()));
    }
    if dr == 0 {
        return Some((df.signum(), 0));
    }
    if df.abs() == dr.abs() {
        return Some((df.signum(), dr.signum()));
    }
    None
}

fn slider_can_move_dir(role: Role, df: i32, dr: i32) -> bool {
    match role {
        Role::Rook => df == 0 || dr == 0,
        Role::Bishop => df.abs() == dr.abs(),
        Role::Queen => df == 0 || dr == 0 || df.abs() == dr.abs(),
        _ => false,
    }
}

fn step_square(sq: Square, df: i32, dr: i32) -> Option<Square> {
    let nf = sq.file() as i32 + df;
    let nr = sq.rank() as i32 + dr;
    if (0..8).contains(&nf) && (0..8).contains(&nr) {
        Some(Square::from_coords(
            File::new(nf as u32),
            Rank::new(nr as u32),
        ))
    } else {
        None
    }
}

/// First occupied square beyond `start` in direction `(df, dr)`.
fn first_piece_on_ray(pos: &Chess, start: Square, df: i32, dr: i32) -> Option<Square> {
    let board = pos.board();
    let mut cur = step_square(start, df, dr);
    while let Some(sq) = cur {
        if board.piece_at(sq).is_some() {
            return Some(sq);
        }
        cur = step_square(sq, df, dr);
    }
    None
}

/// Detector 1: Immediate checkmate.
pub fn detects_checkmate(_before: &Chess, after: &Chess) -> bool {
    after.is_checkmate()
}

/// Helper: count valid fork targets attacked from `sq` by `piece` in `pos`.
fn count_fork_targets(pos: &Chess, sq: Square, mover: Color, role: Role) -> Vec<Square> {
    let enemy = mover.other();
    let my_val = role_value(role);
    let board = pos.board();
    let mut targets = Vec::new();
    for attacked in board.attacks_from(sq) {
        let Some(target) = board.piece_at(attacked) else {
            continue;
        };
        if target.color != enemy {
            continue;
        }
        let target_val = role_value(target.role);
        let is_royal = target.role == Role::King;
        let is_undefended_valuable =
            target.role != Role::Pawn && attackers_of(pos, attacked, enemy).is_empty();
        let is_higher_value = target_val > my_val && target.role != Role::Pawn;
        if is_royal || is_undefended_valuable || is_higher_value {
            targets.push(attacked);
        }
    }
    targets
}

/// Detector 2: Fork — moved piece newly attacks >= 2 valuable/royal/undefended enemy pieces
/// without simply hanging itself on a safe square.
pub fn detects_fork(before: &Chess, after: &Chess, mv: Move) -> bool {
    let mover = before.turn();
    let to = mv.to();
    let Some(moved_piece) = after.board().piece_at(to) else {
        return false;
    };
    if moved_piece.color != mover || moved_piece.role == Role::King {
        return false;
    }
    let after_targets = count_fork_targets(after, to, mover, moved_piece.role);
    if after_targets.len() < 2 {
        return false;
    }
    // Must actually create the fork rather than just already having >=2 targets on the previous square.
    if let Some(from) = mv.from() {
        if let Some(before_piece) = before.board().piece_at(from) {
            if before_piece.role == moved_piece.role
                && count_fork_targets(before, from, mover, before_piece.role).len() >= 2
            {
                return false;
            }
        }
    }
    // Require the forking piece to be safe OR delivering check against a royal fork where
    // the checker isn't simply captured with no net gain (e.g. knight fork defended or on safe square).
    is_piece_safe(after, to, mover)
}

/// Find all `(pinner_sq, pinned_sq, back_sq)` pins held by `mover` in `pos`.
fn find_pins(pos: &Chess, mover: Color) -> Vec<(Square, Square, Square)> {
    let enemy = mover.other();
    let board = pos.board();
    let mut pins = Vec::new();
    for sq in board.by_color(mover) {
        let Some(piece) = board.piece_at(sq) else {
            continue;
        };
        if !is_slider(piece.role) {
            continue;
        }
        let dirs: &[(i32, i32)] = match piece.role {
            Role::Bishop => &[(1, 1), (1, -1), (-1, 1), (-1, -1)],
            Role::Rook => &[(1, 0), (-1, 0), (0, 1), (0, -1)],
            Role::Queen => &[
                (1, 1),
                (1, -1),
                (-1, 1),
                (-1, -1),
                (1, 0),
                (-1, 0),
                (0, 1),
                (0, -1),
            ],
            _ => &[],
        };
        for &(df, dr) in dirs {
            let Some(front_sq) = first_piece_on_ray(pos, sq, df, dr) else {
                continue;
            };
            let Some(front) = board.piece_at(front_sq) else {
                continue;
            };
            if front.color != enemy || front.role == Role::King {
                continue;
            }
            let Some(back_sq) = first_piece_on_ray(pos, front_sq, df, dr) else {
                continue;
            };
            let Some(back) = board.piece_at(back_sq) else {
                continue;
            };
            if back.color != enemy {
                continue;
            }
            let front_val = role_value(front.role);
            let back_val = role_value(back.role);
            let is_absolute = back.role == Role::King;
            let is_valuable_relative = back_val >= front_val + 2 && back.role != Role::Pawn;
            if is_absolute || is_valuable_relative {
                pins.push((sq, front_sq, back_sq));
            }
        }
    }
    pins
}

/// Detector 4: Discovered attack — vacating `mv.from()` opens a friendly slider's line
/// onto an enemy King, Queen, Rook, or undefended minor piece.
pub fn detects_discovery(before: &Chess, after: &Chess, mv: Move) -> bool {
    let mover = before.turn();
    let Some(from) = mv.from() else {
        return false;
    };
    let enemy = mover.other();
    let board_after = after.board();
    let board_before = before.board();

    for slider_sq in board_after.by_color(mover) {
        if slider_sq == mv.to() {
            continue;
        }
        let Some(slider) = board_after.piece_at(slider_sq) else {
            continue;
        };
        if !is_slider(slider.role) {
            continue;
        }
        let Some((df, dr)) = ray_direction(slider_sq, from) else {
            continue;
        };
        if !slider_can_move_dir(slider.role, df, dr) {
            continue;
        }
        // Confirm nothing stood between the slider and `from` before the move.
        if first_piece_on_ray(before, slider_sq, df, dr) != Some(from) {
            continue;
        }
        let Some(target_sq) = first_piece_on_ray(after, slider_sq, df, dr) else {
            continue;
        };
        let Some(target) = board_after.piece_at(target_sq) else {
            continue;
        };
        if target.color != enemy || target.role == Role::Pawn {
            continue;
        }
        // Require the discovered target to be significant (royal, higher value, or undefended).
        let is_royal = target.role == Role::King;
        let is_undefended = attackers_of(after, target_sq, enemy).is_empty();
        let is_higher_value = role_value(target.role) > role_value(slider.role);
        let was_already_hanging =
            board_before.piece_at(target_sq).is_some() && is_square_hanging_or_losing(before, target_sq, enemy);
        if is_royal || is_undefended || is_higher_value || !was_already_hanging && target.role == Role::Queen {
            return true;
        }
    }
    false
}

/// Detector 5: Free / hanging piece capture.
pub fn detects_free_piece(before: &Chess, after: &Chess, mv: Move) -> bool {
    if !mv.is_capture() {
        return false;
    }
    let mover = before.turn();
    let enemy = mover.other();
    let captured_role = before
        .board()
        .piece_at(mv.to())
        .map(|p| p.role)
        .or_else(|| mv.capture());
    let Some(captured) = captured_role else {
        return false;
    };
    if captured == Role::Pawn || captured == Role::King {
        return false;
    }
    let capturer_role = after
        .board()
        .piece_at(mv.to())
        .map(|p| p.role)
        .unwrap_or(Role::Queen);
    let captured_val = role_value(captured);
    let capturer_val = role_value(capturer_role);
    let enemy_can_recapture = !attackers_of(after, mv.to(), enemy).is_empty();
    if !enemy_can_recapture {
        return true;
    }
    // Even if recaptured, capturing a much higher-value piece wins material cleanly.
    captured_val >= capturer_val + 2
}

/// Detector 6: Removes defender — captures a piece defending another non-pawn enemy piece
/// that becomes newly hanging/under-defended.
pub fn detects_removes_defender(before: &Chess, after: &Chess, mv: Move) -> bool {
    if !mv.is_capture() {
        return false;
    }
    let mover = before.turn();
    let enemy = mover.other();
    let captured_sq = mv.to();
    let Some(captured_piece) = before.board().piece_at(captured_sq) else {
        return false;
    };
    if captured_piece.color != enemy {
        return false;
    }

    let defended_before = before.board().attacks_from(captured_sq);
    for target_sq in defended_before {
        if target_sq == captured_sq {
            continue;
        }
        let Some(target) = after.board().piece_at(target_sq) else {
            continue;
        };
        if target.color != enemy || target.role == Role::Pawn || target.role == Role::King {
            continue;
        }
        // Must have been attacked by mover before (or now) and NOT already hanging before.
        let attacked_before = !attackers_of(before, target_sq, mover).is_empty();
        let attacked_after = !attackers_of(after, target_sq, mover).is_empty();
        if !attacked_after {
            continue;
        }
        let was_hanging = attacked_before && is_square_hanging_or_losing(before, target_sq, enemy);
        if !was_hanging && is_square_hanging_or_losing(after, target_sq, enemy) {
            return true;
        }
    }
    false
}

/// Detector 7: Trapped piece — attacks a non-pawn enemy piece that cannot legally escape
/// without landing on an unsafe square or losing significant material.
pub fn detects_trapped_piece(before: &Chess, after: &Chess, _mv: Move) -> bool {
    // When the opponent is in check, non-king pieces cannot legally move away —
    // they aren't trapped, the king is simply in check.
    if after.is_check() {
        return false;
    }
    let mover = before.turn();
    let enemy = mover.other();
    let board_after = after.board();
    let legal_replies = after.legal_moves();

    for sq in board_after.by_color(enemy) {
        let Some(piece) = board_after.piece_at(sq) else {
            continue;
        };
        if piece.role == Role::Pawn || piece.role == Role::King {
            continue;
        }
        // Only check pieces that are attacked after `mv` and were NOT already trapped/hanging.
        if !is_square_hanging_or_losing(after, sq, enemy) {
            continue;
        }
        if is_square_hanging_or_losing(before, sq, enemy) {
            continue;
        }
        // Ignore if the enemy can simply capture our attacker on `mv.to()` safely with a cheaper piece.
        let victim_val = role_value(piece.role);
        let escape_moves: Vec<Move> = legal_replies
            .iter()
            .copied()
            .filter(|m| m.from() == Some(sq))
            .collect();
        let has_safe_escape = escape_moves.into_iter().any(|reply| {
            let captured_val = board_after
                .piece_at(reply.to())
                .map(|p| role_value(p.role))
                .unwrap_or(0);
            if captured_val >= victim_val {
                return true;
            }
            let mut next = after.clone();
            next.play_unchecked(reply);
            is_piece_safe(&next, reply.to(), enemy)
        });
        if !has_safe_escape {
            return true;
        }
    }
    false
}

fn slider_dirs(role: Role) -> &'static [(i32, i32)] {
    match role {
        Role::Bishop => &[(1, 1), (1, -1), (-1, 1), (-1, -1)],
        Role::Rook => &[(1, 0), (-1, 0), (0, 1), (0, -1)],
        Role::Queen => &[
            (1, 1),
            (1, -1),
            (-1, 1),
            (-1, -1),
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
        ],
        _ => &[],
    }
}

/// Detector: Double check — two or more friendly pieces check the enemy king simultaneously.
pub fn detects_double_check(_before: &Chess, after: &Chess) -> bool {
    after.checkers().count() >= 2
}

/// Detector: Skewer — safe slider attacks a high-value enemy piece (K/Q/R) with a
/// lower-value or undefended enemy piece directly behind it on the same ray.
pub fn detects_skewer(before: &Chess, after: &Chess, mv: Move) -> bool {
    let mover = before.turn();
    let enemy = mover.other();
    let to = mv.to();
    let Some(slider) = after.board().piece_at(to) else {
        return false;
    };
    if slider.color != mover || !is_slider(slider.role) || !is_piece_safe(after, to, mover) {
        return false;
    }
    let board_after = after.board();
    for &(df, dr) in slider_dirs(slider.role) {
        let Some(front_sq) = first_piece_on_ray(after, to, df, dr) else {
            continue;
        };
        let Some(front) = board_after.piece_at(front_sq) else {
            continue;
        };
        if front.color != enemy || !matches!(front.role, Role::King | Role::Queen | Role::Rook) {
            continue;
        }
        let Some(back_sq) = first_piece_on_ray(after, front_sq, df, dr) else {
            continue;
        };
        let Some(back) = board_after.piece_at(back_sq) else {
            continue;
        };
        if back.color != enemy || back.role == Role::Pawn {
            continue;
        }
        let is_skewer = if front.role == Role::King {
            attackers_of(after, back_sq, enemy).is_empty()
                || role_value(back.role) > role_value(slider.role)
                || matches!(back.role, Role::Queen | Role::Rook | Role::Bishop | Role::Knight)
        } else {
            role_value(back.role) < role_value(front.role)
                && attackers_of(after, back_sq, enemy).is_empty()
        };
        if is_skewer {
            return true;
        }
    }
    false
}

/// Detector: Weak back-rank check — safe rook or queen checks an enemy king trapped
/// on its back rank with no escape square on the adjacent rank.
pub fn detects_weak_back_rank(before: &Chess, after: &Chess, mv: Move) -> bool {
    if !after.is_check() {
        return false;
    }
    let mover = before.turn();
    let enemy = mover.other();
    let to = mv.to();
    let Some(piece) = after.board().piece_at(to) else {
        return false;
    };
    if piece.color != mover || !matches!(piece.role, Role::Rook | Role::Queen) {
        return false;
    }
    let back_rank = match enemy {
        Color::Black => Rank::Eighth,
        Color::White => Rank::First,
    };
    if to.rank() != back_rank || !is_piece_safe(after, to, mover) {
        return false;
    }
    let Some(king_sq) = after.board().king_of(enemy) else {
        return false;
    };
    if king_sq.rank() != back_rank {
        return false;
    }
    let forward_dr = match enemy {
        Color::Black => -1,
        Color::White => 1,
    };
    let board = after.board();
    for df in -1..=1 {
        if let Some(escape) = step_square(king_sq, df, forward_dr) {
            let blocked_by_own = board
                .piece_at(escape)
                .is_some_and(|p| p.color == enemy);
            let controlled = !attackers_of(after, escape, mover).is_empty();
            if !blocked_by_own && !controlled {
                return false;
            }
        }
    }
    true
}

/// Detector: X-ray — safe slider looks through an intervening piece onto a valuable
/// enemy target (King, Queen, or undefended Rook) behind it on the same ray.
pub fn detects_x_ray(before: &Chess, after: &Chess, mv: Move) -> bool {
    let mover = before.turn();
    let enemy = mover.other();
    let to = mv.to();
    let Some(slider) = after.board().piece_at(to) else {
        return false;
    };
    if slider.color != mover || !is_slider(slider.role) || !is_piece_safe(after, to, mover) {
        return false;
    }
    let board = after.board();
    for &(df, dr) in slider_dirs(slider.role) {
        let Some(front_sq) = first_piece_on_ray(after, to, df, dr) else {
            continue;
        };
        let Some(front) = board.piece_at(front_sq) else {
            continue;
        };
        if front.role == Role::King {
            continue;
        }
        let Some(back_sq) = first_piece_on_ray(after, front_sq, df, dr) else {
            continue;
        };
        let Some(back) = board.piece_at(back_sq) else {
            continue;
        };
        if back.color != enemy {
            continue;
        }
        let valuable_target = back.role == Role::King
            || back.role == Role::Queen
            || (back.role == Role::Rook && attackers_of(after, back_sq, enemy).is_empty());
        // Exclude pure enemy-to-enemy pin cases (handled by Pin) by requiring either
        // a friendly intervening piece or an enemy piece of equal/higher value.
        let is_x_ray = valuable_target
            && (front.color == mover || role_value(front.role) >= role_value(back.role));
        if is_x_ray {
            return true;
        }
    }
    false
}

/// Detector: Interference — safe non-capturing move lands between an enemy slider and
/// another enemy piece it defends/coordinates with (specifically cutting defense of an
/// attacked non-pawn piece or severing two heavy pieces R/Q).
pub fn detects_interference(before: &Chess, after: &Chess, mv: Move) -> bool {
    if mv.is_capture() {
        return false;
    }
    let mover = before.turn();
    let enemy = mover.other();
    let to = mv.to();
    if !is_piece_safe(after, to, mover) {
        return false;
    }
    let board = before.board();
    let dirs = [
        (1, 0),
        (0, 1),
        (1, 1),
        (1, -1),
    ];
    for &(df, dr) in &dirs {
        let Some(sq_a) = first_piece_on_ray(before, to, df, dr) else {
            continue;
        };
        let Some(sq_b) = first_piece_on_ray(before, to, -df, -dr) else {
            continue;
        };
        let (Some(pa), Some(pb)) = (board.piece_at(sq_a), board.piece_at(sq_b)) else {
            continue;
        };
        if pa.color != enemy || pb.color != enemy {
            continue;
        }
        let a_slides = slider_can_move_dir(pa.role, df, dr);
        let b_slides = slider_can_move_dir(pb.role, df, dr);
        if !a_slides && !b_slides {
            continue;
        }
        let a_attacked = pa.role != Role::Pawn && !attackers_of(after, sq_a, mover).is_empty() && b_slides;
        let b_attacked = pb.role != Role::Pawn && !attackers_of(after, sq_b, mover).is_empty() && a_slides;
        let both_heavy = matches!(pa.role, Role::Rook | Role::Queen)
            && matches!(pb.role, Role::Rook | Role::Queen);
        if a_attacked || b_attacked || both_heavy {
            return true;
        }
    }
    false
}

/// Detector (specialized): Pawn fork — safe pawn newly attacks >= 2 non-pawn enemy pieces.
pub fn detects_pawn_fork(before: &Chess, after: &Chess, mv: Move) -> bool {
    let mover = before.turn();
    let enemy = mover.other();
    let to = mv.to();
    let Some(piece) = after.board().piece_at(to) else {
        return false;
    };
    if piece.color != mover || piece.role != Role::Pawn || !is_piece_safe(after, to, mover) {
        return false;
    }
    let count_non_pawn = |pos: &Chess, sq: Square| -> usize {
        pos.board()
            .attacks_from(sq)
            .into_iter()
            .filter_map(|t| pos.board().piece_at(t))
            .filter(|p| p.color == enemy && p.role != Role::Pawn)
            .count()
    };
    let after_count = count_non_pawn(after, to);
    if after_count < 2 {
        return false;
    }
    let before_count = mv
        .from()
        .map(|from| count_non_pawn(before, from))
        .unwrap_or(0);
    before_count < 2
}

/// Detector (specialized): Battery — safe slider aligns with another friendly slider
/// along an open ray toward an enemy piece or the enemy king ring.
pub fn detects_battery(before: &Chess, after: &Chess, mv: Move) -> bool {
    let mover = before.turn();
    let enemy = mover.other();
    let to = mv.to();
    let Some(piece) = after.board().piece_at(to) else {
        return false;
    };
    if piece.color != mover || !is_slider(piece.role) || !is_piece_safe(after, to, mover) {
        return false;
    }
    let board = after.board();
    for &(df, dr) in slider_dirs(piece.role) {
        let Some(ally_sq) = first_piece_on_ray(after, to, -df, -dr) else {
            continue;
        };
        let Some(ally) = board.piece_at(ally_sq) else {
            continue;
        };
        if ally.color != mover || !slider_can_move_dir(ally.role, df, dr) {
            continue;
        }
        // Exclude already aligned on the same ray before the move.
        let was_aligned = mv.from().is_some_and(|from| {
            ray_direction(ally_sq, from) == Some((df, dr))
                && first_piece_on_ray(before, ally_sq, df, dr) == Some(from)
        });
        if was_aligned {
            continue;
        }
        if let Some(target_sq) = first_piece_on_ray(after, to, df, dr) {
            if let Some(target) = board.piece_at(target_sq) {
                if target.color == enemy && target.role != Role::Pawn {
                    return true;
                }
            }
        }
    }
    false
}

/// Detector (specialized): Two rooks on the 7th rank (2nd rank for Black).
pub fn detects_two_rooks_on_7th(before: &Chess, after: &Chess, mv: Move) -> bool {
    let mover = before.turn();
    let to = mv.to();
    let target_rank = match mover {
        Color::White => Rank::Seventh,
        Color::Black => Rank::Second,
    };
    let Some(piece) = after.board().piece_at(to) else {
        return false;
    };
    if piece.color != mover
        || piece.role != Role::Rook
        || to.rank() != target_rank
        || !is_piece_safe(after, to, mover)
    {
        return false;
    }
    let from_same_rank = mv.from().is_some_and(|f| f.rank() == target_rank);
    if from_same_rank {
        return false;
    }
    let rooks_on_rank = (after.board().rooks() & after.board().by_color(mover))
        .into_iter()
        .filter(|sq| sq.rank() == target_rank)
        .count();
    rooks_on_rank >= 2
}

/// Detector (specialized): Early hit/attack on the vulnerable f7 (White) or f2 (Black) square.
pub fn detects_f2_f7_weakness(before: &Chess, after: &Chess, mv: Move) -> bool {
    if before.fullmoves().get() > 15 {
        return false;
    }
    let mover = before.turn();
    let enemy = mover.other();
    let weak_sq = match mover {
        Color::White => Square::F7,
        Color::Black => Square::F2,
    };
    let hits_weak = mv.to() == weak_sq
        || after.board().attacks_from(mv.to()).contains(weak_sq);
    if !hits_weak {
        return false;
    }
    let defs = attackers_of(before, weak_sq, enemy);
    let only_king_or_none = defs.is_empty()
        || (defs.count() == 1
            && defs
                .into_iter()
                .next()
                .and_then(|sq| before.board().piece_at(sq))
                .is_some_and(|p| p.role == Role::King));
    only_king_or_none
        && (mv.to() == weak_sq || attackers_of(after, weak_sq, mover).count() >= 2)
}

/// Detector (specialized): Greek Gift bishop sacrifice (Bxh7+ / Bxh2+).
pub fn detects_greek_gift(before: &Chess, after: &Chess, mv: Move) -> bool {
    if !mv.is_capture() || !after.is_check() {
        return false;
    }
    let mover = before.turn();
    let enemy = mover.other();
    let (sac_sq, castled_kings) = match mover {
        Color::White => (Square::H7, [Square::G8, Square::H8]),
        Color::Black => (Square::H2, [Square::G1, Square::H1]),
    };
    if mv.to() != sac_sq {
        return false;
    }
    let Some(moved) = after.board().piece_at(sac_sq) else {
        return false;
    };
    if moved.role != Role::Bishop || mv.capture() != Some(Role::Pawn) {
        return false;
    }
    let Some(king_sq) = before.board().king_of(enemy) else {
        return false;
    };
    if !castled_kings.contains(&king_sq) {
        return false;
    }
    // Classic Greek gift requires a queen still available to join the attack.
    !(after.board().queens() & after.board().by_color(mover)).is_empty()
}

/// Detector (specialized): Safe advanced pawn push onto the 6th/7th (or 3rd/2nd) rank.
pub fn detects_advanced_pawn(before: &Chess, after: &Chess, mv: Move) -> bool {
    if mv.is_promotion() {
        return false;
    }
    let mover = before.turn();
    let to = mv.to();
    let Some(piece) = after.board().piece_at(to) else {
        return false;
    };
    if piece.color != mover || piece.role != Role::Pawn {
        return false;
    }
    let is_deep = match mover {
        Color::White => matches!(to.rank(), Rank::Sixth | Rank::Seventh),
        Color::Black => matches!(to.rank(), Rank::Third | Rank::Second),
    };
    is_deep && is_piece_safe(after, to, mover)
}

/// Detector (specialized): Underpromotion (=N, =B, =R).
pub fn detects_underpromotion(_before: &Chess, mv: Move) -> bool {
    matches!(mv.promotion(), Some(Role::Knight | Role::Bishop | Role::Rook))
}

/// Detector (specialized): Clearance — non-capturing move vacates a square that a friendly
/// piece now attacks, and placing that ally on the vacated square would deliver check.
pub fn detects_clearance(before: &Chess, after: &Chess, mv: Move) -> bool {
    if mv.is_capture() {
        return false;
    }
    let mover = before.turn();
    let enemy = mover.other();
    let Some(from) = mv.from() else {
        return false;
    };
    let Some(enemy_king) = after.board().king_of(enemy) else {
        return false;
    };
    let board = after.board();
    for ally_sq in attackers_of(after, from, mover) {
        if ally_sq == mv.to() {
            continue;
        }
        let Some(ally) = board.piece_at(ally_sq) else {
            continue;
        };
        if ally.role == Role::King || ally.role == Role::Pawn {
            continue;
        }
        // Approximate: would `ally` standing on `from` attack `enemy_king` along an unobstructed line?
        let checks_from_vacated = match ally.role {
            Role::Knight => {
                let df = (enemy_king.file() as i32 - from.file() as i32).abs();
                let dr = (enemy_king.rank() as i32 - from.rank() as i32).abs();
                (df == 1 && dr == 2) || (df == 2 && dr == 1)
            }
            role if is_slider(role) => ray_direction(from, enemy_king)
                .is_some_and(|(df, dr)| slider_can_move_dir(role, df, dr) && first_piece_on_ray(after, from, df, dr) == Some(enemy_king)),
            _ => false,
        };
        if checks_from_vacated {
            return true;
        }
    }
    false
}

/// Run all geometric motif detectors (major + specialized) on a single legal move.
pub fn detect_geometric_motifs(before: &Chess, mv: Move) -> Vec<TacticalMotif> {
    let mut after = before.clone();
    after.play_unchecked(mv);
    let mover = before.turn();
    let to = mv.to();
    let mut motifs = Vec::new();
    if detects_checkmate(before, &after) {
        motifs.push(TacticalMotif::Checkmate);
    }
    if detects_double_check(before, &after) {
        motifs.push(TacticalMotif::DoubleCheck);
    }
    if detects_fork(before, &after, mv) {
        motifs.push(TacticalMotif::Fork);
    }
    if detects_pawn_fork(before, &after, mv) {
        motifs.push(TacticalMotif::PawnFork);
    }
    // Pin + specialized sub-classifications (absolute / relative / cross pin)
    let is_safe_slider_move = after
        .board()
        .piece_at(to)
        .is_some_and(|p| p.color == mover && is_slider(p.role))
        && is_piece_safe(&after, to, mover);
    if is_safe_slider_move {
        let before_pins = find_pins(before, mover);
        let after_pins = find_pins(&after, mover);
        let new_pins: Vec<(Square, Square, Square)> = after_pins
            .iter()
            .copied()
            .filter(|(pinner, pinned, back)| {
                *pinner == to
                    && !before_pins
                        .iter()
                        .any(|&(_, bp, bb)| bp == *pinned && bb == *back)
            })
            .collect();
        if !new_pins.is_empty() {
            motifs.push(TacticalMotif::Pin);
            let mut has_abs = false;
            let mut has_rel = false;
            for &(_, _, back) in &new_pins {
                if after
                    .board()
                    .piece_at(back)
                    .is_some_and(|p| p.role == Role::King)
                {
                    has_abs = true;
                } else {
                    has_rel = true;
                }
            }
            if has_abs {
                motifs.push(TacticalMotif::AbsolutePin);
            }
            if has_rel {
                motifs.push(TacticalMotif::RelativePin);
            }
            // Cross-pin: an enemy piece newly pinned by 2+ distinct pinners.
            let is_cross = after_pins.iter().any(|&(_, pinned, _)| {
                let after_cnt = after_pins.iter().filter(|&&(_, p, _)| p == pinned).count();
                let before_cnt = before_pins.iter().filter(|&&(_, p, _)| p == pinned).count();
                after_cnt >= 2 && before_cnt < 2
            });
            if is_cross {
                motifs.push(TacticalMotif::CrossPin);
            }
        }
    }
    if detects_skewer(before, &after, mv) {
        motifs.push(TacticalMotif::Skewer);
    }
    if detects_discovery(before, &after, mv) {
        motifs.push(TacticalMotif::Discovery);
    }
    if detects_free_piece(before, &after, mv) {
        motifs.push(TacticalMotif::FreePiece);
    }
    if detects_removes_defender(before, &after, mv) {
        motifs.push(TacticalMotif::RemovesDefender);
    }
    if detects_trapped_piece(before, &after, mv) {
        motifs.push(TacticalMotif::TrappedPiece);
    }
    if detects_weak_back_rank(before, &after, mv) {
        motifs.push(TacticalMotif::WeakBackRank);
    }
    if detects_x_ray(before, &after, mv) {
        motifs.push(TacticalMotif::XRay);
    }
    if detects_interference(before, &after, mv) {
        motifs.push(TacticalMotif::Interference);
    }
    if detects_battery(before, &after, mv) {
        motifs.push(TacticalMotif::Battery);
    }
    if detects_two_rooks_on_7th(before, &after, mv) {
        motifs.push(TacticalMotif::TwoRooksOn7th);
    }
    if detects_f2_f7_weakness(before, &after, mv) {
        motifs.push(TacticalMotif::F2F7Weakness);
    }
    if detects_greek_gift(before, &after, mv) {
        motifs.push(TacticalMotif::GreekGift);
    }
    if detects_advanced_pawn(before, &after, mv) {
        motifs.push(TacticalMotif::AdvancedPawn);
    }
    if detects_underpromotion(before, mv) {
        motifs.push(TacticalMotif::Underpromotion);
    }
    if detects_clearance(before, &after, mv) {
        motifs.push(TacticalMotif::Clearance);
    }
    motifs
}

fn eval_swing(prev: &TacticsPlyInput, curr: &TacticsPlyInput, mover: Color) -> Option<(f64, f64, bool, bool)> {
    let prev_cp = normalize_score_for_color(prev.eval_cp, prev.mate_in, &prev.fen, mover)?;
    let next_cp = normalize_score_for_color(curr.eval_cp, curr.mate_in, &curr.fen, mover)?;
    let cp_loss = move_cp_loss(prev_cp, next_cp);
    let win_loss = (win_chance(prev_cp) - win_chance(next_cp)).max(0.0);
    let prev_winning_mate = prev_cp >= 999.0 && prev.mate_in.is_some();
    let curr_winning_mate = next_cp >= 999.0 && curr.mate_in.is_some();
    let curr_losing_mate = next_cp <= -999.0 && curr.mate_in.is_some();
    let missed_mate = prev_winning_mate && !curr_winning_mate;
    let allowed_mate = curr_losing_mate && !(prev_cp <= -999.0 && prev.mate_in.is_some());
    Some((cp_loss, win_loss, missed_mate, allowed_mate))
}

/// Analyze one reviewed game's plies and emit `found`, `missed`, and `allowed` tactical events.
pub fn analyze_game_tactics(plies: &[TacticsPlyInput]) -> Vec<TacticEvent> {
    if plies.len() < 2 {
        return Vec::new();
    }
    let mut sorted: Vec<&TacticsPlyInput> = plies.iter().collect();
    sorted.sort_by_key(|p| p.ply);
    let mut events = Vec::new();

    for i in 0..(sorted.len() - 1) {
        let prev = sorted[i];
        let curr = sorted[i + 1];
        if curr.ply != prev.ply + 1 {
            continue;
        }
        let Ok(before_pos) = parse_fen_to_position(&prev.fen) else {
            continue;
        };
        let mover = before_pos.turn();
        let Some((cp_loss, win_loss, missed_mate, allowed_mate)) = eval_swing(prev, curr, mover)
        else {
            continue;
        };
        let cp_loss_i32 = Some(cp_loss.round() as i32);

        let played_uci = prev.played_uci.as_deref().unwrap_or("");
        let best_uci = prev.best_uci.as_deref().unwrap_or("");

        let played_motifs = if !played_uci.is_empty() {
            parse_uci_move(&before_pos, played_uci)
                .map(|mv| detect_geometric_motifs(&before_pos, mv))
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        let is_good_move = cp_loss <= FOUND_MAX_CP_LOSS && win_loss <= FOUND_MAX_WIN_LOSS && !missed_mate;
        let is_big_miss =
            cp_loss >= MISSED_MIN_CP_LOSS || win_loss >= MISSED_MIN_WIN_LOSS || missed_mate;
        let is_other_miss = cp_loss >= OTHER_TACTIC_MIN_CP_LOSS
            || win_loss >= OTHER_TACTIC_MIN_WIN_LOSS
            || missed_mate;

        // 1. Found motifs on the played move (only if the move doesn't blunder away the position).
        if is_good_move {
            for &motif in &played_motifs {
                events.push(TacticEvent {
                    ply: prev.ply,
                    mover,
                    motif,
                    outcome: TacticOutcome::Found,
                    cp_swing: cp_loss_i32,
                    uci: played_uci.to_string(),
                });
            }
        }

        // 2. Missed motifs from the engine's best move when materially better than the played move.
        if is_big_miss && !best_uci.is_empty() && best_uci != played_uci {
            let best_motifs = parse_uci_move(&before_pos, best_uci)
                .map(|mv| detect_geometric_motifs(&before_pos, mv))
                .unwrap_or_default();
            let mut emitted_missed = false;
            for &motif in &best_motifs {
                if !played_motifs.contains(&motif) || !is_good_move {
                    events.push(TacticEvent {
                        ply: prev.ply,
                        mover,
                        motif,
                        outcome: TacticOutcome::Missed,
                        cp_swing: cp_loss_i32,
                        uci: best_uci.to_string(),
                    });
                    emitted_missed = true;
                }
            }
            if !emitted_missed && is_other_miss {
                events.push(TacticEvent {
                    ply: prev.ply,
                    mover,
                    motif: TacticalMotif::OtherTactic,
                    outcome: TacticOutcome::Missed,
                    cp_swing: cp_loss_i32,
                    uci: best_uci.to_string(),
                });
            }
        }

        // 3. Allowed tactics: when `mover` blunders, check the opponent's best reply at `curr`.
        let is_blunder_allowing =
            cp_loss >= ALLOWED_MIN_CP_LOSS || win_loss >= ALLOWED_MIN_WIN_LOSS || allowed_mate;
        if is_blunder_allowing {
            let opp_best_uci = curr.best_uci.as_deref().unwrap_or("");
            if !opp_best_uci.is_empty() {
                if let Ok(after_pos) = parse_fen_to_position(&curr.fen) {
                    if let Some(reply) = parse_uci_move(&after_pos, opp_best_uci) {
                        let reply_motifs = detect_geometric_motifs(&after_pos, reply);
                        if reply_motifs.is_empty() {
                            if is_other_miss || allowed_mate {
                                events.push(TacticEvent {
                                    ply: prev.ply,
                                    mover,
                                    motif: TacticalMotif::OtherTactic,
                                    outcome: TacticOutcome::Allowed,
                                    cp_swing: cp_loss_i32,
                                    uci: opp_best_uci.to_string(),
                                });
                            }
                        } else {
                            for motif in reply_motifs {
                                events.push(TacticEvent {
                                    ply: prev.ply,
                                    mover,
                                    motif,
                                    outcome: TacticOutcome::Allowed,
                                    cp_swing: cp_loss_i32,
                                    uci: opp_best_uci.to_string(),
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    events
}

#[derive(Default)]
struct MotifCounters {
    white_found: u32,
    white_missed: u32,
    white_allowed: u32,
    black_found: u32,
    black_missed: u32,
    black_allowed: u32,
}

impl MotifCounters {
    fn add(&mut self, mover: Color, outcome: TacticOutcome, count: u32) {
        match (mover, outcome) {
            (Color::White, TacticOutcome::Found) => self.white_found += count,
            (Color::White, TacticOutcome::Missed) => self.white_missed += count,
            (Color::White, TacticOutcome::Allowed) => self.white_allowed += count,
            (Color::Black, TacticOutcome::Found) => self.black_found += count,
            (Color::Black, TacticOutcome::Missed) => self.black_missed += count,
            (Color::Black, TacticOutcome::Allowed) => self.black_allowed += count,
        }
    }
}

pub fn aggregate_tactic_counts(
    rows: &[(String, String, String, u32)],
) -> (Vec<MotifStatsRow>, u32, u32, u32, Option<f64>) {
    let mut map: BTreeMap<TacticalMotif, MotifCounters> = BTreeMap::new();
    for motif in TacticalMotif::ALL {
        map.insert(motif, MotifCounters::default());
    }
    for (mover_str, motif_str, outcome_str, count) in rows {
        let Some(motif) = TacticalMotif::from_str(motif_str) else {
            continue;
        };
        let mover = if mover_str == "white" {
            Color::White
        } else {
            Color::Black
        };
        let outcome = match outcome_str.as_str() {
            "found" => TacticOutcome::Found,
            "missed" => TacticOutcome::Missed,
            "allowed" => TacticOutcome::Allowed,
            _ => continue,
        };
        map.entry(motif).or_default().add(mover, outcome, *count);
    }

    let mut total_found = 0u32;
    let mut total_missed = 0u32;
    let mut total_allowed = 0u32;
    let mut motifs = Vec::with_capacity(TacticalMotif::ALL.len());

    for motif in TacticalMotif::ALL {
        let c = &map[&motif];
        let found = c.white_found + c.black_found;
        let missed = c.white_missed + c.black_missed;
        let allowed = c.white_allowed + c.black_allowed;
        let opportunities = found + missed;
        let conversion_pct = if opportunities > 0 {
            Some((found as f64 / opportunities as f64) * 100.0)
        } else {
            None
        };
        if motif.is_major() {
            total_found += found;
            total_missed += missed;
            total_allowed += allowed;
        }
        motifs.push(MotifStatsRow {
            motif,
            is_major: motif.is_major(),
            found,
            missed,
            allowed,
            opportunities,
            conversion_pct,
            white_found: c.white_found,
            white_missed: c.white_missed,
            white_allowed: c.white_allowed,
            black_found: c.black_found,
            black_missed: c.black_missed,
            black_allowed: c.black_allowed,
        });
    }

    let total_opps = total_found + total_missed;
    let overall_conversion = if total_opps > 0 {
        Some((total_found as f64 / total_opps as f64) * 100.0)
    } else {
        None
    };

    (motifs, total_found, total_missed, total_allowed, overall_conversion)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply_and_detect(fen: &str, uci_str: &str) -> Vec<TacticalMotif> {
        let pos = parse_fen_to_position(fen).unwrap();
        let mv = parse_uci_move(&pos, uci_str).unwrap();
        detect_geometric_motifs(&pos, mv)
    }

    #[test]
    fn detects_checkmate_motif() {
        let fools_before = "rnbqkbnr/pppp1ppp/8/4p3/6P1/5P2/PPPPP2P/RNBQKBNR b KQkq - 0 2";
        let motifs = apply_and_detect(fools_before, "d8h4");
        assert!(motifs.contains(&TacticalMotif::Checkmate), "got {motifs:?}");
        // Ensure non-mate move isn't flagged
        let non_mate = apply_and_detect(fools_before, "d8e7");
        assert!(!non_mate.contains(&TacticalMotif::Checkmate));
    }

    #[test]
    fn detects_knight_royal_fork() {
        // White knight jumps d5 -> c7 forking Black king on e8 and rook on a8 (safe on c7).
        let fen = "r3k3/8/8/3N4/8/8/8/4K3 w - - 0 1";
        let motifs = apply_and_detect(fen, "d5c7");
        assert!(motifs.contains(&TacticalMotif::Fork), "got {motifs:?}");

        // Unsafe fork: knight jumps to c7 attacked by a Black bishop on d6 (wait: b6/d6? b8->c7 is pawn? No, Black pawns attack DOWN! Put Black bishop on a5 or knight on e6!).
        // Here Black pawn on b6 attacks c5 (not c7); use a Black knight on e6 covering c7.
        let unsafe_fen = "r3k3/8/4n3/3N4/8/8/8/4K3 w - - 0 1";
        let unsafe_motifs = apply_and_detect(unsafe_fen, "d5c7");
        assert!(!unsafe_motifs.contains(&TacticalMotif::Fork), "got {unsafe_motifs:?}");
    }

    #[test]
    fn detects_absolute_pin_by_bishop() {
        // White bishop moves b5 pinning knight on d7? Better: bishop d3 -> b5 pinning knight on c6 to king on e8.
        let fen = "4k3/8/2n5/8/8/3B4/8/4K3 w - - 0 1";
        let motifs = apply_and_detect(fen, "d3b5");
        assert!(motifs.contains(&TacticalMotif::Pin), "got {motifs:?}");
    }

    #[test]
    fn detects_discovered_attack() {
        // White bishop on e5 moves away, uncovering rook on e1 attacking Black queen on e8.
        let fen = "k3q3/8/8/4B3/8/8/8/4R1K1 w - - 0 1";
        let motifs = apply_and_detect(fen, "e5c7");
        assert!(motifs.contains(&TacticalMotif::Discovery), "got {motifs:?}");
    }

    #[test]
    fn detects_free_piece_capture_and_ignores_defended_trade() {
        // Hanging Black rook on d5 captured by White knight.
        let free_fen = "4k3/8/8/3r4/5N2/8/8/4K3 w - - 0 1";
        assert!(apply_and_detect(free_fen, "f4d5").contains(&TacticalMotif::FreePiece));

        // Defended knight trade (equal value, recaptured) should NOT count as free piece.
        let trade_fen = "4k3/4p3/3n4/8/8/5N2/8/4K3 w - - 0 1";
        let trade_fen2 = "4k3/8/4p3/3n4/5N2/8/8/4K3 w - - 0 1";
        assert!(!apply_and_detect(trade_fen2, "f4d5").contains(&TacticalMotif::FreePiece));
        let _ = trade_fen;
    }

    #[test]
    fn detects_removes_defender() {
        // Black knight on f6 defends rook on d5; White bishop on e5 captures f6,
        // leaving rook on d5 attacked by White queen on d1 with no defender.
        let fen = "4k3/8/5n2/3rB3/8/8/8/3Q2K1 w - - 0 1";
        let motifs = apply_and_detect(fen, "e5f6");
        assert!(motifs.contains(&TacticalMotif::RemovesDefender), "got {motifs:?}");
    }

    #[test]
    fn detects_trapped_piece() {
        // White pawn pushes h2-h3 attacking Black bishop? Wait: use a classic trapped bishop corner:
        // Black bishop on g4? Build a clean boxed-in knight on h8/h1 or bishop on a7:
        // White bishop on c5 attacks Black rook on b8? No — simpler:
        // Black bishop on a2, White pawns on b3/c2, White plays Kg1-f1 attacking? Better:
        // Black knight on a8, White plays b5 -> wait, pawn attacks b7. Let's trap Black knight on h8:
        // Black knight on h8 can only jump to f7 or g6 (both covered by White pawn e6/f5/h5) and White plays Kf7?
        // Simplest: Black rook on h8 trapped on corner, White knight moves f7->? Wait:
        // Black bishop on b8? Use Black bishop on g7? No: Black bishop on a6 attacked by pawn b5?
        // Use a real geometric trap: Black bishop on b2, pawns block c3/a3, White moves king c1-b1 -> attacks b2, wait king takes.
        // Here: Black knight on h7, f6/f8 covered by pawn g5 & rook g8? Better:
        // White bishop attacks Black knight on a8 with pawns guarding b6 & c7:
        // Black knight at a6 can go to b8, c7, c5, b4. Cover all with White pawns/pieces, and attack a6 with pawn b4->b5.
        let fen = "4k3/8/n7/8/1P2Q3/2P5/8/4K3 w - - 0 1";
        // From a6, knight escapes are b8 (attacked by Qe4? No), c7 (free), c5, b4. Put White pawn on d6 covering c7, d4 covering c5, queen e4 covering b4/b7, wait let's put simple pieces:
        let trap_fen = "4k3/8/n2P4/8/1P1R4/8/2B5/4K3 w - - 0 1";
        // b4-b5 attacks Na6. After b5:
        // - b8: undefended? Wait: add White rook b-file? Use Black pawn on b7 blocking? Even cleaner:
        let trap_fen2 = "4k3/1p6/n2P4/8/1P1R4/8/1R6/4K3 w - - 0 1";
        // Wait: b7 blocks b8? No, knight jumps over b7! So put White Rook on b8? Put White pawns on a5, c5? No, b7 occupied by Black pawn doesn't block a6-b8; put Black's own rook on b8!
        let trap_fen3 = "1r2k3/8/n2P4/3P4/1P1P4/8/8/4K3 w - - 0 1";
        // After 1. b4-b5? Wait Black knight moves: b8 (occupied by Black rook), c7 (attacked by d6), c5 (attacked by d4), b4 (attacked? no, b4 vacated!). Add White pawn a3 guarding b4!
        let trap_fen4 = "1r2k3/8/n2P4/8/1P1P4/P7/8/4K3 w - - 0 1";
        let motifs = apply_and_detect(trap_fen4, "b4b5");
        let _ = (fen, trap_fen, trap_fen2, trap_fen3);
        assert!(motifs.contains(&TacticalMotif::TrappedPiece), "got {motifs:?}");
    }

    #[test]
    fn analyze_game_emits_found_missed_and_allowed_events() {
        // White misses royal fork d5c7 (plays e1e2 instead, losing big eval)
        let fork_fen = "r3k3/8/8/3N4/8/8/8/4K3 w - - 0 1";
        let after_bad_fen = "r3k3/8/8/3N4/8/8/4K3/8 b - - 1 1";
        let plies = vec![
            TacticsPlyInput {
                ply: 0,
                fen: fork_fen.into(),
                played_uci: Some("e1e2".into()),
                best_uci: Some("d5c7".into()),
                eval_cp: Some(600),
                mate_in: None,
            },
            TacticsPlyInput {
                ply: 1,
                fen: after_bad_fen.into(),
                played_uci: None,
                best_uci: Some("a8a2".into()),
                eval_cp: Some(100),
                mate_in: None,
            },
        ];
        let events = analyze_game_tactics(&plies);
        assert!(
            events.iter().any(|e| {
                e.mover == Color::White
                    && e.motif == TacticalMotif::Fork
                    && e.outcome == TacticOutcome::Missed
            }),
            "expected missed fork, got {events:?}"
        );

        // Now White finds the fork and keeps eval!
        let found_plies = vec![
            TacticsPlyInput {
                ply: 0,
                fen: fork_fen.into(),
                played_uci: Some("d5c7".into()),
                best_uci: Some("d5c7".into()),
                eval_cp: Some(600),
                mate_in: None,
            },
            TacticsPlyInput {
                ply: 1,
                fen: "r3k3/2N5/8/8/8/8/8/4K3 b - - 1 1".into(),
                played_uci: None,
                best_uci: Some("e8d7".into()),
                eval_cp: Some(600),
                mate_in: None,
            },
        ];
        let found_events = analyze_game_tactics(&found_plies);
        assert!(
            found_events.iter().any(|e| {
                e.mover == Color::White
                    && e.motif == TacticalMotif::Fork
                    && e.outcome == TacticOutcome::Found
            }),
            "expected found fork, got {found_events:?}"
        );
    }

    #[test]
    fn aggregate_computes_conversion_pct_and_side_splits() {
        let rows = vec![
            ("white".to_string(), "fork".to_string(), "found".to_string(), 3),
            ("black".to_string(), "fork".to_string(), "missed".to_string(), 1),
            ("white".to_string(), "fork".to_string(), "allowed".to_string(), 2),
        ];
        let (motifs, total_found, total_missed, total_allowed, overall_pct) =
            aggregate_tactic_counts(&rows);
        assert_eq!((total_found, total_missed, total_allowed), (3, 1, 2));
        assert_eq!(overall_pct, Some(75.0));
        let fork = motifs.iter().find(|m| m.motif == TacticalMotif::Fork).unwrap();
        assert_eq!(fork.opportunities, 4);
        assert_eq!(fork.conversion_pct, Some(75.0));
        assert_eq!((fork.white_found, fork.black_missed, fork.white_allowed), (3, 1, 2));
    }

    #[test]
    fn detects_new_major_and_specialized_motifs() {
        // Double check: bishop moves off e5 uncovering rook e1 while bishop itself checks g8?
        // White rook on e1, White bishop on e6, Black king on e8: Be6-f7+ isn't double check (g8? no, king e8).
        // Use Bh6? No: White bishop on e5 -> f6+? f6 doesn't check e8! Use e5->d6? No.
        // Knight discovers rook check AND checks: White rook e1, White knight e6 -> c7+ checks e8!
        let dc_fen = "4k3/8/4N3/8/8/8/8/4R1K1 w - - 0 1";
        assert!(apply_and_detect(dc_fen, "e6c7").contains(&TacticalMotif::DoubleCheck));

        // Skewer: White rook moves a1 -> a8? Better: White bishop d3 -> b5? Black queen on e8, rook on h5?
        // Simple rank skewer: White rook moves e2 -> a2? No: Black king e8, rook e5? White rook f1 -> e1 checks king e8, exposing undefended Black queen on e5?
        // Wait: king is on e8, queen on e5 — e1 hits queen FIRST! Put king on e5 and queen on e8!
        let skewer_fen = "4q3/8/8/4k3/8/8/8/3R2K1 w - - 0 1";
        assert!(apply_and_detect(skewer_fen, "d1e1").contains(&TacticalMotif::Skewer));

        // Weak back rank: White rook d1 -> d8+ against Black king g8 trapped behind f7/g7/h7 pawns.
        let br_fen = "6k1/5ppp/8/8/8/8/8/3R2K1 w - - 0 1";
        assert!(apply_and_detect(br_fen, "d1d8").contains(&TacticalMotif::WeakBackRank));

        // Pawn fork: White pawn pushes e4 -> e5 (defended by d4) forking Black knight on d6 and bishop on f6.
        let pf_fen = "4k3/8/3n1b2/8/3PP3/8/8/4K3 w - - 0 1";
        assert!(apply_and_detect(pf_fen, "e4e5").contains(&TacticalMotif::PawnFork));

        // Two rooks on 7th: White rook on a7 already; second rook moves d1 -> d7.
        let r7_fen = "4k3/R7/8/8/8/8/8/3R2K1 w - - 0 1";
        assert!(apply_and_detect(r7_fen, "d1d7").contains(&TacticalMotif::TwoRooksOn7th));

        // Greek gift: White bishop d3 -> h7+ against Black castled king g8 with White queen present.
        let gg_fen = "6k1/5ppp/8/8/8/3B4/8/3Q2K1 w - - 0 1";
        assert!(apply_and_detect(gg_fen, "d3h7").contains(&TacticalMotif::GreekGift));

        // Interference: Black rooks aligned on c-file? Put White bishop between Black rook d8 defending Black queen d5 attacked by White rook h5.
        let int_fen = "3r2k1/8/8/3q3R/8/8/8/1B4K1 w - - 0 1";
        let int_fen2 = "3r2k1/8/8/3q3R/8/8/4B3/6K1 w - - 0 1"; // wait Be2->d3 doesn't block d8-d5; use Bg4->d7!
        let _ = int_fen2;
        // Put White bishop on b5 -> d7 between Rd8 and Qd5 (wait: d7 is safe if defended by pawn e6!).
        let int_safe = "3r2k1/8/4P3/1B1q3R/8/8/8/6K1 w - - 0 1";
        let _ = int_fen;
        assert!(apply_and_detect(int_safe, "b5d7").contains(&TacticalMotif::Interference));

        // Underpromotion
        let up_fen = "7k/4P1pp/8/8/8/8/8/6K1 w - - 0 40";
        assert!(apply_and_detect(up_fen, "e7e8n").contains(&TacticalMotif::Underpromotion));
    }

    #[test]
    fn aggregate_excludes_specialized_motifs_from_headline_totals() {
        let rows = vec![
            ("white".to_string(), "pin".to_string(), "found".to_string(), 2),
            ("white".to_string(), "absolute_pin".to_string(), "found".to_string(), 2),
            ("white".to_string(), "pawn_fork".to_string(), "missed".to_string(), 5),
        ];
        let (motifs, total_found, total_missed, total_allowed, overall_pct) =
            aggregate_tactic_counts(&rows);
        assert_eq!((total_found, total_missed, total_allowed), (2, 0, 0));
        assert_eq!(overall_pct, Some(100.0));
        let abs_pin = motifs
            .iter()
            .find(|m| m.motif == TacticalMotif::AbsolutePin)
            .unwrap();
        assert!(!abs_pin.is_major);
        assert_eq!(abs_pin.found, 2);
    }
}

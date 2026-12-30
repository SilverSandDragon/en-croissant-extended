//! Tactical motif detectors (Tactics v3) and versioned aggregation.
//!
//! Every motif detector is pure, deterministic, and independently unit-testable
//! using `shakmaty` positions, legal Static Exchange Evaluation (SEE), recapture
//! context, and optional multi-ply principal-variation (`pv_uci`) lookahead.
//! Results are heuristic estimates derived from saved engine evaluations and PVs;
//! they never modify `reviewed_plies` or re-run Stockfish.

use crate::advanced_stats_metrics::{
    move_cp_loss, normalize_score_for_color, win_chance, PlyEvalRecord,
};
use crate::engine::parse_fen_to_position;
use serde::Serialize;
use shakmaty::{
    uci::UciMove, Bitboard, CastlingMode, Chess, Color, EnPassantMode, File, FromSetup, Move,
    Position, Rank, Role, Square,
};
use specta::Type;
use std::collections::BTreeMap;

/// Bumped whenever tactical motif definitions or thresholds change.
/// Changing this only refreshes derived `tactics_events`; `reviewed_plies` stay valid.
/// v3: upgrades all detectors with legal Static Exchange Evaluation (SEE, respecting
/// pinned defenders and multi-attacker chains), filters routine recaptures out of
/// `free_piece`, excludes dead blocked-pawn pins, adds 2-ply legal trap verification,
/// adds 3-ply PV combination lookahead, and adds specialized `deflection`,
/// `overloaded_defender`, `zwischenzug`, and `discovered_check` detectors (28 motifs).
pub const TACTICS_RULES_VERSION: i64 = 3;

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
    Deflection,
    OverloadedDefender,
    Zwischenzug,
    DiscoveredCheck,
}

impl TacticalMotif {
    pub const ALL: [TacticalMotif; 28] = [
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
        Self::Deflection,
        Self::OverloadedDefender,
        Self::Zwischenzug,
        Self::DiscoveredCheck,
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
            Self::Deflection => "deflection",
            Self::OverloadedDefender => "overloaded_defender",
            Self::Zwischenzug => "zwischenzug",
            Self::DiscoveredCheck => "discovered_check",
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
            "deflection" => Some(Self::Deflection),
            "overloaded_defender" => Some(Self::OverloadedDefender),
            "zwischenzug" => Some(Self::Zwischenzug),
            "discovered_check" => Some(Self::DiscoveredCheck),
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
    pub pv_uci: Option<String>,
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

/// Optional context from the preceding ply and engine PV line to eliminate
/// recapture false-positives and unlock multi-ply tactical combinations.
#[derive(Debug, Clone, Copy, Default)]
pub struct MoveTacticContext<'a> {
    pub prev_capture_sq: Option<Square>,
    pub prev_captured_val: i32,
    pub pv_uci: Option<&'a str>,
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

pub(crate) fn role_value(role: Role) -> i32 {
    match role {
        Role::Pawn => 1,
        Role::Knight => 3,
        Role::Bishop => 3,
        Role::Rook => 5,
        Role::Queen => 9,
        Role::King => 100,
    }
}

pub(crate) fn is_slider(role: Role) -> bool {
    matches!(role, Role::Bishop | Role::Rook | Role::Queen)
}

pub(crate) fn parse_uci_move(pos: &Chess, uci_str: &str) -> Option<Move> {
    let uci = UciMove::from_ascii(uci_str.as_bytes()).ok()?;
    uci.to_move(pos).ok()
}

pub(crate) fn attackers_of(pos: &Chess, square: Square, by_color: Color) -> Bitboard {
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

/// Legal Static Exchange Evaluation (SEE) on `target` for `pos.turn()`.
/// Uses `pos.legal_moves()` so pinned defenders and illegal king captures are
/// automatically excluded, and multi-attacker chains (2 vs 1) are resolved accurately.
pub fn see_gain_for_turn(pos: &Chess, target: Square) -> i32 {
    let Some(victim) = pos.board().piece_at(target) else {
        return 0;
    };
    if victim.role == Role::King || victim.color == pos.turn() {
        return 0;
    }
    // Fast pre-check: if no raw pseudo-legal attacker exists, no legal capture exists.
    if attackers_of(pos, target, pos.turn()).is_empty() && victim.role != Role::Pawn {
        return 0;
    }
    let legal = pos.legal_moves();
    let best_capture = legal
        .iter()
        .copied()
        .filter(|m| m.to() == target && m.is_capture())
        .min_by_key(|m| role_value(m.role()));
    let Some(mv) = best_capture else {
        return 0;
    };
    let gained = role_value(victim.role)
        + mv.promotion()
            .map(|p| role_value(p) - role_value(Role::Pawn))
            .unwrap_or(0);
    let mut next = pos.clone();
    next.play_unchecked(mv);
    (gained - see_gain_for_turn(&next, target)).max(0)
}

/// Flip side-to-move when legal (i.e. when the new non-moving side's king is not currently in check)
/// so we can evaluate `by_color`'s immediate legal SEE threat on any enemy square.
pub(crate) fn position_with_turn(pos: &Chess, desired_turn: Color) -> Option<Chess> {
    if pos.turn() == desired_turn {
        return Some(pos.clone());
    }
    if pos.is_check() {
        return None;
    }
    let mut setup = pos.to_setup(EnPassantMode::Legal);
    setup.turn = desired_turn;
    setup.ep_square = None;
    Chess::from_setup(setup, CastlingMode::Standard).ok()
}

/// Maximum net material `by_color` could win by initiating captures on `target` right now.
pub fn see_threat_by(pos: &Chess, target: Square, by_color: Color) -> i32 {
    if let Some(turned) = position_with_turn(pos, by_color) {
        return see_gain_for_turn(&turned, target);
    }
    // Fallback when `pos.is_check()` prevents flipping turn: pseudo-legal lowest-attacker check.
    let Some(victim) = pos.board().piece_at(target) else {
        return 0;
    };
    if victim.color == by_color || victim.role == Role::King {
        return 0;
    }
    let atk = attackers_of(pos, target, by_color);
    if atk.is_empty() {
        return 0;
    }
    let def = attackers_of(pos, target, victim.color);
    if def.is_empty() {
        return role_value(victim.role);
    }
    if let Some(min_atk) = lowest_attacker_value(pos, target, by_color) {
        (role_value(victim.role) - min_atk).max(0)
    } else {
        0
    }
}

/// True if `piece_sq` (occupied by `mover` right after `mover`'s move, so `after.turn() == mover.other()`)
/// cannot be profitably captured by the opponent via legal SEE.
pub(crate) fn is_piece_safe(after: &Chess, piece_sq: Square, mover: Color) -> bool {
    let Some(piece) = after.board().piece_at(piece_sq) else {
        return true;
    };
    if piece.color != mover {
        return true;
    }
    if after.turn() == mover.other() {
        see_gain_for_turn(after, piece_sq) == 0
    } else {
        see_threat_by(after, piece_sq, mover.other()) == 0
    }
}

/// True if `sq` (occupied by `defender`) is currently hanging or losing material (>= `min_gain`)
/// to `defender.other()` via legal SEE.
pub(crate) fn is_square_losing_see(pos: &Chess, sq: Square, defender: Color, min_gain: i32) -> bool {
    let Some(piece) = pos.board().piece_at(sq) else {
        return false;
    };
    if piece.color != defender || piece.role == Role::King {
        return false;
    }
    see_threat_by(pos, sq, defender.other()) >= min_gain
}

/// Unit step `(df, dr)` between two squares if they share a rank, file, or diagonal.
pub(crate) fn ray_direction(from: Square, to: Square) -> Option<(i32, i32)> {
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

pub(crate) fn slider_can_move_dir(role: Role, df: i32, dr: i32) -> bool {
    match role {
        Role::Rook => df == 0 || dr == 0,
        Role::Bishop => df.abs() == dr.abs(),
        Role::Queen => df == 0 || dr == 0 || df.abs() == dr.abs(),
        _ => false,
    }
}

pub(crate) fn step_square(sq: Square, df: i32, dr: i32) -> Option<Square> {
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
pub(crate) fn first_piece_on_ray(pos: &Chess, start: Square, df: i32, dr: i32) -> Option<Square> {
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

pub(crate) fn slider_dirs(role: Role) -> &'static [(i32, i32)] {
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

/// Detector 1: Immediate checkmate.
pub fn detects_checkmate(_before: &Chess, after: &Chess) -> bool {
    after.is_checkmate()
}

/// Collect valid fork targets attacked from `sq` by `mover`'s `role` in `pos`.
pub(crate) fn collect_fork_targets(pos: &Chess, sq: Square, mover: Color, role: Role) -> Vec<Square> {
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
        let is_higher_value = target_val > my_val && target.role != Role::Pawn;
        let is_winnable_non_pawn = target.role != Role::Pawn
            && (attackers_of(pos, attacked, enemy).is_empty()
                || see_threat_by(pos, attacked, mover) >= 2);
        if is_royal || is_higher_value || is_winnable_non_pawn {
            targets.push(attacked);
        }
    }
    targets
}

/// Detector 2: Fork — moved piece newly attacks >= 2 valuable/royal/winnable enemy pieces
/// and cannot simply be captured profitably via legal SEE.
pub fn detects_fork(before: &Chess, after: &Chess, mv: Move) -> bool {
    let mover = before.turn();
    let to = mv.to();
    let Some(moved_piece) = after.board().piece_at(to) else {
        return false;
    };
    if moved_piece.color != mover || moved_piece.role == Role::King {
        return false;
    }
    let after_targets = collect_fork_targets(after, to, mover, moved_piece.role);
    if after_targets.len() < 2 {
        return false;
    }
    if let Some(from) = mv.from() {
        if let Some(before_piece) = before.board().piece_at(from) {
            if before_piece.role == moved_piece.role {
                let before_targets = collect_fork_targets(before, from, mover, before_piece.role);
                let new_targets = after_targets
                    .iter()
                    .filter(|sq| !before_targets.contains(sq))
                    .count();
                if before_targets.len() >= 2 && new_targets == 0 {
                    return false;
                }
            }
        }
    }
    // Check that the forking piece isn't trivially lost via legal SEE (net of any capture just made).
    let captured_val = mv.capture().map(role_value).unwrap_or(0);
    let enemy_gain = see_gain_for_turn(after, to);
    enemy_gain <= captured_val
}

/// Find all meaningful `(pinner_sq, pinned_sq, back_sq)` pins held by `mover` in `pos`.
/// Excludes meaningless "pins" of dead blocked pawns that neither defend an ally nor threaten an enemy.
pub(crate) fn find_pins(pos: &Chess, mover: Color) -> Vec<(Square, Square, Square)> {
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
        for &(df, dr) in slider_dirs(piece.role) {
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
            // If `front` is a pawn, only count it as a meaningful pin when that pawn actually
            // attacks a friendly piece or defends an enemy non-pawn piece off the pin ray.
            if front.role == Role::Pawn {
                let pawn_attacks = board.attacks_from(front_sq);
                let has_tactical_duty = pawn_attacks.into_iter().any(|t| {
                    board.piece_at(t).is_some_and(|p| {
                        (p.color == mover && p.role != Role::Pawn)
                            || (p.color == enemy && p.role != Role::Pawn && p.role != Role::King)
                    })
                });
                if !has_tactical_duty {
                    continue;
                }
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

/// Detector: Discovered attack (and discovered check). Returns `(has_discovery, has_discovered_check)`.
pub(crate) fn detect_discovery_details(
    before: &Chess,
    after: &Chess,
    mv: Move,
) -> Option<(Square, Square, bool)> {
    let mover = before.turn();
    let Some(from) = mv.from() else {
        return None;
    };
    let enemy = mover.other();
    let board_after = after.board();
    let board_before = before.board();

    let mut found: Option<(Square, Square, bool)> = None;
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
        // If `mv.to()` stayed on the exact same ray in the same direction, the line isn't opened!
        if ray_direction(slider_sq, mv.to()) == Some((df, dr)) {
            continue;
        }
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
        let is_royal = target.role == Role::King;
        let is_winnable = is_square_losing_see(after, target_sq, enemy, 2);
        let is_higher_value = role_value(target.role) > role_value(slider.role);
        let was_already_losing = board_before.piece_at(target_sq).is_some()
            && is_square_losing_see(before, target_sq, enemy, 2);
        if is_royal || (!was_already_losing && (is_winnable || is_higher_value)) {
            if is_royal {
                return Some((slider_sq, target_sq, true));
            }
            found = Some((slider_sq, target_sq, false));
        }
    }
    found
}

/// Detector: Free / hanging piece capture (SEE-verified & recapture-aware).
pub fn detects_free_piece_with_context(
    before: &Chess,
    after: &Chess,
    mv: Move,
    ctx: MoveTacticContext<'_>,
) -> bool {
    if !mv.is_capture() {
        return false;
    }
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
    let captured_val = role_value(captured);
    // Filter out routine equal recaptures (e.g. Bxf6 Bxf6, Nxd3+ Qxd3).
    if ctx.prev_capture_sq == Some(mv.to()) && captured_val <= ctx.prev_captured_val + 1 {
        return false;
    }
    // Check net material won after legal opponent recapture sequence on `mv.to()`.
    let enemy_recapture_gain = see_gain_for_turn(after, mv.to());
    captured_val - enemy_recapture_gain >= 2
}

/// Detector: Removes defender — captures a piece defending another non-pawn enemy piece
/// that becomes newly losing (>= 2 pts via SEE), with positive combined material expectation.
pub(crate) fn find_removed_defender_target(
    before: &Chess,
    after: &Chess,
    mv: Move,
) -> Option<Square> {
    if !mv.is_capture() {
        return None;
    }
    let mover = before.turn();
    let enemy = mover.other();
    let captured_sq = mv.to();
    let captured_piece = before.board().piece_at(captured_sq)?;
    if captured_piece.color != enemy {
        return None;
    }
    let net_on_capture_sq = role_value(captured_piece.role) - see_gain_for_turn(after, captured_sq);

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
        let before_gain = see_threat_by(before, target_sq, mover);
        if before_gain >= 2 {
            continue;
        }
        let after_gain = see_threat_by(after, target_sq, mover);
        if after_gain >= 2 && net_on_capture_sq + after_gain >= 2 {
            return Some(target_sq);
        }
    }
    None
}

pub fn detects_removes_defender(before: &Chess, after: &Chess, mv: Move) -> bool {
    find_removed_defender_target(before, after, mv).is_some()
}

/// Detector: Overloaded defender — an enemy piece is the sole protector keeping two
/// distinct attacked non-pawn targets from falling (after `mv` adds the new threat).
pub fn detects_overloaded_defender(before: &Chess, after: &Chess, _mv: Move) -> bool {
    if after.is_check() {
        return false;
    }
    let mover = before.turn();
    let enemy = mover.other();
    let board = after.board();

    for def_sq in board.by_color(enemy) {
        let Some(def_piece) = board.piece_at(def_sq) else {
            continue;
        };
        if def_piece.role == Role::King {
            continue;
        }
        let defended = board.attacks_from(def_sq);
        let mut critical_targets = Vec::new();
        for t_sq in defended {
            if t_sq == def_sq {
                continue;
            }
            let Some(t_piece) = board.piece_at(t_sq) else {
                continue;
            };
            if t_piece.color != enemy || t_piece.role == Role::Pawn || t_piece.role == Role::King {
                continue;
            }
            if attackers_of(after, t_sq, mover).is_empty() {
                continue;
            }
            // Currently held (see_gain < 2), AND `def_sq` is the ONLY non-king defender or removing it drops SEE.
            let enemy_defs = attackers_of(after, t_sq, enemy);
            let mover_atks = attackers_of(after, t_sq, mover);
            if enemy_defs.count() == 1
                && enemy_defs.contains(def_sq)
                && !mover_atks.is_empty()
                && see_threat_by(after, t_sq, mover) == 0
            {
                critical_targets.push(t_sq);
            }
        }
        if critical_targets.len() >= 2 {
            // Confirm this overload wasn't already identically present before `mv`.
            let already_before = critical_targets
                .iter()
                .all(|&t_sq| !attackers_of(before, t_sq, mover).is_empty());
            if !already_before {
                return true;
            }
        }
    }
    false
}

/// Detector: Trapped piece — 2-ply legal SEE verification!
/// Finds a newly threatened non-pawn enemy piece (`mover_see >= 2`) such that NO legal
/// opponent reply (escaping, capturing our attacker, interposing, or defending) prevents
/// `mover` from winning >= 2 material points net.
pub(crate) fn find_trapped_piece_sq(before: &Chess, after: &Chess) -> Option<Square> {
    if after.is_check() {
        return None;
    }
    let mover = before.turn();
    let enemy = mover.other();
    let board_after = after.board();
    let legal_replies = after.legal_moves();
    if legal_replies.is_empty() {
        return None;
    }

    for sq in board_after.by_color(enemy) {
        let Some(piece) = board_after.piece_at(sq) else {
            continue;
        };
        if piece.role == Role::Pawn || piece.role == Role::King {
            continue;
        }
        if see_threat_by(after, sq, mover) < 2 {
            continue;
        }
        if see_threat_by(before, sq, mover) >= 2 {
            continue;
        }

        // Test all legal replies for `enemy`: if ANY reply rescues the piece without
        // dropping >= 2 net points (either on the trapped piece or on the square `reply`
        // moved to, e.g. a desperate rook sacrifice / spite-check), it's not trapped.
        let can_save = legal_replies.iter().copied().any(|reply| {
            let reply_captured = reply.capture().map(role_value).unwrap_or(0);
            let mut next = after.clone();
            next.play_unchecked(reply);
            let victim_now_sq = if reply.from() == Some(sq) {
                reply.to()
            } else {
                sq
            };
            let mover_follow_gain =
                see_gain_for_turn(&next, victim_now_sq).max(see_gain_for_turn(&next, reply.to()));
            mover_follow_gain - reply_captured < 2
        });

        if !can_save {
            return Some(sq);
        }
    }
    None
}

pub fn detects_trapped_piece(before: &Chess, after: &Chess, _mv: Move) -> bool {
    find_trapped_piece_sq(before, after).is_some()
}

/// Detector: Double check — two or more friendly pieces check the enemy king simultaneously.
pub fn detects_double_check(_before: &Chess, after: &Chess) -> bool {
    after.checkers().count() >= 2
}

/// Detector: Skewer — safe slider newly attacks a high-value enemy piece (K/Q/R) with a
/// lower-value or undefended enemy piece directly behind it on the same ray.
pub(crate) fn find_skewer_targets(
    before: &Chess,
    after: &Chess,
    mv: Move,
) -> Option<(Square, Square)> {
    let mover = before.turn();
    let enemy = mover.other();
    let to = mv.to();
    let slider = after.board().piece_at(to)?;
    if slider.color != mover || !is_slider(slider.role) || !is_piece_safe(after, to, mover) {
        return None;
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
        // Must compel `front` to move (in check, higher value than slider, or undefended).
        let compels_front = front.role == Role::King
            || role_value(front.role) > role_value(slider.role)
            || is_square_losing_see(after, front_sq, enemy, 2);
        if !compels_front {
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
                || matches!(
                    back.role,
                    Role::Queen | Role::Rook | Role::Bishop | Role::Knight
                )
        } else {
            role_value(back.role) <= role_value(front.role)
                && (attackers_of(after, back_sq, enemy).is_empty()
                    || role_value(back.role) > role_value(slider.role))
        };
        if is_skewer {
            return Some((front_sq, back_sq));
        }
    }
    None
}

pub fn detects_skewer(before: &Chess, after: &Chess, mv: Move) -> bool {
    find_skewer_targets(before, after, mv).is_some()
}

/// Detector: Weak back-rank check — rook or queen checks an enemy king boxed in on its
/// back rank with no escape square off the back rank (either immediate mate or safe check).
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
    if to.rank() != back_rank {
        return false;
    }
    if !after.is_checkmate() && !is_piece_safe(after, to, mover) {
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
            let blocked_by_own = board.piece_at(escape).is_some_and(|p| p.color == enemy);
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
        let is_x_ray = valuable_target
            && (front.color == mover || role_value(front.role) >= role_value(back.role));
        if is_x_ray {
            return true;
        }
    }
    false
}

/// Detector: Interference — safe non-capturing move lands between an enemy slider and
/// another enemy piece it defends/coordinates with.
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
    let dirs = [(1, 0), (0, 1), (1, 1), (1, -1)];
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
        let a_attacked =
            pa.role != Role::Pawn && !attackers_of(after, sq_a, mover).is_empty() && b_slides;
        let b_attacked =
            pb.role != Role::Pawn && !attackers_of(after, sq_b, mover).is_empty() && a_slides;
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
/// along an open ray toward an enemy non-pawn piece or enemy king ring.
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
    let hits_weak = mv.to() == weak_sq || after.board().attacks_from(mv.to()).contains(weak_sq);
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
    only_king_or_none && (mv.to() == weak_sq || attackers_of(after, weak_sq, mover).count() >= 2)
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
    matches!(
        mv.promotion(),
        Some(Role::Knight | Role::Bishop | Role::Rook)
    )
}

/// Detector (specialized): Clearance — non-capturing move vacates a square (or line) that
/// a friendly piece immediately exploits with check or in the 3-ply PV follow-up.
pub fn detects_clearance(
    before: &Chess,
    after: &Chess,
    mv: Move,
    pv_uci: Option<&str>,
) -> bool {
    if mv.is_capture() {
        return false;
    }
    let mover = before.turn();
    let enemy = mover.other();
    let Some(from) = mv.from() else {
        return false;
    };
    // 1. PV-confirmed square clearance: ally jumps directly onto `from` on `pv[2]`.
    if let Some(pv) = pv_uci {
        let mut toks = pv.split_whitespace();
        let _m0 = toks.next();
        if let (Some(opp_str), Some(m2_str)) = (toks.next(), toks.next()) {
            if let Some(opp_mv) = parse_uci_move(after, opp_str) {
                let mut pos2 = after.clone();
                pos2.play_unchecked(opp_mv);
                if let Some(m2) = parse_uci_move(&pos2, m2_str) {
                    if m2.to() == from && m2.from() != Some(mv.to()) {
                        return true;
                    }
                }
            }
        }
    }
    // 2. Geometric square clearance for check.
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
        let checks_from_vacated = match ally.role {
            Role::Knight => {
                let df = (enemy_king.file() as i32 - from.file() as i32).abs();
                let dr = (enemy_king.rank() as i32 - from.rank() as i32).abs();
                (df == 1 && dr == 2) || (df == 2 && dr == 1)
            }
            role if is_slider(role) => ray_direction(from, enemy_king).is_some_and(|(df, dr)| {
                slider_can_move_dir(role, df, dr)
                    && first_piece_on_ray(after, from, df, dr) == Some(enemy_king)
            }),
            _ => false,
        };
        if checks_from_vacated {
            return true;
        }
    }
    false
}

/// Detector (specialized): Zwischenzug (in-between move) — right after the opponent captures
/// a piece (`prev_captured_val >= 3`), instead of immediately recapturing on `prev_capture_sq`,
/// `mv` plays an intermediate check or stronger threat and then recaptures/wins in `pv[2]`.
pub fn detects_zwischenzug(
    before: &Chess,
    after: &Chess,
    mv: Move,
    ctx: MoveTacticContext<'_>,
) -> bool {
    let Some(recap_sq) = ctx.prev_capture_sq else {
        return false;
    };
    if ctx.prev_captured_val < 3 || mv.to() == recap_sq {
        return false;
    }
    let mover = before.turn();
    // We must actually have had a legal recapture available on `recap_sq` before `mv`!
    let had_recapture = before
        .legal_moves()
        .iter()
        .any(|m| m.to() == recap_sq && m.is_capture());
    if !had_recapture {
        return false;
    }
    // `mv` must create an urgent intermediate threat (check, or safe attack on enemy Queen/Rook).
    let attacks_heavy = after
        .board()
        .attacks_from(mv.to())
        .into_iter()
        .any(|sq| {
            after.board().piece_at(sq).is_some_and(|p| {
                p.color == mover.other()
                    && matches!(p.role, Role::Queen | Role::Rook)
                    && role_value(p.role) > role_value(mv.role())
            })
        });
    if !after.is_check() && !attacks_heavy {
        return false;
    }
    // Confirm via PV (if present) that `mv2` recaptures on `recap_sq` or delivers checkmate.
    if let Some(pv) = ctx.pv_uci {
        let mut toks = pv.split_whitespace();
        let _m0 = toks.next();
        if let (Some(opp_str), Some(m2_str)) = (toks.next(), toks.next()) {
            if let Some(opp_mv) = parse_uci_move(after, opp_str) {
                let mut pos2 = after.clone();
                pos2.play_unchecked(opp_mv);
                if let Some(m2) = parse_uci_move(&pos2, m2_str) {
                    let mut pos3 = pos2.clone();
                    pos3.play_unchecked(m2);
                    return m2.to() == recap_sq || pos3.is_checkmate();
                }
            }
        }
        false
    } else {
        after.is_check()
    }
}

/// 3-ply PV Combination Lookahead (`mv0 -> opp1 -> mv2`):
/// Detects `Deflection` (sacrifice/check lures an enemy defender or king onto a vulnerable square)
/// and surfaces the concrete follow-up tactical motif (`Checkmate`, `Fork`, `Skewer`, `WeakBackRank`, `Pin`).
fn detect_pv_combination_motifs(
    before: &Chess,
    after: &Chess,
    mv: Move,
    pv_uci: &str,
    out: &mut Vec<TacticalMotif>,
) {
    let mut toks = pv_uci.split_whitespace();
    let Some(first_tok) = toks.next() else {
        return;
    };
    // Ensure the PV starts with `mv` itself!
    if parse_uci_move(before, first_tok) != Some(mv) {
        return;
    }
    let (Some(opp_str), Some(m2_str)) = (toks.next(), toks.next()) else {
        return;
    };
    let Some(opp_mv) = parse_uci_move(after, opp_str) else {
        return;
    };

    let mover = before.turn();
    let captured_val = mv.capture().map(role_value).unwrap_or(0);
    let is_forcing_setup =
        after.is_check() || mv.is_capture() || see_gain_for_turn(after, mv.to()) > captured_val;
    if !is_forcing_setup {
        return;
    }

    let mut pos2 = after.clone();
    pos2.play_unchecked(opp_mv);
    let Some(m2) = parse_uci_move(&pos2, m2_str) else {
        return;
    };
    let mut pos3 = pos2.clone();
    pos3.play_unchecked(m2);

    let mut follow_motifs = Vec::new();
    if detects_checkmate(&pos2, &pos3) {
        follow_motifs.push(TacticalMotif::Checkmate);
    }
    if detects_weak_back_rank(&pos2, &pos3, m2) {
        follow_motifs.push(TacticalMotif::WeakBackRank);
    }
    if detects_fork(&pos2, &pos3, m2) {
        follow_motifs.push(TacticalMotif::Fork);
    }
    if detects_skewer(&pos2, &pos3, m2) {
        follow_motifs.push(TacticalMotif::Skewer);
    }
    if detects_double_check(&pos2, &pos3) {
        follow_motifs.push(TacticalMotif::DoubleCheck);
    }
    if detects_free_piece_with_context(
        &pos2,
        &pos3,
        m2,
        MoveTacticContext {
            prev_capture_sq: opp_mv.is_capture().then(|| opp_mv.to()),
            prev_captured_val: opp_mv.capture().map(role_value).unwrap_or(0),
            pv_uci: None,
        },
    ) {
        follow_motifs.push(TacticalMotif::FreePiece);
    }

    if follow_motifs.is_empty() {
        return;
    }

    // Did `opp_mv` get deflected/decoyed (captured our sacrificed piece on `mv.to()`, or king was
    // forced onto `opp_mv.to()`)?
    let deflected = opp_mv.to() == mv.to()
        || (after.is_check() && opp_mv.role() == Role::King);
    if deflected && !out.contains(&TacticalMotif::Deflection) {
        out.push(TacticalMotif::Deflection);
    }

    // Surface high-value follow-up motif (excluding immediate Checkmate on `mv` itself, so we only
    // promote Fork/Skewer/WeakBackRank/DoubleCheck when `mv0` set it up!).
    for fm in follow_motifs {
        if fm != TacticalMotif::Checkmate && fm != TacticalMotif::FreePiece && !out.contains(&fm) {
            out.push(fm);
        } else if fm == TacticalMotif::WeakBackRank && !out.contains(&TacticalMotif::WeakBackRank) {
            out.push(TacticalMotif::WeakBackRank);
        }
    }
    let _ = mover;
}

/// Run all geometric & PV-aware motif detectors (major + specialized) on a single legal move.
pub fn detect_motifs_with_context(
    before: &Chess,
    mv: Move,
    ctx: MoveTacticContext<'_>,
) -> Vec<TacticalMotif> {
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
    let captured_val = mv.capture().map(role_value).unwrap_or(0);
    let is_safe_slider_move = after
        .board()
        .piece_at(to)
        .is_some_and(|p| p.color == mover && is_slider(p.role))
        && see_gain_for_turn(&after, to) <= captured_val;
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
    if let Some((_, _, is_disc_check)) = detect_discovery_details(before, &after, mv) {
        motifs.push(TacticalMotif::Discovery);
        if is_disc_check {
            motifs.push(TacticalMotif::DiscoveredCheck);
        }
    }
    if detects_free_piece_with_context(before, &after, mv, ctx) {
        motifs.push(TacticalMotif::FreePiece);
    }
    if detects_removes_defender(before, &after, mv) {
        motifs.push(TacticalMotif::RemovesDefender);
    }
    if detects_overloaded_defender(before, &after, mv) {
        motifs.push(TacticalMotif::OverloadedDefender);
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
    if detects_clearance(before, &after, mv, ctx.pv_uci) {
        motifs.push(TacticalMotif::Clearance);
    }
    if detects_zwischenzug(before, &after, mv, ctx) {
        motifs.push(TacticalMotif::Zwischenzug);
    }
    if let Some(pv) = ctx.pv_uci {
        detect_pv_combination_motifs(before, &after, mv, pv, &mut motifs);
    }
    motifs
}

/// Convenience wrapper without previous-ply recapture or PV context (used by unit tests).
#[cfg(test)]
pub fn detect_geometric_motifs(before: &Chess, mv: Move) -> Vec<TacticalMotif> {
    detect_motifs_with_context(before, mv, MoveTacticContext::default())
}

fn eval_swing(
    prev: &TacticsPlyInput,
    curr: &TacticsPlyInput,
    mover: Color,
) -> Option<(f64, f64, bool, bool)> {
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

        // Extract whether the opponent's previous move captured one of our pieces so
        // routine recaptures aren't miscounted as winning free pieces (and intermediate
        // checks can be detected as Zwischenzug!).
        let (prev_capture_sq, prev_captured_val) = if i > 0 && sorted[i - 1].ply + 1 == prev.ply {
            let earlier = sorted[i - 1];
            earlier
                .played_uci
                .as_deref()
                .and_then(|u| {
                    let pos0 = parse_fen_to_position(&earlier.fen).ok()?;
                    let m0 = parse_uci_move(&pos0, u)?;
                    m0.capture().map(|role| (Some(m0.to()), role_value(role)))
                })
                .unwrap_or((None, 0))
        } else {
            (None, 0)
        };

        let played_uci = prev.played_uci.as_deref().unwrap_or("");
        let best_uci = prev.best_uci.as_deref().unwrap_or("");
        let pv_str = prev.pv_uci.as_deref();

        let played_ctx = MoveTacticContext {
            prev_capture_sq,
            prev_captured_val,
            pv_uci: (played_uci == best_uci).then_some(pv_str).flatten(),
        };
        let best_ctx = MoveTacticContext {
            prev_capture_sq,
            prev_captured_val,
            pv_uci: pv_str,
        };

        let played_motifs = if !played_uci.is_empty() {
            parse_uci_move(&before_pos, played_uci)
                .map(|mv| detect_motifs_with_context(&before_pos, mv, played_ctx))
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        let is_good_move =
            cp_loss <= FOUND_MAX_CP_LOSS && win_loss <= FOUND_MAX_WIN_LOSS && !missed_mate;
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
                .map(|mv| detect_motifs_with_context(&before_pos, mv, best_ctx))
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
                        let played_mv_opt = parse_uci_move(&before_pos, played_uci);
                        let opp_ctx = MoveTacticContext {
                            prev_capture_sq: played_mv_opt
                                .and_then(|m| m.is_capture().then(|| m.to())),
                            prev_captured_val: played_mv_opt
                                .and_then(|m| m.capture().map(role_value))
                                .unwrap_or(0),
                            pv_uci: curr.pv_uci.as_deref(),
                        };
                        let reply_motifs = detect_motifs_with_context(&after_pos, reply, opp_ctx);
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

    (
        motifs,
        total_found,
        total_missed,
        total_allowed,
        overall_conversion,
    )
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
        let non_mate = apply_and_detect(fools_before, "d8e7");
        assert!(!non_mate.contains(&TacticalMotif::Checkmate));
    }

    #[test]
    fn detects_knight_royal_fork_and_respects_pinned_defender_via_see() {
        let fen = "r3k3/8/8/3N4/8/8/8/4K3 w - - 0 1";
        let motifs = apply_and_detect(fen, "d5c7");
        assert!(motifs.contains(&TacticalMotif::Fork), "got {motifs:?}");

        // Unsafe fork: Black knight on e6 legally captures on c7.
        let unsafe_fen = "r3k3/8/4n3/3N4/8/8/8/4K3 w - - 0 1";
        let unsafe_motifs = apply_and_detect(unsafe_fen, "d5c7");
        assert!(!unsafe_motifs.contains(&TacticalMotif::Fork), "got {unsafe_motifs:?}");

        // Pinned "defender" on e6 (pinned to Black king e8 by White rook e1!) CANNOT capture c7!
        let pinned_def_fen = "r3k3/8/4n3/3N4/8/8/8/4R1K1 w - - 0 1";
        let pinned_motifs = apply_and_detect(pinned_def_fen, "d5c7");
        assert!(
            pinned_motifs.contains(&TacticalMotif::Fork),
            "pinned defender should not prevent fork: got {pinned_motifs:?}"
        );
    }

    #[test]
    fn detects_absolute_pin_and_ignores_dead_blocked_pawn_pin() {
        let fen = "4k3/8/2n5/8/8/3B4/8/4K3 w - - 0 1";
        let motifs = apply_and_detect(fen, "d3b5");
        assert!(motifs.contains(&TacticalMotif::Pin), "got {motifs:?}");
        assert!(motifs.contains(&TacticalMotif::AbsolutePin), "got {motifs:?}");

        // Queen moving behind a lone non-defending pawn in K+Q vs K+P endgame should NOT be called a pin.
        let dead_pawn_fen = "8/7K/6P1/6k1/8/5q2/8/8 b - - 0 43";
        let dead_motifs = apply_and_detect(dead_pawn_fen, "f3f5");
        assert!(
            !dead_motifs.contains(&TacticalMotif::Pin),
            "dead blocked pawn should not trigger pin: got {dead_motifs:?}"
        );
    }

    #[test]
    fn detects_discovered_attack_and_discovered_check() {
        let fen = "k3q3/8/8/4B3/8/8/8/4R1K1 w - - 0 1";
        let motifs = apply_and_detect(fen, "e5c7");
        assert!(motifs.contains(&TacticalMotif::Discovery), "got {motifs:?}");

        let disc_check_fen = "4k3/8/8/4B3/8/8/8/4R1K1 w - - 0 1";
        let dc_motifs = apply_and_detect(disc_check_fen, "e5g7");
        assert!(dc_motifs.contains(&TacticalMotif::Discovery), "got {dc_motifs:?}");
        assert!(
            dc_motifs.contains(&TacticalMotif::DiscoveredCheck),
            "got {dc_motifs:?}"
        );
    }

    #[test]
    fn detects_free_piece_and_filters_routine_recapture() {
        let free_fen = "4k3/8/8/3r4/5N2/8/8/4K3 w - - 0 1";
        assert!(apply_and_detect(free_fen, "f4d5").contains(&TacticalMotif::FreePiece));

        // Defended knight trade should NOT count as free piece.
        let trade_fen = "4k3/8/4p3/3n4/5N2/8/8/4K3 w - - 0 1";
        assert!(!apply_and_detect(trade_fen, "f4d5").contains(&TacticalMotif::FreePiece));

        // Equal recapture (Black bishop just took our knight on f6, now White queen recaptures Qxf6)
        // must NOT be labeled FreePiece!
        let recap_pos = parse_fen_to_position("4k3/8/5b2/8/8/5Q2/8/4K3 w - - 0 10").unwrap();
        let recap_mv = parse_uci_move(&recap_pos, "f3f6").unwrap();
        let recap_motifs = detect_motifs_with_context(
            &recap_pos,
            recap_mv,
            MoveTacticContext {
                prev_capture_sq: Some(Square::F6),
                prev_captured_val: 3,
                pv_uci: None,
            },
        );
        assert!(
            !recap_motifs.contains(&TacticalMotif::FreePiece),
            "equal recapture should not count as FreePiece: got {recap_motifs:?}"
        );
    }

    #[test]
    fn detects_removes_defender() {
        let fen = "4k3/8/5n2/3rB3/8/8/8/3Q2K1 w - - 0 1";
        let motifs = apply_and_detect(fen, "e5f6");
        assert!(
            motifs.contains(&TacticalMotif::RemovesDefender),
            "got {motifs:?}"
        );
    }

    #[test]
    fn detects_trapped_piece_with_2ply_legal_verification() {
        // White plays b4-b5 (supported by a4!) trapping Black knight on a6:
        // b8 is occupied by Black's own rook, c7/c5 covered by d6/d4 pawns, b4 covered by a3 pawn,
        // and 1... Rxb5 loses the rook to 2. axb5!
        let trap_fen = "1r2k3/8/n2P4/8/PP1P4/P7/8/4K3 w - - 0 1";
        let motifs = apply_and_detect(trap_fen, "b4b5");
        assert!(motifs.contains(&TacticalMotif::TrappedPiece), "got {motifs:?}");

        // Without the a4 pawn defending b5, Black has 1... Rxb5! saving the knight, so it's NOT trapped!
        let escapable_fen = "1r2k3/8/n2P4/8/1P1P4/P7/8/4K3 w - - 0 1";
        let escapable_motifs = apply_and_detect(escapable_fen, "b4b5");
        assert!(
            !escapable_motifs.contains(&TacticalMotif::TrappedPiece),
            "1... Rxb5 rescues the knight, should not be trapped: got {escapable_motifs:?}"
        );
    }

    #[test]
    fn detects_pv_deflection_and_zwischenzug() {
        // Textbook deflection/attraction sacrifice: 1. Bxf7+ Kxf7 2. Nd6+ forking Kf7 and Qc8!
        let attract_fen = "2q1k3/5ppp/8/8/2B1N3/8/8/4K3 w - - 0 20";
        let bpos = parse_fen_to_position(attract_fen).unwrap();
        let bmv = parse_uci_move(&bpos, "c4f7").unwrap();
        let motifs = detect_motifs_with_context(
            &bpos,
            bmv,
            MoveTacticContext {
                prev_capture_sq: None,
                prev_captured_val: 0,
                pv_uci: Some("c4f7 e8f7 e4d6"),
            },
        );
        assert!(motifs.contains(&TacticalMotif::Deflection), "got {motifs:?}");
        assert!(motifs.contains(&TacticalMotif::Fork), "got {motifs:?}");

        // Zwischenzug: Black just captured on d4 (`prev_capture_sq = d4, val = 3`); instead of
        // Qxd4 immediately, White plays intermediate check Bb5+ first, then Qxd4!
        let zw_fen = "4k3/8/8/8/3n4/8/8/3QKB2 w - - 0 15";
        let zpos = parse_fen_to_position(zw_fen).unwrap();
        let zmv = parse_uci_move(&zpos, "f1b5").unwrap();
        let zmotifs = detect_motifs_with_context(
            &zpos,
            zmv,
            MoveTacticContext {
                prev_capture_sq: Some(Square::D4),
                prev_captured_val: 3,
                pv_uci: Some("f1b5 e8e7 d1d4"),
            },
        );
        assert!(
            zmotifs.contains(&TacticalMotif::Zwischenzug),
            "got {zmotifs:?}"
        );
    }

    #[test]
    fn analyze_game_emits_found_missed_and_allowed_events() {
        let fork_fen = "r3k3/8/8/3N4/8/8/8/4K3 w - - 0 1";
        let after_bad_fen = "r3k3/8/8/3N4/8/8/4K3/8 b - - 1 1";
        let plies = vec![
            TacticsPlyInput {
                ply: 0,
                fen: fork_fen.into(),
                played_uci: Some("e1e2".into()),
                best_uci: Some("d5c7".into()),
                pv_uci: Some("d5c7 e8d7 c7a8".into()),
                eval_cp: Some(600),
                mate_in: None,
            },
            TacticsPlyInput {
                ply: 1,
                fen: after_bad_fen.into(),
                played_uci: None,
                best_uci: Some("a8a2".into()),
                pv_uci: None,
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

        let found_plies = vec![
            TacticsPlyInput {
                ply: 0,
                fen: fork_fen.into(),
                played_uci: Some("d5c7".into()),
                best_uci: Some("d5c7".into()),
                pv_uci: Some("d5c7 e8d7 c7a8".into()),
                eval_cp: Some(600),
                mate_in: None,
            },
            TacticsPlyInput {
                ply: 1,
                fen: "r3k3/2N5/8/8/8/8/8/4K3 b - - 1 1".into(),
                played_uci: None,
                best_uci: Some("e8d7".into()),
                pv_uci: None,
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
        let dc_fen = "4k3/8/4N3/8/8/8/8/4R1K1 w - - 0 1";
        assert!(apply_and_detect(dc_fen, "e6c7").contains(&TacticalMotif::DoubleCheck));

        let skewer_fen = "4q3/8/8/4k3/8/8/8/3R2K1 w - - 0 1";
        assert!(apply_and_detect(skewer_fen, "d1e1").contains(&TacticalMotif::Skewer));

        let br_fen = "6k1/5ppp/8/8/8/8/8/3R2K1 w - - 0 1";
        assert!(apply_and_detect(br_fen, "d1d8").contains(&TacticalMotif::WeakBackRank));

        let pf_fen = "4k3/8/3n1b2/8/3PP3/8/8/4K3 w - - 0 1";
        assert!(apply_and_detect(pf_fen, "e4e5").contains(&TacticalMotif::PawnFork));

        let r7_fen = "4k3/R7/8/8/8/8/8/3R2K1 w - - 0 1";
        assert!(apply_and_detect(r7_fen, "d1d7").contains(&TacticalMotif::TwoRooksOn7th));

        let gg_fen = "6k1/5ppp/8/8/8/3B4/8/3Q2K1 w - - 0 1";
        assert!(apply_and_detect(gg_fen, "d3h7").contains(&TacticalMotif::GreekGift));

        let int_safe = "3r2k1/8/4P3/1B1q3R/8/8/8/6K1 w - - 0 1";
        assert!(apply_and_detect(int_safe, "b5d7").contains(&TacticalMotif::Interference));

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

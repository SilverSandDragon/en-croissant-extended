//! Rich plain-English Chess Coach move explanation generator (Coach v2).
//!
//! Combines:
//! - `Tactics v3` (28 motifs with legal SEE, recapture filtering, and 3-ply PV lookahead)
//!   with exact piece-and-square target naming ("forks the king on e8 and rook on a8",
//!   "pins the knight on c6 to the king on e8").
//! - Deep positional & pressure analysis for non-tactical moves ("applies pressure to the
//!   undefended pawn on d6", "improves the bishop's scope on the long diagonal",
//!   "plants the knight on a strong outpost on d5", "places the rook on the semi-open
//!   c-file, pressuring c6", "pushes the passed d-pawn", "defends the vulnerable knight on e4").
//! - Concrete blunder diagnostics explaining *what* the played move hung or left undefended,
//!   *what* the missed best move achieved, and *what* tactical reply it allows.
//!
//! Runs in <5 ms per game with zero Stockfish re-runs.

use crate::advanced_stats_insights::{classify_sacrifice_type, detect_brilliant_sacrifice};
use crate::advanced_stats_tactics::{
    attackers_of, collect_fork_targets, detect_discovery_details, detect_motifs_with_context,
    find_pins, find_removed_defender_target, find_skewer_targets, find_trapped_piece_sq,
    is_piece_safe, parse_uci_move, role_value, see_gain_for_turn, see_threat_by,
    MoveTacticContext, TacticalMotif,
};
use crate::engine::parse_fen_to_position;
use crate::opening::lookup_opening_by_fen;
use serde::{Deserialize, Serialize};
use shakmaty::{san::SanPlus, Chess, Color, File, Move, Position, Rank, Role, Square};
use specta::Type;

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ExplainMoveInput {
    pub ply: u32,
    pub fen_before: String,
    pub fen_after: String,
    pub played_uci: String,
    pub played_san: String,
    pub classification: String,
    pub best_uci: Option<String>,
    pub best_san: Option<String>,
    pub opp_best_uci: Option<String>,
    pub opp_best_san: Option<String>,
    pub eval_before_cp: Option<i32>,
    pub eval_after_cp: Option<i32>,
    pub mate_after: Option<i32>,
    #[serde(default)]
    pub prev_capture_sq: Option<String>,
    #[serde(default)]
    pub prev_captured_piece: Option<String>,
    #[serde(default)]
    pub best_pv_uci: Option<String>,
    #[serde(default)]
    pub opp_pv_uci: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ExplainMoveOutput {
    pub ply: u32,
    pub explanation: String,
}

fn role_name(role: Role) -> &'static str {
    match role {
        Role::Pawn => "pawn",
        Role::Knight => "knight",
        Role::Bishop => "bishop",
        Role::Rook => "rook",
        Role::Queen => "queen",
        Role::King => "king",
    }
}

fn parse_role_name(name: &str) -> Option<Role> {
    match name.trim().to_ascii_lowercase().as_str() {
        "pawn" | "p" => Some(Role::Pawn),
        "knight" | "n" => Some(Role::Knight),
        "bishop" | "b" => Some(Role::Bishop),
        "rook" | "r" => Some(Role::Rook),
        "queen" | "q" => Some(Role::Queen),
        "king" | "k" => Some(Role::King),
        _ => None,
    }
}

fn parse_sq(s: &str) -> Option<Square> {
    Square::from_ascii(s.trim().as_bytes()).ok()
}

fn file_char(file: File) -> char {
    file.char()
}

fn piece_on(pos: &Chess, sq: Square) -> String {
    match pos.board().piece_at(sq) {
        Some(p) => format!("{} on {sq}", role_name(p.role)),
        None => format!("{sq}"),
    }
}

fn fmt_cp(cp: i32) -> String {
    let pawns = cp as f64 / 100.0;
    if pawns > 0.0 {
        format!("+{pawns:.1}")
    } else {
        format!("{pawns:.1}")
    }
}

/// Choose the highest-impact motif for a concise coaching explanation.
fn pick_top_motif(motifs: &[TacticalMotif]) -> Option<TacticalMotif> {
    const PRIORITY: &[TacticalMotif] = &[
        TacticalMotif::Checkmate,
        TacticalMotif::DoubleCheck,
        TacticalMotif::DiscoveredCheck,
        TacticalMotif::GreekGift,
        TacticalMotif::Underpromotion,
        TacticalMotif::Deflection,
        TacticalMotif::Zwischenzug,
        TacticalMotif::WeakBackRank,
        TacticalMotif::PawnFork,
        TacticalMotif::Fork,
        TacticalMotif::Skewer,
        TacticalMotif::Discovery,
        TacticalMotif::RemovesDefender,
        TacticalMotif::OverloadedDefender,
        TacticalMotif::TrappedPiece,
        TacticalMotif::FreePiece,
        TacticalMotif::CrossPin,
        TacticalMotif::AbsolutePin,
        TacticalMotif::RelativePin,
        TacticalMotif::Pin,
        TacticalMotif::Interference,
        TacticalMotif::Clearance,
        TacticalMotif::TwoRooksOn7th,
        TacticalMotif::F2F7Weakness,
        TacticalMotif::XRay,
        TacticalMotif::Battery,
        TacticalMotif::AdvancedPawn,
    ];
    for &candidate in PRIORITY {
        if motifs.contains(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn motif_noun(motif: TacticalMotif) -> Option<&'static str> {
    match motif {
        TacticalMotif::Checkmate => Some("checkmate"),
        TacticalMotif::DoubleCheck => Some("a double check"),
        TacticalMotif::DiscoveredCheck => Some("a discovered check"),
        TacticalMotif::PawnFork => Some("a pawn fork"),
        TacticalMotif::Fork => Some("a fork"),
        TacticalMotif::AbsolutePin => Some("an absolute pin"),
        TacticalMotif::CrossPin => Some("a cross-pin"),
        TacticalMotif::RelativePin => Some("a relative pin"),
        TacticalMotif::Pin => Some("a pin"),
        TacticalMotif::Skewer => Some("a skewer"),
        TacticalMotif::Discovery => Some("a discovered attack"),
        TacticalMotif::WeakBackRank => Some("a back-rank threat"),
        TacticalMotif::FreePiece => Some("winning hanging material"),
        TacticalMotif::RemovesDefender => Some("removing the defender"),
        TacticalMotif::OverloadedDefender => Some("an overloaded defender"),
        TacticalMotif::TrappedPiece => Some("trapping a piece"),
        TacticalMotif::Interference => Some("interference"),
        TacticalMotif::GreekGift => Some("a Greek Gift sacrifice"),
        TacticalMotif::Underpromotion => Some("an underpromotion"),
        TacticalMotif::Clearance => Some("a clearance tactic"),
        TacticalMotif::Deflection => Some("a deflection tactic"),
        TacticalMotif::Zwischenzug => Some("a zwischenzug"),
        TacticalMotif::TwoRooksOn7th => Some("doubled rooks on the 7th"),
        TacticalMotif::F2F7Weakness => Some("f2/f7 pressure"),
        TacticalMotif::XRay => Some("an X-ray"),
        TacticalMotif::Battery => Some("a battery"),
        TacticalMotif::AdvancedPawn => Some("an advanced pawn push"),
        TacticalMotif::OtherTactic => None,
    }
}

/// Build a concrete, square-accurate verb phrase for a detected tactical motif!
fn describe_tactical_action(
    before: &Chess,
    mv: Move,
    motif: TacticalMotif,
    pv_uci: Option<&str>,
) -> String {
    let mut after = before.clone();
    after.play_unchecked(mv);
    let mover = before.turn();
    let enemy = mover.other();
    let to = mv.to();

    match motif {
        TacticalMotif::Checkmate => "delivers checkmate".to_string(),
        TacticalMotif::DoubleCheck => {
            "delivers a devastating double check, forcing the enemy king to move".to_string()
        }
        TacticalMotif::DiscoveredCheck => {
            if let Some((slider_sq, _, _)) = detect_discovery_details(before, &after, mv) {
                format!(
                    "unleashes a discovered check from the {}",
                    piece_on(&after, slider_sq)
                )
            } else {
                "unleashes a discovered check".to_string()
            }
        }
        TacticalMotif::PawnFork | TacticalMotif::Fork => {
            let role = after.board().piece_at(to).map(|p| p.role).unwrap_or_else(|| mv.role());
            let mut targets: Vec<Square> = if motif == TacticalMotif::PawnFork {
                after
                    .board()
                    .attacks_from(to)
                    .into_iter()
                    .filter(|&sq| {
                        after
                            .board()
                            .piece_at(sq)
                            .is_some_and(|p| p.color == enemy && p.role != Role::Pawn)
                    })
                    .collect()
            } else {
                collect_fork_targets(&after, to, mover, role)
            };
            targets.sort_by_key(|&sq| {
                std::cmp::Reverse(
                    after
                        .board()
                        .piece_at(sq)
                        .map(|p| role_value(p.role))
                        .unwrap_or(0),
                )
            });
            let kind = if motif == TacticalMotif::PawnFork {
                "creates a pawn fork against"
            } else {
                "creates a fork attacking"
            };
            if targets.len() >= 2 {
                format!(
                    "{kind} the {} and {}",
                    piece_on(&after, targets[0]),
                    piece_on(&after, targets[1])
                )
            } else {
                "creates a fork".to_string()
            }
        }
        TacticalMotif::AbsolutePin
        | TacticalMotif::RelativePin
        | TacticalMotif::CrossPin
        | TacticalMotif::Pin => {
            let after_pins = find_pins(&after, mover);
            if let Some(&(_, pinned_sq, back_sq)) =
                after_pins.iter().find(|&&(pinner, _, _)| pinner == to)
            {
                let pin_kind = if motif == TacticalMotif::CrossPin {
                    "sets up a cross-pin on"
                } else if motif == TacticalMotif::AbsolutePin {
                    "sets up an absolute pin on"
                } else {
                    "creates a pin on"
                };
                format!(
                    "{pin_kind} the {} against the {}",
                    piece_on(&after, pinned_sq),
                    piece_on(&after, back_sq)
                )
            } else if motif == TacticalMotif::AbsolutePin {
                "sets up an absolute pin against the king".to_string()
            } else {
                "creates a pin".to_string()
            }
        }
        TacticalMotif::Skewer => {
            if let Some((front_sq, back_sq)) = find_skewer_targets(before, &after, mv) {
                format!(
                    "sets up a skewer against the {}, exposing the {} behind it",
                    piece_on(&after, front_sq),
                    piece_on(&after, back_sq)
                )
            } else {
                "sets up a skewer".to_string()
            }
        }
        TacticalMotif::Discovery => {
            if let Some((slider_sq, target_sq, _)) = detect_discovery_details(before, &after, mv) {
                format!(
                    "unleashes a discovered attack from the {} against the {}",
                    piece_on(&after, slider_sq),
                    piece_on(&after, target_sq)
                )
            } else {
                "unleashes a discovered attack".to_string()
            }
        }
        TacticalMotif::RemovesDefender => {
            let cap_desc = before
                .board()
                .piece_at(to)
                .map(|p| format!("{} on {to}", role_name(p.role)))
                .unwrap_or_else(|| format!("defender on {to}"));
            if let Some(target_sq) = find_removed_defender_target(before, &after, mv) {
                format!(
                    "removes a key defender ({cap_desc}), leaving the {} vulnerable",
                    piece_on(&after, target_sq)
                )
            } else {
                format!("removes a key defender ({cap_desc})")
            }
        }
        TacticalMotif::OverloadedDefender => {
            "exploits an overloaded enemy defender tied down to multiple threats".to_string()
        }
        TacticalMotif::TrappedPiece => {
            if let Some(trapped_sq) = find_trapped_piece_sq(before, &after) {
                format!(
                    "traps the {} with no safe escape",
                    piece_on(&after, trapped_sq)
                )
            } else {
                "traps an enemy piece".to_string()
            }
        }
        TacticalMotif::FreePiece => {
            let cap_role = before
                .board()
                .piece_at(to)
                .map(|p| p.role)
                .or_else(|| mv.capture())
                .unwrap_or(Role::Knight);
            let enemy_recap = see_gain_for_turn(&after, to);
            if enemy_recap == 0 {
                format!("wins hanging material (the undefended {} on {to})", role_name(cap_role))
            } else {
                format!(
                    "wins material by capturing the {} on {to}",
                    role_name(cap_role)
                )
            }
        }
        TacticalMotif::WeakBackRank => {
            "exploits the weak back rank while the enemy king is boxed in".to_string()
        }
        TacticalMotif::Deflection => {
            if let Some(followup_san) = pv_followup_san(before, mv, pv_uci) {
                format!("uses deflection to lure the defender away and set up {followup_san}")
            } else {
                "uses deflection to pull a key enemy piece off its defensive post".to_string()
            }
        }
        TacticalMotif::Zwischenzug => {
            if let Some(followup_san) = pv_followup_san(before, mv, pv_uci) {
                format!("inserts an in-between move (zwischenzug) with tempo before playing {followup_san}")
            } else {
                "inserts a strong in-between check (zwischenzug) before recapturing".to_string()
            }
        }
        TacticalMotif::Interference => {
            format!("steps onto {to} with interference, cutting enemy defensive coordination")
        }
        TacticalMotif::GreekGift => {
            format!("launches a Greek Gift sacrifice on {to} to rip open the castled king")
        }
        TacticalMotif::Underpromotion => {
            let promo = mv.promotion().unwrap_or(Role::Knight);
            format!("uses a clever underpromotion to a {}", role_name(promo))
        }
        TacticalMotif::Clearance => {
            if let Some(from) = mv.from() {
                format!("clears {from} with tempo so another piece can exploit the square")
            } else {
                "clears a key square with tempo".to_string()
            }
        }
        TacticalMotif::TwoRooksOn7th => {
            "doubles rooks on the 7th rank, paralyzing enemy pawns and king".to_string()
        }
        TacticalMotif::F2F7Weakness => {
            let sq = if mover == Color::White { "f7" } else { "f2" };
            format!("applies dangerous tactical pressure to the weak {sq} square")
        }
        TacticalMotif::XRay => "creates an X-ray threat through the line".to_string(),
        TacticalMotif::Battery => {
            format!("builds a battery on {to} aimed at the enemy position")
        }
        TacticalMotif::AdvancedPawn => {
            format!("pushes a dangerous advanced pawn to {to}")
        }
        TacticalMotif::OtherTactic => "creates a strong tactical threat".to_string(),
    }
}

/// Extract `pv[2]` formatted in SAN when `pv_uci` begins with `mv`.
fn pv_followup_san(before: &Chess, mv: Move, pv_uci: Option<&str>) -> Option<String> {
    let pv = pv_uci?;
    let mut toks = pv.split_whitespace();
    let first = toks.next()?;
    if parse_uci_move(before, first) != Some(mv) {
        return None;
    }
    let opp_str = toks.next()?;
    let m2_str = toks.next()?;
    let mut after = before.clone();
    after.play_unchecked(mv);
    let opp_mv = parse_uci_move(&after, opp_str)?;
    after.play_unchecked(opp_mv);
    let m2 = parse_uci_move(&after, m2_str)?;
    Some(SanPlus::from_move(after, m2).to_string())
}

fn is_center_sq(sq: Square) -> bool {
    matches!(
        sq,
        Square::D4 | Square::E4 | Square::D5 | Square::E5
    )
}

fn is_extended_center(sq: Square) -> bool {
    let f = sq.file() as i32;
    let r = sq.rank() as i32;
    (2..=5).contains(&f) && (2..=5).contains(&r)
}

fn is_passed_pawn(pos: &Chess, sq: Square, color: Color) -> bool {
    let enemy_pawns = pos.board().pawns() & pos.board().by_color(color.other());
    let f = sq.file() as i32;
    let r = sq.rank() as i32;
    for ep in enemy_pawns {
        let ef = ep.file() as i32;
        let er = ep.rank() as i32;
        if (ef - f).abs() <= 1 {
            let ahead = match color {
                Color::White => er > r,
                Color::Black => er < r,
            };
            if ahead {
                return false;
            }
        }
    }
    true
}

fn is_knight_outpost(pos: &Chess, sq: Square, color: Color) -> bool {
    let r = sq.rank() as i32;
    let in_outpost_ranks = match color {
        Color::White => (3..=5).contains(&r), // ranks 4, 5, 6
        Color::Black => (2..=4).contains(&r), // ranks 5, 4, 3
    };
    if !in_outpost_ranks {
        return false;
    }
    let f = sq.file() as i32;
    if !(1..=6).contains(&f) {
        return false;
    }
    // Supported by at least one friendly pawn.
    let friendly_pawns = pos.board().pawns() & pos.board().by_color(color);
    let pawn_defended = attackers_of(pos, sq, color)
        .into_iter()
        .any(|a| friendly_pawns.contains(a));
    if !pawn_defended {
        return false;
    }
    // No enemy pawn on adjacent files can still advance to attack `sq`.
    let enemy_pawns = pos.board().pawns() & pos.board().by_color(color.other());
    for ep in enemy_pawns {
        let ef = ep.file() as i32;
        let er = ep.rank() as i32;
        if (ef - f).abs() == 1 {
            let can_chase = match color {
                Color::White => er > r,
                Color::Black => er < r,
            };
            if can_chase {
                return false;
            }
        }
    }
    true
}

/// Find the strongest newly created pressure target on the enemy camp after `mv` (when safe).
fn describe_pressure_clause(before: &Chess, after: &Chess, mv: Move, mover: Color) -> Option<String> {
    let enemy = mover.other();
    let to = mv.to();
    if !is_piece_safe(after, to, mover) {
        return None;
    }
    let moved_role = after.board().piece_at(to).map(|p| p.role)?;
    let my_val = role_value(moved_role);

    // 1. Piling up pressure on an already-pinned enemy piece!
    let existing_pins = find_pins(after, mover);
    for &(_, pinned_sq, _) in &existing_pins {
        if after.board().attacks_from(to).contains(pinned_sq)
            && !mv
                .from()
                .is_some_and(|f| before.board().attacks_from(f).contains(pinned_sq))
        {
            return Some(format!(
                "applies pressure to the pinned {}",
                piece_on(after, pinned_sq)
            ));
        }
    }

    // 2. Direct safe attack on a higher-value enemy piece (tempo!) or undefended enemy piece/pawn.
    let mut best_tempo: Option<(i32, Square)> = None;
    let mut best_undefended: Option<(i32, Square)> = None;
    let mut best_contested: Option<(i32, Square)> = None;

    for attacked in after.board().attacks_from(to) {
        let Some(target) = after.board().piece_at(attacked) else {
            continue;
        };
        if target.color != enemy || target.role == Role::King {
            continue;
        }
        let was_attacked_by_same = mv
            .from()
            .is_some_and(|f| before.board().attacks_from(f).contains(attacked));
        if was_attacked_by_same {
            continue;
        }
        let t_val = role_value(target.role);
        if t_val > my_val {
            if best_tempo.is_none_or(|(v, _)| t_val > v) {
                best_tempo = Some((t_val, attacked));
            }
        } else if attackers_of(after, attacked, enemy).is_empty() {
            if best_undefended.is_none_or(|(v, _)| t_val > v) {
                best_undefended = Some((t_val, attacked));
            }
        } else if attackers_of(after, attacked, mover).count() >= 2 && t_val >= 1 {
            if best_contested.is_none_or(|(v, _)| t_val > v) {
                best_contested = Some((t_val, attacked));
            }
        }
    }

    if let Some((_, sq)) = best_tempo {
        return Some(format!("attacks the {} with tempo", piece_on(after, sq)));
    }
    if let Some((_, sq)) = best_undefended {
        return Some(format!(
            "applies pressure to the undefended {}",
            piece_on(after, sq)
        ));
    }
    if let Some((_, sq)) = best_contested {
        return Some(format!(
            "increases pressure on the {}",
            piece_on(after, sq)
        ));
    }
    None
}

/// Deep positional & pressure explanation for non-tactical moves.
fn describe_positional_action(
    before: &Chess,
    mv: Move,
    san: &str,
    ctx: MoveTacticContext<'_>,
) -> String {
    let mut after = before.clone();
    after.play_unchecked(mv);
    let mover = before.turn();
    let enemy = mover.other();
    let to = mv.to();
    let from_opt = mv.from();
    let role = mv.role();

    // 1. Castling
    if mv.is_castle() {
        return if san.starts_with("O-O-O") {
            "castles queenside, tucking the king away and activating the rook toward the center"
                .to_string()
        } else {
            "castles kingside, securing the king and connecting the rooks".to_string()
        };
    }

    // 2. Promotion
    if let Some(promo) = mv.promotion() {
        return format!("promotes the pawn on {to} to a {}", role_name(promo));
    }

    // 3. Resolving check
    if before.is_check() {
        if let Some(cap) = mv.capture() {
            return format!("eliminates the checking {} on {to}", role_name(cap));
        }
        if role == Role::King {
            return format!("steps the king to {to} out of check");
        }
        return format!("interposes the {} on {to} to block the check", role_name(role));
    }

    let pressure = describe_pressure_clause(before, &after, mv, mover);

    // 4. Recaptures vs regular captures
    if let Some(cap) = mv.capture() {
        if ctx.prev_capture_sq == Some(to) {
            if let Some(p) = pressure {
                return format!("recaptures on {to} and {p}");
            }
            return format!(
                "recaptures the {} on {to} to maintain material balance",
                role_name(cap)
            );
        }
        let cap_val = role_value(cap);
        let mover_val = role_value(role);
        let enemy_recap = see_gain_for_turn(&after, to);
        if cap == Role::Pawn && enemy_recap == 0 {
            if let Some(p) = pressure {
                return format!("wins the pawn on {to} and {p}");
            }
            return format!("wins the pawn on {to}");
        }
        if cap_val == mover_val && enemy_recap > 0 {
            return format!("trades {}s on {to} to simplify the position", role_name(role));
        }
        if role == Role::Pawn && is_extended_center(to) {
            return format!("captures on {to} toward the center");
        }
        if let Some(p) = pressure {
            return format!("captures the {} on {to} and {p}", role_name(cap));
        }
        return format!("captures the {} on {to}", role_name(cap));
    }

    // 5. Rescuing a threatened friendly piece!
    if let Some(from) = from_opt {
        if role != Role::Pawn
            && see_threat_by(before, from, enemy) >= 2
            && is_piece_safe(&after, to, mover)
        {
            if let Some(p) = pressure {
                return format!(
                    "moves the threatened {} from {from} to safety on {to} while it {p}",
                    role_name(role)
                );
            }
            return format!(
                "sidesteps the attack on {from}, moving the {} to safety on {to}",
                role_name(role)
            );
        }
    }

    // 6. Defending an undefended / threatened friendly piece!
    let mut best_saved_ally: Option<(i32, Square, Role)> = None;
    for ally_sq in after.board().by_color(mover) {
        if ally_sq == to {
            continue;
        }
        let Some(ally) = after.board().piece_at(ally_sq) else {
            continue;
        };
        if ally.role == Role::King {
            continue;
        }
        let loss_before = see_threat_by(before, ally_sq, enemy);
        let loss_after = see_threat_by(&after, ally_sq, enemy);
        if loss_before >= 1 && loss_after == 0 {
            let v = role_value(ally.role);
            if best_saved_ally.is_none_or(|(bv, _, _)| v > bv) {
                best_saved_ally = Some((v, ally_sq, ally.role));
            }
        }
    }

    // 7. Piece-specific positional improvements (combined with pressure when present!)
    let back_rank = match mover {
        Color::White => Rank::First,
        Color::Black => Rank::Eighth,
    };
    let before_mob = from_opt
        .map(|f| before.board().attacks_from(f).count() as i32)
        .unwrap_or(0);
    let after_mob = after.board().attacks_from(to).count() as i32;

    let positional_core: Option<String> = match role {
        Role::Bishop => {
            let is_fianchetto = match mover {
                Color::White => matches!(to, Square::G2 | Square::B2),
                Color::Black => matches!(to, Square::G7 | Square::B7),
            };
            if is_fianchetto {
                Some(format!(
                    "fianchettoes the bishop on {to}, commanding the long diagonal"
                ))
            } else if from_opt.is_some_and(|f| f.rank() == back_rank) {
                Some(format!(
                    "develops the bishop to an active diagonal on {to}"
                ))
            } else if after_mob >= before_mob + 3 {
                Some(format!(
                    "improves the bishop's position onto a much more open diagonal on {to}"
                ))
            } else if after_mob > before_mob {
                Some(format!("improves the bishop's scope from {to}"))
            } else {
                None
            }
        }
        Role::Knight => {
            if is_knight_outpost(&after, to, mover) {
                Some(format!("plants the knight on a strong outpost on {to}"))
            } else if from_opt.is_some_and(|f| f.rank() == back_rank) {
                Some(format!(
                    "develops the knight to {to}, fighting for central control"
                ))
            } else if from_opt
                .is_some_and(|f| matches!(f.file(), File::A | File::H))
                && is_extended_center(to)
            {
                Some(format!(
                    "reroutes the knight off the rim to an active central post on {to}"
                ))
            } else if is_center_sq(to) || (is_extended_center(to) && after_mob > before_mob) {
                Some(format!(
                    "improves the knight's position by centralizing it on {to}"
                ))
            } else {
                None
            }
        }
        Role::Rook => {
            let seventh = match mover {
                Color::White => Rank::Seventh,
                Color::Black => Rank::Second,
            };
            let file_mask = shakmaty::Bitboard::from_file(to.file());
            let friendly_pawns_on_file =
                (after.board().pawns() & after.board().by_color(mover) & file_mask).any();
            let enemy_pawns_on_file =
                after.board().pawns() & after.board().by_color(enemy) & file_mask;

            if to.rank() == seventh {
                Some(format!(
                    "invades the 7th rank ({to}), pressuring enemy pawns and restricting the king"
                ))
            } else if !friendly_pawns_on_file && enemy_pawns_on_file.is_empty() {
                Some(format!(
                    "places the rook on the open {}-file",
                    file_char(to.file())
                ))
            } else if !friendly_pawns_on_file && enemy_pawns_on_file.any() {
                let target_pawn = enemy_pawns_on_file.into_iter().next();
                if let Some(psq) = target_pawn {
                    Some(format!(
                        "places the rook on the semi-open {}-file, applying pressure to {psq}",
                        file_char(to.file())
                    ))
                } else {
                    Some(format!(
                        "places the rook on the semi-open {}-file",
                        file_char(to.file())
                    ))
                }
            } else if matches!(to.file(), File::D | File::E)
                && from_opt.is_some_and(|f| matches!(f.file(), File::A | File::H))
            {
                Some(format!(
                    "centralizes the rook on {to} to support the center"
                ))
            } else {
                None
            }
        }
        Role::Pawn => {
            let enemy_pawn_targets: Vec<Square> = after
                .board()
                .attacks_from(to)
                .into_iter()
                .filter(|&sq| {
                    after
                        .board()
                        .piece_at(sq)
                        .is_some_and(|p| p.color == enemy && p.role == Role::Pawn)
                })
                .collect();
            let own_king = after.board().king_of(mover);
            let is_luft = match mover {
                Color::White => {
                    matches!(to, Square::H3 | Square::G3)
                        && own_king.is_some_and(|k| matches!(k, Square::G1 | Square::H1))
                }
                Color::Black => {
                    matches!(to, Square::H6 | Square::G6)
                        && own_king.is_some_and(|k| matches!(k, Square::G8 | Square::H8))
                }
            };
            if is_passed_pawn(&after, to, mover)
                && match mover {
                    Color::White => to.rank() as usize >= 4,
                    Color::Black => to.rank() as usize <= 3,
                }
            {
                Some(format!(
                    "pushes the passed {}-pawn to {to}, increasing promotion pressure",
                    file_char(to.file())
                ))
            } else if !enemy_pawn_targets.is_empty() && is_piece_safe(&after, to, mover) {
                Some(format!(
                    "challenges the pawn structure on {}",
                    enemy_pawn_targets[0]
                ))
            } else if is_center_sq(to) {
                Some(format!("claims central space on {to}"))
            } else if is_luft {
                Some("creates breathing room (luft) for the king on the back rank".to_string())
            } else if is_extended_center(to) {
                Some(format!("gains space on {to} and supports piece development"))
            } else {
                None
            }
        }
        Role::Queen => {
            if after.is_check() {
                Some(format!("checks the enemy king from {to}"))
            } else if after_mob >= before_mob + 3 && is_piece_safe(&after, to, mover) {
                Some(format!(
                    "improves the queen's activity on {to}, eyeing multiple lines"
                ))
            } else {
                None
            }
        }
        Role::King => {
            let non_pawn_mat: i32 = after
                .board()
                .occupied()
                .into_iter()
                .filter_map(|sq| after.board().piece_at(sq))
                .filter(|p| !matches!(p.role, Role::Pawn | Role::King))
                .map(|p| role_value(p.role))
                .sum();
            if non_pawn_mat <= 26 && is_extended_center(to) {
                Some(format!(
                    "activates the king toward the center ({to}) for the endgame"
                ))
            } else {
                Some(format!("tucks the king onto a safer square ({to})"))
            }
        }
    };

    // Combine positional improvement + pressure / defence naturally!
    if let Some((_, ally_sq, ally_role)) = best_saved_ally {
        if let Some(pos_text) = positional_core {
            return format!(
                "{pos_text} and defends the vulnerable {} on {ally_sq}",
                role_name(ally_role)
            );
        }
        if let Some(p) = pressure {
            return format!(
                "defends the vulnerable {} on {ally_sq} and {p}",
                role_name(ally_role)
            );
        }
        return format!(
            "defends the vulnerable {} on {ally_sq}",
            role_name(ally_role)
        );
    }

    match (positional_core, pressure) {
        (Some(pos_text), Some(p)) if !pos_text.contains("pressure") => {
            format!("{pos_text} and {p}")
        }
        (Some(pos_text), _) => pos_text,
        (None, Some(p)) => p,
        (None, None) => {
            if after.is_check() {
                format!("delivers a check from {to}")
            } else if after_mob > before_mob {
                format!("improves the {}'s activity on {to}", role_name(role))
            } else {
                format!(
                    "repositions the {} to {to} to improve coordination",
                    role_name(role)
                )
            }
        }
    }
}

/// Identify what concrete blunder/oversight the played move committed on the board.
fn diagnose_mistake_oversight(before: &Chess, after: &Chess, mv: Move) -> Option<String> {
    let mover = before.turn();
    let enemy = mover.other();
    let to = mv.to();
    let captured_val = mv.capture().map(role_value).unwrap_or(0);

    // 1. Did `mv` directly hang the moved piece itself on `to`?
    let self_loss = see_gain_for_turn(after, to) - captured_val;
    if self_loss >= 2 {
        return Some(format!(
            "leaves the {} en prise on {to}",
            role_name(mv.role())
        ));
    }

    // 2. Did `mv` leave another friendly non-pawn piece newly undefended/hanging?
    let mut worst_hung: Option<(i32, Square, Role)> = None;
    for sq in after.board().by_color(mover) {
        if sq == to {
            continue;
        }
        let Some(ally) = after.board().piece_at(sq) else {
            continue;
        };
        if matches!(ally.role, Role::Pawn | Role::King) {
            continue;
        }
        let before_loss = see_threat_by(before, sq, enemy);
        let after_loss = see_threat_by(after, sq, enemy);
        if before_loss < 2 && after_loss >= 2 {
            if worst_hung.is_none_or(|(w, _, _)| after_loss > w) {
                worst_hung = Some((after_loss, sq, ally.role));
            }
        }
    }
    if let Some((_, sq, role)) = worst_hung {
        return Some(format!(
            "leaves the {} on {sq} vulnerable",
            role_name(role)
        ));
    }
    None
}

pub fn explain_one_move(input: &ExplainMoveInput) -> String {
    let before_opt = parse_fen_to_position(&input.fen_before).ok();
    let after_opt = parse_fen_to_position(&input.fen_after).ok();
    let played_mv = before_opt
        .as_ref()
        .and_then(|pos| parse_uci_move(pos, &input.played_uci));
    let mover = before_opt
        .as_ref()
        .map(Position::turn)
        .unwrap_or(Color::White);
    let opp_name = match mover {
        Color::White => "Black",
        Color::Black => "White",
    };

    let prev_capture_sq = input.prev_capture_sq.as_deref().and_then(parse_sq);
    let prev_captured_val = input
        .prev_captured_piece
        .as_deref()
        .and_then(parse_role_name)
        .map(role_value)
        .unwrap_or(3);

    let played_pv = (input.best_uci.as_deref() == Some(input.played_uci.as_str()))
        .then_some(input.best_pv_uci.as_deref())
        .flatten();

    let played_ctx = MoveTacticContext {
        prev_capture_sq,
        prev_captured_val: if prev_capture_sq.is_some() {
            prev_captured_val
        } else {
            0
        },
        pv_uci: played_pv,
    };
    let best_ctx = MoveTacticContext {
        prev_capture_sq,
        prev_captured_val: if prev_capture_sq.is_some() {
            prev_captured_val
        } else {
            0
        },
        pv_uci: input.best_pv_uci.as_deref(),
    };

    let played_motifs = match (before_opt.as_ref(), played_mv) {
        (Some(pos), Some(mv)) => detect_motifs_with_context(pos, mv, played_ctx),
        _ => Vec::new(),
    };
    let top_played = pick_top_motif(&played_motifs);

    let best_mv = match (before_opt.as_ref(), input.best_uci.as_deref()) {
        (Some(pos), Some(uci)) if uci != input.played_uci => parse_uci_move(pos, uci),
        _ => None,
    };
    let best_motifs = match (before_opt.as_ref(), best_mv) {
        (Some(pos), Some(mv)) => detect_motifs_with_context(pos, mv, best_ctx),
        _ => Vec::new(),
    };
    let top_best = pick_top_motif(&best_motifs);

    let opp_mv = match (after_opt.as_ref(), input.opp_best_uci.as_deref()) {
        (Some(pos), Some(uci)) => parse_uci_move(pos, uci),
        _ => None,
    };
    let opp_ctx = MoveTacticContext {
        prev_capture_sq: played_mv.and_then(|m| m.is_capture().then(|| m.to())),
        prev_captured_val: played_mv
            .and_then(|m| m.capture().map(role_value))
            .unwrap_or(0),
        pv_uci: input.opp_pv_uci.as_deref(),
    };
    let opp_motifs = match (after_opt.as_ref(), opp_mv) {
        (Some(pos), Some(mv)) => detect_motifs_with_context(pos, mv, opp_ctx),
        _ => Vec::new(),
    };
    let top_opp = pick_top_motif(&opp_motifs);

    let eval_delta = match (input.eval_before_cp, input.eval_after_cp) {
        (Some(b), Some(a)) => Some(format!(" ({} → {})", fmt_cp(b), fmt_cp(a))),
        _ => None,
    };

    let sac_label = match (before_opt.as_ref(), played_mv) {
        (Some(pos), Some(mv)) if detect_brilliant_sacrifice(pos, mv, mover) >= 2 => {
            Some(classify_sacrifice_type(&input.fen_before, &input.played_uci).to_lowercase())
        }
        _ => None,
    };

    let opp_checks = after_opt
        .as_ref()
        .zip(opp_mv)
        .map(|(pos, mv)| {
            let mut next = pos.clone();
            next.play_unchecked(mv);
            next.is_check()
        })
        .unwrap_or(false);

    match input.classification.as_str() {
        "book" => {
            if let Some((_, name)) = lookup_opening_by_fen(&input.fen_after) {
                if name != "Starting Position" {
                    return format!("Book move in the {name}.");
                }
            }
            "Book move — follows established opening theory.".to_string()
        }
        "brilliant" => {
            let mut parts = Vec::new();
            if let Some(sac) = sac_label {
                parts.push(format!(
                    "Brilliant! {} with {}",
                    capitalize(&sac),
                    input.played_san
                ));
            } else {
                parts.push(format!(
                    "Brilliant! {} finds a strong tactical resource",
                    input.played_san
                ));
            }
            if let (Some(pos), Some(mv), Some(motif)) = (before_opt.as_ref(), played_mv, top_played)
            {
                let action = describe_tactical_action(pos, mv, motif, played_pv);
                parts.push(format!("that {action}."));
            } else if let (Some(pos), Some(mv)) = (before_opt.as_ref(), played_mv) {
                let pos_action =
                    describe_positional_action(pos, mv, &input.played_san, played_ctx);
                parts.push(format!("that {pos_action}."));
            } else {
                parts.push("that keeps a decisive edge.".to_string());
            }
            parts.join(" ")
        }
        "great" => {
            if let (Some(pos), Some(mv), Some(motif)) = (before_opt.as_ref(), played_mv, top_played)
            {
                let action = describe_tactical_action(pos, mv, motif, played_pv);
                format!(
                    "Great move! {} {action} and stands clearly above the alternatives.",
                    input.played_san
                )
            } else if let (Some(pos), Some(mv)) = (before_opt.as_ref(), played_mv) {
                let action = describe_positional_action(pos, mv, &input.played_san, played_ctx);
                format!(
                    "Great move! {} is the only strong move here — it {action}.",
                    input.played_san
                )
            } else {
                format!(
                    "Great move! {} is the only strong move keeping the advantage.",
                    input.played_san
                )
            }
        }
        "best" => {
            if input.mate_after == Some(0) || top_played == Some(TacticalMotif::Checkmate) {
                format!("Checkmate! {} ends the game.", input.played_san)
            } else if let (Some(pos), Some(mv), Some(motif)) =
                (before_opt.as_ref(), played_mv, top_played)
            {
                let action = describe_tactical_action(pos, mv, motif, played_pv);
                format!("Best move! {} {action}.", input.played_san)
            } else if let (Some(pos), Some(mv)) = (before_opt.as_ref(), played_mv) {
                let action = describe_positional_action(pos, mv, &input.played_san, played_ctx);
                format!("Best move — {} {action}.", input.played_san)
            } else {
                format!("Best move — {} matches the engine's top choice.", input.played_san)
            }
        }
        "excellent" => {
            if let (Some(pos), Some(mv), Some(motif)) = (before_opt.as_ref(), played_mv, top_played)
            {
                let action = describe_tactical_action(pos, mv, motif, played_pv);
                format!("Excellent move — {} {action}.", input.played_san)
            } else if let (Some(pos), Some(mv)) = (before_opt.as_ref(), played_mv) {
                let action = describe_positional_action(pos, mv, &input.played_san, played_ctx);
                format!("Excellent move — {} {action}.", input.played_san)
            } else {
                "Excellent move — nearly as strong as the engine's top choice.".to_string()
            }
        }
        "good" => {
            if let (Some(pos), Some(mv), Some(motif)) = (before_opt.as_ref(), played_mv, top_played)
            {
                let action = describe_tactical_action(pos, mv, motif, played_pv);
                format!("Good move — {} {action}.", input.played_san)
            } else if let (Some(pos), Some(mv)) = (before_opt.as_ref(), played_mv) {
                let action = describe_positional_action(pos, mv, &input.played_san, played_ctx);
                format!("Good move — {} {action}.", input.played_san)
            } else {
                "Solid move.".to_string()
            }
        }
        "inaccuracy" | "mistake" | "miss" | "blunder" => {
            let label = match input.classification.as_str() {
                "inaccuracy" => "Inaccuracy",
                "mistake" => "Mistake",
                "miss" => "Miss",
                _ => "Blunder",
            };
            let delta = eval_delta.unwrap_or_default();

            // Lead sentence with optional board oversight diagnosis.
            let oversight = match (before_opt.as_ref(), after_opt.as_ref(), played_mv) {
                (Some(b), Some(a), Some(mv)) => diagnose_mistake_oversight(b, a, mv),
                _ => None,
            };
            let first = if let Some(ov) = oversight {
                format!("{label}{delta} — {} {ov}.", input.played_san)
            } else {
                format!("{label}{delta}.")
            };
            let mut sentences = vec![first];

            // Missed engine-best alternative (tactical OR positional explanation!).
            if let Some(best_san) = input.best_san.as_deref() {
                if input.best_uci.as_deref() != Some(input.played_uci.as_str()) {
                    if let (Some(pos), Some(bmv), Some(motif)) =
                        (before_opt.as_ref(), best_mv, top_best)
                    {
                        let action = describe_tactical_action(
                            pos,
                            bmv,
                            motif,
                            input.best_pv_uci.as_deref(),
                        );
                        sentences.push(format!("Misses {best_san}, which {action}."));
                    } else if let Some(noun) = top_best.and_then(motif_noun) {
                        sentences.push(format!("Misses {best_san} ({noun})."));
                    } else if let (Some(pos), Some(bmv)) = (before_opt.as_ref(), best_mv) {
                        let pos_reason = describe_positional_action(pos, bmv, best_san, best_ctx);
                        sentences.push(format!("Better was {best_san}, which {pos_reason}."));
                    } else {
                        sentences.push(format!("Better was {best_san}."));
                    }
                }
            }

            // Tactical punishment allowed for the opponent.
            if let (Some(opp_san), Some(motif)) = (input.opp_best_san.as_deref(), top_opp) {
                if let (Some(apos), Some(omv)) = (after_opt.as_ref(), opp_mv) {
                    let action = describe_tactical_action(
                        apos,
                        omv,
                        motif,
                        input.opp_pv_uci.as_deref(),
                    );
                    let zw = if opp_checks
                        && !matches!(
                            motif,
                            TacticalMotif::DoubleCheck
                                | TacticalMotif::Checkmate
                                | TacticalMotif::DiscoveredCheck
                        )
                        && !opp_san.ends_with('+')
                        && !opp_san.ends_with('#')
                    {
                        " with check"
                    } else {
                        ""
                    };
                    sentences.push(format!("Allows {opp_name} {opp_san}{zw}, which {action}."));
                } else if let Some(noun) = motif_noun(motif) {
                    sentences.push(format!("Allows {opp_name} {opp_san} ({noun})."));
                }
            }
            sentences.join(" ")
        }
        _ => "Solid move.".to_string(),
    }
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

#[tauri::command]
#[specta::specta]
pub fn explain_game_moves(moves: Vec<ExplainMoveInput>) -> Vec<ExplainMoveOutput> {
    moves
        .iter()
        .map(|m| ExplainMoveOutput {
            ply: m.ply,
            explanation: explain_one_move(m),
        })
        .collect()
}

/// Human-friendly callout pill for an opening move (e.g. `"Pawn to c5"`, `"Knight to f3"`,
/// `"Pawn captures d4"`, `"Castle kingside"`), matching interactive opening-trainer style.
pub(crate) fn friendly_move_callout(mv: Move, san: &str) -> String {
    if mv.is_castle() {
        return if san.starts_with("O-O-O") {
            "Castle queenside".to_string()
        } else {
            "Castle kingside".to_string()
        };
    }
    let piece = match mv.role() {
        Role::Pawn => "Pawn",
        Role::Knight => "Knight",
        Role::Bishop => "Bishop",
        Role::Rook => "Rook",
        Role::Queen => "Queen",
        Role::King => "King",
    };
    let to = mv.to();
    if let Some(cap) = mv.capture() {
        if mv.role() == Role::Pawn {
            return format!("Pawn captures {to}");
        }
        return format!("{piece} captures {} on {to}", role_name(cap));
    }
    format!("{piece} to {to}")
}

/// Compute up to 2 strategic control/pressure arrows `(from_sq, target_sq)` created from `mv.to()`
/// (highlighting central squares d4/e4/d5/e5 or newly pressured enemy pieces).
pub(crate) fn compute_opening_control_arrows(before: &Chess, mv: Move) -> Vec<(String, String)> {
    let mut after = before.clone();
    after.play_unchecked(mv);
    let mover = before.turn();
    let enemy = mover.other();
    let to = mv.to();
    let to_str = to.to_string();
    let attacks = after.board().attacks_from(to);

    let mut arrows: Vec<(i32, String)> = Vec::new();
    for sq in attacks {
        if let Some(p) = after.board().piece_at(sq) {
            if p.color == enemy && p.role != Role::King {
                let score = 20 + role_value(p.role);
                arrows.push((score, sq.to_string()));
                continue;
            }
        }
        if is_center_sq(sq) {
            arrows.push((15, sq.to_string()));
        } else if matches!(sq, Square::C4 | Square::F4 | Square::C5 | Square::F5 | Square::F7 | Square::F2) {
            arrows.push((8, sq.to_string()));
        }
    }
    arrows.sort_by(|a, b| b.0.cmp(&a.0));
    arrows
        .into_iter()
        .take(2)
        .map(|(_, dst)| (to_str.clone(), dst))
        .collect()
}

/// Build an automatic Coach teaching note for an ECO opening ply, combining opponent context
/// with the strategic reason for playing `mv`.
pub(crate) fn explain_eco_opening_step(
    before: &Chess,
    mv: Move,
    san: &str,
    opp_prev_before: Option<&Chess>,
    opp_prev_mv: Option<(Move, &str)>,
) -> String {
    let opp_sentence = if let (Some(ob), Some((omv, osan))) = (opp_prev_before, opp_prev_mv) {
        let opp_color = if ob.turn() == Color::White {
            "White"
        } else {
            "Black"
        };
        let opp_reason = describe_positional_action(ob, omv, osan, MoveTacticContext::default());
        Some(format!("{opp_color} played {osan}, which {opp_reason}."))
    } else {
        None
    };

    let my_reason = describe_positional_action(before, mv, san, MoveTacticContext::default());
    let my_sentence = capitalize(&format!("{my_reason} to keep your pieces coordinated and active."));
    match opp_sentence {
        Some(o) => format!("{o} {my_sentence}"),
        None => my_sentence,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_input() -> ExplainMoveInput {
        ExplainMoveInput {
            ply: 1,
            fen_before: String::new(),
            fen_after: String::new(),
            played_uci: String::new(),
            played_san: String::new(),
            classification: "best".into(),
            best_uci: None,
            best_san: None,
            opp_best_uci: None,
            opp_best_san: None,
            eval_before_cp: None,
            eval_after_cp: None,
            mate_after: None,
            prev_capture_sq: None,
            prev_captured_piece: None,
            best_pv_uci: None,
            opp_pv_uci: None,
        }
    }

    #[test]
    fn explains_best_move_with_royal_fork_motif_and_exact_targets() {
        let input = ExplainMoveInput {
            ply: 20,
            fen_before: "r3k3/8/8/3N4/8/8/8/4K3 w - - 0 1".into(),
            fen_after: "r3k3/2N5/8/8/8/8/8/4K3 b - - 1 1".into(),
            played_uci: "d5c7".into(),
            played_san: "Nc7+".into(),
            classification: "best".into(),
            best_uci: Some("d5c7".into()),
            best_san: Some("Nc7+".into()),
            opp_best_uci: Some("e8d7".into()),
            opp_best_san: Some("Kd7".into()),
            eval_before_cp: Some(600),
            eval_after_cp: Some(600),
            ..base_input()
        };
        let text = explain_one_move(&input);
        assert!(text.contains("fork"), "got: {text}");
        assert!(text.contains("Nc7+"), "got: {text}");
        assert!(text.contains("king on e8"), "got: {text}");
        assert!(text.contains("rook on a8"), "got: {text}");
    }

    #[test]
    fn explains_blunder_with_missed_motif_and_eval_delta() {
        let input = ExplainMoveInput {
            ply: 20,
            fen_before: "r3k3/8/8/3N4/8/8/8/4K3 w - - 0 1".into(),
            fen_after: "r3k3/8/8/3N4/8/8/4K3/8 b - - 1 1".into(),
            played_uci: "e1e2".into(),
            played_san: "Ke2".into(),
            classification: "blunder".into(),
            best_uci: Some("d5c7".into()),
            best_san: Some("Nc7+".into()),
            eval_before_cp: Some(600),
            eval_after_cp: Some(100),
            ..base_input()
        };
        let text = explain_one_move(&input);
        assert!(text.contains("Blunder"), "got: {text}");
        assert!(text.contains("Misses Nc7+"), "got: {text}");
        assert!(text.contains("fork"), "got: {text}");
    }

    #[test]
    fn explains_book_move_with_opening_name() {
        let input = ExplainMoveInput {
            ply: 2,
            fen_before: "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1".into(),
            fen_after: "rnbqkbnr/pp1ppppp/8/2p5/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 2".into(),
            played_uci: "c7c5".into(),
            played_san: "c5".into(),
            classification: "book".into(),
            eval_before_cp: Some(25),
            eval_after_cp: Some(25),
            ..base_input()
        };
        let text = explain_one_move(&input);
        assert!(text.contains("Sicilian"), "got: {text}");
    }

    #[test]
    fn explains_positional_pressure_bishop_improvement_and_recaptures() {
        // 1. Rook moves to semi-open c-file applying pressure to Black pawn on c6!
        let rook_input = ExplainMoveInput {
            ply: 18,
            fen_before: "r3k3/pp3ppp/2p5/8/8/8/PP1P1PPP/R3K3 w Qq - 0 10".into(),
            fen_after: "r3k3/pp3ppp/2p5/8/8/8/PP1P1PPP/2R1K3 b q - 1 10".into(),
            played_uci: "a1c1".into(),
            played_san: "Rc1".into(),
            classification: "best".into(),
            ..base_input()
        };
        let rook_text = explain_one_move(&rook_input);
        assert!(
            rook_text.contains("semi-open c-file") && rook_text.contains("pressure to c6"),
            "got: {rook_text}"
        );

        // 2. Bishop fianchettoes onto g2 commanding the long diagonal!
        let bishop_input = ExplainMoveInput {
            ply: 7,
            fen_before: "rnbqkbnr/pppppppp/8/8/8/6P1/PPPPPP1P/RNBQKBNR w KQkq - 0 2".into(),
            fen_after: "rnbqkbnr/pppppppp/8/8/8/6P1/PPPPPPBP/RNBQK1NR b KQkq - 1 2".into(),
            played_uci: "f1g2".into(),
            played_san: "Bg2".into(),
            classification: "good".into(),
            ..base_input()
        };
        let bishop_text = explain_one_move(&bishop_input);
        assert!(
            bishop_text.contains("fianchettoes the bishop") && bishop_text.contains("diagonal"),
            "got: {bishop_text}"
        );

        // 3. Routine recapture is called a recapture — NOT "wins hanging material"!
        let recap_input = ExplainMoveInput {
            ply: 14,
            fen_before: "4k3/8/5b2/8/8/5Q2/8/4K3 w - - 0 8".into(),
            fen_after: "4k3/8/5Q2/8/8/8/8/4K3 b - - 0 8".into(),
            played_uci: "f3f6".into(),
            played_san: "Qxf6".into(),
            classification: "best".into(),
            prev_capture_sq: Some("f6".into()),
            prev_captured_piece: Some("knight".into()),
            ..base_input()
        };
        let recap_text = explain_one_move(&recap_input);
        assert!(
            recap_text.contains("recaptures") && !recap_text.contains("hanging"),
            "got: {recap_text}"
        );
    }
}

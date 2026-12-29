//! Stage 5 derived insights: opening-book stats, endgame material families,
//! transparent strategy indicators, and heuristic brilliant-move candidates.
//!
//! All calculations run purely over saved `reviewed_plies` (no Stockfish re-run)
//! and are cached under `INSIGHTS_RULES_VERSION` so rules can evolve safely.
//! Because harmonic mean is `count / sum(1 / max(1, acc))`, storing `(count, sum_inv)`
//! per game lets timeframe, opening, and structure filters stay exact and fast.

use crate::advanced_stats_metrics::{
    get_game_phases, move_accuracy, move_cp_loss, normalize_score_for_color, win_chance,
    PlyEvalRecord,
};
use crate::engine::parse_fen_to_position;
use crate::opening::{is_book_position, lookup_opening_by_fen};
use serde::{Deserialize, Serialize};
use shakmaty::{uci::UciMove, Chess, Color, Move, Position, Role};
use specta::Type;
use std::collections::{BTreeMap, HashMap};

/// Bumped whenever Stage 5 definitions or thresholds change.
/// v2: uses legal-capture Static Exchange Evaluation (SEE) with king value 100
/// so protected pieces near the enemy king are never misclassified as sacrifices.
/// v3: detects engine-best underpromotions alongside piece sacrifices.
/// v4: counts intermediate ECO prefix positions in `BOOK_POSITIONS` so book streaks
///     no longer cut off early on unnamed intermediate moves (e.g. Ruy Lopez `4. Ba4`).
pub const INSIGHTS_RULES_VERSION: i64 = 4;

const OPENING_MISTAKE_MIN_CP: f64 = 100.0;
const OPENING_MISTAKE_MIN_WIN: f64 = 10.0;
const ENDGAME_BETTER_THRESHOLD_CP: f64 = 150.0;
const BRILLIANT_MAX_CP_LOSS: f64 = 25.0;
const BRILLIANT_MIN_PREV_CP: f64 = -150.0;
const BRILLIANT_MAX_PREV_CP: f64 = 500.0;
const BRILLIANT_MIN_NEXT_CP: f64 = 0.0;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HarmonicAcc {
    pub count: u32,
    pub sum_inv: f64,
    pub sum_cpl: f64,
}

impl HarmonicAcc {
    pub fn push(&mut self, accuracy: f64, cpl: f64) {
        self.count += 1;
        self.sum_inv += 1.0 / accuracy.max(1.0);
        self.sum_cpl += cpl;
    }

    pub fn merge(&mut self, other: &HarmonicAcc) {
        self.count += other.count;
        self.sum_inv += other.sum_inv;
        self.sum_cpl += other.sum_cpl;
    }

    pub fn accuracy(&self) -> Option<f64> {
        if self.count == 0 || self.sum_inv <= 0.0 {
            None
        } else {
            Some(self.count as f64 / self.sum_inv)
        }
    }

    pub fn avg_cpl(&self) -> Option<f64> {
        if self.count == 0 {
            None
        } else {
            Some(self.sum_cpl / self.count as f64)
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StrategyGameBuckets {
    pub active_piece: HarmonicAcc,
    pub attacking: HarmonicAcc,
    pub defending: HarmonicAcc,
    pub pawn_structure: HarmonicAcc,
    pub space_advantage: HarmonicAcc,
    pub overall: HarmonicAcc,
}

impl StrategyGameBuckets {
    pub fn merge(&mut self, other: &StrategyGameBuckets) {
        self.active_piece.merge(&other.active_piece);
        self.attacking.merge(&other.attacking);
        self.defending.merge(&other.defending);
        self.pawn_structure.merge(&other.pawn_structure);
        self.space_advantage.merge(&other.space_advantage);
        self.overall.merge(&other.overall);
    }
}

#[derive(Debug, Clone)]
pub struct InsightsPlyInput {
    pub ply: u32,
    pub fen: String,
    pub played_uci: Option<String>,
    pub best_uci: Option<String>,
    pub pv_uci: String,
    pub eval_cp: Option<i32>,
    pub mate_in: Option<i32>,
}

impl From<&InsightsPlyInput> for PlyEvalRecord {
    fn from(value: &InsightsPlyInput) -> Self {
        Self {
            ply: value.ply,
            fen: value.fen.clone(),
            eval_cp: value.eval_cp,
            mate_in: value.mate_in,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComputedGameInsights {
    pub result: String,
    pub book_plies: u32,
    pub eco: Option<String>,
    pub opening_name: Option<String>,
    pub opening_family: Option<String>,
    pub opening_mistakes: u32,
    pub opening_acc: HarmonicAcc,
    pub endgame_family: Option<String>,
    pub endgame_start_white_cp: Option<f64>,
    pub endgame_acc: HarmonicAcc,
    pub structure_type: String,
    pub strategy: StrategyGameBuckets,
}

#[derive(Debug, Clone)]
pub struct BrilliantCandidateRecord {
    pub ply: u32,
    pub mover: Color,
    pub fen: String,
    pub move_uci: String,
    pub pv_uci: String,
    pub eval_before_cp: i32,
    pub eval_after_cp: i32,
    pub sacrifice_value: i32,
    pub result: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OpeningPerformanceRow {
    pub family: String,
    pub games: u32,
    pub wins: u32,
    pub draws: u32,
    pub losses: u32,
    pub win_pct: f64,
    pub score_pct: f64,
    pub accuracy: Option<f64>,
    pub avg_book_moves: f64,
    pub avg_opening_mistakes: f64,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EndgameOutcomeBucket {
    pub label: String,
    pub games: u32,
    pub wins: u32,
    pub draws: u32,
    pub losses: u32,
    pub win_pct: Option<f64>,
    pub hold_pct: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EndgameFamilyRow {
    pub family: String,
    pub label: String,
    pub games: u32,
    pub move_count: u32,
    pub accuracy: Option<f64>,
    pub avg_cpl: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StrategyIndicatorRow {
    pub key: String,
    pub label: String,
    pub description: String,
    pub accuracy: Option<f64>,
    pub avg_cpl: Option<f64>,
    pub move_count: u32,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BrilliantMoveItem {
    pub game_id: i64,
    pub ply: u32,
    pub mover: String,
    pub fen: String,
    pub move_uci: String,
    pub pv_uci: String,
    pub eval_before_cp: i32,
    pub eval_after_cp: i32,
    pub sacrifice_value: i32,
    pub sacrifice_type: String,
    pub result: String,
    pub game_date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct InsightsSummary {
    pub source_database: String,
    pub stats_path: String,
    pub insights_rules_version: i64,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub analyzed_games: u32,
    pub total_reviewed_games: u32,
    pub pending_games: u32,
    pub filtered_games: u32,
    // Openings
    pub detected_player: Option<String>,
    pub avg_book_moves: Option<f64>,
    pub avg_opening_mistakes: Option<f64>,
    pub opening_accuracy: Option<f64>,
    pub openings_by_family: Vec<OpeningPerformanceRow>,
    // Endgames
    pub endgame_games: u32,
    pub endgame_outcomes: Vec<EndgameOutcomeBucket>,
    pub endgame_families: Vec<EndgameFamilyRow>,
    // Strategy
    pub structure_filter: String,
    pub structure_counts: BTreeMap<String, u32>,
    pub strategy_indicators: Vec<StrategyIndicatorRow>,
    // Brilliant candidates
    pub sacrifice_filter: String,
    pub brilliant_count: u32,
    pub brilliant_type_counts: BTreeMap<String, u32>,
    pub brilliant_moves: Vec<BrilliantMoveItem>,
}

fn role_value(role: Role) -> i32 {
    match role {
        Role::Pawn => 1,
        Role::Knight => 3,
        Role::Bishop => 3,
        Role::Rook => 5,
        Role::Queen => 9,
        Role::King => 0,
    }
}

fn parse_uci_move(pos: &Chess, uci_str: &str) -> Option<Move> {
    UciMove::from_ascii(uci_str.as_bytes())
        .ok()?
        .to_move(pos)
        .ok()
}

pub fn opening_family_name(full_name: &str) -> String {
    full_name
        .split(':')
        .next()
        .unwrap_or(full_name)
        .trim()
        .to_string()
}

/// Classify endgame material family matching the Endgames tab categories.
pub fn classify_endgame_family(pos: &Chess) -> &'static str {
    let board = pos.board();
    if board.queens().any() {
        "queen"
    } else if board.rooks().any() {
        "rook_and_pawn"
    } else if board.knights().is_empty() && board.bishops().is_empty() {
        "king_and_pawn"
    } else {
        "other"
    }
}

pub fn endgame_family_label(family: &str) -> &'static str {
    match family {
        "king_and_pawn" => "King and pawn endgames",
        "rook_and_pawn" => "Rook and pawn endgames",
        "queen" => "Queen endgames",
        _ => "Other endgames",
    }
}

/// Transparent pawn-structure classifier based on remaining central (`d`/`e`) pawns
/// around move 10–15 (`ply 20..=30`, falling back to mid-game position).
pub fn classify_structure(pos: &Chess) -> &'static str {
    let pawns = pos.board().pawns();
    let mut center_pawns = 0;
    for sq in pawns {
        let f = sq.file() as usize;
        if f == 3 || f == 4 {
            center_pawns += 1;
        }
    }
    if center_pawns <= 2 {
        "open"
    } else if center_pawns == 3 {
        "semi_open"
    } else {
        "closed"
    }
}

fn material_balance_for(pos: &Chess, color: Color) -> i32 {
    let board = pos.board();
    let sum = |c: Color| -> i32 {
        board
            .by_color(c)
            .into_iter()
            .filter_map(|sq| board.piece_at(sq))
            .map(|p| role_value(p.role))
            .sum()
    };
    sum(color) - sum(color.other())
}

fn space_score(pos: &Chess, color: Color) -> i32 {
    let board = pos.board();
    let occupied = board.occupied();
    let mut controlled = 0;
    for sq in board.by_color(color) {
        for target in board.attacks_from(sq) {
            let r = target.rank() as usize;
            let in_enemy_half = match color {
                Color::White => r >= 4,
                Color::Black => r <= 3,
            };
            if in_enemy_half && !occupied.contains(target) {
                controlled += 1;
            }
        }
    }
    controlled
}

fn piece_mobility(pos: &Chess, color: Color) -> i32 {
    let board = pos.board();
    let mut mob = 0;
    for sq in board.by_color(color) {
        let Some(p) = board.piece_at(sq) else {
            continue;
        };
        if matches!(p.role, Role::Knight | Role::Bishop | Role::Rook | Role::Queen) {
            mob += board.attacks_from(sq).count() as i32;
        }
    }
    mob
}

fn enemy_king_pressure(pos: &Chess, color: Color) -> i32 {
    let board = pos.board();
    let Some(king_sq) = board.king_of(color.other()) else {
        return 0;
    };
    let kf = king_sq.file() as i32;
    let kr = king_sq.rank() as i32;
    let mut pressure = 0;
    for sq in board.by_color(color) {
        for target in board.attacks_from(sq) {
            if (target.file() as i32 - kf).abs() <= 1 && (target.rank() as i32 - kr).abs() <= 1 {
                pressure += 1;
            }
        }
    }
    pressure
}

fn see_piece_value(role: Role) -> i32 {
    match role {
        Role::Pawn => 1,
        Role::Knight => 3,
        Role::Bishop => 3,
        Role::Rook => 5,
        Role::Queen => 9,
        // High sentinel so a king is never treated as a cheap attacker; legality
        // already prevents a king from capturing any defended piece.
        Role::King => 100,
    }
}

/// Static Exchange Evaluation (SEE): maximum net material gain the side to move
/// can win by legally capturing (and trading down) on `target` square.
pub fn see_gain_on_square(pos: &Chess, target: shakmaty::Square) -> i32 {
    let Some(victim) = pos.board().piece_at(target) else {
        return 0;
    };
    if victim.role == Role::King || victim.color == pos.turn() {
        return 0;
    }
    let legal = pos.legal_moves();
    let best_capture = legal
        .iter()
        .copied()
        .filter(|m| m.to() == target && m.is_capture())
        .min_by_key(|m| see_piece_value(m.role()));
    let Some(mv) = best_capture else {
        return 0;
    };
    let captured_val = see_piece_value(victim.role);
    let mut next = pos.clone();
    next.play_unchecked(mv);
    (captured_val - see_gain_on_square(&next, target)).max(0)
}

/// Classify a brilliant sacrifice by the piece risked (and capture type for exchange sacs).
/// Computed on the fly from `(fen, move_uci)` so no SQLite migration or cache rebuild is needed.
pub fn classify_sacrifice_type(fen: &str, move_uci: &str) -> String {
    let Ok(before) = parse_fen_to_position(fen) else {
        return "Material sacrifice".to_string();
    };
    let Some(mv) = parse_uci_move(&before, move_uci) else {
        return "Material sacrifice".to_string();
    };
    if let Some(promo) = mv.promotion() {
        if promo != Role::Queen {
            return "Underpromotion".to_string();
        }
    }
    let role = mv.promotion().unwrap_or_else(|| mv.role());
    match role {
        Role::Queen => "Queen sacrifice",
        Role::Rook => {
            if matches!(mv.capture(), Some(Role::Knight | Role::Bishop)) {
                "Exchange sacrifice"
            } else {
                "Rook sacrifice"
            }
        }
        Role::Bishop => "Bishop sacrifice",
        Role::Knight => "Knight sacrifice",
        Role::Pawn => "Pawn sacrifice",
        Role::King => "Material sacrifice",
    }
    .to_string()
}

/// Detect a TRUE sacrifice: after `mv`, the opponent can legally win >= 2 material points
/// via capture sequence on `mv.to()`, net of whatever `mv` itself captured.
/// Protected pieces (including next to the enemy king) return 0.
pub fn detect_brilliant_sacrifice(before: &Chess, mv: Move, _mover: Color) -> i32 {
    let mut after = before.clone();
    after.play_unchecked(mv);
    let to = mv.to();
    let Some(moved_piece) = after.board().piece_at(to) else {
        return 0;
    };
    let piece_val = see_piece_value(moved_piece.role);
    if piece_val < 3 || moved_piece.role == Role::King {
        return 0;
    }
    let captured_val = mv.capture().map(see_piece_value).unwrap_or(0);
    // Must not simply be trading into a bigger piece.
    if captured_val >= piece_val {
        return 0;
    }
    let enemy_see = see_gain_on_square(&after, to);
    let net_sacrifice = enemy_see - captured_val;
    if net_sacrifice >= 2 {
        net_sacrifice
    } else {
        0
    }
}

/// Compute all Stage 5 insights and brilliant candidates for one reviewed game.
pub fn compute_game_insights(
    result: &str,
    plies: &[InsightsPlyInput],
) -> (ComputedGameInsights, Vec<BrilliantCandidateRecord>) {
    let mut sorted: Vec<&InsightsPlyInput> = plies.iter().collect();
    sorted.sort_by_key(|p| p.ply);

    let parsed_positions: Vec<Option<Chess>> = sorted
        .iter()
        .map(|p| parse_fen_to_position(&p.fen).ok())
        .collect();
    let phase_boards: Vec<Chess> = parsed_positions
        .iter()
        .skip(1)
        .filter_map(|p| p.clone())
        .collect();
    let phases = get_game_phases(&phase_boards);

    // 1. Opening book detection (consecutive plies matching any ECO position or prefix).
    let mut book_plies = 0u32;
    let mut eco: Option<String> = None;
    let mut opening_name: Option<String> = None;
    let mut book_open = true;
    for ply_row in sorted.iter().skip(1) {
        if !book_open {
            break;
        }
        if ply_row.ply > 40 {
            break;
        }
        if is_book_position(&ply_row.fen) {
            book_plies += 1;
            if let Some((e, name)) = lookup_opening_by_fen(&ply_row.fen) {
                if name != "Starting Position" {
                    eco = Some(e);
                    opening_name = Some(name);
                }
            }
        } else {
            book_open = false;
        }
    }
    let opening_family = opening_name.as_deref().map(opening_family_name);

    // 2. Endgame family & start evaluation.
    let endgame_ply_idx = phases.endgame_ply;
    let (endgame_family, endgame_start_white_cp) = if let Some(ep) = endgame_ply_idx {
        let board_opt = phase_boards.get(ep);
        let family = board_opt.map(|b| classify_endgame_family(b).to_string());
        let eval_row = sorted.iter().find(|p| p.ply as usize == ep + 1);
        let white_cp = eval_row
            .and_then(|p| normalize_score_for_color(p.eval_cp, p.mate_in, &p.fen, Color::White));
        (family, white_cp)
    } else {
        (None, None)
    };

    // 3. Pawn structure classification around ply 20 (move 10), fallback to middlegame/middle ply.
    let struct_pos = parsed_positions
        .get(20)
        .and_then(|p| p.as_ref())
        .or_else(|| {
            let mid = parsed_positions.len() / 2;
            parsed_positions.get(mid).and_then(|p| p.as_ref())
        });
    let structure_type = struct_pos
        .map(classify_structure)
        .unwrap_or("open")
        .to_string();

    let mut opening_acc = HarmonicAcc::default();
    let mut opening_mistakes = 0u32;
    let mut endgame_acc = HarmonicAcc::default();
    let mut strategy = StrategyGameBuckets::default();
    let mut brilliants = Vec::new();

    for i in 0..sorted.len().saturating_sub(1) {
        let prev = sorted[i];
        let curr = sorted[i + 1];
        if curr.ply != prev.ply + 1 {
            continue;
        }
        let Some(before_pos) = parsed_positions[i].as_ref() else {
            continue;
        };
        let Some(after_pos) = parsed_positions[i + 1].as_ref() else {
            continue;
        };
        let mover = before_pos.turn();
        let Some(prev_cp) = normalize_score_for_color(prev.eval_cp, prev.mate_in, &prev.fen, mover)
        else {
            continue;
        };
        let Some(next_cp) = normalize_score_for_color(curr.eval_cp, curr.mate_in, &curr.fen, mover)
        else {
            continue;
        };
        let acc = move_accuracy(prev_cp, next_cp);
        let cpl = move_cp_loss(prev_cp, next_cp);
        let win_loss = (win_chance(prev_cp) - win_chance(next_cp)).max(0.0);
        let ply_index = curr.ply.saturating_sub(1) as usize;

        let is_endgame = endgame_ply_idx.is_some_and(|e| ply_index >= e);
        let is_opening = !is_endgame
            && phases
                .middlegame_ply
                .is_none_or(|m| ply_index < m);

        if is_opening {
            opening_acc.push(acc, cpl);
        }
        // Opening mistake: significant error while still in book or immediately leaving book.
        if curr.ply <= book_plies + 2
            && (cpl >= OPENING_MISTAKE_MIN_CP || win_loss >= OPENING_MISTAKE_MIN_WIN)
        {
            opening_mistakes += 1;
        }
        if is_endgame {
            endgame_acc.push(acc, cpl);
        }

        // Strategy indicators (middlegame moves + any measurable proxy change).
        if !is_opening && !is_endgame {
            strategy.overall.push(acc, cpl);
        }
        if let Some(mv_str) = prev.played_uci.as_deref() {
            if let Some(mv) = parse_uci_move(before_pos, mv_str) {
                let role = mv.role();
                if matches!(role, Role::Pawn) && !mv.is_promotion() {
                    strategy.pawn_structure.push(acc, cpl);
                }
                if matches!(role, Role::Knight | Role::Bishop | Role::Rook | Role::Queen)
                    && piece_mobility(after_pos, mover) > piece_mobility(before_pos, mover)
                {
                    strategy.active_piece.push(acc, cpl);
                }
                if enemy_king_pressure(after_pos, mover) > enemy_king_pressure(before_pos, mover)
                    || after_pos.is_check()
                {
                    strategy.attacking.push(acc, cpl);
                }
                if before_pos.is_check()
                    || prev_cp <= -100.0
                    || material_balance_for(before_pos, mover) < 0
                {
                    strategy.defending.push(acc, cpl);
                }
                if space_score(after_pos, mover) > space_score(before_pos, mover) {
                    strategy.space_advantage.push(acc, cpl);
                }

                // Stricter heuristic brilliant-move candidate (MultiPV=1 caveat disclosed in UI).
                let played_is_best = prev.best_uci.as_deref() == Some(mv_str);
                let underpromo = mv
                    .promotion()
                    .filter(|p| matches!(p, Role::Knight | Role::Bishop | Role::Rook));
                let qualifies_underpromo = underpromo.is_some()
                    && played_is_best
                    && cpl <= BRILLIANT_MAX_CP_LOSS
                    && prev_cp >= BRILLIANT_MIN_PREV_CP
                    && next_cp >= BRILLIANT_MIN_NEXT_CP
                    && curr.ply >= 8;
                let qualifies_sac = played_is_best
                    && cpl <= BRILLIANT_MAX_CP_LOSS
                    && prev_cp >= BRILLIANT_MIN_PREV_CP
                    && prev_cp <= BRILLIANT_MAX_PREV_CP
                    && next_cp >= BRILLIANT_MIN_NEXT_CP
                    && curr.ply >= 8
                    && !after_pos.is_checkmate();
                if qualifies_underpromo || qualifies_sac {
                    let sac = detect_brilliant_sacrifice(before_pos, mv, mover);
                    let value = if let Some(promo) = underpromo {
                        sac.max(9 - see_piece_value(promo))
                    } else {
                        sac
                    };
                    if underpromo.is_some() || sac >= 2 {
                        brilliants.push(BrilliantCandidateRecord {
                            ply: prev.ply,
                            mover,
                            fen: prev.fen.clone(),
                            move_uci: mv_str.to_string(),
                            pv_uci: prev.pv_uci.clone(),
                            eval_before_cp: prev_cp.round() as i32,
                            eval_after_cp: next_cp.round() as i32,
                            sacrifice_value: value,
                            result: result.to_string(),
                        });
                    }
                }
            }
        }
    }

    (
        ComputedGameInsights {
            result: result.to_string(),
            book_plies,
            eco,
            opening_name,
            opening_family,
            opening_mistakes,
            opening_acc,
            endgame_family,
            endgame_start_white_cp,
            endgame_acc,
            structure_type,
            strategy,
        },
        brilliants,
    )
}

pub fn aggregate_insights(
    games: &[(i64, ComputedGameInsights)],
    brilliants: Vec<BrilliantMoveItem>,
    structure_filter: &str,
    sacrifice_filter: &str,
    source_database: String,
    stats_path: String,
    start_date: Option<String>,
    end_date: Option<String>,
    analyzed_games: u32,
    total_reviewed_games: u32,
    detected_player: Option<String>,
    player_color_by_id: &HashMap<i64, Color>,
) -> InsightsSummary {
    let mut book_moves_sum = 0.0;
    let mut opening_mistakes_sum = 0u64;
    let mut total_opening_acc = HarmonicAcc::default();

    #[derive(Default)]
    struct OpFamAcc {
        games: u32,
        wins: u32,
        draws: u32,
        losses: u32,
        book_plies_sum: u64,
        mistakes_sum: u64,
        acc: HarmonicAcc,
    }
    let mut op_families: BTreeMap<String, OpFamAcc> = BTreeMap::new();

    #[derive(Default)]
    struct EgFamAcc {
        games: u32,
        acc: HarmonicAcc,
    }
    let mut eg_families: BTreeMap<String, EgFamAcc> = BTreeMap::new();
    let mut eg_games = 0u32;

    // Better / Equal / Worse from side-to-lead perspective on the whole DB.
    let mut better_w = 0u32;
    let mut better_d = 0u32;
    let mut better_l = 0u32;
    let mut worse_w = 0u32;
    let mut worse_d = 0u32;
    let mut worse_l = 0u32;
    let mut equal_w = 0u32;
    let mut equal_d = 0u32;
    let mut equal_l = 0u32;

    let mut structure_counts: BTreeMap<String, u32> = BTreeMap::new();
    let mut strat_acc = StrategyGameBuckets::default();

    for (gid, g) in games {
        book_moves_sum += g.book_plies as f64 / 2.0;
        opening_mistakes_sum += g.opening_mistakes as u64;
        total_opening_acc.merge(&g.opening_acc);

        if let Some(ref fam) = g.opening_family {
            let entry = op_families.entry(fam.clone()).or_default();
            entry.games += 1;
            let perspective = player_color_by_id.get(gid).copied().unwrap_or(Color::White);
            match (g.result.as_str(), perspective) {
                ("1-0", Color::White) | ("0-1", Color::Black) => entry.wins += 1,
                ("1/2-1/2", _) => entry.draws += 1,
                ("0-1", Color::White) | ("1-0", Color::Black) => entry.losses += 1,
                _ => {}
            }
            entry.book_plies_sum += g.book_plies as u64;
            entry.mistakes_sum += g.opening_mistakes as u64;
            entry.acc.merge(&g.opening_acc);
        }

        if let Some(ref ef) = g.endgame_family {
            eg_games += 1;
            let entry = eg_families.entry(ef.clone()).or_default();
            entry.games += 1;
            entry.acc.merge(&g.endgame_acc);

            if let Some(wcp) = g.endgame_start_white_cp {
                if wcp >= ENDGAME_BETTER_THRESHOLD_CP {
                    match g.result.as_str() {
                        "1-0" => {
                            better_w += 1;
                            worse_l += 1;
                        }
                        "1/2-1/2" => {
                            better_d += 1;
                            worse_d += 1;
                        }
                        "0-1" => {
                            better_l += 1;
                            worse_w += 1;
                        }
                        _ => {}
                    }
                } else if wcp <= -ENDGAME_BETTER_THRESHOLD_CP {
                    match g.result.as_str() {
                        "0-1" => {
                            better_w += 1;
                            worse_l += 1;
                        }
                        "1/2-1/2" => {
                            better_d += 1;
                            worse_d += 1;
                        }
                        "1-0" => {
                            better_l += 1;
                            worse_w += 1;
                        }
                        _ => {}
                    }
                } else {
                    match g.result.as_str() {
                        "1-0" => equal_w += 1,
                        "1/2-1/2" => equal_d += 1,
                        "0-1" => equal_l += 1,
                        _ => {}
                    }
                }
            }
        }

        *structure_counts
            .entry(g.structure_type.clone())
            .or_insert(0) += 1;
        if structure_filter == "all" || structure_filter == g.structure_type {
            strat_acc.merge(&g.strategy);
        }
    }

    let n = games.len() as u32;
    let avg_book_moves = (n > 0).then(|| book_moves_sum / n as f64);
    let avg_opening_mistakes = (n > 0).then(|| opening_mistakes_sum as f64 / n as f64);

    let mut openings_by_family: Vec<OpeningPerformanceRow> = op_families
        .into_iter()
        .map(|(family, acc)| {
            let decisive = acc.wins + acc.draws + acc.losses;
            let win_pct = if decisive > 0 {
                (acc.wins as f64 / decisive as f64) * 100.0
            } else {
                0.0
            };
            let score_pct = if decisive > 0 {
                ((acc.wins as f64 + 0.5 * acc.draws as f64) / decisive as f64) * 100.0
            } else {
                0.0
            };
            OpeningPerformanceRow {
                family,
                games: acc.games,
                wins: acc.wins,
                draws: acc.draws,
                losses: acc.losses,
                win_pct,
                score_pct,
                accuracy: acc.acc.accuracy(),
                avg_book_moves: (acc.book_plies_sum as f64 / 2.0) / acc.games.max(1) as f64,
                avg_opening_mistakes: acc.mistakes_sum as f64 / acc.games.max(1) as f64,
            }
        })
        .collect();
    openings_by_family.sort_by(|a, b| b.games.cmp(&a.games).then_with(|| a.family.cmp(&b.family)));
    openings_by_family.truncate(25);

    let make_outcome = |label: &str, wins: u32, draws: u32, losses: u32| {
        let total = wins + draws + losses;
        EndgameOutcomeBucket {
            label: label.to_string(),
            games: total,
            wins,
            draws,
            losses,
            win_pct: (total > 0).then(|| (wins as f64 / total as f64) * 100.0),
            hold_pct: (total > 0).then(|| ((wins + draws) as f64 / total as f64) * 100.0),
        }
    };
    let endgame_outcomes = vec![
        make_outcome("From better position (side ahead)", better_w, better_d, better_l),
        make_outcome("From equal position (White W/D/L)", equal_w, equal_d, equal_l),
        make_outcome("From worse position (side behind)", worse_w, worse_d, worse_l),
    ];

    let family_order = ["king_and_pawn", "rook_and_pawn", "queen", "other"];
    let endgame_families = family_order
        .into_iter()
        .map(|key| {
            let entry = eg_families.get(key);
            EndgameFamilyRow {
                family: key.to_string(),
                label: endgame_family_label(key).to_string(),
                games: entry.map_or(0, |e| e.games),
                move_count: entry.map_or(0, |e| e.acc.count),
                accuracy: entry.and_then(|e| e.acc.accuracy()),
                avg_cpl: entry.and_then(|e| e.acc.avg_cpl()),
            }
        })
        .collect();

    let strat_row = |key: &str, label: &str, description: &str, acc: &HarmonicAcc| {
        StrategyIndicatorRow {
            key: key.to_string(),
            label: label.to_string(),
            description: description.to_string(),
            accuracy: acc.accuracy(),
            avg_cpl: acc.avg_cpl(),
            move_count: acc.count,
        }
    };
    let strategy_indicators = vec![
        strat_row(
            "active_piece",
            "Active piece accuracy",
            "Moves by pieces (N/B/R/Q) that increase total pseudo-legal piece mobility.",
            &strat_acc.active_piece,
        ),
        strat_row(
            "attacking",
            "Attacking accuracy",
            "Checks and moves that increase attacks on the ring around the opponent king.",
            &strat_acc.attacking,
        ),
        strat_row(
            "defending",
            "Defending accuracy",
            "Moves played while in check, down material, or defending from eval <= -100 cp.",
            &strat_acc.defending,
        ),
        strat_row(
            "overall",
            "Overall strategic accuracy",
            "Move-weighted harmonic-mean accuracy across middlegame moves (proxy indicator).",
            &strat_acc.overall,
        ),
        strat_row(
            "pawn_structure",
            "Pawn structure accuracy",
            "Non-promotion pawn moves affecting central control and pawn chains.",
            &strat_acc.pawn_structure,
        ),
        strat_row(
            "space_advantage",
            "Space advantage accuracy",
            "Moves that expand empty-square control in the opponent's half of the board.",
            &strat_acc.space_advantage,
        ),
    ];

    let brilliant_count = brilliants.len() as u32;
    let mut brilliant_type_counts: BTreeMap<String, u32> = BTreeMap::new();
    for item in &brilliants {
        *brilliant_type_counts
            .entry(item.sacrifice_type.clone())
            .or_insert(0) += 1;
    }
    let mut sorted_brilliants: Vec<BrilliantMoveItem> = if sacrifice_filter == "all" {
        brilliants
    } else {
        brilliants
            .into_iter()
            .filter(|item| item.sacrifice_type == sacrifice_filter)
            .collect()
    };
    sorted_brilliants.sort_by(|a, b| {
        b.sacrifice_value
            .cmp(&a.sacrifice_value)
            .then_with(|| b.game_id.cmp(&a.game_id))
    });
    sorted_brilliants.truncate(60);

    InsightsSummary {
        source_database,
        stats_path,
        insights_rules_version: INSIGHTS_RULES_VERSION,
        start_date,
        end_date,
        analyzed_games,
        total_reviewed_games,
        pending_games: total_reviewed_games.saturating_sub(analyzed_games),
        filtered_games: n,
        detected_player,
        avg_book_moves,
        avg_opening_mistakes,
        opening_accuracy: total_opening_acc.accuracy(),
        openings_by_family,
        endgame_games: eg_games,
        endgame_outcomes,
        endgame_families,
        structure_filter: structure_filter.to_string(),
        structure_counts,
        strategy_indicators,
        sacrifice_filter: sacrifice_filter.to_string(),
        brilliant_count,
        brilliant_type_counts,
        brilliant_moves: sorted_brilliants,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_lookup_detects_book_moves_and_family_name() {
        let start = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";
        let e4 = "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1";
        let c5 = "rnbqkbnr/pp1ppppp/8/2p5/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 2";
        assert_eq!(opening_family_name("Sicilian Defense: Najdorf Variation"), "Sicilian Defense");
        let plies = vec![
            InsightsPlyInput {
                ply: 0,
                fen: start.into(),
                played_uci: Some("e2e4".into()),
                best_uci: Some("e2e4".into()),
                pv_uci: "e2e4".into(),
                eval_cp: Some(25),
                mate_in: None,
            },
            InsightsPlyInput {
                ply: 1,
                fen: e4.into(),
                played_uci: Some("c7c5".into()),
                best_uci: Some("c7c5".into()),
                pv_uci: "c7c5".into(),
                eval_cp: Some(25),
                mate_in: None,
            },
            InsightsPlyInput {
                ply: 2,
                fen: c5.into(),
                played_uci: None,
                best_uci: None,
                pv_uci: "".into(),
                eval_cp: Some(30),
                mate_in: None,
            },
        ];
        let (ins, _) = compute_game_insights("1-0", &plies);
        assert_eq!(ins.book_plies, 2);
        assert_eq!(ins.opening_family.as_deref(), Some("Sicilian Defense"));
        assert_eq!(ins.opening_mistakes, 0);
    }

    #[test]
    fn endgame_family_classifier_covers_all_buckets() {
        let kp = parse_fen_to_position("4k3/4p3/8/8/8/8/4P3/4K3 w - - 0 40").unwrap();
        assert_eq!(classify_endgame_family(&kp), "king_and_pawn");

        let rp = parse_fen_to_position("4k3/4p3/8/8/8/8/4P3/4K2R w - - 0 40").unwrap();
        assert_eq!(classify_endgame_family(&rp), "rook_and_pawn");

        let q = parse_fen_to_position("4k3/4q3/8/8/8/8/4P3/4K2Q w - - 0 40").unwrap();
        assert_eq!(classify_endgame_family(&q), "queen");

        let minor = parse_fen_to_position("4k3/4b3/8/8/8/8/4N3/4K3 w - - 0 40").unwrap();
        assert_eq!(classify_endgame_family(&minor), "other");
    }

    #[test]
    fn structure_classifier_buckets_open_semi_open_closed() {
        let closed = parse_fen_to_position("rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1").unwrap();
        assert_eq!(classify_structure(&closed), "closed");

        let semi = parse_fen_to_position("4k3/8/8/3pp3/4P3/8/8/4K3 w - - 0 15").unwrap();
        assert_eq!(classify_structure(&semi), "semi_open");

        let open = parse_fen_to_position("4k3/8/8/3p4/4P3/8/8/4K3 w - - 0 15").unwrap();
        assert_eq!(classify_structure(&open), "open");
    }

    #[test]
    fn brilliant_candidate_requires_best_move_and_sacrifice_without_blunder() {
        // White rook on e1 sacrifices onto e6 guarded by Black pawn on f7, staying engine-best & good eval.
        let fen = "4k3/5p2/4n3/8/8/8/8/4R1K1 w - - 0 10";
        let plies = vec![
            InsightsPlyInput {
                ply: 18,
                fen: fen.into(),
                played_uci: Some("e1e6".into()),
                best_uci: Some("e1e6".into()),
                pv_uci: "e1e6 f7e6".into(),
                eval_cp: Some(250),
                mate_in: None,
            },
            InsightsPlyInput {
                ply: 19,
                fen: "4k3/5p2/4R3/8/8/8/8/6K1 b - - 0 10".into(),
                played_uci: None,
                best_uci: Some("f7e6".into()),
                pv_uci: "f7e6".into(),
                eval_cp: Some(245),
                mate_in: None,
            },
        ];
        let (_, brilliants) = compute_game_insights("1-0", &plies);
        assert_eq!(brilliants.len(), 1);
        assert_eq!(brilliants[0].move_uci, "e1e6");
        assert!(brilliants[0].sacrifice_value >= 2);
    }

    #[test]
    fn protected_queen_next_to_king_is_not_a_sacrifice() {
        // Mirrors the reported false positive: White queen on e4 moves to f3 next to Black king on g3,
        // protected by White pawn on g2. Black king CANNOT legally capture on f3.
        let fen = "8/8/8/8/4Q3/6k1/6P1/2K5 w - - 0 40";
        let pos = parse_fen_to_position(fen).unwrap();
        let mv = parse_uci_move(&pos, "e4f3").unwrap();
        assert_eq!(detect_brilliant_sacrifice(&pos, mv, Color::White), 0);
    }

    #[test]
    fn sacrifice_type_distinguishes_piece_and_exchange_sacrifices() {
        let rook_sac = "4k3/5p2/4p3/8/8/8/8/4R1K1 w - - 0 10";
        assert_eq!(classify_sacrifice_type(rook_sac, "e1e6"), "Rook sacrifice");

        let exchange_sac = "4k3/5p2/4n3/8/8/8/8/4R1K1 w - - 0 10";
        assert_eq!(classify_sacrifice_type(exchange_sac, "e1e6"), "Exchange sacrifice");

        let queen_sac = "4k3/5p2/4r3/8/8/8/8/4Q1K1 w - - 0 10";
        assert_eq!(classify_sacrifice_type(queen_sac, "e1e6"), "Queen sacrifice");

        let knight_sac = "4k3/5p2/4p3/8/8/5N2/8/6K1 w - - 0 10";
        assert_eq!(classify_sacrifice_type(knight_sac, "f3e5"), "Knight sacrifice");

        let bishop_sac = "4k3/5p2/4p3/8/8/8/1B6/6K1 w - - 0 10";
        assert_eq!(classify_sacrifice_type(bishop_sac, "b2f6"), "Bishop sacrifice");

        let underpromo_n = "7k/4P1pp/8/8/8/8/8/6K1 w - - 0 40";
        assert_eq!(classify_sacrifice_type(underpromo_n, "e7e8n"), "Underpromotion");
        assert_eq!(classify_sacrifice_type(underpromo_n, "e7e8r"), "Underpromotion");
        assert_eq!(classify_sacrifice_type(underpromo_n, "e7e8b"), "Underpromotion");
    }

    #[test]
    fn underpromotion_is_detected_and_classified() {
        // White pawn promotes to a knight with check/winning eval; even from > +5.00
        // (common for stalemate-avoiding underpromotions) it is flagged when engine-best.
        let fen = "7k/4P1pp/8/8/8/8/8/6K1 w - - 0 40";
        let plies = vec![
            InsightsPlyInput {
                ply: 78,
                fen: fen.into(),
                played_uci: Some("e7e8n".into()),
                best_uci: Some("e7e8n".into()),
                pv_uci: "e7e8n".into(),
                eval_cp: Some(650),
                mate_in: None,
            },
            InsightsPlyInput {
                ply: 79,
                fen: "4N2k/6pp/8/8/8/8/8/6K1 b - - 0 40".into(),
                played_uci: None,
                best_uci: None,
                pv_uci: "".into(),
                eval_cp: Some(650),
                mate_in: None,
            },
        ];
        let (_, brilliants) = compute_game_insights("1-0", &plies);
        assert_eq!(brilliants.len(), 1);
        assert_eq!(brilliants[0].move_uci, "e7e8n");
        assert_eq!(brilliants[0].sacrifice_value, 6);
        assert_eq!(
            classify_sacrifice_type(&brilliants[0].fen, &brilliants[0].move_uci),
            "Underpromotion"
        );
    }

    #[test]
    fn aggregate_filters_brilliants_by_type_and_preserves_counts() {
        let items = vec![
            BrilliantMoveItem {
                game_id: 1,
                ply: 20,
                mover: "white".into(),
                fen: "4k3/5p2/4r3/8/8/8/8/4Q1K1 w - - 0 10".into(),
                move_uci: "e1e6".into(),
                pv_uci: "".into(),
                eval_before_cp: 100,
                eval_after_cp: 200,
                sacrifice_value: 4,
                sacrifice_type: "Queen sacrifice".into(),
                result: "1-0".into(),
                game_date: None,
            },
            BrilliantMoveItem {
                game_id: 2,
                ply: 40,
                mover: "black".into(),
                fen: "7k/4P1pp/8/8/8/8/8/6K1 w - - 0 40".into(),
                move_uci: "e7e8n".into(),
                pv_uci: "".into(),
                eval_before_cp: 600,
                eval_after_cp: 600,
                sacrifice_value: 6,
                sacrifice_type: "Underpromotion".into(),
                result: "1-0".into(),
                game_date: None,
            },
        ];
        let empty_colors = HashMap::new();
        let summary = aggregate_insights(
            &[],
            items,
            "all",
            "Underpromotion",
            "db".into(),
            "stats".into(),
            None,
            None,
            0,
            0,
            None,
            &empty_colors,
        );
        assert_eq!(summary.brilliant_count, 2);
        assert_eq!(summary.brilliant_type_counts.get("Queen sacrifice"), Some(&1));
        assert_eq!(summary.brilliant_type_counts.get("Underpromotion"), Some(&1));
        assert_eq!(summary.brilliant_moves.len(), 1);
        assert_eq!(summary.brilliant_moves[0].sacrifice_type, "Underpromotion");
    }

    #[test]
    fn openings_win_pct_counts_player_wins_as_both_colors() {
        let make_game = |result: &str| ComputedGameInsights {
            result: result.into(),
            book_plies: 4,
            eco: Some("B20".into()),
            opening_name: Some("Sicilian Defense".into()),
            opening_family: Some("Sicilian Defense".into()),
            opening_mistakes: 0,
            opening_acc: HarmonicAcc::default(),
            endgame_family: None,
            endgame_start_white_cp: None,
            endgame_acc: HarmonicAcc::default(),
            structure_type: "open".into(),
            strategy: StrategyGameBuckets::default(),
        };
        let games = vec![
            (1, make_game("1-0")),     // player is White -> win
            (2, make_game("0-1")),     // player is Black -> win
            (3, make_game("1/2-1/2")), // player is Black -> draw
            (4, make_game("1-0")),     // player is Black -> loss
        ];
        let mut colors = HashMap::new();
        colors.insert(1, Color::White);
        colors.insert(2, Color::Black);
        colors.insert(3, Color::Black);
        colors.insert(4, Color::Black);
        let summary = aggregate_insights(
            &games,
            Vec::new(),
            "all",
            "all",
            "db".into(),
            "stats".into(),
            None,
            None,
            4,
            4,
            Some("SilverMaxime".into()),
            &colors,
        );
        assert_eq!(summary.detected_player.as_deref(), Some("SilverMaxime"));
        let row = &summary.openings_by_family[0];
        assert_eq!((row.wins, row.draws, row.losses), (2, 1, 1));
        assert!((row.win_pct - 50.0).abs() < 1e-6);
        assert!((row.score_pct - 62.5).abs() < 1e-6);
    }

    #[test]
    fn harmonic_acc_is_additive_and_exact() {
        let mut a = HarmonicAcc::default();
        a.push(100.0, 0.0);
        let mut b = HarmonicAcc::default();
        b.push(50.0, 100.0);
        a.merge(&b);
        let expected = 2.0 / (1.0 / 100.0 + 1.0 / 50.0);
        assert!((a.accuracy().unwrap() - expected).abs() < 1e-6);
        assert_eq!(a.avg_cpl(), Some(50.0));
    }
}

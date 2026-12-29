//! Pure metric calculations and phase detection for Stage 3 Advanced Stats.
//! Kept independent of Tauri, SQLite, and UI layers so the same functions can
//! power large databases and future date/player/opening filters.

use crate::engine::parse_fen_to_position;
use serde::Serialize;
use shakmaty::{fen::Fen, uci::UciMove, Bitboard, Color, EnPassantMode, Position};
use specta::Type;
use std::collections::BTreeMap;

/// Bumped whenever stored review rows change format or semantics (e.g. per-ply FENs).
pub const REVIEW_RULES_VERSION: i64 = 2;

/// Bumped whenever derived metric formulas change (accuracy, phase, mate clamping).
pub const METRICS_RULES_VERSION: i64 = 1;

/// All stored review evaluations (`eval_cp` and `mate_in`) are from White's perspective:
/// positive favors White, negative favors Black.
pub const SCORE_PERSPECTIVE: &str = "white";

const CP_CEILING: f64 = 1000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum GamePhase {
    Opening,
    Middlegame,
    Endgame,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GamePhases {
    pub middlegame_ply: Option<usize>,
    pub endgame_ply: Option<usize>,
}

fn majors_and_minors(pos: &Chess) -> usize {
    let board = pos.board();
    (board.occupied() & !board.kings() & !board.pawns()).count()
}

fn backrank_sparse(pos: &Chess) -> bool {
    let first_rank = Bitboard(0x0000_0000_0000_00ff);
    let last_rank = Bitboard(0xff00_0000_0000_0000);
    let board = pos.board();
    let white_backrank = (first_rank & board.white()).count();
    let black_backrank = (last_rank & board.black()).count();
    white_backrank < 4 || black_backrank < 4
}

fn region_score(y: usize, white: usize, black: usize) -> i32 {
    match (white, black) {
        (0, 0) => 0,
        (1, 0) => 1 + (8 - y as i32),
        (2, 0) => {
            if y > 2 {
                2 + (y as i32 - 2)
            } else {
                0
            }
        }
        (3, 0) | (4, 0) => {
            if y > 1 {
                3 + (y as i32 - 1)
            } else {
                0
            }
        }
        (0, 1) => 1 + y as i32,
        (1, 1) => 5 + (4 - y as i32).abs(),
        (2, 1) => 4 + (y as i32 - 1),
        (3, 1) => 5 + (y as i32 - 1),
        (0, 2) => {
            if y < 6 {
                2 + (6 - y as i32)
            } else {
                0
            }
        }
        (1, 2) => 4 + (7 - y as i32),
        (2, 2) => 7,
        (0, 3) | (0, 4) => {
            if y < 7 {
                3 + (7 - y as i32)
            } else {
                0
            }
        }
        (1, 3) => 5 + (7 - y as i32),
        _ => 0,
    }
}

fn mixedness(pos: &Chess) -> i32 {
    let board = pos.board();
    let white = board.white();
    let black = board.black();
    let mut total = 0;
    for y in 0..=6_usize {
        for x in 0..=6_usize {
            let region = Bitboard(0x0303_u64 << (x + 8 * y));
            let white_pieces = (white & region).count();
            let black_pieces = (black & region).count();
            total += region_score(y + 1, white_pieces, black_pieces);
        }
    }
    total
}

use shakmaty::Chess;

/// Mirrors `src/utils/phase.ts::getGamePhases` (Lichess Divider logic).
/// `boards` contains the positions reached AFTER each played move (`boards[0]` = after ply 1).
pub fn get_game_phases(boards: &[Chess]) -> GamePhases {
    let mut middlegame_ply: Option<usize> = None;
    let mut endgame_ply: Option<usize> = None;

    for (i, board) in boards.iter().enumerate() {
        if middlegame_ply.is_none()
            && (majors_and_minors(board) <= 10 || backrank_sparse(board) || mixedness(board) > 150)
        {
            middlegame_ply = Some(i);
        }
        if middlegame_ply.is_some() && endgame_ply.is_none() && majors_and_minors(board) <= 6 {
            endgame_ply = Some(i);
        }
    }

    GamePhases {
        middlegame_ply,
        endgame_ply,
    }
}

/// Maps a 0-based move index (`ply - 1`) to its game phase, matching `src/utils/chess.ts`.
pub fn phase_for_ply_index(phases: &GamePhases, ply_index: usize) -> GamePhase {
    if phases.endgame_ply.is_some_and(|e| ply_index >= e) {
        GamePhase::Endgame
    } else if phases.middlegame_ply.is_some_and(|m| ply_index >= m) {
        GamePhase::Middlegame
    } else {
        GamePhase::Opening
    }
}

/// Build the exact FEN for every ply (`0..=moves.len()`) along a main line.
pub fn build_ply_fens(start_fen: &str, moves: &[String]) -> Result<Vec<String>, String> {
    let mut pos = parse_fen_to_position(start_fen).map_err(|e| e.to_string())?;
    let mut fens = Vec::with_capacity(moves.len() + 1);
    fens.push(Fen::from_position(&pos, EnPassantMode::Legal).to_string());
    for uci_str in moves {
        let uci = UciMove::from_ascii(uci_str.as_bytes()).map_err(|e| e.to_string())?;
        let mv = uci.to_move(&pos).map_err(|e| e.to_string())?;
        pos.play_unchecked(mv);
        fens.push(Fen::from_position(&pos, EnPassantMode::Legal).to_string());
    }
    Ok(fens)
}

/// Resolve mate score 0 from the actual position FEN (White perspective).
/// If White is to move and checkmated, returns -1; if Black is to move and checkmated, returns +1.
pub fn resolve_mate_score(mate_in: i32, fen: &str) -> i32 {
    if mate_in != 0 {
        return mate_in;
    }
    if let Ok(pos) = parse_fen_to_position(fen) {
        if pos.is_checkmate() {
            return if pos.turn() == Color::White { -1 } else { 1 };
        }
    }
    0
}

/// Convert a stored White-perspective score (`eval_cp` / `mate_in`) into a clamped
/// centipawn score from `mover`'s perspective. Mirrors `src/utils/score.ts::normalizeScore`.
pub fn normalize_score_for_color(
    eval_cp: Option<i32>,
    mate_in: Option<i32>,
    fen: &str,
    mover: Color,
) -> Option<f64> {
    let mut cp = if let Some(mate) = mate_in {
        let resolved = resolve_mate_score(mate, fen);
        if resolved > 0 {
            CP_CEILING
        } else if resolved < 0 {
            -CP_CEILING
        } else {
            0.0
        }
    } else if let Some(value) = eval_cp {
        value as f64
    } else {
        return None;
    };

    if mover == Color::Black {
        cp = -cp;
    }

    Some(cp.clamp(-CP_CEILING, CP_CEILING))
}

/// Mirrors `src/utils/score.ts::getWinChance`.
pub fn win_chance(centipawns: f64) -> f64 {
    50.0 + 50.0 * (2.0 / (1.0 + (-0.00368208_f64 * centipawns).exp()) - 1.0)
}

/// Mirrors `src/utils/score.ts::getAccuracy` (inputs normalized to mover's perspective).
pub fn move_accuracy(prev_cp: f64, next_cp: f64) -> f64 {
    (103.1668 * (-0.04354 * (win_chance(prev_cp) - win_chance(next_cp))).exp() - 3.1669 + 1.0)
        .clamp(0.0, 100.0)
}

/// Mirrors `src/utils/score.ts::getCPLoss` (inputs normalized to mover's perspective).
pub fn move_cp_loss(prev_cp: f64, next_cp: f64) -> f64 {
    (prev_cp - next_cp).max(0.0)
}

/// Mirrors `src/utils/misc.ts::harmonicMean`.
pub fn harmonic_mean(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let sum: f64 = values.iter().map(|v| 1.0 / v.max(1.0)).sum();
    Some(values.len() as f64 / sum)
}

pub fn mean(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    Some(values.iter().sum::<f64>() / values.len() as f64)
}

#[derive(Debug, Clone)]
pub struct PlyEvalRecord {
    pub ply: u32,
    pub fen: String,
    pub eval_cp: Option<i32>,
    pub mate_in: Option<i32>,
}

#[derive(Debug, Clone)]
pub struct GameEvalRecord {
    pub game_id: i64,
    pub result: String,
    pub reviewed_at: String,
    pub game_date: Option<String>,
    pub plies: Vec<PlyEvalRecord>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SideMetric {
    pub accuracy: Option<f64>,
    pub avg_cpl: Option<f64>,
    pub move_count: u32,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SplitMetrics {
    pub white: SideMetric,
    pub black: SideMetric,
    pub combined: SideMetric,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PhaseMetrics {
    pub opening: SplitMetrics,
    pub middlegame: SplitMetrics,
    pub endgame: SplitMetrics,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GameSummaryPoint {
    pub game_id: i64,
    pub result: String,
    pub reviewed_at: String,
    pub evaluated_moves: u32,
    pub white_accuracy: Option<f64>,
    pub black_accuracy: Option<f64>,
    pub combined_accuracy: Option<f64>,
    pub white_avg_cpl: Option<f64>,
    pub black_avg_cpl: Option<f64>,
    pub opening_accuracy: Option<f64>,
    pub middlegame_accuracy: Option<f64>,
    pub endgame_accuracy: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DailySummaryPoint {
    pub date: String,
    pub game_count: u32,
    pub evaluated_moves: u32,
    pub white_accuracy: Option<f64>,
    pub black_accuracy: Option<f64>,
    pub combined_accuracy: Option<f64>,
    pub white_avg_cpl: Option<f64>,
    pub black_avg_cpl: Option<f64>,
    pub opening_accuracy: Option<f64>,
    pub middlegame_accuracy: Option<f64>,
    pub endgame_accuracy: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseWdl {
    pub total_games: u32,
    pub white_wins: u32,
    pub draws: u32,
    pub black_wins: u32,
    pub unknown_results: u32,
}

/// Classify a game's time control using the standard 40-move formula
/// (`initial_seconds + increment_seconds * 40`), matching `src/utils/timeControl.ts`.
/// - Daily/correspondence: `1/...` or `-`
/// - Chess.com (`site` contains `chess.com`): Bullet `< 180s`, Blitz `180..=500s`, Rapid `> 500s`
///   (matches Chess.com's Sept 2020 change making `10+0` Rapid and keeping `3+0`/`5+0`/`5+5` Blitz)
/// - Lichess / other: Bullet `< 180s` (incl. UltraBullet), Blitz `< 480s`, Rapid `< 1500s`, Classical `>= 1500s`
pub fn classify_time_control(site: &str, time_control: &str) -> &'static str {
    let tc = time_control.trim();
    if tc.is_empty() || tc == "?" {
        return "unknown";
    }
    if tc.starts_with("1/") || tc == "-" {
        return "daily";
    }
    // Strip any multi-stage suffix after ':' (rare FIDE/OTB controls).
    let primary = tc.split(':').next().unwrap_or(tc);
    let mut parts = primary.split('+');
    let Some(initial_str) = parts.next() else {
        return "unknown";
    };
    let Ok(initial) = initial_str.trim().parse::<u64>() else {
        return "unknown";
    };
    let increment = parts
        .next()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0);
    let total = initial.saturating_add(increment.saturating_mul(40));
    if site.to_lowercase().contains("chess.com") {
        if total < 180 {
            "bullet"
        } else if total <= 500 {
            "blitz"
        } else {
            "rapid"
        }
    } else if total < 180 {
        "bullet"
    } else if total < 480 {
        "blitz"
    } else if total < 1500 {
        "rapid"
    } else {
        "classical"
    }
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AdvancedStatsSummary {
    pub source_database: String,
    pub stats_path: String,
    pub rules_version: i64,
    pub metrics_rules_version: i64,
    pub score_perspective: String,
    pub engine_path: Option<String>,
    pub budget_kind: Option<String>,
    pub budget_value: Option<u32>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub earliest_game_date: Option<String>,
    pub latest_game_date: Option<String>,
    pub time_control_filter: String,
    pub time_control_counts: BTreeMap<String, u32>,
    pub detected_player: Option<String>,
    pub player_avg_elo: Option<u32>,
    pub total_database_games: u32,
    pub total_analyzed_games: u32,
    pub database_wdl: DatabaseWdl,
    pub analyzed_games: u32,
    pub stale_games: u32,
    pub failed_games: u32,
    pub remaining_games: u32,
    pub total_plies: u32,
    pub evaluated_moves: u32,
    pub last_reviewed_at: Option<String>,
    pub overall: SplitMetrics,
    pub phases: PhaseMetrics,
    pub daily_trend: Vec<DailySummaryPoint>,
    pub game_trend: Vec<GameSummaryPoint>,
}

#[derive(Default)]
struct MetricBucket {
    accuracies: Vec<f64>,
    cplosses: Vec<f64>,
}

impl MetricBucket {
    fn push(&mut self, accuracy: f64, cpl: f64) {
        self.accuracies.push(accuracy);
        self.cplosses.push(cpl);
    }

    fn extend(&mut self, other: &MetricBucket) {
        self.accuracies.extend_from_slice(&other.accuracies);
        self.cplosses.extend_from_slice(&other.cplosses);
    }

    fn to_side_metric(&self) -> SideMetric {
        SideMetric {
            accuracy: harmonic_mean(&self.accuracies),
            avg_cpl: mean(&self.cplosses),
            move_count: self.accuracies.len() as u32,
        }
    }
}

#[derive(Default)]
struct SplitBucket {
    white: MetricBucket,
    black: MetricBucket,
}

impl SplitBucket {
    fn push(&mut self, mover: Color, accuracy: f64, cpl: f64) {
        match mover {
            Color::White => self.white.push(accuracy, cpl),
            Color::Black => self.black.push(accuracy, cpl),
        }
    }

    fn to_split_metrics(&self) -> SplitMetrics {
        let mut combined = MetricBucket::default();
        combined.extend(&self.white);
        combined.extend(&self.black);
        SplitMetrics {
            white: self.white.to_side_metric(),
            black: self.black.to_side_metric(),
            combined: combined.to_side_metric(),
        }
    }
}

struct EvaluatedMove {
    mover: Color,
    phase: GamePhase,
    accuracy: f64,
    cpl: f64,
}

fn evaluate_game_moves(plies: &[PlyEvalRecord]) -> Vec<EvaluatedMove> {
    if plies.len() < 2 {
        return Vec::new();
    }
    let mut sorted: Vec<&PlyEvalRecord> = plies.iter().collect();
    sorted.sort_by_key(|p| p.ply);

    // Parse positions along the game; positions after ply 1..=N match `phaseBoards` in `chess.ts`.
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

    let mut out = Vec::new();
    for pair_idx in 0..(sorted.len() - 1) {
        let prev = sorted[pair_idx];
        let curr = sorted[pair_idx + 1];
        // Require consecutive plies so a missing evaluation never creates a bogus jump.
        if curr.ply != prev.ply + 1 {
            continue;
        }
        // Use the actual side to move from the previous position when parseable;
        // fall back to ply parity for standard games.
        let mover = parsed_positions[pair_idx]
            .as_ref()
            .map(|p| p.turn())
            .unwrap_or_else(|| {
                if curr.ply % 2 == 1 {
                    Color::White
                } else {
                    Color::Black
                }
            });
        let Some(prev_cp) = normalize_score_for_color(prev.eval_cp, prev.mate_in, &prev.fen, mover)
        else {
            continue;
        };
        let Some(next_cp) = normalize_score_for_color(curr.eval_cp, curr.mate_in, &curr.fen, mover)
        else {
            continue;
        };
        let accuracy = move_accuracy(prev_cp, next_cp);
        let cpl = move_cp_loss(prev_cp, next_cp);
        let ply_index = curr.ply.saturating_sub(1) as usize;
        let phase = phase_for_ply_index(&phases, ply_index);
        out.push(EvaluatedMove {
            mover,
            phase,
            accuracy,
            cpl,
        });
    }
    out
}

#[derive(Default)]
struct DayBucket {
    game_count: u32,
    overall: SplitBucket,
    opening: SplitBucket,
    middlegame: SplitBucket,
    endgame: SplitBucket,
}

pub struct AggregatedMetrics {
    pub total_plies: u32,
    pub evaluated_moves: u32,
    pub overall: SplitMetrics,
    pub phases: PhaseMetrics,
    pub daily_trend: Vec<DailySummaryPoint>,
    pub game_trend: Vec<GameSummaryPoint>,
}

const MAX_TREND_POINTS: usize = 100;

/// Aggregate move-weighted overall accuracy, ACPL, phase accuracy, daily trend, and per-game trend
/// across a collection of reviewed games.
pub fn aggregate_reviewed_games(games: &[GameEvalRecord]) -> AggregatedMetrics {
    let mut overall = SplitBucket::default();
    let mut opening = SplitBucket::default();
    let mut middlegame = SplitBucket::default();
    let mut endgame = SplitBucket::default();
    let mut by_day: BTreeMap<String, DayBucket> = BTreeMap::new();
    let mut total_plies: u32 = 0;
    let mut evaluated_moves: u32 = 0;
    let mut game_trend = Vec::with_capacity(games.len().min(MAX_TREND_POINTS));

    for game in games {
        total_plies += game.plies.len() as u32;
        let moves = evaluate_game_moves(&game.plies);
        evaluated_moves += moves.len() as u32;

        let mut g_overall = SplitBucket::default();
        let mut g_opening = SplitBucket::default();
        let mut g_middlegame = SplitBucket::default();
        let mut g_endgame = SplitBucket::default();
        let day_entry = game
            .game_date
            .as_deref()
            .filter(|d| !d.is_empty())
            .map(|date| {
                let entry = by_day.entry(date.to_string()).or_default();
                entry.game_count += 1;
                entry
            });

        // Use a borrow scope so we can push into day_entry without extra lookups.
        if let Some(day) = day_entry {
            for mv in moves {
                overall.push(mv.mover, mv.accuracy, mv.cpl);
                g_overall.push(mv.mover, mv.accuracy, mv.cpl);
                day.overall.push(mv.mover, mv.accuracy, mv.cpl);
                match mv.phase {
                    GamePhase::Opening => {
                        opening.push(mv.mover, mv.accuracy, mv.cpl);
                        g_opening.push(mv.mover, mv.accuracy, mv.cpl);
                        day.opening.push(mv.mover, mv.accuracy, mv.cpl);
                    }
                    GamePhase::Middlegame => {
                        middlegame.push(mv.mover, mv.accuracy, mv.cpl);
                        g_middlegame.push(mv.mover, mv.accuracy, mv.cpl);
                        day.middlegame.push(mv.mover, mv.accuracy, mv.cpl);
                    }
                    GamePhase::Endgame => {
                        endgame.push(mv.mover, mv.accuracy, mv.cpl);
                        g_endgame.push(mv.mover, mv.accuracy, mv.cpl);
                        day.endgame.push(mv.mover, mv.accuracy, mv.cpl);
                    }
                }
            }
        } else {
            for mv in moves {
                overall.push(mv.mover, mv.accuracy, mv.cpl);
                g_overall.push(mv.mover, mv.accuracy, mv.cpl);
                match mv.phase {
                    GamePhase::Opening => {
                        opening.push(mv.mover, mv.accuracy, mv.cpl);
                        g_opening.push(mv.mover, mv.accuracy, mv.cpl);
                    }
                    GamePhase::Middlegame => {
                        middlegame.push(mv.mover, mv.accuracy, mv.cpl);
                        g_middlegame.push(mv.mover, mv.accuracy, mv.cpl);
                    }
                    GamePhase::Endgame => {
                        endgame.push(mv.mover, mv.accuracy, mv.cpl);
                        g_endgame.push(mv.mover, mv.accuracy, mv.cpl);
                    }
                }
            }
        }

        let g_overall_m = g_overall.to_split_metrics();
        let g_opening_m = g_opening.to_split_metrics();
        let g_middlegame_m = g_middlegame.to_split_metrics();
        let g_endgame_m = g_endgame.to_split_metrics();

        game_trend.push(GameSummaryPoint {
            game_id: game.game_id,
            result: game.result.clone(),
            reviewed_at: game.reviewed_at.clone(),
            evaluated_moves: g_overall_m.combined.move_count,
            white_accuracy: g_overall_m.white.accuracy,
            black_accuracy: g_overall_m.black.accuracy,
            combined_accuracy: g_overall_m.combined.accuracy,
            white_avg_cpl: g_overall_m.white.avg_cpl,
            black_avg_cpl: g_overall_m.black.avg_cpl,
            opening_accuracy: g_opening_m.combined.accuracy,
            middlegame_accuracy: g_middlegame_m.combined.accuracy,
            endgame_accuracy: g_endgame_m.combined.accuracy,
        });
    }

    if game_trend.len() > MAX_TREND_POINTS {
        let keep_from = game_trend.len() - MAX_TREND_POINTS;
        game_trend = game_trend.split_off(keep_from);
    }

    let daily_trend = by_day
        .into_iter()
        .map(|(date, bucket)| {
            let d_overall = bucket.overall.to_split_metrics();
            let d_opening = bucket.opening.to_split_metrics();
            let d_middlegame = bucket.middlegame.to_split_metrics();
            let d_endgame = bucket.endgame.to_split_metrics();
            DailySummaryPoint {
                date,
                game_count: bucket.game_count,
                evaluated_moves: d_overall.combined.move_count,
                white_accuracy: d_overall.white.accuracy,
                black_accuracy: d_overall.black.accuracy,
                combined_accuracy: d_overall.combined.accuracy,
                white_avg_cpl: d_overall.white.avg_cpl,
                black_avg_cpl: d_overall.black.avg_cpl,
                opening_accuracy: d_opening.combined.accuracy,
                middlegame_accuracy: d_middlegame.combined.accuracy,
                endgame_accuracy: d_endgame.combined.accuracy,
            }
        })
        .collect();

    AggregatedMetrics {
        total_plies,
        evaluated_moves,
        overall: overall.to_split_metrics(),
        phases: PhaseMetrics {
            opening: opening.to_split_metrics(),
            middlegame: middlegame.to_split_metrics(),
            endgame: endgame.to_split_metrics(),
        },
        daily_trend,
        game_trend,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START_FEN: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

    #[test]
    fn build_ply_fens_tracks_every_position() {
        let moves = vec![
            "e2e4".to_string(),
            "e7e5".to_string(),
            "g1f3".to_string(),
        ];
        let fens = build_ply_fens(START_FEN, &moves).unwrap();
        assert_eq!(fens.len(), 4);
        assert_eq!(fens[0], START_FEN);
        assert_eq!(
            fens[1],
            "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1"
        );
        assert_eq!(
            fens[2],
            "rnbqkbnr/pppp1ppp/8/4p3/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 2"
        );
        assert_eq!(
            fens[3],
            "rnbqkbnr/pppp1ppp/8/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R b KQkq - 1 2"
        );
    }

    #[test]
    fn build_ply_fens_rejects_illegal_move() {
        let err = build_ply_fens(START_FEN, &["e2e5".to_string()]);
        assert!(err.is_err());
    }

    #[test]
    fn score_perspective_and_accuracy_match_score_ts() {
        // White drops from 0 to -500 cp (White perspective)
        let prev_w = normalize_score_for_color(Some(0), None, START_FEN, Color::White).unwrap();
        let next_w = normalize_score_for_color(Some(-500), None, START_FEN, Color::White).unwrap();
        assert_eq!(move_cp_loss(prev_w, next_w), 500.0);
        let acc_w = move_accuracy(prev_w, next_w);
        assert!((acc_w - 19.07).abs() < 0.05, "expected ~19.07, got {acc_w}");

        // Black drops from 0 to +50 cp (White perspective = Black lost 50 cp)
        let prev_b = normalize_score_for_color(Some(0), None, START_FEN, Color::Black).unwrap();
        let next_b = normalize_score_for_color(Some(50), None, START_FEN, Color::Black).unwrap();
        assert_eq!(move_cp_loss(prev_b, next_b), 50.0);

        // Black goes from being down mate-in-1 (White +M1) to equal (0) -> Black gained 1000 cp, loss 0
        let prev_b2 = normalize_score_for_color(None, Some(1), START_FEN, Color::Black).unwrap();
        let next_b2 = normalize_score_for_color(Some(0), None, START_FEN, Color::Black).unwrap();
        assert_eq!(prev_b2, -1000.0);
        assert_eq!(move_cp_loss(prev_b2, next_b2), 0.0);
        assert_eq!(move_accuracy(prev_b2, next_b2), 100.0);

        // Black goes from winning mate-in-1 (White -M1) to equal (0) -> Black lost 1000 cp
        let prev_b3 = normalize_score_for_color(None, Some(-1), START_FEN, Color::Black).unwrap();
        let next_b3 = normalize_score_for_color(Some(0), None, START_FEN, Color::Black).unwrap();
        assert_eq!(prev_b3, 1000.0);
        assert_eq!(move_cp_loss(prev_b3, next_b3), 1000.0);
    }

    #[test]
    fn mate_zero_resolves_from_checkmated_fen() {
        // Fool's mate: White is to move and checkmated -> White perspective mate = -1
        let fools_mate = "rnb1kbnr/pppp1ppp/8/4p3/6Pq/5P2/PPPPP2P/RNBQKBNR w KQkq - 1 3";
        assert_eq!(resolve_mate_score(0, fools_mate), -1);
        assert_eq!(
            normalize_score_for_color(None, Some(0), fools_mate, Color::White),
            Some(-1000.0)
        );
        assert_eq!(
            normalize_score_for_color(None, Some(0), fools_mate, Color::Black),
            Some(1000.0)
        );

        // Scholar's mate: Black is to move and checkmated -> White perspective mate = +1
        let scholars_mate = "r1bqkb1r/pppp1Qpp/2n2n2/4p3/2B1P3/8/PPPP1PPP/RNB1K1NR b KQkq - 0 4";
        assert_eq!(resolve_mate_score(0, scholars_mate), 1);
        assert_eq!(
            normalize_score_for_color(None, Some(0), scholars_mate, Color::White),
            Some(1000.0)
        );
        assert_eq!(
            normalize_score_for_color(None, Some(0), scholars_mate, Color::Black),
            Some(-1000.0)
        );
    }

    #[test]
    fn white_and_black_moves_are_scored_separately_and_per_phase() {
        // Start -> e4 -> e5 (opening), then jump to an endgame-material position for ply 3 & 4
        let fens = vec![
            START_FEN.to_string(),
            "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1".to_string(),
            "rnbqkbnr/pppp1ppp/8/4p3/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 2".to_string(),
            // Rook+pawn endgame: 2 majors/minors <= 6 -> triggers middlegame AND endgame at ply_index=2
            "4k3/4p3/8/8/8/8/4P3/4K2R b - - 0 40".to_string(),
            "4k3/8/4p3/8/8/8/4P3/4K2R w - - 0 41".to_string(),
        ];
        let game = GameEvalRecord {
            game_id: 1,
            result: "1-0".to_string(),
            reviewed_at: "2026-12-28 12:00:00".to_string(),
            game_date: Some("2026-12-20".to_string()),
            plies: vec![
                PlyEvalRecord {
                    ply: 0,
                    fen: fens[0].clone(),
                    eval_cp: Some(20),
                    mate_in: None,
                },
                // White plays e4: eval 20 -> 20 (perfect, 0 cp loss, opening)
                PlyEvalRecord {
                    ply: 1,
                    fen: fens[1].clone(),
                    eval_cp: Some(20),
                    mate_in: None,
                },
                // Black plays e5: eval 20 -> 120 (Black lost 100 cp, opening)
                PlyEvalRecord {
                    ply: 2,
                    fen: fens[2].clone(),
                    eval_cp: Some(120),
                    mate_in: None,
                },
                // White moves in endgame: eval 120 -> 70 (White lost 50 cp, endgame)
                PlyEvalRecord {
                    ply: 3,
                    fen: fens[3].clone(),
                    eval_cp: Some(70),
                    mate_in: None,
                },
                // Black moves in endgame: eval 70 -> 70 (perfect, 0 cp loss, endgame)
                PlyEvalRecord {
                    ply: 4,
                    fen: fens[4].clone(),
                    eval_cp: Some(70),
                    mate_in: None,
                },
            ],
        };

        let agg = aggregate_reviewed_games(&[game]);
        assert_eq!(agg.total_plies, 5);
        assert_eq!(agg.evaluated_moves, 4);

        // Opening phase: White 1 perfect move, Black 1 move losing 100 cp
        assert_eq!(agg.phases.opening.white.move_count, 1);
        assert_eq!(agg.phases.opening.white.avg_cpl, Some(0.0));
        assert_eq!(agg.phases.opening.white.accuracy, Some(100.0));
        assert_eq!(agg.phases.opening.black.move_count, 1);
        assert_eq!(agg.phases.opening.black.avg_cpl, Some(100.0));
        assert!(agg.phases.opening.black.accuracy.unwrap() < 90.0);

        // Middlegame was skipped cleanly because material dropped straight to <= 6
        assert_eq!(agg.phases.middlegame.combined.move_count, 0);
        assert_eq!(agg.phases.middlegame.combined.accuracy, None);

        // Endgame phase: White 1 move losing 50 cp, Black 1 perfect move
        assert_eq!(agg.phases.endgame.white.move_count, 1);
        assert_eq!(agg.phases.endgame.white.avg_cpl, Some(50.0));
        assert_eq!(agg.phases.endgame.black.move_count, 1);
        assert_eq!(agg.phases.endgame.black.avg_cpl, Some(0.0));
        assert_eq!(agg.phases.endgame.black.accuracy, Some(100.0));

        // Overall average CPL: White = (0+50)/2 = 25, Black = (100+0)/2 = 50
        assert_eq!(agg.overall.white.avg_cpl, Some(25.0));
        assert_eq!(agg.overall.black.avg_cpl, Some(50.0));
        assert_eq!(agg.overall.combined.avg_cpl, Some(37.5));
        assert_eq!(agg.game_trend.len(), 1);
        assert_eq!(agg.game_trend[0].game_id, 1);
    }

    #[test]
    fn phase_detection_matches_starting_and_endgame_positions() {
        let start = parse_fen_to_position(START_FEN).unwrap();
        assert_eq!(majors_and_minors(&start), 14);
        assert!(!backrank_sparse(&start));
        assert!(mixedness(&start) <= 150);

        let phases = get_game_phases(&[start]);
        assert_eq!(phases.middlegame_ply, None);
        assert_eq!(phases.endgame_ply, None);
        assert_eq!(phase_for_ply_index(&phases, 0), GamePhase::Opening);

        let after_sparse =
            parse_fen_to_position("r1bqk2r/pppp1ppp/2n2n2/2b1p3/2B1P3/2N2N2/PPPPQPPP/R4RK1 b kq - 5 5")
                .unwrap();
        assert!(backrank_sparse(&after_sparse));
        let phases2 = get_game_phases(&[after_sparse]);
        assert_eq!(phases2.middlegame_ply, Some(0));
        assert_eq!(phases2.endgame_ply, None);
        assert_eq!(phase_for_ply_index(&phases2, 0), GamePhase::Middlegame);
    }

    #[test]
    fn missing_ply_gap_is_skipped_and_harmonic_mean_handles_empty() {
        assert_eq!(harmonic_mean(&[]), None);
        let game = GameEvalRecord {
            game_id: 2,
            result: "1/2-1/2".to_string(),
            reviewed_at: "2026-12-28 12:00:00".to_string(),
            game_date: Some("2026-12-21".to_string()),
            plies: vec![
                PlyEvalRecord {
                    ply: 0,
                    fen: START_FEN.to_string(),
                    eval_cp: Some(15),
                    mate_in: None,
                },
                PlyEvalRecord {
                    ply: 2,
                    fen: START_FEN.to_string(),
                    eval_cp: Some(200),
                    mate_in: None,
                },
            ],
        };
        let agg = aggregate_reviewed_games(&[game]);
        assert_eq!(agg.evaluated_moves, 0);
        assert_eq!(agg.overall.combined.accuracy, None);
    }

    #[test]
    fn fools_mate_game_with_black_move_scores_accurately() {
        let moves = vec![
            "f2f3".to_string(),
            "e7e5".to_string(),
            "g2g4".to_string(),
            "d8h4".to_string(),
        ];
        let fens = build_ply_fens(START_FEN, &moves).unwrap();
        let game = GameEvalRecord {
            game_id: 3,
            result: "0-1".to_string(),
            reviewed_at: "2026-12-28 12:00:00".to_string(),
            game_date: Some("2026-12-22".to_string()),
            plies: vec![
                PlyEvalRecord { ply: 0, fen: fens[0].clone(), eval_cp: Some(20), mate_in: None },
                PlyEvalRecord { ply: 1, fen: fens[1].clone(), eval_cp: Some(-60), mate_in: None },
                PlyEvalRecord { ply: 2, fen: fens[2].clone(), eval_cp: Some(-60), mate_in: None },
                // White allows mate in 1 (White perspective: -M1)
                PlyEvalRecord { ply: 3, fen: fens[3].clone(), eval_cp: None, mate_in: Some(-1) },
                // Black delivers checkmate (mate 0 resolved from FEN -> White perspective -1)
                PlyEvalRecord { ply: 4, fen: fens[4].clone(), eval_cp: None, mate_in: Some(0) },
            ],
        };
        let agg = aggregate_reviewed_games(&[game]);
        assert_eq!(agg.evaluated_moves, 4);
        assert_eq!(agg.overall.black.accuracy, Some(100.0));
        assert_eq!(agg.overall.black.avg_cpl, Some(0.0));
        assert!(agg.overall.white.avg_cpl.unwrap() > 400.0);
    }

    #[test]
    fn daily_trend_groups_by_date_with_move_weighted_harmonic_mean() {
        let e4_fen = "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1";
        let e5_fen = "rnbqkbnr/pppp1ppp/8/4p3/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 2";
        // Day 2: game A has 1 blunder move (500 cp loss), game B has 2 perfect moves (0 cp loss).
        // Move-weighted harmonic mean combines all 3 moves, not (accA + accB) / 2.
        let game_a = GameEvalRecord {
            game_id: 10,
            result: "0-1".to_string(),
            reviewed_at: "2026-12-28 12:00:00".to_string(),
            game_date: Some("2026-12-20".to_string()),
            plies: vec![
                PlyEvalRecord { ply: 0, fen: START_FEN.to_string(), eval_cp: Some(0), mate_in: None },
                PlyEvalRecord { ply: 1, fen: e4_fen.to_string(), eval_cp: Some(-500), mate_in: None },
            ],
        };
        let game_b = GameEvalRecord {
            game_id: 11,
            result: "1/2-1/2".to_string(),
            reviewed_at: "2026-12-28 12:00:00".to_string(),
            game_date: Some("2026-12-20".to_string()),
            plies: vec![
                PlyEvalRecord { ply: 0, fen: START_FEN.to_string(), eval_cp: Some(0), mate_in: None },
                PlyEvalRecord { ply: 1, fen: e4_fen.to_string(), eval_cp: Some(0), mate_in: None },
                PlyEvalRecord { ply: 2, fen: e5_fen.to_string(), eval_cp: Some(0), mate_in: None },
            ],
        };
        let game_older = GameEvalRecord {
            game_id: 9,
            result: "1-0".to_string(),
            reviewed_at: "2026-12-28 12:00:00".to_string(),
            game_date: Some("2026-12-10".to_string()),
            plies: vec![
                PlyEvalRecord { ply: 0, fen: START_FEN.to_string(), eval_cp: Some(0), mate_in: None },
                PlyEvalRecord { ply: 1, fen: e4_fen.to_string(), eval_cp: Some(0), mate_in: None },
            ],
        };
        let agg = aggregate_reviewed_games(&[game_a, game_b, game_older]);
        assert_eq!(agg.daily_trend.len(), 2);
        // Sorted chronologically even though older game came last in input
        assert_eq!(agg.daily_trend[0].date, "2026-12-10");
        assert_eq!(agg.daily_trend[0].game_count, 1);
        assert_eq!(agg.daily_trend[0].combined_accuracy, Some(100.0));

        assert_eq!(agg.daily_trend[1].date, "2026-12-20");
        assert_eq!(agg.daily_trend[1].game_count, 2);
        assert_eq!(agg.daily_trend[1].evaluated_moves, 3);
        let blunder_acc = move_accuracy(0.0, -500.0);
        let expected_hm = harmonic_mean(&[blunder_acc, 100.0, 100.0]).unwrap();
        let actual = agg.daily_trend[1].combined_accuracy.unwrap();
        assert!((actual - expected_hm).abs() < 1e-6, "expected {expected_hm}, got {actual}");
    }

    #[test]
    fn classify_time_control_matches_chesscom_and_lichess_rules() {
        // Chess.com: < 180 bullet, <= 500 blitz, > 500 rapid (10+0 is rapid since Sept 2020)
        assert_eq!(classify_time_control("Chess.com", "60"), "bullet");
        assert_eq!(classify_time_control("Chess.com", "60+1"), "bullet");
        assert_eq!(classify_time_control("Chess.com", "120+1"), "bullet");
        assert_eq!(classify_time_control("Chess.com", "180"), "blitz");
        assert_eq!(classify_time_control("Chess.com", "180+2"), "blitz");
        assert_eq!(classify_time_control("Chess.com", "300"), "blitz");
        assert_eq!(classify_time_control("Chess.com", "300+5"), "blitz");
        assert_eq!(classify_time_control("Chess.com", "600"), "rapid");
        assert_eq!(classify_time_control("Chess.com", "900+10"), "rapid");
        assert_eq!(classify_time_control("Chess.com", "1800"), "rapid");
        assert_eq!(classify_time_control("Chess.com", "1/259200"), "daily");

        // Lichess: < 180 bullet, < 480 blitz, < 1500 rapid, >= 1500 classical
        assert_eq!(classify_time_control("https://lichess.org/abc", "29+0"), "bullet");
        assert_eq!(classify_time_control("https://lichess.org/abc", "120+1"), "bullet");
        assert_eq!(classify_time_control("https://lichess.org/abc", "180+0"), "blitz");
        assert_eq!(classify_time_control("https://lichess.org/abc", "300+3"), "blitz");
        assert_eq!(classify_time_control("https://lichess.org/abc", "300+5"), "rapid");
        assert_eq!(classify_time_control("https://lichess.org/abc", "600+0"), "rapid");
        assert_eq!(classify_time_control("https://lichess.org/abc", "1800+0"), "classical");
        assert_eq!(classify_time_control("https://lichess.org/abc", "-"), "daily");

        // Edge cases
        assert_eq!(classify_time_control("", ""), "unknown");
        assert_eq!(classify_time_control("", "?"), "unknown");
    }
}

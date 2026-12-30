//! Personalized Learning Hub backend:
//! 1. Generates a prioritized Learn Plan from either the last 30 days or last 100 games.
//! 2. Pulls playable custom tactical puzzles directly from the player's own missed tactics.
//! 3. Detects where the player left book or erred in their chosen main openings for drilling.
//!
//! All commands read purely from the existing `advanced-stats.sqlite` and DuckDB metadata
//! (zero Stockfish re-runs and zero schema changes).

use crate::advanced_stats::{
    collect_latest_reviewed_games, date_in_range, detect_primary_player, open_stats_database,
    time_control_matches,
};
use crate::advanced_stats_insights::{
    ComputedGameInsights, HarmonicAcc, INSIGHTS_RULES_VERSION,
};
use crate::advanced_stats_metrics::{
    classify_time_control, get_game_phases, move_accuracy, move_cp_loss,
    normalize_score_for_color, PlyEvalRecord,
};
use crate::advanced_stats_tactics::{TacticalMotif, TACTICS_RULES_VERSION};
use crate::db::{get_database_game_dates, GameDateResult};
use crate::engine::parse_fen_to_position;
use crate::opening::is_book_position;
use crate::AppState;
use rusqlite::{Connection, Result};
use serde::Serialize;
use shakmaty::{san::SanPlus, uci::UciMove, Chess, Color, Position};
use specta::Type;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Maps our `TacticalMotif` keys to official Lichess puzzle database theme names.
pub fn motif_to_lichess_theme(motif: &str) -> Option<&'static str> {
    match motif {
        "checkmate" => Some("mateIn1"),
        "fork" | "pawn_fork" => Some("fork"),
        "pin" | "absolute_pin" | "relative_pin" | "cross_pin" => Some("pin"),
        "skewer" => Some("skewer"),
        "discovery" => Some("discoveredAttack"),
        "double_check" => Some("doubleCheck"),
        "free_piece" => Some("hangingPiece"),
        "removes_defender" => Some("capturingDefender"),
        "trapped_piece" => Some("trappedPiece"),
        "weak_back_rank" => Some("backRankMate"),
        "x_ray" => Some("xRayAttack"),
        "interference" => Some("interference"),
        "greek_gift" => Some("sacrifice"),
        "advanced_pawn" => Some("advancedPawn"),
        "underpromotion" => Some("underPromotion"),
        "clearance" => Some("clearance"),
        "deflection" => Some("deflection"),
        "overloaded_defender" => Some("overloading"),
        "zwischenzug" => Some("intermezzo"),
        "discovered_check" => Some("discoveredCheck"),
        _ => None,
    }
}

fn motif_label(motif: &str) -> &'static str {
    match motif {
        "checkmate" => "Checkmates",
        "double_check" => "Double checks",
        "fork" => "Forks",
        "pawn_fork" => "Pawn forks",
        "pin" => "Pins",
        "absolute_pin" => "Absolute pins",
        "relative_pin" => "Relative pins",
        "cross_pin" => "Cross-pins",
        "skewer" => "Skewers",
        "discovery" => "Discoveries",
        "free_piece" => "Free pieces",
        "removes_defender" => "Removes defender",
        "trapped_piece" => "Trapped pieces",
        "weak_back_rank" => "Weak back rank",
        "x_ray" => "X-rays",
        "interference" => "Interference",
        "battery" => "Batteries",
        "two_rooks_on_7th" => "Two rooks on 7th",
        "f2_f7_weakness" => "f2 / f7 weakness",
        "greek_gift" => "Greek gift",
        "advanced_pawn" => "Advanced pawns",
        "underpromotion" => "Underpromotions",
        "clearance" => "Clearance",
        "deflection" => "Deflection / decoy",
        "overloaded_defender" => "Overloaded defender",
        "zwischenzug" => "Zwischenzug",
        "discovered_check" => "Discovered checks",
        _ => "Other tactics",
    }
}

fn uci_to_san(fen: &str, uci_str: &str) -> String {
    let Ok(pos) = parse_fen_to_position(fen) else {
        return uci_str.to_string();
    };
    let Ok(uci) = UciMove::from_ascii(uci_str.as_bytes()) else {
        return uci_str.to_string();
    };
    let Ok(mv) = uci.to_move(&pos) else {
        return uci_str.to_string();
    };
    SanPlus::from_move(pos, mv).to_string()
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LearningMotifWeakness {
    pub motif: String,
    pub label: String,
    pub lichess_theme: Option<String>,
    pub found: u32,
    pub missed: u32,
    pub allowed: u32,
    pub opportunities: u32,
    pub conversion_pct: f64,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LearningOpeningWeakness {
    pub family: String,
    pub games: u32,
    pub wins: u32,
    pub draws: u32,
    pub losses: u32,
    pub score_pct: f64,
    pub accuracy: Option<f64>,
    pub avg_book_moves: f64,
    pub avg_mistakes: f64,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LearningPhaseSummary {
    pub phase: String,
    pub label: String,
    pub accuracy: Option<f64>,
    pub avg_cpl: Option<f64>,
    pub move_count: u32,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LearningRecommendation {
    pub priority: u32,
    pub category: String,
    pub title: String,
    pub reason: String,
    pub action_kind: String, // "custom_puzzles" | "lichess_puzzles" | "opening_practice" | "endgames"
    pub action_target: String,
    pub lichess_theme: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LearningPlan {
    pub mode: String, // "last_30_days" | "last_100_games"
    pub time_control: String,
    pub detected_player: Option<String>,
    pub games_considered: u32,
    pub total_reviewed_in_filter: u32,
    pub date_range_label: String,
    pub overall_accuracy: Option<f64>,
    pub overall_avg_cpl: Option<f64>,
    pub phases: Vec<LearningPhaseSummary>,
    pub weakest_motifs: Vec<LearningMotifWeakness>,
    pub weakest_openings: Vec<LearningOpeningWeakness>,
    pub all_opening_families: Vec<String>,
    pub recommendations: Vec<LearningRecommendation>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CustomPuzzleItem {
    pub game_id: i64,
    pub ply: u32,
    pub mover: String,
    pub motif: String,
    pub motif_label: String,
    pub lichess_theme: Option<String>,
    pub outcome: String,
    pub fen: String,
    pub solution_uci: String,
    pub solution_san: String,
    pub pv_uci: String,
    pub cp_swing: i32,
    pub game_date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OpeningPracticeLine {
    pub game_id: i64,
    pub opening_family: String,
    pub opening_name: String,
    pub eco: String,
    pub deviation_ply: u32,
    pub mover: String,
    pub fen_before: String,
    pub played_uci: String,
    pub played_san: String,
    pub best_uci: String,
    pub best_san: String,
    pub line_san: Vec<String>,
    pub reason: String, // "left_book" | "opening_mistake"
    pub cp_loss: i32,
    pub occurrences: u32,
    pub game_date: Option<String>,
}

/// Select reviewed games for either `"last_30_days"` or `"last_100_games"` within `time_control`.
fn select_games_for_mode(
    game_dates: &[GameDateResult],
    latest: &HashMap<i64, crate::advanced_stats::LatestGameRow>,
    mode: &str,
    time_control: &str,
    start_date: Option<&str>,
    end_date: Option<&str>,
) -> (Vec<i64>, String, HashMap<i64, Option<String>>) {
    let mut date_by_id: HashMap<i64, Option<String>> = HashMap::with_capacity(game_dates.len());
    let mut candidates: Vec<(String, i64)> = Vec::new();
    for g in game_dates {
        date_by_id.insert(g.id, g.date.clone());
        if !latest.contains_key(&g.id) {
            continue;
        }
        let tc = classify_time_control(&g.site, &g.time_control);
        if !time_control_matches(tc, time_control) {
            continue;
        }
        if mode == "last_30_days" && !date_in_range(g.date.as_deref(), start_date, end_date) {
            continue;
        }
        candidates.push((g.date.clone().unwrap_or_default(), g.id));
    }
    // Sort newest first.
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    if mode == "last_100_games" {
        candidates.truncate(100);
    }
    let label = if candidates.is_empty() {
        "No matching games".to_string()
    } else {
        let oldest = candidates
            .iter()
            .filter(|(d, _)| !d.is_empty())
            .last()
            .map(|(d, _)| d.as_str())
            .unwrap_or("?");
        let newest = candidates
            .iter()
            .find(|(d, _)| !d.is_empty())
            .map(|(d, _)| d.as_str())
            .unwrap_or("?");
        format!("{oldest} – {newest}")
    };
    let ids = candidates.into_iter().map(|(_, id)| id).collect();
    (ids, label, date_by_id)
}

pub fn build_learning_plan(
    connection: &Connection,
    source_database: &str,
    game_dates: &[GameDateResult],
    mode: &str,
    time_control: &str,
    start_date: Option<&str>,
    end_date: Option<&str>,
    engine_path: Option<&str>,
    depth: Option<u32>,
) -> Result<LearningPlan> {
    let latest = collect_latest_reviewed_games(connection, source_database, engine_path, depth)?;
    let (detected_player, player_colors) = detect_primary_player(game_dates);
    let (selected_ids, date_range_label, _date_by_id) =
        select_games_for_mode(game_dates, &latest, mode, time_control, start_date, end_date);
    let selected_set: HashSet<i64> = selected_ids.iter().copied().collect();
    let total_reviewed_in_filter = latest
        .keys()
        .filter(|id| {
            game_dates
                .iter()
                .find(|g| g.id == **id)
                .is_some_and(|g| time_control_matches(classify_time_control(&g.site, &g.time_control), time_control))
        })
        .count() as u32;

    // 1. Gather per-phase accuracy/ACPL strictly for the player's own moves (or both if no player detected).
    let mut overall_acc = HarmonicAcc::default();
    let mut open_acc = HarmonicAcc::default();
    let mut mid_acc = HarmonicAcc::default();
    let mut end_acc = HarmonicAcc::default();

    if !selected_set.is_empty() {
        let mut plies_by_game: HashMap<i64, Vec<PlyEvalRecord>> = HashMap::new();
        let selected_keys: HashSet<(i64, String, i64)> = selected_ids
            .iter()
            .filter_map(|id| {
                let info = latest.get(id)?;
                Some((info.game_id, info.game_fingerprint.clone(), info.run_id))
            })
            .collect();
        let mut stmt = connection.prepare(
            "SELECT game_id, game_fingerprint, run_id, ply, fen, eval_cp, mate_in
             FROM reviewed_plies
             WHERE source_database = ?1
             ORDER BY game_id ASC, run_id ASC, ply ASC",
        )?;
        let rows = stmt.query_map([source_database], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, u32>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<i32>>(5)?,
                row.get::<_, Option<i32>>(6)?,
            ))
        })?;
        for row in rows {
            let (gid, fp, rid, ply, fen, eval_cp, mate_in) = row?;
            if selected_keys.contains(&(gid, fp, rid)) {
                plies_by_game.entry(gid).or_default().push(PlyEvalRecord {
                    ply,
                    fen,
                    eval_cp,
                    mate_in,
                });
            }
        }
        for (gid, plies) in plies_by_game {
            let my_color = player_colors.get(&gid).copied();
            let boards: Vec<Chess> = plies
                .iter()
                .skip(1)
                .filter_map(|p| parse_fen_to_position(&p.fen).ok())
                .collect();
            let phases = get_game_phases(&boards);
            for i in 0..plies.len().saturating_sub(1) {
                let prev = &plies[i];
                let curr = &plies[i + 1];
                if curr.ply != prev.ply + 1 {
                    continue;
                }
                let Ok(before) = parse_fen_to_position(&prev.fen) else {
                    continue;
                };
                let mover = before.turn();
                if let Some(c) = my_color {
                    if mover != c {
                        continue;
                    }
                }
                let Some(p_cp) = normalize_score_for_color(prev.eval_cp, prev.mate_in, &prev.fen, mover) else {
                    continue;
                };
                let Some(n_cp) = normalize_score_for_color(curr.eval_cp, curr.mate_in, &curr.fen, mover) else {
                    continue;
                };
                let acc = move_accuracy(p_cp, n_cp);
                let cpl = move_cp_loss(p_cp, n_cp);
                overall_acc.push(acc, cpl);
                let ply_idx = curr.ply.saturating_sub(1) as usize;
                if phases.endgame_ply.is_some_and(|e| ply_idx >= e) {
                    end_acc.push(acc, cpl);
                } else if phases.middlegame_ply.is_some_and(|m| ply_idx >= m) {
                    mid_acc.push(acc, cpl);
                } else {
                    open_acc.push(acc, cpl);
                }
            }
        }
    }

    let phases = vec![
        LearningPhaseSummary {
            phase: "opening".into(),
            label: "Opening".into(),
            accuracy: open_acc.accuracy(),
            avg_cpl: open_acc.avg_cpl(),
            move_count: open_acc.count,
        },
        LearningPhaseSummary {
            phase: "middlegame".into(),
            label: "Middlegame".into(),
            accuracy: mid_acc.accuracy(),
            avg_cpl: mid_acc.avg_cpl(),
            move_count: mid_acc.count,
        },
        LearningPhaseSummary {
            phase: "endgame".into(),
            label: "Endgame".into(),
            accuracy: end_acc.accuracy(),
            avg_cpl: end_acc.avg_cpl(),
            move_count: end_acc.count,
        },
    ];

    // 2. Weakest tactical motifs (major motifs only, strictly player's moves when detected).
    let mut motif_map: BTreeMap<String, (u32, u32, u32)> = BTreeMap::new(); // found, missed, allowed
    if !selected_set.is_empty() {
        let mut stmt = connection.prepare(
            "SELECT game_id, game_fingerprint, run_id, mover, motif, outcome
             FROM tactics_events
             WHERE source_database = ?1 AND rules_version = ?2",
        )?;
        let rows = stmt.query_map(rusqlite::params![source_database, TACTICS_RULES_VERSION], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
            ))
        })?;
        for row in rows {
            let (gid, fp, rid, mover, motif, outcome) = row?;
            let Some(info) = latest.get(&gid) else { continue; };
            if !selected_set.contains(&gid) || info.game_fingerprint != fp || info.run_id != rid {
                continue;
            }
            if let Some(c) = player_colors.get(&gid) {
                let expected = if *c == Color::White { "white" } else { "black" };
                if mover != expected {
                    continue;
                }
            }
            if motif == "other_tactic" {
                continue;
            }
            let Some(m) = TacticalMotif::from_str(&motif) else { continue; };
            if !m.is_major() {
                continue;
            }
            let entry = motif_map.entry(motif).or_default();
            match outcome.as_str() {
                "found" => entry.0 += 1,
                "missed" => entry.1 += 1,
                "allowed" => entry.2 += 1,
                _ => {}
            }
        }
    }

    let mut weakest_motifs: Vec<LearningMotifWeakness> = motif_map
        .into_iter()
        .filter(|(_, (f, m, _))| f + m >= 2)
        .map(|(motif, (found, missed, allowed))| {
            let opps = found + missed;
            let conversion_pct = (found as f64 / opps.max(1) as f64) * 100.0;
            LearningMotifWeakness {
                label: motif_label(&motif).to_string(),
                lichess_theme: motif_to_lichess_theme(&motif).map(|s| s.to_string()),
                motif,
                found,
                missed,
                allowed,
                opportunities: opps,
                conversion_pct,
            }
        })
        .collect();
    weakest_motifs.sort_by(|a, b| {
        a.conversion_pct
            .partial_cmp(&b.conversion_pct)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.missed.cmp(&a.missed))
    });
    weakest_motifs.truncate(5);

    // 3. Weakest openings + list of ALL played opening families for Opening Practicer selector.
    #[derive(Default)]
    struct OpAcc {
        games: u32,
        wins: u32,
        draws: u32,
        losses: u32,
        book_plies: u64,
        mistakes: u64,
        acc: HarmonicAcc,
    }
    let mut op_map: BTreeMap<String, OpAcc> = BTreeMap::new();
    let mut all_families_count: BTreeMap<String, u32> = BTreeMap::new();
    {
        let mut stmt = connection.prepare(
            "SELECT game_id, game_fingerprint, run_id, payload_json
             FROM game_insights
             WHERE source_database = ?1 AND rules_version = ?2",
        )?;
        let rows = stmt.query_map(
            rusqlite::params![source_database, INSIGHTS_RULES_VERSION],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )?;
        for row in rows {
            let (gid, fp, rid, payload) = row?;
            let Some(info) = latest.get(&gid) else { continue; };
            if info.game_fingerprint != fp || info.run_id != rid {
                continue;
            }
            let Ok(ins) = serde_json::from_str::<ComputedGameInsights>(&payload) else {
                continue;
            };
            if let Some(ref fam) = ins.opening_family {
                *all_families_count.entry(fam.clone()).or_insert(0) += 1;
                if selected_set.contains(&gid) {
                    let e = op_map.entry(fam.clone()).or_default();
                    e.games += 1;
                    let perspective = player_colors.get(&gid).copied().unwrap_or(Color::White);
                    match (ins.result.as_str(), perspective) {
                        ("1-0", Color::White) | ("0-1", Color::Black) => e.wins += 1,
                        ("1/2-1/2", _) => e.draws += 1,
                        ("0-1", Color::White) | ("1-0", Color::Black) => e.losses += 1,
                        _ => {}
                    }
                    e.book_plies += ins.book_plies as u64;
                    e.mistakes += ins.opening_mistakes as u64;
                    e.acc.merge(&ins.opening_acc);
                }
            }
        }
    }

    let mut all_opening_families: Vec<(String, u32)> = all_families_count.into_iter().collect();
    all_opening_families.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let all_opening_families: Vec<String> = all_opening_families.into_iter().map(|(f, _)| f).collect();

    let mut weakest_openings: Vec<LearningOpeningWeakness> = op_map
        .into_iter()
        .filter(|(_, acc)| acc.games >= 2)
        .map(|(family, acc)| {
            let total = (acc.wins + acc.draws + acc.losses).max(1) as f64;
            let score_pct = ((acc.wins as f64 + 0.5 * acc.draws as f64) / total) * 100.0;
            LearningOpeningWeakness {
                family,
                games: acc.games,
                wins: acc.wins,
                draws: acc.draws,
                losses: acc.losses,
                score_pct,
                accuracy: acc.acc.accuracy(),
                avg_book_moves: (acc.book_plies as f64 / 2.0) / acc.games.max(1) as f64,
                avg_mistakes: acc.mistakes as f64 / acc.games.max(1) as f64,
            }
        })
        .collect();
    weakest_openings.sort_by(|a, b| {
        a.score_pct
            .partial_cmp(&b.score_pct)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.games.cmp(&a.games))
    });
    weakest_openings.truncate(5);

    // 4. Turn top weaknesses into concrete actionable recommendations.
    let mut recommendations = Vec::new();
    let mut prio = 1u32;

    if let Some(top_motif) = weakest_motifs.first() {
        recommendations.push(LearningRecommendation {
            priority: prio,
            category: "Tactics".into(),
            title: format!("Drill {} ({:.0}% conversion)", top_motif.label, top_motif.conversion_pct),
            reason: format!(
                "You missed {} {} and allowed {} in this sample.",
                top_motif.missed,
                top_motif.label.to_lowercase(),
                top_motif.allowed
            ),
            action_kind: "custom_puzzles".into(),
            action_target: top_motif.motif.clone(),
            lichess_theme: top_motif.lichess_theme.clone(),
        });
        prio += 1;
    }
    if let Some(second_motif) = weakest_motifs.get(1) {
        recommendations.push(LearningRecommendation {
            priority: prio,
            category: "Tactics".into(),
            title: format!(
                "Practice Lichess {} puzzles",
                second_motif.label.to_lowercase()
            ),
            reason: format!(
                "Only {:.0}% found ({}/{} opportunities).",
                second_motif.conversion_pct, second_motif.found, second_motif.opportunities
            ),
            action_kind: "lichess_puzzles".into(),
            action_target: second_motif.motif.clone(),
            lichess_theme: second_motif.lichess_theme.clone(),
        });
        prio += 1;
    }
    if let Some(op) = weakest_openings.first() {
        recommendations.push(LearningRecommendation {
            priority: prio,
            category: "Openings".into(),
            title: format!("Review your {} lines", op.family),
            reason: format!(
                "{:.1}% score over {} games (avg {:.1} book moves, {:.2} opening mistakes/game).",
                op.score_pct, op.games, op.avg_book_moves, op.avg_mistakes
            ),
            action_kind: "opening_practice".into(),
            action_target: op.family.clone(),
            lichess_theme: None,
        });
        prio += 1;
    }
    if let Some(worst_phase) = phases
        .iter()
        .filter(|p| p.avg_cpl.is_some())
        .max_by(|a, b| a.avg_cpl.unwrap().partial_cmp(&b.avg_cpl.unwrap()).unwrap_or(std::cmp::Ordering::Equal))
    {
        recommendations.push(LearningRecommendation {
            priority: prio,
            category: worst_phase.label.clone(),
            title: format!("Focus on {} accuracy", worst_phase.label.to_lowercase()),
            reason: format!(
                "Highest average loss in this sample: {:.1} ACPL ({:.1}% accuracy over {} moves).",
                worst_phase.avg_cpl.unwrap(),
                worst_phase.accuracy.unwrap_or(0.0),
                worst_phase.move_count
            ),
            action_kind: if worst_phase.phase == "endgame" {
                "endgames".into()
            } else {
                "custom_puzzles".into()
            },
            action_target: if worst_phase.phase == "endgame" {
                "endgame".into()
            } else {
                "all".into()
            },
            lichess_theme: (worst_phase.phase == "endgame").then(|| "endgame".to_string()),
        });
    }

    Ok(LearningPlan {
        mode: mode.to_string(),
        time_control: time_control.to_string(),
        detected_player,
        games_considered: selected_ids.len() as u32,
        total_reviewed_in_filter,
        date_range_label,
        overall_accuracy: overall_acc.accuracy(),
        overall_avg_cpl: overall_acc.avg_cpl(),
        phases,
        weakest_motifs,
        weakest_openings,
        all_opening_families,
        recommendations,
    })
}

#[tauri::command]
#[specta::specta]
pub async fn get_learning_plan(
    source_database: String,
    stats_path: String,
    mode: String,
    time_control: Option<String>,
    start_date: Option<String>,
    end_date: Option<String>,
    engine_path: Option<String>,
    depth: Option<u32>,
    state: tauri::State<'_, AppState>,
) -> std::result::Result<LearningPlan, String> {
    let tc = time_control.unwrap_or_else(|| "all".to_string());
    let stats_file = PathBuf::from(&stats_path);
    if !stats_file.exists() {
        return Err("No stats database found yet. Analyze games in Advanced Stats first.".into());
    }
    let game_dates =
        get_database_game_dates(&state, Path::new(&source_database)).map_err(|e| e.to_string())?;
    let start = start_date.filter(|s| !s.is_empty());
    let end = end_date.filter(|s| !s.is_empty());
    tokio::task::spawn_blocking(move || {
        let connection = open_stats_database(&stats_file).map_err(|e| e.to_string())?;
        build_learning_plan(
            &connection,
            &source_database,
            &game_dates,
            &mode,
            &tc,
            start.as_deref(),
            end.as_deref(),
            engine_path.as_deref(),
            depth,
        )
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
#[specta::specta]
pub async fn get_custom_puzzles(
    source_database: String,
    stats_path: String,
    motif_filter: Option<String>,
    mode: Option<String>,
    time_control: Option<String>,
    start_date: Option<String>,
    end_date: Option<String>,
    limit: Option<u32>,
    state: tauri::State<'_, AppState>,
) -> std::result::Result<Vec<CustomPuzzleItem>, String> {
    let stats_file = PathBuf::from(&stats_path);
    if !stats_file.exists() {
        return Ok(Vec::new());
    }
    let game_dates =
        get_database_game_dates(&state, Path::new(&source_database)).map_err(|e| e.to_string())?;
    let mf = motif_filter.unwrap_or_else(|| "all".to_string());
    let m = mode.unwrap_or_else(|| "last_100_games".to_string());
    let tc = time_control.unwrap_or_else(|| "all".to_string());
    let start = start_date.filter(|s| !s.is_empty());
    let end = end_date.filter(|s| !s.is_empty());
    let max_items = limit.unwrap_or(40) as usize;

    tokio::task::spawn_blocking(move || {
        let connection = open_stats_database(&stats_file).map_err(|e| e.to_string())?;
        let latest = collect_latest_reviewed_games(
            &connection,
            &source_database,
            None,
            None,
        )
        .map_err(|e| e.to_string())?;
        let (_, player_colors) = detect_primary_player(&game_dates);
        let (selected_ids, _, date_by_id) = select_games_for_mode(
            &game_dates,
            &latest,
            &m,
            &tc,
            start.as_deref(),
            end.as_deref(),
        );
        let selected_set: HashSet<i64> = selected_ids.into_iter().collect();
        if selected_set.is_empty() {
            return Ok(Vec::new());
        }

        // Load tactic events (`missed` only — playable from the player's own turn!).
        let mut events: Vec<(i64, String, i64, u32, String, String, String, i32)> = Vec::new();
        {
            let mut stmt = connection
                .prepare(
                    "SELECT game_id, game_fingerprint, run_id, ply, mover, motif, uci, COALESCE(cp_swing, 0)
                     FROM tactics_events
                     WHERE source_database = ?1 AND rules_version = ?2 AND outcome = 'missed'
                     ORDER BY COALESCE(cp_swing, 0) DESC",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(rusqlite::params![source_database, TACTICS_RULES_VERSION], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, u32>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, String>(6)?,
                        row.get::<_, i32>(7)?,
                    ))
                })
                .map_err(|e| e.to_string())?;
            let mut seen: HashSet<(i64, u32)> = HashSet::new();
            for row in rows {
                let (gid, fp, rid, ply, mover, motif, uci, swing) = row.map_err(|e| e.to_string())?;
                let Some(info) = latest.get(&gid) else { continue; };
                if !selected_set.contains(&gid) || info.game_fingerprint != fp || info.run_id != rid {
                    continue;
                }
                if let Some(c) = player_colors.get(&gid) {
                    let expected = if *c == Color::White { "white" } else { "black" };
                    if mover != expected {
                        continue;
                    }
                }
                if mf != "all" && motif != mf {
                    continue;
                }
                if seen.insert((gid, ply)) {
                    events.push((gid, fp, rid, ply, mover, motif, uci, swing));
                }
                if events.len() >= max_items * 2 {
                    break;
                }
            }
        }

        // Fetch the exact FEN and PV line for each event.
        let mut out = Vec::new();
        let mut ply_stmt = connection
            .prepare(
                "SELECT fen, pv_uci FROM reviewed_plies
                 WHERE source_database = ?1 AND game_id = ?2 AND game_fingerprint = ?3 AND run_id = ?4 AND ply = ?5",
            )
            .map_err(|e| e.to_string())?;
        for (gid, fp, rid, ply, mover, motif, uci, swing) in events {
            let ply_res: Result<(String, String)> = ply_stmt.query_row(
                rusqlite::params![source_database, gid, fp, rid, ply],
                |row| Ok((row.get(0)?, row.get(1)?)),
            );
            let Ok((fen, pv_uci)) = ply_res else { continue; };
            let solution_san = uci_to_san(&fen, &uci);
            out.push(CustomPuzzleItem {
                game_id: gid,
                ply,
                mover,
                motif_label: motif_label(&motif).to_string(),
                lichess_theme: motif_to_lichess_theme(&motif).map(|s| s.to_string()),
                motif,
                outcome: "missed".into(),
                fen,
                solution_uci: uci,
                solution_san,
                pv_uci,
                cp_swing: swing,
                game_date: date_by_id.get(&gid).cloned().flatten(),
            });
            if out.len() >= max_items {
                break;
            }
        }
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
#[specta::specta]
pub async fn get_opening_practice_lines(
    source_database: String,
    stats_path: String,
    families: Vec<String>,
    time_control: Option<String>,
    engine_path: Option<String>,
    depth: Option<u32>,
    limit: Option<u32>,
    state: tauri::State<'_, AppState>,
) -> std::result::Result<Vec<OpeningPracticeLine>, String> {
    if families.is_empty() {
        return Ok(Vec::new());
    }
    let stats_file = PathBuf::from(&stats_path);
    if !stats_file.exists() {
        return Ok(Vec::new());
    }
    let game_dates =
        get_database_game_dates(&state, Path::new(&source_database)).map_err(|e| e.to_string())?;
    let tc = time_control.unwrap_or_else(|| "all".to_string());
    let family_set: HashSet<String> = families.into_iter().collect();
    let max_items = limit.unwrap_or(50) as usize;

    tokio::task::spawn_blocking(move || {
        let connection = open_stats_database(&stats_file).map_err(|e| e.to_string())?;
        let latest = collect_latest_reviewed_games(
            &connection,
            &source_database,
            engine_path.as_deref(),
            depth,
        )
        .map_err(|e| e.to_string())?;
        let (_, player_colors) = detect_primary_player(&game_dates);
        let date_by_id: HashMap<i64, Option<String>> = game_dates
            .iter()
            .map(|g| (g.id, g.date.clone()))
            .collect();
        let tc_by_id: HashMap<i64, &'static str> = game_dates
            .iter()
            .map(|g| (g.id, classify_time_control(&g.site, &g.time_control)))
            .collect();

        // Collect matching games from game_insights.
        let mut target_games: Vec<(i64, String, i64, ComputedGameInsights)> = Vec::new();
        {
            let mut stmt = connection
                .prepare(
                    "SELECT game_id, game_fingerprint, run_id, payload_json
                     FROM game_insights
                     WHERE source_database = ?1 AND rules_version = ?2",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(rusqlite::params![source_database, INSIGHTS_RULES_VERSION], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                })
                .map_err(|e| e.to_string())?;
            for row in rows {
                let (gid, fp, rid, payload) = row.map_err(|e| e.to_string())?;
                let Some(info) = latest.get(&gid) else { continue; };
                if info.game_fingerprint != fp || info.run_id != rid {
                    continue;
                }
                let gtc = tc_by_id.get(&gid).copied().unwrap_or("unknown");
                if !time_control_matches(gtc, &tc) {
                    continue;
                }
                let Ok(ins) = serde_json::from_str::<ComputedGameInsights>(&payload) else {
                    continue;
                };
                if let Some(ref fam) = ins.opening_family {
                    if family_set.contains(fam) {
                        target_games.push((gid, fp, rid, ins));
                    }
                }
            }
        }
        // Newest games first.
        target_games.sort_by(|a, b| {
            let da = date_by_id.get(&a.0).and_then(|d| d.as_deref()).unwrap_or("");
            let db = date_by_id.get(&b.0).and_then(|d| d.as_deref()).unwrap_or("");
            db.cmp(da).then_with(|| b.0.cmp(&a.0))
        });
        target_games.truncate(250);

        let mut ply_stmt = connection
            .prepare(
                "SELECT ply, fen, played_uci, best_uci, eval_cp, mate_in
                 FROM reviewed_plies
                 WHERE source_database = ?1 AND game_id = ?2 AND game_fingerprint = ?3 AND run_id = ?4 AND ply <= 26
                 ORDER BY ply ASC",
            )
            .map_err(|e| e.to_string())?;

        // Deduplicate by (fen_before, best_uci) and count how often you hit that position.
        let mut by_key: HashMap<(String, String), OpeningPracticeLine> = HashMap::new();
        for (gid, fp, rid, ins) in target_games {
            let my_color = player_colors.get(&gid).copied();
            let rows = ply_stmt
                .query_map(rusqlite::params![source_database, gid, fp, rid], |row| {
                    Ok((
                        row.get::<_, u32>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, Option<i32>>(4)?,
                        row.get::<_, Option<i32>>(5)?,
                    ))
                })
                .map_err(|e| e.to_string())?;
            let mut plies = Vec::new();
            for r in rows {
                plies.push(r.map_err(|e| e.to_string())?);
            }
            if plies.len() < 3 {
                continue;
            }
            let mut line_san = Vec::new();
            for i in 0..plies.len().saturating_sub(1) {
                let (ply, ref fen_before, ref played_opt, ref best_opt, eval_cp, mate_in) = plies[i];
                let (next_ply, ref fen_after, _, _, next_eval_cp, next_mate_in) = plies[i + 1];
                if next_ply != ply + 1 {
                    break;
                }
                let Some(ref played_uci) = played_opt else { break; };
                let played_san = uci_to_san(fen_before, played_uci);
                let Ok(before_pos) = parse_fen_to_position(fen_before) else { break; };
                let mover = before_pos.turn();
                let is_mine = my_color.is_none_or(|c| mover == c);
                let left_book = ply > 0 && !is_book_position(fen_after);
                let cp_loss = match (
                    normalize_score_for_color(eval_cp, mate_in, fen_before, mover),
                    normalize_score_for_color(next_eval_cp, next_mate_in, fen_after, mover),
                ) {
                    (Some(b), Some(a)) => move_cp_loss(b, a).round() as i32,
                    _ => 0,
                };
                let is_mistake = cp_loss >= 80 && ply <= ins.book_plies + 4;
                if is_mine && (left_book || is_mistake) {
                    if let Some(ref best_uci) = best_opt {
                        if best_uci != played_uci {
                            let best_san = uci_to_san(fen_before, best_uci);
                            let reason = if is_mistake { "opening_mistake" } else { "left_book" };
                            let key = (fen_before.clone(), best_uci.clone());
                            if let Some(existing) = by_key.get_mut(&key) {
                                existing.occurrences += 1;
                                if cp_loss > existing.cp_loss {
                                    existing.cp_loss = cp_loss;
                                }
                            } else {
                                by_key.insert(
                                    key,
                                    OpeningPracticeLine {
                                        game_id: gid,
                                        opening_family: ins.opening_family.clone().unwrap_or_default(),
                                        opening_name: ins.opening_name.clone().unwrap_or_default(),
                                        eco: ins.eco.clone().unwrap_or_default(),
                                        deviation_ply: ply,
                                        mover: if mover == Color::White { "white" } else { "black" }.into(),
                                        fen_before: fen_before.clone(),
                                        played_uci: played_uci.clone(),
                                        played_san,
                                        best_uci: best_uci.clone(),
                                        best_san,
                                        line_san: line_san.clone(),
                                        reason: reason.into(),
                                        cp_loss,
                                        occurrences: 1,
                                        game_date: date_by_id.get(&gid).cloned().flatten(),
                                    },
                                );
                            }
                            break;
                        }
                    }
                }
                line_san.push(played_san);
            }
        }

        let mut lines: Vec<OpeningPracticeLine> = by_key.into_values().collect();
        lines.sort_by(|a, b| {
            b.occurrences
                .cmp(&a.occurrences)
                .then_with(|| b.cp_loss.cmp(&a.cp_loss))
        });
        lines.truncate(max_items);
        Ok(lines)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_motifs_to_lichess_themes() {
        assert_eq!(motif_to_lichess_theme("fork"), Some("fork"));
        assert_eq!(motif_to_lichess_theme("discovery"), Some("discoveredAttack"));
        assert_eq!(motif_to_lichess_theme("weak_back_rank"), Some("backRankMate"));
        assert_eq!(motif_to_lichess_theme("free_piece"), Some("hangingPiece"));
        assert_eq!(motif_to_lichess_theme("removes_defender"), Some("capturingDefender"));
        assert_eq!(motif_to_lichess_theme("underpromotion"), Some("underPromotion"));
    }

    #[test]
    fn uci_to_san_converts_valid_moves() {
        let start = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";
        assert_eq!(uci_to_san(start, "e2e4"), "e4");
        assert_eq!(uci_to_san(start, "g1f3"), "Nf3");
    }
}

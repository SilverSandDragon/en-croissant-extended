//! Time-management statistics for Advanced Stats.
//!
//! Reads `[%clk ...]` / `[%timestamp ...]` annotations directly from DuckDB
//! (without decoding `movedata`) and joins with existing `reviewed_plies` in
//! `advanced-stats.sqlite` — zero Stockfish re-runs and zero schema changes.

use crate::advanced_stats::{
    collect_latest_reviewed_games, date_in_range, detect_primary_player, open_stats_database,
    time_control_matches,
};
use crate::advanced_stats_insights::HarmonicAcc;
use crate::advanced_stats_metrics::{
    classify_time_control, move_accuracy, move_cp_loss, normalize_score_for_color, PlyEvalRecord,
};
use crate::db::{extract_mainline_clocks_from_blob, get_database_game_clocks, GameDateResult};
use crate::engine::parse_fen_to_position;
use crate::AppState;
use rusqlite::Connection;
use serde::Serialize;
use shakmaty::{Color, Position};
use specta::Type;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

const BLUNDER_CP_LOSS: f64 = 200.0;
const SWINDLE_WORSE_CP: f64 = -200.0;
const FAST_LOSS_CLOCK_SHARE: f64 = 0.50;
const FAST_LOSS_FALLBACK_MAX_PLY: i64 = 40;
const TIME_ADVANTAGE_RATIO: f64 = 1.10; // >= 10% more clock on average than opponent

/// Parses PGN `TimeControl` like `"600"`, `"180+2"`, `"300+0"` into `(base_secs, inc_secs)`.
/// Returns `None` for daily (`"1/86400"`), unknown (`"-"`), or unparseable strings.
pub fn parse_time_control_seconds(tc: &str) -> Option<(f64, f64)> {
    let trimmed = tc.trim();
    if trimmed.is_empty() || trimmed == "-" || trimmed.contains('/') {
        return None;
    }
    let mut parts = trimmed.split('+');
    let base: f64 = parts.next()?.trim().parse().ok()?;
    if !base.is_finite() || base <= 0.0 {
        return None;
    }
    let inc: f64 = parts
        .next()
        .and_then(|s| s.trim().parse().ok())
        .filter(|v: &f64| v.is_finite() && *v >= 0.0)
        .unwrap_or(0.0);
    Some((base, inc))
}

/// Low-time threshold in seconds: 15% of base clock, clamped to `[10s, 60s]`.
pub fn low_time_threshold(base_seconds: f64) -> f64 {
    (base_seconds * 0.15).clamp(10.0, 60.0)
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TimeDailyPoint {
    pub date: String,
    pub games: u32,
    pub timed_games: u32,
    pub low_time_moves: u32,
    pub low_time_accuracy: Option<f64>,
    pub time_blunder_rate: Option<f64>,
    pub fast_loss_rate: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TimeStatsSummary {
    pub source_database: String,
    pub time_control_filter: String,
    pub detected_player: Option<String>,
    pub games_considered: u32,
    pub timed_games: u32,
    pub reviewed_timed_games: u32,
    pub total_losses: u32,
    pub overall_accuracy: Option<f64>,
    // Core metrics
    pub fast_loss_count: u32,
    pub fast_loss_rate: Option<f64>,
    pub time_blunder_count: u32,
    pub low_time_moves: u32,
    pub time_blunder_rate: Option<f64>,
    pub flag_count: u32,
    pub flag_rate: Option<f64>,
    pub low_time_accuracy: Option<f64>,
    pub swindle_wins: u32,
    pub swindle_opportunities: u32,
    pub swindle_rate: Option<f64>,
    pub time_advantage_games: u32,
    pub time_advantage_rate: Option<f64>,
    pub time_usage_games: u32,
    pub time_usage_pct: Option<f64>,
    pub avg_time_per_move_secs: Option<f64>,
    pub daily_trend: Vec<TimeDailyPoint>,
}

#[derive(Default)]
struct DailyAcc {
    games: u32,
    timed_games: u32,
    losses: u32,
    fast_losses: u32,
    low_time_moves: u32,
    low_time_blunders: u32,
    low_time_acc: HarmonicAcc,
}

fn build_time_stats(
    records: &[crate::db::GameClockRecord],
    connection: Option<&Connection>,
    source_database: &str,
    time_control_filter: &str,
    start_date: Option<&str>,
    end_date: Option<&str>,
) -> TimeStatsSummary {
    let date_rows: Vec<GameDateResult> = records
        .iter()
        .map(|r| GameDateResult {
            id: r.id,
            result: r.result.clone(),
            date: r.date.clone(),
            white: r.white.clone(),
            black: r.black.clone(),
            time_control: r.time_control.clone(),
            site: r.site.clone(),
            white_rating: None,
            black_rating: None,
        })
        .collect();
    let (detected_player, player_colors) = detect_primary_player(&date_rows);

    let latest = connection
        .and_then(|conn| collect_latest_reviewed_games(conn, source_database, None, None).ok())
        .unwrap_or_default();

    // Filter games in range/time-control.
    let filtered: Vec<&crate::db::GameClockRecord> = records
        .iter()
        .filter(|r| {
            let tc = classify_time_control(&r.site, &r.time_control);
            time_control_matches(tc, time_control_filter)
                && date_in_range(r.date.as_deref(), start_date, end_date)
        })
        .collect();

    let selected_keys: HashSet<(i64, String, i64)> = filtered
        .iter()
        .filter_map(|r| {
            let info = latest.get(&r.id)?;
            Some((info.game_id, info.game_fingerprint.clone(), info.run_id))
        })
        .collect();

    // Load reviewed_plies once for all matching reviewed games.
    let mut plies_by_game: HashMap<i64, Vec<PlyEvalRecord>> = HashMap::new();
    if let Some(conn) = connection {
        if !selected_keys.is_empty() {
            if let Ok(mut stmt) = conn.prepare(
                "SELECT game_id, game_fingerprint, run_id, ply, fen, eval_cp, mate_in
                 FROM reviewed_plies
                 WHERE source_database = ?1
                 ORDER BY game_id ASC, run_id ASC, ply ASC",
            ) {
                if let Ok(rows) = stmt.query_map([source_database], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, u32>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, Option<i32>>(5)?,
                        row.get::<_, Option<i32>>(6)?,
                    ))
                }) {
                    for row in rows.flatten() {
                        let (gid, fp, rid, ply, fen, eval_cp, mate_in) = row;
                        if selected_keys.contains(&(gid, fp, rid)) {
                            plies_by_game.entry(gid).or_default().push(PlyEvalRecord {
                                ply,
                                fen,
                                eval_cp,
                                mate_in,
                            });
                        }
                    }
                }
            }
        }
    }

    let mut games_considered = 0u32;
    let mut timed_games = 0u32;
    let mut reviewed_timed_games = 0u32;
    let mut total_losses = 0u32;
    let mut fast_loss_count = 0u32;
    let mut flag_count = 0u32;
    let mut flag_eligible_losses = 0u32;
    let mut time_blunder_count = 0u32;
    let mut low_time_moves = 0u32;
    let mut swindle_wins = 0u32;
    let mut swindle_opportunities = 0u32;
    let mut time_advantage_games = 0u32;
    let mut time_usage_sum = 0.0f64;
    let mut time_usage_games = 0u32;
    let mut total_move_secs = 0.0f64;
    let mut total_move_samples = 0u64;

    let mut overall_acc = HarmonicAcc::default();
    let mut low_time_acc = HarmonicAcc::default();
    let mut daily: BTreeMap<String, DailyAcc> = BTreeMap::new();

    for g in filtered {
        games_considered += 1;
        let my_color = player_colors.get(&g.id).copied();
        let perspective = my_color.unwrap_or(Color::White);
        let is_win = matches!(
            (g.result.as_str(), perspective),
            ("1-0", Color::White) | ("0-1", Color::Black)
        );
        let is_loss = matches!(
            (g.result.as_str(), perspective),
            ("0-1", Color::White) | ("1-0", Color::Black)
        );
        let has_result = is_win || is_loss || g.result == "1/2-1/2";
        if !has_result {
            continue;
        }

        let tc_parsed = parse_time_control_seconds(&g.time_control);
        let (base_secs, inc_secs) = tc_parsed.unzip();
        let inc = inc_secs.unwrap_or(0.0);
        let clocks = g
            .annotations
            .as_deref()
            .map(|blob| extract_mainline_clocks_from_blob(blob, base_secs, inc))
            .unwrap_or_default();
        let has_clocks = !clocks.is_empty() && base_secs.is_some();

        let day_entry = g
            .date
            .as_deref()
            .filter(|d| !d.is_empty())
            .map(|d| daily.entry(d.to_string()).or_default());
        let mut day_games = 0u32;
        let mut day_timed = 0u32;
        let mut day_losses = 0u32;
        let mut day_fast_losses = 0u32;
        let mut day_low_moves = 0u32;
        let mut day_low_blunders = 0u32;
        let mut day_low_acc = HarmonicAcc::default();

        day_games += 1;
        if has_clocks {
            timed_games += 1;
            day_timed += 1;
        }

        // Player/opponent clock series (ply parity: odd=White, even=Black).
        let is_my_ply = |ply: u32| -> bool {
            let mover = if ply % 2 == 1 {
                Color::White
            } else {
                Color::Black
            };
            my_color.is_none_or(|c| c == mover)
        };

        let mut last_my_clock: Option<f64> = None;
        let mut prev_my_clock: Option<f64> = base_secs;
        let mut my_clk_sum = 0.0f64;
        let mut my_clk_cnt = 0u32;
        let mut opp_clk_sum = 0.0f64;
        let mut opp_clk_cnt = 0u32;

        for (&ply, &clk) in &clocks {
            let mine = if let Some(c) = my_color {
                (ply % 2 == 1) == (c == Color::White)
            } else {
                ply % 2 == 1
            };
            if mine {
                if let Some(prev) = prev_my_clock {
                    let spent = (prev - clk + inc).max(0.0);
                    if spent <= base_secs.unwrap_or(600.0) {
                        total_move_secs += spent;
                        total_move_samples += 1;
                    }
                }
                prev_my_clock = Some(clk);
                last_my_clock = Some(clk);
                if ply >= 16 {
                    my_clk_sum += clk;
                    my_clk_cnt += 1;
                }
            } else if ply >= 16 {
                opp_clk_sum += clk;
                opp_clk_cnt += 1;
            }
        }

        // Time advantage: average remaining clock from move 8 onward >= 10% higher than opponent.
        if has_clocks && my_clk_cnt > 0 && opp_clk_cnt > 0 {
            let my_avg = my_clk_sum / my_clk_cnt as f64;
            let opp_avg = opp_clk_sum / opp_clk_cnt as f64;
            if opp_avg > 0.0 && my_avg >= opp_avg * TIME_ADVANTAGE_RATIO {
                time_advantage_games += 1;
            } else if opp_avg <= 0.0 && my_avg > 5.0 {
                time_advantage_games += 1;
            }
        }

        // Time usage: average % of starting clock consumed by the end of the game (clamped 0-100%).
        if let (Some(base), Some(final_clk)) = (base_secs, last_my_clock) {
            if base > 0.0 {
                let used_pct = ((base - final_clk) / base).clamp(0.0, 1.0) * 100.0;
                time_usage_sum += used_pct;
                time_usage_games += 1;
            }
        }

        // Loss-based metrics: Fast Loss Rate & Flag Rate.
        let plies_opt = plies_by_game.get(&g.id);
        let ended_in_checkmate = plies_opt
            .and_then(|ps| ps.last())
            .and_then(|p| parse_fen_to_position(&p.fen).ok())
            .is_some_and(|pos| pos.is_checkmate());

        if is_loss {
            total_losses += 1;
            day_losses += 1;
            if let (Some(base), Some(final_clk)) = (base_secs, last_my_clock) {
                if final_clk >= base * FAST_LOSS_CLOCK_SHARE {
                    fast_loss_count += 1;
                    day_fast_losses += 1;
                }
                flag_eligible_losses += 1;
                if !ended_in_checkmate && final_clk <= inc + 1.5 {
                    flag_count += 1;
                }
            } else if g.ply_count.is_some_and(|pc| pc > 0 && pc <= FAST_LOSS_FALLBACK_MAX_PLY) {
                fast_loss_count += 1;
                day_fast_losses += 1;
            }
        }

        // Reviewed-ply metrics: Low Time Accuracy, Time Blunders, Overall Accuracy, Swindle Rate.
        if let Some(plies) = plies_opt {
            if has_clocks {
                reviewed_timed_games += 1;
            }
            let threshold = base_secs.map(low_time_threshold);
            let mut was_down_badly = false;

            for i in 0..plies.len().saturating_sub(1) {
                let prev = &plies[i];
                let curr = &plies[i + 1];
                if curr.ply != prev.ply + 1 {
                    continue;
                }
                if !is_my_ply(curr.ply) {
                    continue;
                }
                let Ok(before_pos) = parse_fen_to_position(&prev.fen) else {
                    continue;
                };
                let mover = before_pos.turn();
                let Some(p_cp) =
                    normalize_score_for_color(prev.eval_cp, prev.mate_in, &prev.fen, mover)
                else {
                    continue;
                };
                let Some(n_cp) =
                    normalize_score_for_color(curr.eval_cp, curr.mate_in, &curr.fen, mover)
                else {
                    continue;
                };
                if curr.ply >= 20 && p_cp <= SWINDLE_WORSE_CP {
                    was_down_badly = true;
                }
                let acc = move_accuracy(p_cp, n_cp);
                let cpl = move_cp_loss(p_cp, n_cp);
                overall_acc.push(acc, cpl);

                // Clock before this move = player's previous recorded clock (or base_secs on move 1).
                if let Some(low_thr) = threshold {
                    let clk_before = if curr.ply >= 3 {
                        clocks.get(&(curr.ply - 2)).copied()
                    } else {
                        base_secs
                    };
                    if let Some(rem) = clk_before {
                        if rem <= low_thr {
                            low_time_moves += 1;
                            day_low_moves += 1;
                            low_time_acc.push(acc, cpl);
                            day_low_acc.push(acc, cpl);
                            if cpl >= BLUNDER_CP_LOSS {
                                time_blunder_count += 1;
                                day_low_blunders += 1;
                            }
                        }
                    }
                }
            }

            if was_down_badly {
                swindle_opportunities += 1;
                if is_win {
                    swindle_wins += 1;
                }
            }
        }

        if let Some(entry) = day_entry {
            entry.games += day_games;
            entry.timed_games += day_timed;
            entry.losses += day_losses;
            entry.fast_losses += day_fast_losses;
            entry.low_time_moves += day_low_moves;
            entry.low_time_blunders += day_low_blunders;
            entry.low_time_acc.merge(&day_low_acc);
        }
    }

    let pct = |num: u32, den: u32| -> Option<f64> { (den > 0).then(|| (num as f64 / den as f64) * 100.0) };

    let daily_trend = daily
        .into_iter()
        .map(|(date, d)| TimeDailyPoint {
            date,
            games: d.games,
            timed_games: d.timed_games,
            low_time_moves: d.low_time_moves,
            low_time_accuracy: d.low_time_acc.accuracy(),
            time_blunder_rate: pct(d.low_time_blunders, d.low_time_moves),
            fast_loss_rate: pct(d.fast_losses, d.games),
        })
        .collect();

    TimeStatsSummary {
        source_database: source_database.to_string(),
        time_control_filter: time_control_filter.to_string(),
        detected_player,
        games_considered,
        timed_games,
        reviewed_timed_games,
        total_losses,
        overall_accuracy: overall_acc.accuracy(),
        fast_loss_count,
        fast_loss_rate: pct(fast_loss_count, games_considered),
        time_blunder_count,
        low_time_moves,
        time_blunder_rate: pct(time_blunder_count, low_time_moves),
        flag_count,
        flag_rate: pct(flag_count, flag_eligible_losses),
        low_time_accuracy: low_time_acc.accuracy(),
        swindle_wins,
        swindle_opportunities,
        swindle_rate: pct(swindle_wins, swindle_opportunities),
        time_advantage_games,
        time_advantage_rate: pct(time_advantage_games, timed_games),
        time_usage_games,
        time_usage_pct: (time_usage_games > 0)
            .then(|| time_usage_sum / time_usage_games as f64),
        avg_time_per_move_secs: (total_move_samples > 0)
            .then(|| total_move_secs / total_move_samples as f64),
        daily_trend,
    }
}

#[tauri::command]
#[specta::specta]
pub async fn get_time_stats(
    source_database: String,
    stats_path: String,
    time_control: Option<String>,
    start_date: Option<String>,
    end_date: Option<String>,
    state: tauri::State<'_, AppState>,
) -> std::result::Result<TimeStatsSummary, String> {
    let tc = time_control.unwrap_or_else(|| "all".to_string());
    let records =
        get_database_game_clocks(&state, Path::new(&source_database)).map_err(|e| e.to_string())?;
    let stats_file = PathBuf::from(&stats_path);
    let start = start_date.filter(|s| !s.is_empty());
    let end = end_date.filter(|s| !s.is_empty());

    tokio::task::spawn_blocking(move || {
        let conn = if stats_file.exists() {
            open_stats_database(&stats_file).ok()
        } else {
            None
        };
        Ok(build_time_stats(
            &records,
            conn.as_ref(),
            &source_database,
            &tc,
            start.as_deref(),
            end.as_deref(),
        ))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_time_controls_and_thresholds() {
        assert_eq!(parse_time_control_seconds("600"), Some((600.0, 0.0)));
        assert_eq!(parse_time_control_seconds("180+2"), Some((180.0, 2.0)));
        assert_eq!(parse_time_control_seconds("60+1"), Some((60.0, 1.0)));
        assert_eq!(parse_time_control_seconds("1/86400"), None);
        assert_eq!(parse_time_control_seconds("-"), None);

        assert_eq!(low_time_threshold(600.0), 60.0);
        assert_eq!(low_time_threshold(300.0), 45.0);
        assert_eq!(low_time_threshold(180.0), 27.0);
        assert_eq!(low_time_threshold(60.0), 10.0);
    }

    #[test]
    fn parses_clk_and_timestamp_annotations() {
        let json = r#"{"events":{"1":[{"type":"Comment","value":"[%clk 0:09:58.5]"}],"2":[{"type":"Comment","value":"[%clk 0:09:55]"}]}}"#;
        let compressed = zstd::bulk::compress(json.as_bytes(), 3).unwrap();
        let clocks = extract_mainline_clocks_from_blob(&compressed, Some(600.0), 0.0);
        assert!((clocks[&1] - 598.5).abs() < 0.01);
        assert!((clocks[&2] - 595.0).abs() < 0.01);

        let ts_json = r#"{"events":{"1":[{"type":"Comment","value":"[%timestamp 25]"}],"2":[{"type":"Comment","value":"[%timestamp 100]"}]}}"#;
        let ts_compressed = zstd::bulk::compress(ts_json.as_bytes(), 3).unwrap();
        let ts_clocks = extract_mainline_clocks_from_blob(&ts_compressed, Some(600.0), 0.0);
        assert!((ts_clocks[&1] - 597.5).abs() < 0.01);
        assert!((ts_clocks[&2] - 590.0).abs() < 0.01);
    }
}

//! Persistent records for bulk game review. Kept separate from user game databases.
use crate::advanced_stats_insights::{
    aggregate_insights, classify_sacrifice_type, compute_game_insights, BrilliantMoveItem,
    ComputedGameInsights, InsightsPlyInput, InsightsSummary, INSIGHTS_RULES_VERSION,
};
use crate::advanced_stats_metrics::{
    aggregate_reviewed_games, build_ply_fens, classify_time_control, AdvancedStatsSummary,
    DatabaseWdl, GameEvalRecord, PlyEvalRecord, METRICS_RULES_VERSION, REVIEW_RULES_VERSION,
    SCORE_PERSPECTIVE,
};
use crate::advanced_stats_tactics::{
    aggregate_tactic_counts, analyze_game_tactics, TacticsPlyInput, TacticsSummary,
    TACTICS_RULES_VERSION,
};
use crate::chess::{review_positions, BestMoves};
use crate::db::{get_database_game_dates, GameDateResult};
use crate::AppState;
use rusqlite::{Connection, Result};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use tauri::Emitter;
use vampirc_uci::uci::ScoreValue;

const STATS_SCHEMA_VERSION: i64 = 1;
const DEFAULT_REVIEW_DEPTH: u32 = 10;

/// Build per-ply review records with the exact position FEN for every ply (`0..=moves.len()`).
fn build_ply_reviews(
    start_fen: &str,
    moves: &[String],
    reviewed: Vec<BestMoves>,
) -> std::result::Result<Vec<PlyReview>, String> {
    let fens = build_ply_fens(start_fen, moves)?;
    if reviewed.len() != fens.len() {
        return Err(format!(
            "Engine returned {} evaluations for {} positions",
            reviewed.len(),
            fens.len()
        ));
    }
    let plies = reviewed
        .into_iter()
        .zip(fens)
        .enumerate()
        .map(|(index, (best, ply_fen))| {
            let (eval_cp, mate_in) = match best.score.value {
                ScoreValue::Cp(cp) => (Some(cp), None),
                ScoreValue::Mate(mate) => (None, Some(mate)),
            };
            PlyReview {
                ply: index as u32,
                fen: ply_fen,
                played_uci: moves.get(index).cloned(),
                eval_cp,
                mate_in,
                best_uci: best.uci_moves.first().cloned(),
                pv_uci: best.uci_moves,
                depth: best.depth,
                nodes: best.nodes,
            }
        })
        .collect();
    Ok(plies)
}

/// Stage 2/3 vertical slice: review one explicit UCI game and persist it.
#[tauri::command]
#[specta::specta]
pub async fn review_single_game(
    engine_path: String,
    stats_path: String,
    source_database: String,
    game_id: i64,
    fingerprint: String,
    fen: String,
    moves: Vec<String>,
    depth: u32,
    result: String,
) -> std::result::Result<u32, String> {
    let reviewed = review_positions(
        engine_path.clone().into(),
        fen.clone(),
        moves.clone(),
        depth,
    )
    .await
    .map_err(|e| e.to_string())?;
    let plies = build_ply_reviews(&fen, &moves, reviewed)?;
    let mut connection = open_stats_database(Path::new(&stats_path)).map_err(|e| e.to_string())?;
    let engine_name = Path::new(&engine_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("UCI engine");
    connection
        .execute(
            "INSERT INTO review_runs(source_database,engine_path,engine_name,engine_options_json,budget_kind,budget_value,rules_version,score_perspective) VALUES (?1,?2,?3,'{}','depth',?4,?5,?6)",
            rusqlite::params![
                source_database,
                engine_path,
                engine_name,
                depth,
                REVIEW_RULES_VERSION,
                SCORE_PERSPECTIVE
            ],
        )
        .map_err(|e| e.to_string())?;
    let run_id = connection.last_insert_rowid();
    save_completed_game(
        &mut connection,
        &source_database,
        game_id,
        &fingerprint,
        run_id,
        &result,
        &plies,
    )
    .map_err(|e| e.to_string())?;
    Ok(plies.len() as u32)
}

fn ensure_column(connection: &Connection, table: &str, column: &str, ddl: &str) -> Result<()> {
    let mut stmt = connection.prepare(&format!("PRAGMA table_info({table})"))?;
    let exists = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .any(|name| name.map(|n| n == column).unwrap_or(false));
    if !exists {
        connection.execute_batch(ddl)?;
    }
    Ok(())
}

pub fn open_stats_database(path: &Path) -> Result<Connection> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    let connection = Connection::open(path)?;
    connection.pragma_update(None, "foreign_keys", "ON")?;
    connection.execute_batch(
        "BEGIN;
         CREATE TABLE IF NOT EXISTS stats_meta (
           key TEXT PRIMARY KEY,
           value TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS review_runs (
           id INTEGER PRIMARY KEY,
           source_database TEXT NOT NULL,
           engine_path TEXT NOT NULL,
           engine_name TEXT NOT NULL,
           engine_options_json TEXT NOT NULL,
           budget_kind TEXT NOT NULL CHECK (budget_kind IN ('depth','nodes','time')),
           budget_value INTEGER NOT NULL CHECK (budget_value > 0),
           rules_version INTEGER NOT NULL,
           score_perspective TEXT NOT NULL DEFAULT 'white',
           created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
         );
         CREATE TABLE IF NOT EXISTS reviewed_games (
           source_database TEXT NOT NULL,
           game_id INTEGER NOT NULL,
           game_fingerprint TEXT NOT NULL,
           run_id INTEGER NOT NULL REFERENCES review_runs(id),
           status TEXT NOT NULL CHECK (status IN ('complete','failed')),
           error TEXT,
           result TEXT NOT NULL,
           reviewed_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
           PRIMARY KEY (source_database, game_id, game_fingerprint, run_id)
         );
         CREATE INDEX IF NOT EXISTS reviewed_games_latest
           ON reviewed_games(source_database, game_id, reviewed_at DESC);
         CREATE TABLE IF NOT EXISTS reviewed_plies (
           source_database TEXT NOT NULL,
           game_id INTEGER NOT NULL,
           game_fingerprint TEXT NOT NULL,
           run_id INTEGER NOT NULL REFERENCES review_runs(id),
           ply INTEGER NOT NULL,
           fen TEXT NOT NULL,
           played_uci TEXT,
           eval_cp INTEGER,
           mate_in INTEGER,
           best_uci TEXT,
           pv_uci TEXT NOT NULL,
           depth INTEGER NOT NULL,
           nodes INTEGER NOT NULL,
           PRIMARY KEY (source_database, game_id, game_fingerprint, run_id, ply)
         );
         CREATE TABLE IF NOT EXISTS review_queue (
           source_database TEXT NOT NULL,
           game_id INTEGER NOT NULL,
           game_fingerprint TEXT NOT NULL,
           run_id INTEGER NOT NULL REFERENCES review_runs(id),
           status TEXT NOT NULL CHECK (status IN ('queued','running','complete','failed','cancelled')),
           error TEXT,
           updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
           PRIMARY KEY(source_database, game_id, game_fingerprint, run_id)
         );
         CREATE TABLE IF NOT EXISTS tactics_events (
           source_database TEXT NOT NULL,
           game_id INTEGER NOT NULL,
           game_fingerprint TEXT NOT NULL,
           run_id INTEGER NOT NULL REFERENCES review_runs(id),
           ply INTEGER NOT NULL,
           rules_version INTEGER NOT NULL,
           mover TEXT NOT NULL CHECK (mover IN ('white','black')),
           motif TEXT NOT NULL,
           outcome TEXT NOT NULL CHECK (outcome IN ('found','missed','allowed')),
           cp_swing INTEGER,
           uci TEXT NOT NULL,
           PRIMARY KEY (source_database, game_id, game_fingerprint, run_id, ply, rules_version, motif, outcome)
         );
         CREATE INDEX IF NOT EXISTS tactics_events_lookup
           ON tactics_events(source_database, rules_version, game_id);
         CREATE TABLE IF NOT EXISTS tactics_analyzed_games (
           source_database TEXT NOT NULL,
           game_id INTEGER NOT NULL,
           game_fingerprint TEXT NOT NULL,
           run_id INTEGER NOT NULL REFERENCES review_runs(id),
           rules_version INTEGER NOT NULL,
           computed_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
           PRIMARY KEY (source_database, game_id, game_fingerprint, run_id, rules_version)
         );
         CREATE TABLE IF NOT EXISTS game_insights (
           source_database TEXT NOT NULL,
           game_id INTEGER NOT NULL,
           game_fingerprint TEXT NOT NULL,
           run_id INTEGER NOT NULL REFERENCES review_runs(id),
           rules_version INTEGER NOT NULL,
           payload_json TEXT NOT NULL,
           computed_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
           PRIMARY KEY (source_database, game_id, game_fingerprint, run_id, rules_version)
         );
         CREATE TABLE IF NOT EXISTS brilliant_candidates (
           source_database TEXT NOT NULL,
           game_id INTEGER NOT NULL,
           game_fingerprint TEXT NOT NULL,
           run_id INTEGER NOT NULL REFERENCES review_runs(id),
           ply INTEGER NOT NULL,
           rules_version INTEGER NOT NULL,
           mover TEXT NOT NULL CHECK (mover IN ('white','black')),
           fen TEXT NOT NULL,
           move_uci TEXT NOT NULL,
           pv_uci TEXT NOT NULL,
           eval_before_cp INTEGER NOT NULL,
           eval_after_cp INTEGER NOT NULL,
           sacrifice_value INTEGER NOT NULL,
           result TEXT NOT NULL,
           PRIMARY KEY (source_database, game_id, game_fingerprint, run_id, ply, rules_version)
         );
         CREATE INDEX IF NOT EXISTS brilliant_lookup
           ON brilliant_candidates(source_database, rules_version, game_id);
         COMMIT;",
    )?;
    // Upgrade Stage 1/2 databases transparently before writing metadata.
    ensure_column(
        &connection,
        "review_runs",
        "score_perspective",
        "ALTER TABLE review_runs ADD COLUMN score_perspective TEXT NOT NULL DEFAULT 'white';",
    )?;
    connection.execute(
        "INSERT INTO stats_meta(key, value) VALUES ('schema_version', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [STATS_SCHEMA_VERSION.to_string()],
    )?;
    connection.execute(
        "INSERT INTO stats_meta(key, value) VALUES ('review_rules_version', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [REVIEW_RULES_VERSION.to_string()],
    )?;
    connection.execute(
        "INSERT INTO stats_meta(key, value) VALUES ('metrics_rules_version', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [METRICS_RULES_VERSION.to_string()],
    )?;
    connection.execute(
        "INSERT INTO stats_meta(key, value) VALUES ('score_perspective', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [SCORE_PERSPECTIVE],
    )?;
    connection.execute(
        "INSERT INTO stats_meta(key, value) VALUES ('tactics_rules_version', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [TACTICS_RULES_VERSION.to_string()],
    )?;
    connection.execute(
        "INSERT INTO stats_meta(key, value) VALUES ('insights_rules_version', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [INSIGHTS_RULES_VERSION.to_string()],
    )?;
    Ok(connection)
}

pub fn set_queue_status(
    connection: &Connection,
    source: &str,
    game_id: i64,
    fingerprint: &str,
    run_id: i64,
    status: &str,
    error: Option<&str>,
) -> Result<()> {
    connection.execute(
        "INSERT INTO review_queue(source_database,game_id,game_fingerprint,run_id,status,error) VALUES (?1,?2,?3,?4,?5,?6) ON CONFLICT(source_database,game_id,game_fingerprint,run_id) DO UPDATE SET status=excluded.status,error=excluded.error,updated_at=CURRENT_TIMESTAMP",
        rusqlite::params![source, game_id, fingerprint, run_id, status, error],
    )?;
    Ok(())
}

fn is_game_reviewed(
    connection: &Connection,
    source: &str,
    game_id: i64,
    fingerprint: &str,
    engine_path: &str,
    depth: u32,
) -> Result<bool> {
    connection.query_row(
        "SELECT EXISTS(
           SELECT 1 FROM reviewed_games g
           JOIN review_runs r ON r.id = g.run_id
           WHERE g.source_database = ?1 AND g.game_id = ?2 AND g.game_fingerprint = ?3
             AND g.status = 'complete' AND r.engine_path = ?4
             AND r.budget_kind = 'depth' AND r.budget_value = ?5
             AND r.rules_version = ?6 AND r.score_perspective = ?7
         )",
        rusqlite::params![
            source,
            game_id,
            fingerprint,
            engine_path,
            depth,
            REVIEW_RULES_VERSION,
            SCORE_PERSPECTIVE
        ],
        |row| row.get(0),
    )
}

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ReviewGame {
    pub id: i64,
    pub fingerprint: String,
    pub fen: String,
    pub moves: Vec<String>,
    pub result: String,
}

#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ReviewProgress {
    pub job_id: String,
    pub done: u32,
    pub total: u32,
    pub current_game: Option<i64>,
    pub state: String,
    pub error: Option<String>,
}

#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ReviewedGameKey {
    pub game_id: i64,
    pub game_fingerprint: String,
}

fn list_reviewed_game_keys(
    connection: &Connection,
    source: &str,
    engine_path: &str,
    depth: u32,
) -> Result<Vec<ReviewedGameKey>> {
    let mut stmt = connection.prepare(
        "SELECT DISTINCT g.game_id, g.game_fingerprint
         FROM reviewed_games g
         JOIN review_runs r ON r.id = g.run_id
         WHERE g.source_database = ?1
           AND g.status = 'complete'
           AND r.engine_path = ?2
           AND r.budget_kind = 'depth'
           AND r.budget_value = ?3
           AND r.rules_version = ?4
           AND r.score_perspective = ?5",
    )?;
    let rows = stmt.query_map(
        rusqlite::params![
            source,
            engine_path,
            depth,
            REVIEW_RULES_VERSION,
            SCORE_PERSPECTIVE
        ],
        |row| {
            Ok(ReviewedGameKey {
                game_id: row.get(0)?,
                game_fingerprint: row.get(1)?,
            })
        },
    )?;
    let mut keys = Vec::new();
    for row in rows {
        keys.push(row?);
    }
    Ok(keys)
}

#[tauri::command]
#[specta::specta]
pub async fn get_reviewed_game_keys(
    source_database: String,
    stats_path: String,
    engine_path: String,
    depth: u32,
) -> std::result::Result<Vec<ReviewedGameKey>, String> {
    let stats_file = PathBuf::from(&stats_path);
    if !stats_file.exists() {
        return Ok(Vec::new());
    }
    let connection = open_stats_database(&stats_file).map_err(|e| e.to_string())?;
    list_reviewed_game_keys(&connection, &source_database, &engine_path, depth)
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn set_review_job_state(
    job_id: String,
    state_name: String,
    state: tauri::State<'_, AppState>,
) -> std::result::Result<(), String> {
    let value = match state_name.as_str() {
        "pause" => 1,
        "resume" => 0,
        "cancel" => 2,
        _ => return Err("Unknown review job action".into()),
    };
    let Some(job) = state.review_jobs.get(&job_id) else {
        return Err("Review job is not running".into());
    };
    job.store(value, Ordering::SeqCst);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn review_game_batch(
    job_id: String,
    engine_path: String,
    stats_path: String,
    source_database: String,
    games: Vec<ReviewGame>,
    depth: u32,
    state: tauri::State<'_, AppState>,
    app: tauri::AppHandle,
) -> std::result::Result<Vec<i64>, String> {
    use std::sync::Arc;
    let control = Arc::new(std::sync::atomic::AtomicU8::new(0));
    if state
        .review_jobs
        .insert(job_id.clone(), control.clone())
        .is_some()
    {
        return Err("Review job already exists".into());
    }
    let total = games.len() as u32;
    let result = async {
        let mut failed_ids = Vec::new();
        let mut connection =
            open_stats_database(Path::new(&stats_path)).map_err(|e| e.to_string())?;
        // Avoid creating empty `review_runs` rows when every game in the chunk is already reviewed.
        let mut needs_work = false;
        for game in &games {
            if !is_game_reviewed(
                &connection,
                &source_database,
                game.id,
                &game.fingerprint,
                &engine_path,
                depth,
            )
            .map_err(|e| e.to_string())?
            {
                needs_work = true;
                break;
            }
        }
        if !needs_work {
            let _ = app.emit(
                "advanced-stats-progress",
                ReviewProgress {
                    job_id: job_id.clone(),
                    done: total,
                    total,
                    current_game: None,
                    state: "complete".into(),
                    error: None,
                },
            );
            return Ok::<Vec<i64>, String>(Vec::new());
        }
        let engine_name = Path::new(&engine_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("UCI engine");
        connection
            .execute(
                "INSERT INTO review_runs(source_database,engine_path,engine_name,engine_options_json,budget_kind,budget_value,rules_version,score_perspective) VALUES (?1,?2,?3,'{}','depth',?4,?5,?6)",
                rusqlite::params![
                    source_database,
                    engine_path,
                    engine_name,
                    depth,
                    REVIEW_RULES_VERSION,
                    SCORE_PERSPECTIVE
                ],
            )
            .map_err(|e| e.to_string())?;
        let run_id = connection.last_insert_rowid();
        for (index, game) in games.iter().enumerate() {
            while control.load(Ordering::SeqCst) == 1 {
                tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            }
            if control.load(Ordering::SeqCst) == 2 {
                for pending in games.iter().skip(index) {
                    failed_ids.push(pending.id);
                    set_queue_status(
                        &connection,
                        &source_database,
                        pending.id,
                        &pending.fingerprint,
                        run_id,
                        "cancelled",
                        Some("Cancelled by user"),
                    )
                    .map_err(|e| e.to_string())?;
                }
                break;
            }
            if is_game_reviewed(
                &connection,
                &source_database,
                game.id,
                &game.fingerprint,
                &engine_path,
                depth,
            )
            .map_err(|e| e.to_string())?
            {
                let _ = app.emit(
                    "advanced-stats-progress",
                    ReviewProgress {
                        job_id: job_id.clone(),
                        done: index as u32 + 1,
                        total,
                        current_game: None,
                        state: "running".into(),
                        error: None,
                    },
                );
                continue;
            }
            set_queue_status(
                &connection,
                &source_database,
                game.id,
                &game.fingerprint,
                run_id,
                "running",
                None,
            )
            .map_err(|e| e.to_string())?;
            let event = ReviewProgress {
                job_id: job_id.clone(),
                done: index as u32,
                total,
                current_game: Some(game.id),
                state: "running".into(),
                error: None,
            };
            let _ = app.emit("advanced-stats-progress", event);
            match review_positions(
                engine_path.clone().into(),
                game.fen.clone(),
                game.moves.clone(),
                depth,
            )
            .await
            {
                Ok(reviewed) => match build_ply_reviews(&game.fen, &game.moves, reviewed) {
                    Ok(plies) => {
                        save_completed_game(
                            &mut connection,
                            &source_database,
                            game.id,
                            &game.fingerprint,
                            run_id,
                            &game.result,
                            &plies,
                        )
                        .map_err(|e| e.to_string())?;
                        set_queue_status(
                            &connection,
                            &source_database,
                            game.id,
                            &game.fingerprint,
                            run_id,
                            "complete",
                            None,
                        )
                        .map_err(|e| e.to_string())?;
                    }
                    Err(error) => {
                        failed_ids.push(game.id);
                        set_queue_status(
                            &connection,
                            &source_database,
                            game.id,
                            &game.fingerprint,
                            run_id,
                            "failed",
                            Some(&error),
                        )
                        .map_err(|e| e.to_string())?;
                    }
                },
                Err(error) => {
                    failed_ids.push(game.id);
                    set_queue_status(
                        &connection,
                        &source_database,
                        game.id,
                        &game.fingerprint,
                        run_id,
                        "failed",
                        Some(&error.to_string()),
                    )
                    .map_err(|e| e.to_string())?;
                }
            }
            let _ = app.emit(
                "advanced-stats-progress",
                ReviewProgress {
                    job_id: job_id.clone(),
                    done: index as u32 + 1,
                    total,
                    current_game: None,
                    state: "running".into(),
                    error: None,
                },
            );
        }
        let final_state = if control.load(Ordering::SeqCst) == 2 {
            "cancelled"
        } else {
            "complete"
        };
        let _ = app.emit(
            "advanced-stats-progress",
            ReviewProgress {
                job_id: job_id.clone(),
                done: total,
                total,
                current_game: None,
                state: final_state.into(),
                error: None,
            },
        );
        Ok::<Vec<i64>, String>(failed_ids)
    }
    .await;
    state.review_jobs.remove(&job_id);
    result
}

#[derive(Debug, Clone)]
pub struct PlyReview {
    pub ply: u32,
    pub fen: String,
    pub played_uci: Option<String>,
    pub eval_cp: Option<i32>,
    pub mate_in: Option<i32>,
    pub best_uci: Option<String>,
    pub pv_uci: Vec<String>,
    pub depth: u32,
    pub nodes: u64,
}

pub fn save_completed_game(
    connection: &mut Connection,
    source_database: &str,
    game_id: i64,
    fingerprint: &str,
    run_id: i64,
    result: &str,
    plies: &[PlyReview],
) -> Result<()> {
    let tx = connection.transaction()?;
    tx.execute(
        "INSERT OR REPLACE INTO reviewed_games(source_database, game_id, game_fingerprint, run_id, status, result)
         VALUES (?1, ?2, ?3, ?4, 'complete', ?5)",
        rusqlite::params![source_database, game_id, fingerprint, run_id, result],
    )?;
    tx.execute(
        "DELETE FROM reviewed_plies WHERE source_database=?1 AND game_id=?2 AND game_fingerprint=?3 AND run_id=?4",
        rusqlite::params![source_database, game_id, fingerprint, run_id],
    )?;
    {
        let mut insert = tx.prepare(
            "INSERT INTO reviewed_plies(source_database,game_id,game_fingerprint,run_id,ply,fen,played_uci,eval_cp,mate_in,best_uci,pv_uci,depth,nodes)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
        )?;
        for ply in plies {
            insert.execute(rusqlite::params![
                source_database,
                game_id,
                fingerprint,
                run_id,
                ply.ply,
                ply.fen,
                ply.played_uci,
                ply.eval_cp,
                ply.mate_in,
                ply.best_uci,
                ply.pv_uci.join(" "),
                ply.depth,
                i64::try_from(ply.nodes).unwrap_or(i64::MAX)
            ])?;
        }
    }
    tx.commit()
}

pub(crate) fn date_in_range(date: Option<&str>, start_date: Option<&str>, end_date: Option<&str>) -> bool {
    if start_date.is_none() && end_date.is_none() {
        return true;
    }
    let Some(day) = date.filter(|d| !d.is_empty()) else {
        return false;
    };
    if let Some(start) = start_date {
        if day < start {
            return false;
        }
    }
    if let Some(end) = end_date {
        if day > end {
            return false;
        }
    }
    true
}

pub(crate) fn time_control_matches(bucket: &str, filter: &str) -> bool {
    filter.is_empty() || filter == "all" || bucket == filter
}

fn summarize_game_dates(
    game_dates: &[GameDateResult],
    start_date: Option<&str>,
    end_date: Option<&str>,
    time_control_filter: &str,
) -> (
    DatabaseWdl,
    HashMap<i64, Option<String>>,
    HashMap<i64, &'static str>,
    BTreeMap<String, u32>,
    Option<String>,
    Option<String>,
    u32,
) {
    let mut wdl = DatabaseWdl::default();
    let mut date_by_id = HashMap::with_capacity(game_dates.len());
    let mut tc_by_id = HashMap::with_capacity(game_dates.len());
    let mut tc_counts: BTreeMap<String, u32> = BTreeMap::new();
    let mut earliest: Option<String> = None;
    let mut latest: Option<String> = None;
    let total_database_games = game_dates.len() as u32;

    for game in game_dates {
        if let Some(day) = game.date.as_deref().filter(|d| !d.is_empty()) {
            if earliest.as_deref().is_none_or(|e| day < e) {
                earliest = Some(day.to_string());
            }
            if latest.as_deref().is_none_or(|l| day > l) {
                latest = Some(day.to_string());
            }
        }
        let tc_bucket = classify_time_control(&game.site, &game.time_control);
        date_by_id.insert(game.id, game.date.clone());
        tc_by_id.insert(game.id, tc_bucket);
        if !date_in_range(game.date.as_deref(), start_date, end_date) {
            continue;
        }
        *tc_counts.entry(tc_bucket.to_string()).or_insert(0) += 1;
        if !time_control_matches(tc_bucket, time_control_filter) {
            continue;
        }
        wdl.total_games += 1;
        match game.result.as_str() {
            "1-0" => wdl.white_wins += 1,
            "1/2-1/2" => wdl.draws += 1,
            "0-1" => wdl.black_wins += 1,
            _ => wdl.unknown_results += 1,
        }
    }

    (
        wdl,
        date_by_id,
        tc_by_id,
        tc_counts,
        earliest,
        latest,
        total_database_games,
    )
}

fn empty_summary(
    source_database: String,
    stats_path: String,
    database_wdl: DatabaseWdl,
    total_database_games: u32,
    earliest_game_date: Option<String>,
    latest_game_date: Option<String>,
    start_date: Option<String>,
    end_date: Option<String>,
    time_control_filter: String,
    time_control_counts: BTreeMap<String, u32>,
    engine_path: Option<String>,
    depth: Option<u32>,
) -> AdvancedStatsSummary {
    let agg = aggregate_reviewed_games(&[]);
    AdvancedStatsSummary {
        source_database,
        stats_path,
        rules_version: REVIEW_RULES_VERSION,
        metrics_rules_version: METRICS_RULES_VERSION,
        score_perspective: SCORE_PERSPECTIVE.to_string(),
        engine_path,
        budget_kind: depth.map(|_| "depth".to_string()),
        budget_value: depth,
        start_date,
        end_date,
        earliest_game_date,
        latest_game_date,
        time_control_filter,
        time_control_counts,
        detected_player: None,
        player_avg_elo: None,
        total_database_games,
        total_analyzed_games: 0,
        remaining_games: database_wdl.total_games,
        database_wdl,
        analyzed_games: 0,
        stale_games: 0,
        failed_games: 0,
        total_plies: agg.total_plies,
        evaluated_moves: agg.evaluated_moves,
        last_reviewed_at: None,
        overall: agg.overall,
        phases: agg.phases,
        daily_trend: agg.daily_trend,
        game_trend: agg.game_trend,
    }
}

pub(crate) struct LatestGameRow {
    pub(crate) game_id: i64,
    pub(crate) game_fingerprint: String,
    pub(crate) run_id: i64,
    pub(crate) result: String,
    pub(crate) reviewed_at: String,
    pub(crate) engine_path: String,
    pub(crate) budget_kind: String,
    pub(crate) budget_value: u32,
}

pub fn build_summary_from_db(
    connection: &Connection,
    source_database: &str,
    stats_path: &str,
    game_dates: &[GameDateResult],
    engine_path_filter: Option<&str>,
    depth_filter: Option<u32>,
    start_date: Option<&str>,
    end_date: Option<&str>,
    time_control_filter: &str,
) -> Result<AdvancedStatsSummary> {
    let (
        database_wdl,
        date_by_id,
        tc_by_id,
        time_control_counts,
        earliest_game_date,
        latest_game_date,
        total_database_games,
    ) = summarize_game_dates(game_dates, start_date, end_date, time_control_filter);
    let (detected_player, player_color_by_id) = detect_primary_player(game_dates);
    let player_avg_elo = if detected_player.is_some() {
        let mut sum = 0u64;
        let mut count = 0u64;
        for g in game_dates {
            let tc = tc_by_id.get(&g.id).copied().unwrap_or("unknown");
            if !date_in_range(g.date.as_deref(), start_date, end_date)
                || !time_control_matches(tc, time_control_filter)
            {
                continue;
            }
            let rating = match player_color_by_id.get(&g.id) {
                Some(shakmaty::Color::White) => g.white_rating,
                Some(shakmaty::Color::Black) => g.black_rating,
                None => None,
            };
            if let Some(r) = rating.filter(|&r| r > 0) {
                sum += r as u64;
                count += 1;
            }
        }
        (count > 0).then(|| (sum as f64 / count as f64).round() as u32)
    } else {
        None
    };
    let mut latest_all_by_game: HashMap<i64, LatestGameRow> = HashMap::new();
    let mut all_complete_game_ids: HashSet<i64> = HashSet::new();

    {
        let mut stmt = connection.prepare(
            "SELECT g.game_id, g.game_fingerprint, g.run_id, g.result, g.reviewed_at,
                    r.engine_path, r.budget_kind, r.budget_value, r.rules_version, r.score_perspective
             FROM reviewed_games g
             JOIN review_runs r ON r.id = g.run_id
             WHERE g.source_database = ?1 AND g.status = 'complete'
             ORDER BY g.game_id ASC, g.run_id DESC",
        )?;
        let rows = stmt.query_map([source_database], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, i64>(7)?,
                row.get::<_, i64>(8)?,
                row.get::<_, String>(9)?,
            ))
        })?;
        for row in rows {
            let (
                game_id,
                game_fingerprint,
                run_id,
                result,
                reviewed_at,
                engine_path,
                budget_kind,
                budget_value,
                rules_version,
                score_perspective,
            ) = row?;
            all_complete_game_ids.insert(game_id);
            if latest_all_by_game.contains_key(&game_id) {
                continue;
            }
            if rules_version != REVIEW_RULES_VERSION || score_perspective != SCORE_PERSPECTIVE {
                continue;
            }
            if let Some(expected_engine) = engine_path_filter {
                if engine_path != expected_engine {
                    continue;
                }
            }
            if let Some(expected_depth) = depth_filter {
                if budget_kind != "depth" || budget_value != expected_depth as i64 {
                    continue;
                }
            }
            latest_all_by_game.insert(
                game_id,
                LatestGameRow {
                    game_id,
                    game_fingerprint,
                    run_id,
                    result,
                    reviewed_at,
                    engine_path,
                    budget_kind,
                    budget_value: budget_value.max(0) as u32,
                },
            );
        }
    }

    let total_analyzed_games = latest_all_by_game.len() as u32;
    let stale_games = all_complete_game_ids
        .iter()
        .filter(|game_id| !latest_all_by_game.contains_key(game_id))
        .count() as u32;

    let mut failed_game_ids: HashSet<i64> = HashSet::new();
    {
        let mut seen_queue_game: HashSet<i64> = HashSet::new();
        let mut stmt = connection.prepare(
            "SELECT game_id, status FROM review_queue
             WHERE source_database = ?1
             ORDER BY game_id ASC, run_id DESC, updated_at DESC",
        )?;
        let rows = stmt.query_map([source_database], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (game_id, status) = row?;
            if seen_queue_game.insert(game_id)
                && status == "failed"
                && !latest_all_by_game.contains_key(&game_id)
            {
                failed_game_ids.insert(game_id);
            }
        }
    }
    let failed_games = failed_game_ids.len() as u32;

    // Filter reviewed games to the selected date window and time control.
    let mut game_ids: Vec<i64> = latest_all_by_game
        .keys()
        .copied()
        .filter(|id| {
            let game_date = date_by_id.get(id).and_then(|d| d.as_deref());
            let tc = tc_by_id.get(id).copied().unwrap_or("unknown");
            date_in_range(game_date, start_date, end_date)
                && time_control_matches(tc, time_control_filter)
        })
        .collect();
    game_ids.sort_unstable();

    let analyzed_games = game_ids.len() as u32;
    let mut selected_keys: HashMap<(i64, String, i64), usize> = HashMap::new();
    let mut game_records: Vec<GameEvalRecord> = Vec::with_capacity(game_ids.len());
    let mut last_reviewed_at: Option<String> = None;
    let mut observed_engine: Option<String> = engine_path_filter.map(|s| s.to_string());
    let mut observed_budget_kind: Option<String> = depth_filter.map(|_| "depth".to_string());
    let mut observed_budget_value: Option<u32> = depth_filter;

    for game_id in game_ids {
        let info = &latest_all_by_game[&game_id];
        if last_reviewed_at
            .as_ref()
            .is_none_or(|current| info.reviewed_at > *current)
        {
            last_reviewed_at = Some(info.reviewed_at.clone());
        }
        if observed_engine.is_none() {
            observed_engine = Some(info.engine_path.clone());
        }
        if observed_budget_kind.is_none() {
            observed_budget_kind = Some(info.budget_kind.clone());
        }
        if observed_budget_value.is_none() {
            observed_budget_value = Some(info.budget_value);
        }
        let idx = game_records.len();
        selected_keys.insert(
            (info.game_id, info.game_fingerprint.clone(), info.run_id),
            idx,
        );
        game_records.push(GameEvalRecord {
            game_id: info.game_id,
            result: info.result.clone(),
            reviewed_at: info.reviewed_at.clone(),
            game_date: date_by_id.get(&game_id).cloned().flatten(),
            plies: Vec::new(),
        });
    }

    if !selected_keys.is_empty() {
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
            let (game_id, fingerprint, run_id, ply, fen, eval_cp, mate_in) = row?;
            if let Some(&idx) = selected_keys.get(&(game_id, fingerprint, run_id)) {
                game_records[idx].plies.push(PlyEvalRecord {
                    ply,
                    fen,
                    eval_cp,
                    mate_in,
                });
            }
        }
    }

    let agg = aggregate_reviewed_games(&game_records);
    let remaining_games = database_wdl.total_games.saturating_sub(analyzed_games);

    Ok(AdvancedStatsSummary {
        source_database: source_database.to_string(),
        stats_path: stats_path.to_string(),
        rules_version: REVIEW_RULES_VERSION,
        metrics_rules_version: METRICS_RULES_VERSION,
        score_perspective: SCORE_PERSPECTIVE.to_string(),
        engine_path: observed_engine,
        budget_kind: observed_budget_kind,
        budget_value: observed_budget_value,
        start_date: start_date.map(|s| s.to_string()),
        end_date: end_date.map(|s| s.to_string()),
        earliest_game_date,
        latest_game_date,
        time_control_filter: time_control_filter.to_string(),
        time_control_counts,
        detected_player,
        player_avg_elo,
        total_database_games,
        total_analyzed_games,
        database_wdl,
        analyzed_games,
        stale_games,
        failed_games,
        remaining_games,
        total_plies: agg.total_plies,
        evaluated_moves: agg.evaluated_moves,
        last_reviewed_at,
        overall: agg.overall,
        phases: agg.phases,
        daily_trend: agg.daily_trend,
        game_trend: agg.game_trend,
    })
}

pub(crate) fn collect_latest_reviewed_games(
    connection: &Connection,
    source_database: &str,
    engine_path_filter: Option<&str>,
    depth_filter: Option<u32>,
) -> Result<HashMap<i64, LatestGameRow>> {
    let mut latest: HashMap<i64, LatestGameRow> = HashMap::new();
    let mut stmt = connection.prepare(
        "SELECT g.game_id, g.game_fingerprint, g.run_id, g.result, g.reviewed_at,
                r.engine_path, r.budget_kind, r.budget_value, r.rules_version, r.score_perspective
         FROM reviewed_games g
         JOIN review_runs r ON r.id = g.run_id
         WHERE g.source_database = ?1 AND g.status = 'complete'
         ORDER BY g.game_id ASC, g.run_id DESC",
    )?;
    let rows = stmt.query_map([source_database], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, String>(6)?,
            row.get::<_, i64>(7)?,
            row.get::<_, i64>(8)?,
            row.get::<_, String>(9)?,
        ))
    })?;
    for row in rows {
        let (
            game_id,
            game_fingerprint,
            run_id,
            result,
            reviewed_at,
            engine_path,
            budget_kind,
            budget_value,
            rules_version,
            score_perspective,
        ) = row?;
        if latest.contains_key(&game_id) {
            continue;
        }
        if rules_version != REVIEW_RULES_VERSION || score_perspective != SCORE_PERSPECTIVE {
            continue;
        }
        if let Some(expected_engine) = engine_path_filter {
            if engine_path != expected_engine {
                continue;
            }
        }
        if let Some(expected_depth) = depth_filter {
            if budget_kind != "depth" || budget_value != expected_depth as i64 {
                continue;
            }
        }
        latest.insert(
            game_id,
            LatestGameRow {
                game_id,
                game_fingerprint,
                run_id,
                result,
                reviewed_at,
                engine_path,
                budget_kind,
                budget_value: budget_value.max(0) as u32,
            },
        );
    }
    Ok(latest)
}

pub fn compute_missing_tactics_in_db(
    connection: &mut Connection,
    source_database: &str,
    engine_path_filter: Option<&str>,
    depth_filter: Option<u32>,
) -> Result<u32> {
    let latest = collect_latest_reviewed_games(
        connection,
        source_database,
        engine_path_filter,
        depth_filter,
    )?;
    if latest.is_empty() {
        return Ok(0);
    }

    let mut already_done: HashSet<(i64, String, i64)> = HashSet::new();
    {
        let mut stmt = connection.prepare(
            "SELECT game_id, game_fingerprint, run_id
             FROM tactics_analyzed_games
             WHERE source_database = ?1 AND rules_version = ?2",
        )?;
        let rows = stmt.query_map(
            rusqlite::params![source_database, TACTICS_RULES_VERSION],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, i64>(2)?)),
        )?;
        for row in rows {
            already_done.insert(row?);
        }
    }

    let mut pending_keys: HashMap<(i64, String, i64), Vec<TacticsPlyInput>> = HashMap::new();
    for info in latest.values() {
        let key = (info.game_id, info.game_fingerprint.clone(), info.run_id);
        if !already_done.contains(&key) {
            pending_keys.insert(key, Vec::new());
        }
    }
    if pending_keys.is_empty() {
        return Ok(0);
    }

    {
        let mut stmt = connection.prepare(
            "SELECT game_id, game_fingerprint, run_id, ply, fen, played_uci, best_uci, pv_uci, eval_cp, mate_in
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
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, Option<i32>>(8)?,
                row.get::<_, Option<i32>>(9)?,
            ))
        })?;
        for row in rows {
            let (game_id, fp, run_id, ply, fen, played_uci, best_uci, pv_uci, eval_cp, mate_in) =
                row?;
            if let Some(plies) = pending_keys.get_mut(&(game_id, fp, run_id)) {
                plies.push(TacticsPlyInput {
                    ply,
                    fen,
                    played_uci,
                    best_uci,
                    pv_uci: pv_uci.filter(|s| !s.is_empty()),
                    eval_cp,
                    mate_in,
                });
            }
        }
    }

    let computed_games = pending_keys.len() as u32;
    let tx = connection.transaction()?;
    {
        let mut del_events = tx.prepare(
            "DELETE FROM tactics_events
             WHERE source_database = ?1 AND game_id = ?2 AND game_fingerprint = ?3
               AND run_id = ?4 AND rules_version = ?5",
        )?;
        let mut ins_event = tx.prepare(
            "INSERT OR REPLACE INTO tactics_events(
                source_database, game_id, game_fingerprint, run_id, ply, rules_version,
                mover, motif, outcome, cp_swing, uci
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        )?;
        let mut ins_done = tx.prepare(
            "INSERT OR REPLACE INTO tactics_analyzed_games(
                source_database, game_id, game_fingerprint, run_id, rules_version
             ) VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        for ((game_id, fp, run_id), plies) in pending_keys {
            del_events.execute(rusqlite::params![
                source_database,
                game_id,
                fp,
                run_id,
                TACTICS_RULES_VERSION
            ])?;
            let events = analyze_game_tactics(&plies);
            for ev in events {
                let mover_str = if ev.mover == shakmaty::Color::White {
                    "white"
                } else {
                    "black"
                };
                ins_event.execute(rusqlite::params![
                    source_database,
                    game_id,
                    fp,
                    run_id,
                    ev.ply,
                    TACTICS_RULES_VERSION,
                    mover_str,
                    ev.motif.as_str(),
                    ev.outcome.as_str(),
                    ev.cp_swing,
                    ev.uci
                ])?;
            }
            ins_done.execute(rusqlite::params![
                source_database,
                game_id,
                fp,
                run_id,
                TACTICS_RULES_VERSION
            ])?;
        }
    }
    tx.commit()?;
    Ok(computed_games)
}

pub fn build_tactics_summary_from_db(
    connection: &Connection,
    source_database: &str,
    stats_path: &str,
    game_dates: &[GameDateResult],
    engine_path_filter: Option<&str>,
    depth_filter: Option<u32>,
    start_date: Option<&str>,
    end_date: Option<&str>,
    time_control_filter: &str,
) -> Result<TacticsSummary> {
    let (_, date_by_id, tc_by_id, _, _, _, _) =
        summarize_game_dates(game_dates, start_date, end_date, time_control_filter);
    let latest = collect_latest_reviewed_games(
        connection,
        source_database,
        engine_path_filter,
        depth_filter,
    )?;

    let mut done_keys: HashSet<(i64, String, i64)> = HashSet::new();
    {
        let mut stmt = connection.prepare(
            "SELECT game_id, game_fingerprint, run_id
             FROM tactics_analyzed_games
             WHERE source_database = ?1 AND rules_version = ?2",
        )?;
        let rows = stmt.query_map(
            rusqlite::params![source_database, TACTICS_RULES_VERSION],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, i64>(2)?)),
        )?;
        for row in rows {
            done_keys.insert(row?);
        }
    }

    let mut matching_all_reviewed = 0u32;
    let mut matching_analyzed = 0u32;
    let mut selected_keys: HashSet<(i64, String, i64)> = HashSet::new();
    for info in latest.values() {
        let key = (info.game_id, info.game_fingerprint.clone(), info.run_id);
        matching_all_reviewed += 1;
        if done_keys.contains(&key) {
            matching_analyzed += 1;
            let game_date = date_by_id.get(&info.game_id).and_then(|d| d.as_deref());
            let tc = tc_by_id.get(&info.game_id).copied().unwrap_or("unknown");
            if date_in_range(game_date, start_date, end_date)
                && time_control_matches(tc, time_control_filter)
            {
                selected_keys.insert(key);
            }
        }
    }

    let mut grouped_counts: Vec<(String, String, String, u32)> = Vec::new();
    if !selected_keys.is_empty() {
        let mut stmt = connection.prepare(
            "SELECT game_id, game_fingerprint, run_id, mover, motif, outcome, COUNT(*)
             FROM tactics_events
             WHERE source_database = ?1 AND rules_version = ?2
             GROUP BY game_id, game_fingerprint, run_id, mover, motif, outcome",
        )?;
        let rows = stmt.query_map(
            rusqlite::params![source_database, TACTICS_RULES_VERSION],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, i64>(6)?,
                ))
            },
        )?;
        for row in rows {
            let (game_id, fp, run_id, mover, motif, outcome, count) = row?;
            if selected_keys.contains(&(game_id, fp, run_id)) {
                grouped_counts.push((mover, motif, outcome, count.max(0) as u32));
            }
        }
    }

    let (motifs, total_found, total_missed, total_allowed, overall_conversion_pct) =
        aggregate_tactic_counts(&grouped_counts);

    Ok(TacticsSummary {
        source_database: source_database.to_string(),
        stats_path: stats_path.to_string(),
        tactics_rules_version: TACTICS_RULES_VERSION,
        start_date: start_date.map(|s| s.to_string()),
        end_date: end_date.map(|s| s.to_string()),
        analyzed_games: matching_analyzed,
        total_reviewed_games: matching_all_reviewed,
        pending_games: matching_all_reviewed.saturating_sub(matching_analyzed),
        total_found,
        total_missed,
        total_allowed,
        overall_conversion_pct,
        motifs,
    })
}

fn empty_tactics_summary(
    source_database: String,
    stats_path: String,
    start_date: Option<String>,
    end_date: Option<String>,
) -> TacticsSummary {
    let (motifs, total_found, total_missed, total_allowed, overall_conversion_pct) =
        aggregate_tactic_counts(&[]);
    TacticsSummary {
        source_database,
        stats_path,
        tactics_rules_version: TACTICS_RULES_VERSION,
        start_date,
        end_date,
        analyzed_games: 0,
        total_reviewed_games: 0,
        pending_games: 0,
        total_found,
        total_missed,
        total_allowed,
        overall_conversion_pct,
        motifs,
    }
}

#[tauri::command]
#[specta::specta]
pub async fn get_tactics_summary(
    source_database: String,
    stats_path: String,
    engine_path: Option<String>,
    depth: Option<u32>,
    start_date: Option<String>,
    end_date: Option<String>,
    time_control: Option<String>,
    state: tauri::State<'_, AppState>,
) -> std::result::Result<TacticsSummary, String> {
    let start = start_date.filter(|s| !s.is_empty());
    let end = end_date.filter(|s| !s.is_empty());
    let tc = time_control.unwrap_or_else(|| "all".to_string());
    let stats_file = PathBuf::from(&stats_path);
    if !stats_file.exists() {
        return Ok(empty_tactics_summary(source_database, stats_path, start, end));
    }
    let game_dates =
        get_database_game_dates(&state, Path::new(&source_database)).map_err(|e| e.to_string())?;
    let connection = open_stats_database(&stats_file).map_err(|e| e.to_string())?;
    build_tactics_summary_from_db(
        &connection,
        &source_database,
        &stats_path,
        &game_dates,
        engine_path.as_deref(),
        depth,
        start.as_deref(),
        end.as_deref(),
        &tc,
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn compute_tactics_stats(
    source_database: String,
    stats_path: String,
    engine_path: Option<String>,
    depth: Option<u32>,
    start_date: Option<String>,
    end_date: Option<String>,
    time_control: Option<String>,
    state: tauri::State<'_, AppState>,
) -> std::result::Result<TacticsSummary, String> {
    let start = start_date.filter(|s| !s.is_empty());
    let end = end_date.filter(|s| !s.is_empty());
    let tc = time_control.unwrap_or_else(|| "all".to_string());
    let stats_file = PathBuf::from(&stats_path);
    if !stats_file.exists() {
        return Ok(empty_tactics_summary(source_database, stats_path, start, end));
    }
    let game_dates =
        get_database_game_dates(&state, Path::new(&source_database)).map_err(|e| e.to_string())?;
    let source_clone = source_database.clone();
    let stats_clone = stats_path.clone();
    let engine_clone = engine_path.clone();
    let start_clone = start.clone();
    let end_clone = end.clone();
    let tc_clone = tc.clone();
    tokio::task::spawn_blocking(move || {
        let mut connection = open_stats_database(&stats_file).map_err(|e| e.to_string())?;
        compute_missing_tactics_in_db(
            &mut connection,
            &source_clone,
            engine_clone.as_deref(),
            depth,
        )
        .map_err(|e| e.to_string())?;
        build_tactics_summary_from_db(
            &connection,
            &source_clone,
            &stats_clone,
            &game_dates,
            engine_clone.as_deref(),
            depth,
            start_clone.as_deref(),
            end_clone.as_deref(),
            &tc_clone,
        )
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

pub fn compute_missing_insights_in_db(
    connection: &mut Connection,
    source_database: &str,
    engine_path_filter: Option<&str>,
    depth_filter: Option<u32>,
) -> Result<u32> {
    let latest = collect_latest_reviewed_games(
        connection,
        source_database,
        engine_path_filter,
        depth_filter,
    )?;
    if latest.is_empty() {
        return Ok(0);
    }

    let mut already_done: HashSet<(i64, String, i64)> = HashSet::new();
    {
        let mut stmt = connection.prepare(
            "SELECT game_id, game_fingerprint, run_id
             FROM game_insights
             WHERE source_database = ?1 AND rules_version = ?2",
        )?;
        let rows = stmt.query_map(
            rusqlite::params![source_database, INSIGHTS_RULES_VERSION],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, i64>(2)?)),
        )?;
        for row in rows {
            already_done.insert(row?);
        }
    }

    let mut pending: HashMap<(i64, String, i64), (String, Vec<InsightsPlyInput>)> = HashMap::new();
    for info in latest.values() {
        let key = (info.game_id, info.game_fingerprint.clone(), info.run_id);
        if !already_done.contains(&key) {
            pending.insert(key, (info.result.clone(), Vec::new()));
        }
    }
    if pending.is_empty() {
        return Ok(0);
    }

    {
        let mut stmt = connection.prepare(
            "SELECT game_id, game_fingerprint, run_id, ply, fen, played_uci, best_uci, pv_uci, eval_cp, mate_in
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
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, Option<i32>>(8)?,
                row.get::<_, Option<i32>>(9)?,
            ))
        })?;
        for row in rows {
            let (game_id, fp, run_id, ply, fen, played_uci, best_uci, pv_uci, eval_cp, mate_in) =
                row?;
            if let Some((_, plies)) = pending.get_mut(&(game_id, fp, run_id)) {
                plies.push(InsightsPlyInput {
                    ply,
                    fen,
                    played_uci,
                    best_uci,
                    pv_uci,
                    eval_cp,
                    mate_in,
                });
            }
        }
    }

    let computed_games = pending.len() as u32;
    let tx = connection.transaction()?;
    {
        let mut ins_game = tx.prepare(
            "INSERT OR REPLACE INTO game_insights(
                source_database, game_id, game_fingerprint, run_id, rules_version, payload_json
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        let mut del_brill = tx.prepare(
            "DELETE FROM brilliant_candidates
             WHERE source_database = ?1 AND game_id = ?2 AND game_fingerprint = ?3
               AND run_id = ?4 AND rules_version = ?5",
        )?;
        let mut ins_brill = tx.prepare(
            "INSERT OR REPLACE INTO brilliant_candidates(
                source_database, game_id, game_fingerprint, run_id, ply, rules_version,
                mover, fen, move_uci, pv_uci, eval_before_cp, eval_after_cp, sacrifice_value, result
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        )?;
        for ((game_id, fp, run_id), (result, plies)) in pending {
            let (insights, brilliants) = compute_game_insights(&result, &plies);
            let payload_json = serde_json::to_string(&insights).unwrap_or_default();
            ins_game.execute(rusqlite::params![
                source_database,
                game_id,
                fp,
                run_id,
                INSIGHTS_RULES_VERSION,
                payload_json
            ])?;
            del_brill.execute(rusqlite::params![
                source_database,
                game_id,
                fp,
                run_id,
                INSIGHTS_RULES_VERSION
            ])?;
            for b in brilliants {
                let mover_str = if b.mover == shakmaty::Color::White {
                    "white"
                } else {
                    "black"
                };
                ins_brill.execute(rusqlite::params![
                    source_database,
                    game_id,
                    fp,
                    run_id,
                    b.ply,
                    INSIGHTS_RULES_VERSION,
                    mover_str,
                    b.fen,
                    b.move_uci,
                    b.pv_uci,
                    b.eval_before_cp,
                    b.eval_after_cp,
                    b.sacrifice_value,
                    b.result
                ])?;
            }
        }
    }
    tx.commit()?;
    Ok(computed_games)
}

/// Detect the primary player in a personal database (appearing in >= 60% of games,
/// case-insensitive) and map each game ID to the color that player had.
pub(crate) fn detect_primary_player(
    game_dates: &[GameDateResult],
) -> (Option<String>, HashMap<i64, shakmaty::Color>) {
    if game_dates.is_empty() {
        return (None, HashMap::new());
    }
    let mut counts: HashMap<String, (usize, String)> = HashMap::new();
    for g in game_dates {
        let w = g.white.trim();
        let b = g.black.trim();
        let w_key = w.to_lowercase();
        let b_key = b.to_lowercase();
        if !w_key.is_empty() {
            let entry = counts
                .entry(w_key.clone())
                .or_insert_with(|| (0, w.to_string()));
            entry.0 += 1;
        }
        if !b_key.is_empty() && b_key != w_key {
            let entry = counts
                .entry(b_key)
                .or_insert_with(|| (0, b.to_string()));
            entry.0 += 1;
        }
    }
    let Some((best_key, (best_count, display_name))) = counts
        .into_iter()
        .max_by_key(|(_, (count, _))| *count)
    else {
        return (None, HashMap::new());
    };
    if best_count * 5 < game_dates.len() * 3 {
        return (None, HashMap::new());
    }
    let mut colors = HashMap::with_capacity(best_count);
    for g in game_dates {
        let w_match = g.white.trim().eq_ignore_ascii_case(&best_key);
        let b_match = g.black.trim().eq_ignore_ascii_case(&best_key);
        if w_match && !b_match {
            colors.insert(g.id, shakmaty::Color::White);
        } else if b_match && !w_match {
            colors.insert(g.id, shakmaty::Color::Black);
        }
    }
    (Some(display_name), colors)
}

pub fn build_insights_summary_from_db(
    connection: &Connection,
    source_database: &str,
    stats_path: &str,
    game_dates: &[GameDateResult],
    engine_path_filter: Option<&str>,
    depth_filter: Option<u32>,
    start_date: Option<&str>,
    end_date: Option<&str>,
    time_control_filter: &str,
    structure_filter: &str,
    sacrifice_filter: &str,
) -> Result<InsightsSummary> {
    let (_, date_by_id, tc_by_id, _, _, _, _) =
        summarize_game_dates(game_dates, start_date, end_date, time_control_filter);
    let (detected_player, player_color_by_id) = detect_primary_player(game_dates);
    let latest = collect_latest_reviewed_games(
        connection,
        source_database,
        engine_path_filter,
        depth_filter,
    )?;

    let mut cached_by_key: HashMap<(i64, String, i64), ComputedGameInsights> = HashMap::new();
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
            if let Ok(parsed) = serde_json::from_str::<ComputedGameInsights>(&payload) {
                cached_by_key.insert((gid, fp, rid), parsed);
            }
        }
    }

    let mut total_reviewed_games = 0u32;
    let mut analyzed_games = 0u32;
    let mut selected_keys: HashSet<(i64, String, i64)> = HashSet::new();
    let mut filtered_games: Vec<(i64, ComputedGameInsights)> = Vec::new();
    for info in latest.values() {
        let key = (info.game_id, info.game_fingerprint.clone(), info.run_id);
        total_reviewed_games += 1;
        if let Some(ins) = cached_by_key.get(&key) {
            analyzed_games += 1;
            let game_date = date_by_id.get(&info.game_id).and_then(|d| d.as_deref());
            let tc = tc_by_id.get(&info.game_id).copied().unwrap_or("unknown");
            if date_in_range(game_date, start_date, end_date)
                && time_control_matches(tc, time_control_filter)
            {
                selected_keys.insert(key);
                filtered_games.push((info.game_id, ins.clone()));
            }
        }
    }

    let mut brilliants = Vec::new();
    if !selected_keys.is_empty() {
        let mut stmt = connection.prepare(
            "SELECT game_id, game_fingerprint, run_id, ply, mover, fen, move_uci, pv_uci,
                    eval_before_cp, eval_after_cp, sacrifice_value, result
             FROM brilliant_candidates
             WHERE source_database = ?1 AND rules_version = ?2",
        )?;
        let rows = stmt.query_map(
            rusqlite::params![source_database, INSIGHTS_RULES_VERSION],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, u32>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, i32>(8)?,
                    row.get::<_, i32>(9)?,
                    row.get::<_, i32>(10)?,
                    row.get::<_, String>(11)?,
                ))
            },
        )?;
        for row in rows {
            let (gid, fp, rid, ply, mover, fen, move_uci, pv_uci, eb, ea, sac, result) = row?;
            if selected_keys.contains(&(gid, fp, rid)) {
                let sacrifice_type = classify_sacrifice_type(&fen, &move_uci);
                brilliants.push(BrilliantMoveItem {
                    game_id: gid,
                    ply,
                    mover,
                    fen,
                    move_uci,
                    pv_uci,
                    eval_before_cp: eb,
                    eval_after_cp: ea,
                    sacrifice_value: sac,
                    sacrifice_type,
                    result,
                    game_date: date_by_id.get(&gid).cloned().flatten(),
                });
            }
        }
    }

    Ok(aggregate_insights(
        &filtered_games,
        brilliants,
        structure_filter,
        sacrifice_filter,
        source_database.to_string(),
        stats_path.to_string(),
        start_date.map(|s| s.to_string()),
        end_date.map(|s| s.to_string()),
        analyzed_games,
        total_reviewed_games,
        detected_player,
        &player_color_by_id,
    ))
}

#[tauri::command]
#[specta::specta]
pub async fn get_insights_summary(
    source_database: String,
    stats_path: String,
    engine_path: Option<String>,
    depth: Option<u32>,
    start_date: Option<String>,
    end_date: Option<String>,
    time_control: Option<String>,
    structure_filter: Option<String>,
    sacrifice_filter: Option<String>,
    state: tauri::State<'_, AppState>,
) -> std::result::Result<InsightsSummary, String> {
    let start = start_date.filter(|s| !s.is_empty());
    let end = end_date.filter(|s| !s.is_empty());
    let tc = time_control.unwrap_or_else(|| "all".to_string());
    let sf = structure_filter.unwrap_or_else(|| "all".to_string());
    let brf = sacrifice_filter.unwrap_or_else(|| "all".to_string());
    let stats_file = PathBuf::from(&stats_path);
    if !stats_file.exists() {
        let empty_colors = HashMap::new();
        return Ok(aggregate_insights(
            &[],
            Vec::new(),
            &sf,
            &brf,
            source_database,
            stats_path,
            start,
            end,
            0,
            0,
            None,
            &empty_colors,
        ));
    }
    let game_dates =
        get_database_game_dates(&state, Path::new(&source_database)).map_err(|e| e.to_string())?;
    let connection = open_stats_database(&stats_file).map_err(|e| e.to_string())?;
    build_insights_summary_from_db(
        &connection,
        &source_database,
        &stats_path,
        &game_dates,
        engine_path.as_deref(),
        depth,
        start.as_deref(),
        end.as_deref(),
        &tc,
        &sf,
        &brf,
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn compute_insights_stats(
    source_database: String,
    stats_path: String,
    engine_path: Option<String>,
    depth: Option<u32>,
    start_date: Option<String>,
    end_date: Option<String>,
    time_control: Option<String>,
    structure_filter: Option<String>,
    sacrifice_filter: Option<String>,
    state: tauri::State<'_, AppState>,
) -> std::result::Result<InsightsSummary, String> {
    let start = start_date.filter(|s| !s.is_empty());
    let end = end_date.filter(|s| !s.is_empty());
    let tc = time_control.unwrap_or_else(|| "all".to_string());
    let sf = structure_filter.unwrap_or_else(|| "all".to_string());
    let brf = sacrifice_filter.unwrap_or_else(|| "all".to_string());
    let stats_file = PathBuf::from(&stats_path);
    if !stats_file.exists() {
        let empty_colors = HashMap::new();
        return Ok(aggregate_insights(
            &[],
            Vec::new(),
            &sf,
            &brf,
            source_database,
            stats_path,
            start,
            end,
            0,
            0,
            None,
            &empty_colors,
        ));
    }
    let game_dates =
        get_database_game_dates(&state, Path::new(&source_database)).map_err(|e| e.to_string())?;
    let source_clone = source_database.clone();
    let stats_clone = stats_path.clone();
    let engine_clone = engine_path.clone();
    let start_clone = start.clone();
    let end_clone = end.clone();
    let tc_clone = tc.clone();
    let sf_clone = sf.clone();
    let brf_clone = brf.clone();
    tokio::task::spawn_blocking(move || {
        let mut connection = open_stats_database(&stats_file).map_err(|e| e.to_string())?;
        compute_missing_insights_in_db(
            &mut connection,
            &source_clone,
            engine_clone.as_deref(),
            depth,
        )
        .map_err(|e| e.to_string())?;
        build_insights_summary_from_db(
            &connection,
            &source_clone,
            &stats_clone,
            &game_dates,
            engine_clone.as_deref(),
            depth,
            start_clone.as_deref(),
            end_clone.as_deref(),
            &tc_clone,
            &sf_clone,
            &brf_clone,
        )
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
#[specta::specta]
pub async fn get_advanced_stats_summary(
    source_database: String,
    stats_path: String,
    engine_path: Option<String>,
    depth: Option<u32>,
    start_date: Option<String>,
    end_date: Option<String>,
    time_control: Option<String>,
    state: tauri::State<'_, AppState>,
) -> std::result::Result<AdvancedStatsSummary, String> {
    let start = start_date.filter(|s| !s.is_empty());
    let end = end_date.filter(|s| !s.is_empty());
    let tc = time_control.unwrap_or_else(|| "all".to_string());
    let game_dates =
        get_database_game_dates(&state, Path::new(&source_database)).map_err(|e| e.to_string())?;

    let stats_file = PathBuf::from(&stats_path);
    if !stats_file.exists() {
        let (database_wdl, _, _, time_control_counts, earliest, latest, total_database_games) =
            summarize_game_dates(&game_dates, start.as_deref(), end.as_deref(), &tc);
        return Ok(empty_summary(
            source_database,
            stats_path,
            database_wdl,
            total_database_games,
            earliest,
            latest,
            start,
            end,
            tc,
            time_control_counts,
            engine_path,
            depth.or(Some(DEFAULT_REVIEW_DEPTH)),
        ));
    }

    let connection = open_stats_database(&stats_file).map_err(|e| e.to_string())?;
    build_summary_from_db(
        &connection,
        &source_database,
        &stats_path,
        &game_dates,
        engine_path.as_deref(),
        depth,
        start.as_deref(),
        end.as_deref(),
        &tc,
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn review_positions_runs_against_stockfish_when_path_is_set() {
        let Ok(engine_path) = std::env::var("STOCKFISH_TEST_PATH") else {
            return;
        };
        let fen = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR/ w KQkq - 0 1";
        let moves = vec!["e2e4".to_string(), "e7e5".to_string()];
        let results = review_positions(engine_path.into(), fen.into(), moves.clone(), 10)
            .await
            .unwrap();
        assert_eq!(results.len(), 3);
        assert!(results.iter().all(|result| result.depth >= 10));

        let directory = tempfile::tempdir().unwrap();
        let mut connection =
            open_stats_database(&directory.path().join("stockfish-smoke.sqlite")).unwrap();
        connection
            .execute(
                "INSERT INTO review_runs(source_database,engine_path,engine_name,engine_options_json,budget_kind,budget_value,rules_version,score_perspective) VALUES ('smoke','stockfish','Stockfish','{}','depth',10,?1,?2)",
                rusqlite::params![REVIEW_RULES_VERSION, SCORE_PERSPECTIVE],
            )
            .unwrap();
        let run_id = connection.last_insert_rowid();
        let plies = build_ply_reviews(fen, &moves, results).unwrap();
        assert_ne!(plies[0].fen, plies[1].fen);
        assert_ne!(plies[1].fen, plies[2].fen);
        save_completed_game(
            &mut connection,
            "smoke",
            1,
            "stockfish-smoke",
            run_id,
            "1/2-1/2",
            &plies,
        )
        .unwrap();
        let saved: i64 = connection
            .query_row(
                "SELECT count(*) FROM reviewed_plies WHERE run_id=?1",
                [run_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(saved, 3);
        assert!(
            is_game_reviewed(&connection, "smoke", 1, "stockfish-smoke", "stockfish", 10).unwrap()
        );
        assert!(
            !is_game_reviewed(&connection, "smoke", 1, "changed-game", "stockfish", 10).unwrap()
        );
        assert!(
            !is_game_reviewed(&connection, "smoke", 1, "stockfish-smoke", "stockfish", 11).unwrap()
        );
    }

    #[test]
    fn completed_game_and_plies_are_saved_atomically() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("review-stats.sqlite");
        let mut connection = open_stats_database(&path).unwrap();
        connection
            .execute(
                "INSERT INTO review_runs(source_database,engine_path,engine_name,engine_options_json,budget_kind,budget_value,rules_version,score_perspective) VALUES ('source','stockfish','Stockfish','{}','depth',8,?1,?2)",
                rusqlite::params![REVIEW_RULES_VERSION, SCORE_PERSPECTIVE],
            )
            .unwrap();
        let run_id = connection.last_insert_rowid();
        save_completed_game(
            &mut connection,
            "source",
            17,
            "fingerprint",
            run_id,
            "1-0",
            &[PlyReview {
                ply: 1,
                fen: "startpos".into(),
                played_uci: Some("e2e4".into()),
                eval_cp: Some(23),
                mate_in: None,
                best_uci: Some("e2e4".into()),
                pv_uci: vec!["e2e4".into(), "e7e5".into()],
                depth: 8,
                nodes: 4096,
            }],
        )
        .unwrap();
        let games: i64 = connection
            .query_row(
                "SELECT count(*) FROM reviewed_games WHERE status='complete'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let plies: i64 = connection
            .query_row(
                "SELECT count(*) FROM reviewed_plies WHERE run_id=?1",
                [run_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!((games, plies), (1, 1));
    }

    #[test]
    fn legacy_rules_version_rows_are_marked_stale_and_refreshed() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("legacy.sqlite");
        // Simulate a Stage 2 schema without `score_perspective` and with `rules_version = 1`.
        let legacy = Connection::open(&path).unwrap();
        legacy
            .execute_batch(
                "CREATE TABLE stats_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 CREATE TABLE review_runs (
                   id INTEGER PRIMARY KEY,
                   source_database TEXT NOT NULL,
                   engine_path TEXT NOT NULL,
                   engine_name TEXT NOT NULL,
                   engine_options_json TEXT NOT NULL,
                   budget_kind TEXT NOT NULL,
                   budget_value INTEGER NOT NULL,
                   rules_version INTEGER NOT NULL,
                   created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
                 );
                 CREATE TABLE reviewed_games (
                   source_database TEXT NOT NULL,
                   game_id INTEGER NOT NULL,
                   game_fingerprint TEXT NOT NULL,
                   run_id INTEGER NOT NULL,
                   status TEXT NOT NULL,
                   error TEXT,
                   result TEXT NOT NULL,
                   reviewed_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                   PRIMARY KEY (source_database, game_id, game_fingerprint, run_id)
                 );
                 CREATE TABLE reviewed_plies (
                   source_database TEXT NOT NULL,
                   game_id INTEGER NOT NULL,
                   game_fingerprint TEXT NOT NULL,
                   run_id INTEGER NOT NULL,
                   ply INTEGER NOT NULL,
                   fen TEXT NOT NULL,
                   played_uci TEXT,
                   eval_cp INTEGER,
                   mate_in INTEGER,
                   best_uci TEXT,
                   pv_uci TEXT NOT NULL,
                   depth INTEGER NOT NULL,
                   nodes INTEGER NOT NULL,
                   PRIMARY KEY (source_database, game_id, game_fingerprint, run_id, ply)
                 );
                 CREATE TABLE review_queue (
                   source_database TEXT NOT NULL,
                   game_id INTEGER NOT NULL,
                   game_fingerprint TEXT NOT NULL,
                   run_id INTEGER NOT NULL,
                   status TEXT NOT NULL,
                   error TEXT,
                   updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                   PRIMARY KEY (source_database, game_id, game_fingerprint, run_id)
                 );
                 INSERT INTO review_runs VALUES (1,'db','stockfish','Stockfish','{}','depth',10,1,'2026-12-26 00:00:00');
                 INSERT INTO reviewed_games VALUES ('db',1,'fp1',1,'complete',NULL,'1-0','2026-12-26 00:00:00');",
            )
            .unwrap();
        drop(legacy);

        let mut conn = open_stats_database(&path).unwrap();
        assert!(!is_game_reviewed(&conn, "db", 1, "fp1", "stockfish", 10).unwrap());
        assert!(list_reviewed_game_keys(&conn, "db", "stockfish", 10)
            .unwrap()
            .is_empty());

        let game_dates = vec![
            GameDateResult {
                id: 1,
                result: "1-0".into(),
                date: Some("2026-12-20".into()),
                white: "Alice".into(),
                black: "Bob".into(),
                time_control: "180+0".into(),
                site: "Chess.com".into(),
                white_rating: Some(1500),
                black_rating: Some(1480),
            },
            GameDateResult {
                id: 2,
                result: "0-1".into(),
                date: Some("2026-08-01".into()),
                white: "Bob".into(),
                black: "Alice".into(),
                time_control: "600+0".into(),
                site: "Chess.com".into(),
                white_rating: Some(1520),
                black_rating: Some(1540),
            },
        ];
        let before = build_summary_from_db(
            &conn,
            "db",
            "legacy.sqlite",
            &game_dates,
            Some("stockfish"),
            Some(10),
            None,
            None,
            "all",
        )
        .unwrap();
        assert_eq!(before.analyzed_games, 0);
        assert_eq!(before.stale_games, 1);
        assert_eq!(before.remaining_games, 2);

        // Now save a current-rules review for game 1 with exact per-ply FENs.
        conn.execute(
            "INSERT INTO review_runs(source_database,engine_path,engine_name,engine_options_json,budget_kind,budget_value,rules_version,score_perspective) VALUES ('db','stockfish','Stockfish','{}','depth',10,?1,?2)",
            rusqlite::params![REVIEW_RULES_VERSION, SCORE_PERSPECTIVE],
        )
        .unwrap();
        let run_id = conn.last_insert_rowid();
        let fens = build_ply_fens(
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            &["e2e4".to_string(), "e7e5".to_string()],
        )
        .unwrap();
        save_completed_game(
            &mut conn,
            "db",
            1,
            "fp1",
            run_id,
            "1-0",
            &[
                PlyReview {
                    ply: 0,
                    fen: fens[0].clone(),
                    played_uci: Some("e2e4".into()),
                    eval_cp: Some(20),
                    mate_in: None,
                    best_uci: Some("e2e4".into()),
                    pv_uci: vec!["e2e4".into()],
                    depth: 10,
                    nodes: 1000,
                },
                PlyReview {
                    ply: 1,
                    fen: fens[1].clone(),
                    played_uci: Some("e7e5".into()),
                    eval_cp: Some(20),
                    mate_in: None,
                    best_uci: Some("e7e5".into()),
                    pv_uci: vec!["e7e5".into()],
                    depth: 10,
                    nodes: 1000,
                },
                PlyReview {
                    ply: 2,
                    fen: fens[2].clone(),
                    played_uci: None,
                    eval_cp: Some(120),
                    mate_in: None,
                    best_uci: None,
                    pv_uci: vec![],
                    depth: 10,
                    nodes: 1000,
                },
            ],
        )
        .unwrap();
        assert!(is_game_reviewed(&conn, "db", 1, "fp1", "stockfish", 10).unwrap());
        let keys = list_reviewed_game_keys(&conn, "db", "stockfish", 10).unwrap();
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].game_id, 1);
        assert_eq!(keys[0].game_fingerprint, "fp1");

        let after = build_summary_from_db(
            &conn,
            "db",
            "legacy.sqlite",
            &game_dates,
            Some("stockfish"),
            Some(10),
            None,
            None,
            "all",
        )
        .unwrap();
        assert_eq!(after.analyzed_games, 1);
        assert_eq!(after.stale_games, 0);
        assert_eq!(after.remaining_games, 1);
        assert_eq!(after.evaluated_moves, 2);
        assert_eq!(after.overall.white.avg_cpl, Some(0.0));
        assert_eq!(after.overall.black.avg_cpl, Some(100.0));
        assert_eq!(after.rules_version, REVIEW_RULES_VERSION);
        assert_eq!(after.daily_trend.len(), 1);
        assert_eq!(after.daily_trend[0].date, "2026-12-20");
        assert_eq!(after.earliest_game_date.as_deref(), Some("2026-08-01"));
        assert_eq!(after.latest_game_date.as_deref(), Some("2026-12-20"));

        // Date filter excluding game 1 returns 0 analyzed games in range while preserving totals.
        let filtered = build_summary_from_db(
            &conn,
            "db",
            "legacy.sqlite",
            &game_dates,
            Some("stockfish"),
            Some(10),
            Some("2026-07-01"),
            Some("2026-09-01"),
            "all",
        )
        .unwrap();
        assert_eq!(filtered.total_database_games, 2);
        assert_eq!(filtered.total_analyzed_games, 1);
        assert_eq!(filtered.database_wdl.total_games, 1);
        assert_eq!(filtered.database_wdl.black_wins, 1);
        assert_eq!(filtered.analyzed_games, 0);
        assert_eq!(filtered.daily_trend.len(), 0);
    }

    #[test]
    fn tactics_compute_persists_versioned_events_and_skips_cached_games() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tactics.sqlite");
        let mut conn = open_stats_database(&path).unwrap();
        conn.execute(
            "INSERT INTO review_runs(source_database,engine_path,engine_name,engine_options_json,budget_kind,budget_value,rules_version,score_perspective) VALUES ('db','stockfish','Stockfish','{}','depth',10,?1,?2)",
            rusqlite::params![REVIEW_RULES_VERSION, SCORE_PERSPECTIVE],
        )
        .unwrap();
        let run_id = conn.last_insert_rowid();
        let fork_fen = "r3k3/8/8/3N4/8/8/8/4K3 w - - 0 1";
        let after_bad_fen = "r3k3/8/8/3N4/8/8/4K3/8 b - - 1 1";
        save_completed_game(
            &mut conn,
            "db",
            1,
            "fp-fork",
            run_id,
            "0-1",
            &[
                PlyReview {
                    ply: 0,
                    fen: fork_fen.into(),
                    played_uci: Some("e1e2".into()),
                    eval_cp: Some(600),
                    mate_in: None,
                    best_uci: Some("d5c7".into()),
                    pv_uci: vec!["d5c7".into()],
                    depth: 10,
                    nodes: 1000,
                },
                PlyReview {
                    ply: 1,
                    fen: after_bad_fen.into(),
                    played_uci: None,
                    eval_cp: Some(100),
                    mate_in: None,
                    best_uci: Some("a8a2".into()),
                    pv_uci: vec!["a8a2".into()],
                    depth: 10,
                    nodes: 1000,
                },
            ],
        )
        .unwrap();

        let game_dates = vec![GameDateResult {
            id: 1,
            result: "0-1".into(),
            date: Some("2026-12-20".into()),
            white: "Alice".into(),
            black: "Bob".into(),
            time_control: "180+0".into(),
            site: "Chess.com".into(),
            white_rating: Some(1500),
            black_rating: Some(1500),
        }];
        let before = build_tactics_summary_from_db(
            &conn,
            "db",
            "tactics.sqlite",
            &game_dates,
            Some("stockfish"),
            Some(10),
            None,
            None,
            "all",
        )
        .unwrap();
        assert_eq!(before.analyzed_games, 0);
        assert_eq!(before.pending_games, 1);

        let computed =
            compute_missing_tactics_in_db(&mut conn, "db", Some("stockfish"), Some(10)).unwrap();
        assert_eq!(computed, 1);

        // Second run must skip the already-computed game cleanly.
        let computed_again =
            compute_missing_tactics_in_db(&mut conn, "db", Some("stockfish"), Some(10)).unwrap();
        assert_eq!(computed_again, 0);

        let after = build_tactics_summary_from_db(
            &conn,
            "db",
            "tactics.sqlite",
            &game_dates,
            Some("stockfish"),
            Some(10),
            None,
            None,
            "all",
        )
        .unwrap();
        assert_eq!(after.analyzed_games, 1);
        assert_eq!(after.pending_games, 0);
        assert!(after.total_missed >= 1);
        let fork = after
            .motifs
            .iter()
            .find(|m| m.motif == crate::advanced_stats_tactics::TacticalMotif::Fork)
            .unwrap();
        assert_eq!(fork.missed, 1);
        assert_eq!(fork.white_missed, 1);
    }
}

//! Persistent records for bulk game review. Kept separate from user game databases.
use crate::AppState;
use crate::chess::review_positions;
use rusqlite::{Connection, Result};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::path::Path;
use std::sync::atomic::Ordering;
use tauri::Emitter;
use vampirc_uci::uci::ScoreValue;

const _SCHEMA_VERSION: i64 = 1;

/// Stage 2 vertical slice: review one explicit UCI game and persist it.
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
) -> Result<u32, String> {
    let reviewed = review_positions(
        engine_path.clone().into(),
        fen.clone(),
        moves.clone(),
        depth,
    )
    .await
    .map_err(|e| e.to_string())?;
    let mut connection = open_stats_database(Path::new(&stats_path)).map_err(|e| e.to_string())?;
    let engine_name = Path::new(&engine_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("UCI engine");
    connection.execute(
        "INSERT INTO review_runs(source_database,engine_path,engine_name,engine_options_json,budget_kind,budget_value,rules_version) VALUES (?1,?2,?3,'{}','depth',?4,1)",
        rusqlite::params![source_database, engine_path, engine_name, depth],
    ).map_err(|e| e.to_string())?;
    let run_id = connection.last_insert_rowid();
    let plies: Vec<PlyReview> = reviewed
        .into_iter()
        .enumerate()
        .map(|(index, best)| {
            let score = match best.score.value {
                ScoreValue::Cp(cp) => (Some(cp), None),
                ScoreValue::Mate(mate) => (None, Some(mate)),
            };
            let ply = index as u32;
            PlyReview {
                ply,
                fen: fen.clone(),
                played_uci: moves.get(index).cloned(),
                eval_cp: score.0,
                mate_in: score.1,
                best_uci: best.uci_moves.first().cloned(),
                pv_uci: best.uci_moves,
                depth: best.depth,
                nodes: best.nodes,
            }
        })
        .collect();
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

pub fn open_stats_database(path: &Path) -> Result<Connection> {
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
         INSERT INTO stats_meta(key, value) VALUES ('schema_version', '1')
           ON CONFLICT(key) DO UPDATE SET value = excluded.value;
         COMMIT;"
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
             AND r.budget_kind = 'depth' AND r.budget_value = ?5 AND r.rules_version = 1
         )",
        rusqlite::params![source, game_id, fingerprint, engine_path, depth],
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

#[tauri::command]
#[specta::specta]
pub async fn set_review_job_state(
    job_id: String,
    state_name: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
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
) -> Result<Vec<i64>, String> {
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
        let mut connection = open_stats_database(Path::new(&stats_path)).map_err(|e| e.to_string())?;
        let engine_name = Path::new(&engine_path).file_name().and_then(|n| n.to_str()).unwrap_or("UCI engine");
        connection.execute("INSERT INTO review_runs(source_database,engine_path,engine_name,engine_options_json,budget_kind,budget_value,rules_version) VALUES (?1,?2,?3,'{}','depth',?4,1)", rusqlite::params![source_database, engine_path, engine_name, depth]).map_err(|e| e.to_string())?;
        let run_id = connection.last_insert_rowid();
        for (index, game) in games.iter().enumerate() {
            while control.load(Ordering::SeqCst) == 1 { tokio::time::sleep(std::time::Duration::from_millis(150)).await; }
            if control.load(Ordering::SeqCst) == 2 {
                for pending in games.iter().skip(index) {
                    failed_ids.push(pending.id);
                    set_queue_status(&connection, &source_database, pending.id, &pending.fingerprint, run_id, "cancelled", Some("Cancelled by user")).map_err(|e| e.to_string())?;
                }
                break;
            }
            if is_game_reviewed(&connection, &source_database, game.id, &game.fingerprint, &engine_path, depth).map_err(|e| e.to_string())? {
                let _ = app.emit("advanced-stats-progress", ReviewProgress { job_id: job_id.clone(), done: index as u32 + 1, total, current_game: None, state: "running".into(), error: None });
                continue;
            }
            set_queue_status(&connection, &source_database, game.id, &game.fingerprint, run_id, "running", None).map_err(|e| e.to_string())?;
            let event = ReviewProgress { job_id: job_id.clone(), done: index as u32, total, current_game: Some(game.id), state: "running".into(), error: None };
            let _ = app.emit("advanced-stats-progress", event);
            match review_positions(engine_path.clone().into(), game.fen.clone(), game.moves.clone(), depth).await {
                Ok(reviewed) => {
                    let plies: Vec<PlyReview> = reviewed.into_iter().enumerate().map(|(i,best)| { let score = match best.score.value { ScoreValue::Cp(cp)=>(Some(cp),None), ScoreValue::Mate(mate)=>(None,Some(mate)) }; PlyReview { ply:i as u32, fen:game.fen.clone(), played_uci:game.moves.get(i).cloned(), eval_cp:score.0, mate_in:score.1, best_uci:best.uci_moves.first().cloned(), pv_uci:best.uci_moves, depth:best.depth, nodes:best.nodes } }).collect();
                    save_completed_game(&mut connection, &source_database, game.id, &game.fingerprint, run_id, &game.result, &plies).map_err(|e|e.to_string())?;
                    set_queue_status(&connection, &source_database, game.id, &game.fingerprint, run_id, "complete", None).map_err(|e|e.to_string())?;
                }
                Err(error) => {
                    failed_ids.push(game.id);
                    set_queue_status(&connection, &source_database, game.id, &game.fingerprint, run_id, "failed", Some(&error.to_string())).map_err(|e|e.to_string())?;
                }
            }
            let _ = app.emit("advanced-stats-progress", ReviewProgress { job_id:job_id.clone(), done:index as u32+1, total, current_game:None, state:"running".into(), error:None });
        }
        let final_state = if control.load(Ordering::SeqCst)==2 {"cancelled"} else {"complete"};
        let _ = app.emit("advanced-stats-progress", ReviewProgress {job_id:job_id.clone(),done:total,total,current_game:None,state:final_state.into(),error:None});
        Ok::<Vec<i64>,String>(failed_ids)
    }.await;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn review_positions_runs_against_stockfish_when_path_is_set() {
        let Ok(engine_path) = std::env::var("STOCKFISH_TEST_PATH") else {
            return;
        };
        let fen = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";
        let moves = vec!["e2e4".to_string(), "e7e5".to_string()];
        let results = review_positions(engine_path.into(), fen.into(), moves.clone(), 10)
            .await
            .unwrap();
        assert_eq!(results.len(), 3);
        assert!(results.iter().all(|result| result.depth >= 10));

        let directory = tempfile::tempdir().unwrap();
        let mut connection =
            open_stats_database(&directory.path().join("stockfish-smoke.sqlite")).unwrap();
        connection.execute(
            "INSERT INTO review_runs(source_database,engine_path,engine_name,engine_options_json,budget_kind,budget_value,rules_version) VALUES ('smoke','stockfish','Stockfish','{}','depth',10,1)",
            [],
        ).unwrap();
        let run_id = connection.last_insert_rowid();
        let plies: Vec<PlyReview> = results
            .into_iter()
            .enumerate()
            .map(|(index, best)| {
                let (eval_cp, mate_in) = match best.score.value {
                    ScoreValue::Cp(cp) => (Some(cp), None),
                    ScoreValue::Mate(mate) => (None, Some(mate)),
                };
                PlyReview {
                    ply: index as u32,
                    fen: fen.into(),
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
        connection.execute(
            "INSERT INTO review_runs(source_database,engine_path,engine_name,engine_options_json,budget_kind,budget_value,rules_version) VALUES ('source','stockfish','Stockfish','{}','depth',8,1)",
            [],
        ).unwrap();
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
}

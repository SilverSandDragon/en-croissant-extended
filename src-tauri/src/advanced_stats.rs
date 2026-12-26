//! Persistent records for bulk game review. Kept separate from user game databases.
use rusqlite::{Connection, Result};
use std::path::Path;

pub const SCHEMA_VERSION: i64 = 1;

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
         INSERT INTO stats_meta(key, value) VALUES ('schema_version', '1')
           ON CONFLICT(key) DO UPDATE SET value = excluded.value;
         COMMIT;"
    )?;
    Ok(connection)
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
            insert.execute(rusqlite::params![source_database, game_id, fingerprint, run_id, ply.ply, ply.fen,
                ply.played_uci, ply.eval_cp, ply.mate_in, ply.best_uci, ply.pv_uci.join(" "), ply.depth, i64::try_from(ply.nodes).unwrap_or(i64::MAX)])?;
        }
    }
    tx.commit()
}

#[cfg(test)]
mod tests {
    use super::*;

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
        save_completed_game(&mut connection, "source", 17, "fingerprint", run_id, "1-0", &[PlyReview {
            ply: 1, fen: "startpos".into(), played_uci: Some("e2e4".into()), eval_cp: Some(23),
            mate_in: None, best_uci: Some("e2e4".into()), pv_uci: vec!["e2e4".into(), "e7e5".into()], depth: 8, nodes: 4096,
        }]).unwrap();
        let games: i64 = connection.query_row("SELECT count(*) FROM reviewed_games WHERE status='complete'", [], |row| row.get(0)).unwrap();
        let plies: i64 = connection.query_row("SELECT count(*) FROM reviewed_plies WHERE run_id=?1", [run_id], |row| row.get(0)).unwrap();
        assert_eq!((games, plies), (1, 1));
    }
}

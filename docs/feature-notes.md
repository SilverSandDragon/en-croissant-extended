# Feature notes

This page maps the extended move review features to their main implementation files.

## Move classifications

- `src/utils/moveClassification.ts` defines the move classes, labels, colors, and badge symbols.
- `src/state/store/applyAnalysis.ts` classifies moves when an engine report is applied. It compares the played move with the engine candidates and evaluation change.
- `src/state/store/tree.ts` stores classifications on move nodes and assigns a live class when a move is played during analysis.
- `src/components/boards/Board.tsx` shows the current move's badge on the board and handles the Space shortcut. Space reads the first move of the top live engine principal variation, so it uses the best line currently available when the key is pressed; it does not wait for the engine search to finish.
- `src/components/common/MoveClassMarker.tsx`, `MoveCell.tsx`, `CompleteMoveCell.tsx`, and `GameNotation.tsx` render classification badges in the board and notation.
- `src/components/panels/analysis/ReportPanel.tsx` shows per-class counts for White and Black.

## Accuracy by game phase

- `src/utils/phase.ts` detects the opening-to-middlegame and middlegame-to-endgame boundaries from board positions.
- `src/components/common/EvalChart.tsx` uses those boundaries to place phase markers on the evaluation chart.
- `src/utils/chess.ts` reuses the same boundaries in `getGameStats`, groups move accuracy by phase and side, and calculates each phase's accuracy with the existing harmonic-mean accuracy method.
- `src/components/panels/analysis/ReportPanel.tsx` displays the opening, middlegame, and endgame accuracy rows below the move-class counts. A dash means there are not enough evaluated moves for that side and phase.

## When extending these features

Keep classification labels, symbols, and colors in `moveClassification.ts` so the board and report stay consistent. For phase-based report metrics, use `getGamePhases` from `phase.ts` instead of adding a second phase detector. Keep report presentation in `ReportPanel.tsx` and calculations in `getGameStats`.

## Bulk game review (Stages 1–2)

- `src-tauri/src/advanced_stats.rs` owns schema version 1 for the separate SQLite review store. It keeps run configuration, source game fingerprints/status, and per-ply evaluation records outside the user's game database.
- `open_stats_database` creates or migrates the initial tables. `save_completed_game` writes a game's completion record and all its ply evaluations in one transaction.
- `src-tauri/src/chess.rs::review_positions` launches a fresh UCI process for one main line and analyzes each position at the requested depth. It does not borrow or mutate the regular analysis engine pool. The batch runner calls it sequentially, so it never starts one process per game concurrently.
- `src/components/advanced-stats/AdvancedStatsPage.tsx` pages through the selected database in ascending game ID order, extracts mainline SAN from PGN, converts it to UCI, and submits at most 20 games per call at depth 10. The frontend keeps the database scan bounded instead of loading the whole collection into memory.
- The page exposes progress, pause, resume, cancel, and retry failed. Retry retains the failed game payloads in the current page session and only resubmits those games. Each scan can still walk the selected database from the beginning, but the backend skips games whose fingerprint, engine path, depth, and review rules version already have a completed record. New games and edited games are therefore analyzed without rerunning unchanged games.
- `review_game_batch` writes each successful game's evaluations transactionally and records engine failures in `review_queue`; it returns failed game IDs for the retry control. A fresh run row is created per submitted chunk.
- The opt-in `review_positions_runs_against_stockfish_when_path_is_set` test launches the locally supplied Stockfish binary at depth 10. Set `STOCKFISH_TEST_PATH` to run it; without that variable it exits without launching an engine. The test only reviews a short opening line, not a large database.
- Review runs record engine path/name/options, budget kind/value, and rules version so results can be interpreted and invalidated deliberately when rules change.

## Real metrics and summary (Stage 3)

- `src-tauri/src/advanced_stats_metrics.rs` holds pure, UI-independent Stage 3 calculations:
  - `build_ply_fens` computes the exact FEN for every ply (`0..=moves.len()`), fixing the Stage 2 bug where the game's starting FEN was saved on every ply.
  - `REVIEW_RULES_VERSION` is bumped to `2` and `score_perspective` is recorded explicitly as `"white"` (matching `chess.rs::parse_uci_attrs`, where Black-to-move engine scores are inverted to White's perspective). `METRICS_RULES_VERSION` is `1`.
  - `resolve_mate_score` resolves `mate 0` from the actual position FEN, and `normalize_score_for_color`, `win_chance`, `move_accuracy`, `move_cp_loss`, and `harmonic_mean` mirror `src/utils/score.ts` and `src/utils/misc.ts`.
  - `get_game_phases` and `phase_for_ply_index` mirror `src/utils/phase.ts` and `src/utils/chess.ts` (Lichess Divider boundaries).
  - `aggregate_reviewed_games` computes move-weighted overall accuracy/ACPL, opening/middlegame/endgame accuracy/ACPL (White, Black, Combined), chronological daily move-weighted series (`dailyTrend`), and per-game accuracy trends.
- `src-tauri/src/chess.rs::review_positions`:
  - Canonicalizes the starting FEN with `Fen::from_position(..., EnPassantMode::Legal)` before spawning or querying Stockfish (fixes stray trailing `/` FENs accepted by `shakmaty`/`chessops` but rejected fatally by Stockfish 19, while leaving `game_fingerprint` untouched).
  - Handles terminal positions (checkmate/stalemate/insufficient material) directly with White-perspective scores and skips `lowerbound`/`upperbound` UCI info lines.
- `src-tauri/src/db/mod.rs::get_database_game_dates` queries game IDs, results (`1-0`, `1/2-1/2`, `0-1`, unknown), and played dates (`strftime(utc_timestamp, '%Y-%m-%d')`) directly from DuckDB without requiring re-analysis of existing review records.
- `src-tauri/src/advanced_stats.rs`:
  - `open_stats_database` migrates Stage 1/2 SQLite databases safely (adding `review_runs.score_perspective` if absent) and stores `schema_version`, `review_rules_version`, `metrics_rules_version`, and `score_perspective` in `stats_meta`.
  - `get_advanced_stats_summary` accepts optional `start_date`/`end_date` filters (`YYYY-MM-DD`, inclusive), returns filtered W/D/L, overall/phase accuracy, `dailyTrend`, database-wide totals (`totalDatabaseGames`, `totalAnalyzedGames`), and date bounds (`earliestGameDate`, `latestGameDate`). Older `rules_version = 1` rows are flagged as stale rather than mixed in or skipped on refresh.
  - `get_reviewed_game_keys` returns existing `(gameId, gameFingerprint)` pairs matching the current engine, depth, rules version, and score perspective in one query. `review_game_batch` also checks `needs_work` before creating a `review_runs` row so skipped batches never accumulate empty run records.
- `src/components/advanced-stats/AdvancedStatsPage.tsx`:
  - Provides a persisted timeframe filter (`7d`, `30d`, `90d`, `1y`, `all`; default `90d`) and plots move-weighted **Accuracy by Day** curves (`Combined` or `White & Black`) with formatted date ticks, auto-padded Y-axis domain, and sample-size hover tooltips.
  - Loads `get_reviewed_game_keys` once per scan, pages DuckDB in 200-game scan batches (still submitting at most 20 unreviewed games per `review_game_batch` call at depth 10), skips PGN parsing and redundant `refreshSummary()` calls for already-reviewed games, and reports `up to date (N skipped)` when no new games need work.
  - Tracks `cancelRequested`, `pauseRequested`, and `jobIdRef` via refs and sets them immediately before calling `set_review_job_state` (wrapped in `try/catch`) so Pause/Cancel work reliably even between chunks or during fast scans.
  - Fixes flex height clipping around the progress card, and displays explicit `Not analyzed yet`, `Needs refresh (older rules)`, `Partial analysis`, and `Analyzed` states. Unimplemented Stage 4/5 categories (tactics, strategy proxies, brilliant heuristic, opening-book stats, endgame material families) display `—` / `Planned` instead of placeholder numbers.

See `docs/stage-3-handoff.md` for full verification notes, known caveats, and the Stage 4 handoff checklist.

## Tactical motif rules (Stage 4)

- `src-tauri/src/advanced_stats_tactics.rs` implements 8 pure, independently unit-tested heuristic detectors over saved engine evaluations and per-ply FENs (`TACTICS_RULES_VERSION = 1`), without modifying `reviewed_plies` or re-running Stockfish:
  - Geometric detectors: `checkmate`, `fork`, `pin`, `discovery`, `free_piece`, `removes_defender`, and `trapped_piece` (skipping trapped checks when the opponent king is in check).
  - `other_tactic`: catch-all for large tactical eval swings (`>= 200 cp` or `>= 18%` win-chance loss or mate) when no simpler geometric motif matches.
  - Outcomes: `found` (played move matches motif and keeps `<= 60 cp` / `<= 6%` win-chance loss), `missed` (engine best move matches motif and played move loses `>= 120 cp` / `>= 12%` win-chance or mate), and `allowed` (blunder allows the opponent's best reply to trigger a motif).
- `src-tauri/src/advanced_stats.rs` persists results in dedicated versioned tables (`tactics_events`, `tactics_analyzed_games`) keyed by `TACTICS_RULES_VERSION`, keeping `REVIEW_RULES_VERSION = 2` intact.
  - `get_tactics_summary` reads cached counts filtered by the active DuckDB date window (`startDate` / `endDate`).
  - `compute_tactics_stats` computes only uncomputed reviewed games incrementally in one transaction and returns the refreshed summary.
- `src/components/advanced-stats/AdvancedStatsPage.tsx` connects the **Tactics** tab (`Found` / `Allowed` toggle, conversion rates, White/Black breakdowns, `Tactics v1` + `Heuristic estimate` badges, and **Calculate tactics** button). `Brilliant sacrifices` remains marked `Planned` for Stage 5.

See `docs/stage-4-handoff.md` for live verification counts, known caveats, and the Stage 5 handoff checklist.

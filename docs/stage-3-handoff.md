# Stage 3 Handoff Notes

This document summarizes the completed Stage 3 Advanced Stats implementation on top of Stage 2 (`cb6b84c8`) so the next contributor or session can move straight into Stage 4 without rediscovering context.

## What was completed in Stage 3

1. **Reliable per-ply review storage & engine hardening**
   - `src-tauri/src/advanced_stats_metrics.rs`: `build_ply_fens` stores the exact FEN for every ply (`0..=moves.len()`) instead of repeating the game's starting FEN.
   - `src-tauri/src/chess.rs::review_positions`:
     - Canonicalizes starting FENs via `Fen::from_position(..., EnPassantMode::Legal)` before spawning or querying Stockfish. This fixed real failures on games containing a stray trailing `/` (e.g. `.../RNBQKBNR/ w KQkq - 0 1`), which `shakmaty`/`chessops` tolerate but Stockfish 19 exits on with `CRITICAL ERROR: Invalid FEN. Invalid rank reached.`
     - Handles terminal positions (checkmate/stalemate/insufficient material) directly with White-perspective scores.
     - Skips UCI `lowerbound`/`upperbound` info lines.
   - Explicit versioning and perspective constants:
     - `REVIEW_RULES_VERSION = 2` (bumped from Stage 2's `1` because per-ply FENs and score handling changed).
     - `METRICS_RULES_VERSION = 1`.
     - `SCORE_PERSPECTIVE = "white"` (all `eval_cp` / `mate_in` values are normalized from White's perspective; positive favors White, negative favors Black).
   - `open_stats_database` safely upgrades Stage 1/2 SQLite databases (`ALTER TABLE review_runs ADD COLUMN score_perspective TEXT NOT NULL DEFAULT 'white'` when missing) and writes metadata to `stats_meta`.

2. **Real metrics & phase aggregation (UI-independent)**
   - `src-tauri/src/advanced_stats_metrics.rs` mirrors the existing report formulas:
     - `resolve_mate_score` resolves `mate 0` from the actual position FEN.
     - `normalize_score_for_color`, `win_chance`, `move_accuracy`, `move_cp_loss`, and `harmonic_mean` match `src/utils/score.ts` and `src/utils/misc.ts`.
     - `get_game_phases` / `phase_for_ply_index` match `src/utils/phase.ts` and `src/utils/chess.ts` (Lichess Divider boundaries).
     - `aggregate_reviewed_games` calculates overall & phase accuracy/ACPL (White, Black, Combined), chronological move-weighted `dailyTrend` (`YYYY-MM-DD`), and `gameTrend` (last 100 games).
   - `src-tauri/src/db/mod.rs::get_database_game_dates` reads `(id, result, strftime(utc_timestamp, '%Y-%m-%d'))` from DuckDB so W/D/L and date filtering work without altering or re-analyzing existing SQLite review records.

3. **Backend commands** (`src-tauri/src/advanced_stats.rs`, registered in `src-tauri/src/main.rs`)
   - `get_advanced_stats_summary(sourceDatabase, statsPath, enginePath?, depth?, startDate?, endDate?)`:
     - Returns filtered W/D/L, overall/phase metrics, `dailyTrend`, `gameTrend`, coverage (`analyzedGames`, `staleGames`, `failedGames`, `remainingGames`), unfiltered totals (`totalDatabaseGames`, `totalAnalyzedGames`), and date bounds (`earliestGameDate`, `latestGameDate`).
     - Flags older `rules_version = 1` reviews as `staleGames` instead of silently mixing them into current stats.
   - `get_reviewed_game_keys(sourceDatabase, statsPath, enginePath, depth)`:
     - Returns existing `(gameId, gameFingerprint)` pairs matching the current engine, depth, rules version, and score perspective in one query.
   - `review_game_batch`:
     - Still bounded to sequential single-engine-process execution at depth 10 and max 20 games per batch.
     - Checks `needs_work` before creating a `review_runs` row so skipped batches never accumulate empty run rows.

4. **Frontend UI & workflow fixes** (`src/components/advanced-stats/AdvancedStatsPage.tsx`)
   - Replaced all placeholder ratings (`1280`), dummy percentages, fake `59 moves` badge, and sine-wave chart with real summary data and explicit states (`Not analyzed yet`, `Needs refresh (older rules)`, `Partial analysis`, `Analyzed`).
   - Added a persisted **Timeframe** filter (`7d`, `30d`, `90d`, `1y`, `all`; default `90d`, stored in `localStorage` as `advanced-stats-timeframe`).
   - Switched charts to move-weighted **Accuracy by Day** (`AreaChart`) with formatted date ticks, auto-padded Y-axis domain, `Combined` / `White & Black` toggle, and hover tooltips showing games/moves/accuracy per day. Same daily chart on **Openings** and **Endgames** tabs.
   - Fixed flex vertical clipping around the progress bar and status card by placing the scrollable column inside a non-shrinking `<Stack>` under an `overflow: "auto"` container.
   - Fixed slow rescans: loads `get_reviewed_game_keys` once, pages DuckDB in 200-game scan pages (submitting max 20 unreviewed games per `review_game_batch`), skips PGN parsing and redundant `refreshSummary()` calls for already-reviewed games, and finishes as `up to date (N skipped)` when nothing needs work.
   - Fixed unreliable Cancel/Pause: updates `cancelRequested`, `pauseRequested`, and `jobIdRef` refs **before** invoking `set_review_job_state` (wrapped in `try/catch` so races between chunks cannot abort cancellation), and checks flags before/after scanning and each chunk.
   - Unimplemented Stage 4/5 metrics (tactics, strategy proxies, brilliant heuristic, opening-book stats, endgame material families) display `—` / `Planned`.

## Key files map

| File | Role |
| --- | --- |
| `src-tauri/src/advanced_stats_metrics.rs` | Pure Stage 3 phase detection, score perspective, mate-zero resolution, accuracy/ACPL, daily & multi-game aggregation |
| `src-tauri/src/advanced_stats.rs` | Separate SQLite store (`advanced-stats.sqlite`), migrations, worker commands, summary & key-listing commands |
| `src-tauri/src/chess.rs` | `review_positions` standalone UCI worker (canonical FEN, terminal positions, exact bounds only) |
| `src-tauri/src/db/mod.rs` | `get_database_game_dates` DuckDB query |
| `src-tauri/src/main.rs` | Module and Tauri command registrations |
| `src/components/advanced-stats/AdvancedStatsPage.tsx` | Advanced Stats page, timeframe filter, daily charts, incremental scanner, Pause/Resume/Cancel/Retry UI |
| `docs/feature-notes.md` | Living overview of extended features across Stages 1–3 |

## Database schema & invariants

`advanced-stats.sqlite` lives in `appDataDir()` (`C:\Users\dragon\AppData\Roaming\org.encroissant.app\advanced-stats.sqlite` on Windows), completely separate from user DuckDB game databases.

- Tables: `stats_meta`, `review_runs`, `reviewed_games`, `reviewed_plies`, `review_queue`.
- Every `reviewed_plies` row stores exact `fen`, `played_uci`, `eval_cp`, `mate_in`, `best_uci`, `pv_uci`, `depth`, and `nodes`.
- `eval_cp` and `mate_in` are **always White's perspective**.
- `review_runs.rules_version` = `2`, `review_runs.score_perspective` = `'white'`.
- Normal user engine settings (`engines.json`) and the live analysis engine pool are never modified or borrowed by bulk review.
- **Do not change `game_fingerprint` format casually**: it is currently `${game.id}:${game.fen}:${game.moves}`. Changing it invalidates existing reviewed games (such as the user's 2,982 reviewed games).

## Verification completed

- **Rust unit tests** (`cargo test --manifest-path src-tauri/Cargo.toml advanced_stats`): **12 passed, 0 failed, 0 warnings**, covering per-ply FENs, illegal move rejection, White/Black score perspective matching `score.ts`, Fool's/Scholar's mate-zero resolution, phase boundaries, missing ply gaps, move-weighted daily grouping, date filtering, legacy `rules_version = 1` migration/staleness, and `list_reviewed_game_keys`.
- **Live Stockfish 19 smoke test**: passed with `STOCKFISH_TEST_PATH` including the exact trailing-slash FEN (`rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR/ w KQkq - 0 1`).
- **Frontend**: `npm.cmd run build-vite` (`tsc --noEmit && vite build`) passed cleanly; `oxlint` on `AdvancedStatsPage.tsx` passed with 0 errors (2 existing `set-state-in-effect` warnings).
- **Live dataset check**: All **2,982 / 2,982** games in `SilverMaxime_chesscom.duckdb` completed under `Review v2` (including previously failing games `570–574` after the canonical FEN fix).
- **Installed binary**: Release build copied to `C:\Users\dragon\AppData\Local\en-croissant\en-croissant.exe` (backups kept as `.before-stage3-20261228`, `.before-daily-filter-20261228`, `.before-fen-fix-20261228`, `.before-fast-rescan-20261228`).

## Known caveats & follow-up notes

- **Fingerprint sensitivity on full re-import**: Appending new games preserves `game.id`, so unchanged games are skipped automatically. Deleting and re-importing a whole database in a different order would change `game.id` and cause re-analysis.
- **Pre-existing Vitest failure**: `src/utils/tests/store.test.ts` (`should handle addAnalysis`) expects no `classification` field on the move node; this predates Stage 3 (from commit `02cd7578`).
- **Pre-existing Cargo manifest warnings**: unused dependencies `btoi` and `lazy-regex` in `src-tauri/Cargo.toml`.
- **Historical empty `review_runs` rows**: Prior Stage 3 rescans before `get_reviewed_game_keys` left some empty `review_runs` rows in the user's SQLite DB (`302` total runs). They are harmless and no new empty runs are created.
- **Multi-PV limitation for brilliant/missed-tactic heuristics**: `review_positions` currently queries `MultiPV = 1`. Stage 4/5 rules that need "unique winning move" / second-best move gap (e.g. brilliant moves) should either add a configurable `multipv` / targeted second-pass check on candidate plies (rather than slowing down every ply blindly) and bump a dedicated detector rules version (e.g. `tactics_rules_version`) in `stats_meta` or a new derived-metrics table so existing `reviewed_plies` do not have to be thrown away unnecessarily.

## Build & test environment notes (Windows)

- `aixchess.duckdb_extension` must exist at the repo root (gitignored) for Tauri's build script to succeed; it can be copied from `C:\Users\dragon\AppData\Local\en-croissant\aixchess.duckdb_extension` or fetched via `prepare:aix-extension`.
- `dist/` must exist before `cargo test` (`npm.cmd run build-vite` generates it).
- `link.exe` requires initializing Visual Studio Build Tools in the shell:
  ```cmd
  cmd /c "call ""C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat"" >nul && cargo test --manifest-path src-tauri/Cargo.toml advanced_stats"
  ```
- Optional live Stockfish test: set `STOCKFISH_TEST_PATH` to the local Stockfish executable when running `cargo test`.
- `pnpm` is available via `npx.cmd --yes pnpm@12.15.0` if dependencies need reinstalling (PowerShell execution policy blocks `.ps1` shims, so use `npm.cmd` / `npx.cmd`).

## Recommended next steps (Stage 4+)

1. **Opening book metrics**: Reuse the existing reference/opening database lookup to compute consecutive book move length, opening mistakes (with documented cp/win-chance threshold), and performance grouped by ECO/opening name.
2. **Endgame material families**: Classify endgame positions from board material (K+P, R+P, Q, other) using the same `get_game_phases` boundaries, and report win/draw/loss rates from actual game results (`result`) plus position reached (better/equal/worse thresholds explicitly versioned).
3. **Tactical motif detectors (Stage 4)**: Keep each detector (fork, pin, discovered attack, check/checkmate, hanging piece, removes defender, trapped piece) pure and independently unit-tested on curated FEN/move fixtures. Store derived counts in a separate versioned table keyed by `(source_database, game_id, game_fingerprint, run_id, ply, tactics_rules_version)` so rules can iterate without re-running Stockfish on all 2,982+ games.
4. **Strategy indicators & brilliant heuristic (Stage 5)**: Document transparent position proxies (mobility, king safety, pawn structure, space, piece activity) labeled clearly as indicators/estimates, and keep brilliant-move detection stricter than "best move" (consider targeted MultiPV=2 re-search only on candidate sacrifice plies).
5. **Optional cleanup**: Support user-configurable budget (depth or movetime) and concurrency later, plus a `stats_db` maintenance button to prune superseded/empty `review_runs` rows.

# Stage 4 Handoff Notes

This document summarizes the completed Stage 4 tactical motif implementation on top of Stage 3 (`daf9001c`).

## What was completed in Stage 4

1. **Pure, independently unit-tested tactical motif detectors** (`src-tauri/src/advanced_stats_tactics.rs`)
   - `TACTICS_RULES_VERSION = 1` (independent of `REVIEW_RULES_VERSION = 2` so tactics definitions can be refined without re-running Stockfish).
   - 7 geometric detectors built on `shakmaty`:
     - `checkmate`: immediate checkmate delivered on the move.
     - `fork`: safe piece newly attacks 2+ royal, higher-value, or undefended enemy pieces.
     - `pin`: safe slider creates a new absolute pin (to king) or valuable relative pin.
     - `discovery`: vacating `mv.from()` uncovers a friendly slider attack onto a king, higher-value, or undefended piece.
     - `free_piece`: captures an undefended non-pawn piece (or wins material `>= +2` even after recapture).
     - `removes_defender`: captures a defender of another attacked enemy non-pawn piece, leaving that piece newly hanging.
     - `trapped_piece`: attacks a non-pawn enemy piece that has no safe legal escape square (skips when the opponent king is in check to avoid false positives).
   - `other_tactic`: catch-all for large tactical eval swings (`>= 200 cp` or `>= 18%` win-chance loss or mate) when no simpler geometric motif matches.
   - Outcomes & thresholds:
     - `found`: played move matches motif and keeps `<= 60 cp` (`<= 6%` win-chance) loss without missing mate.
     - `missed`: engine `best_uci` matches motif and played move loses `>= 120 cp` (`>= 12%` win-chance) or forced mate.
     - `allowed`: blunder (`>= 120 cp` / `>= 12%` win-chance loss or allowed mate) lets the opponent's best reply (`next_ply.best_uci`) trigger a motif.

2. **Versioned SQLite cache & commands** (`src-tauri/src/advanced_stats.rs`, registered in `src-tauri/src/main.rs`)
   - Added `tactics_events` and `tactics_analyzed_games` tables keyed by `rules_version` (`TACTICS_RULES_VERSION`) plus `tactics_rules_version` in `stats_meta`.
   - `REVIEW_RULES_VERSION = 2` and all `189,492` saved plies stay untouched.
   - `get_tactics_summary(sourceDatabase, statsPath, enginePath?, depth?, startDate?, endDate?)`: reads cached counts filtered by the active DuckDB timeframe.
   - `compute_tactics_stats(sourceDatabase, statsPath, enginePath?, depth?, startDate?, endDate?)`: incrementally analyzes only uncomputed reviewed games in a single transaction on `spawn_blocking`, then returns the refreshed summary.

3. **Tactics tab UI** (`src/components/advanced-stats/AdvancedStatsPage.tsx`)
   - Connected the **Tactics** tab with live **Found / Allowed** toggle, conversion-rate KPI cards (`found / (found + missed)`), White/Black breakdowns in expandable row panels, `Tactics v1` + `Heuristic estimate` badges, and a **Calculate tactics** button.
   - Kept **Brilliant sacrifices** honestly marked `Planned` for Stage 5 (requires MultiPV=2 sacrifice verification).
   - Updated the Overview info alert to reflect Stages 3–4.

## Key files map

| File | Role |
| --- | --- |
| `src-tauri/src/advanced_stats_tactics.rs` | Pure `shakmaty` motif detectors, found/missed/allowed classification, conversion aggregation, unit tests |
| `src-tauri/src/advanced_stats.rs` | `tactics_events` / `tactics_analyzed_games` schema, incremental compute helper, `get_tactics_summary`, `compute_tactics_stats` |
| `src-tauri/src/main.rs` | Module and command registrations |
| `src/components/advanced-stats/AdvancedStatsPage.tsx` | Live Tactics tab UI (`Found` / `Allowed`, timeframe-filtered summary, calculate button) |
| `docs/feature-notes.md` | Living overview of extended features across Stages 1–4 |

## Verification completed

- **Rust tests** (`cargo test --manifest-path src-tauri/Cargo.toml advanced_stats`): **22 passed, 0 failed, 0 warnings** (`0.09s`), covering all 7 geometric detectors, found/missed/allowed events, conversion aggregation, and versioned SQLite caching/skip.
- **Frontend**: `npm.cmd run build-vite` (`tsc --noEmit && vite build`) passed cleanly; `oxlint` passed with 0 errors (3 existing `set-state-in-effect` warnings).
- **Live dataset check** (`SilverMaxime_chesscom.duckdb` in `advanced-stats.sqlite`, read-only inspection):
  - **2,982 / 2,982** reviewed games processed under `Tactics v1` with **81,691** events:
    - Outcomes: `27,017` found, `25,704` missed, `28,970` allowed.
    - Motifs: `other_tactic` (`31,423`), `free_piece` (`20,751`), `pin` (`13,129`), `fork` (`3,949`), `removes_defender` (`3,909`), `discovery` (`3,697`), `checkmate` (`2,526`), `trapped_piece` (`2,307`).
- **Installed binary**: Release build installed at `C:\Users\dragon\AppData\Local\en-croissant\en-croissant.exe` (`103,297,536` bytes; backup at `en-croissant.exe.before-stage4-20261228`).

## Known caveats & recommended next steps (Stage 5 & remaining gaps)

1. **Opening-book metrics** (still `Planned`): reuse En Croissant's opening/reference lookup for consecutive book move length, opening mistakes, and performance grouped by ECO/opening name.
2. **Endgame material families** (still `Planned`): classify endgame positions (K+P, R+P, Q, other) using existing `get_game_phases` boundaries and report win/draw/loss rates from actual game `result` plus starting position advantage buckets.
3. **Stage 5 — Strategy indicators & Brilliant moves**:
   - Add transparent position proxies (mobility, king safety, pawn structure, space, piece activity) labeled clearly as indicators/estimates.
   - Keep **Brilliant sacrifices** stricter than "best move" using targeted MultiPV=2 re-search only on candidate sacrifice plies.
   - Optional: category rating estimates and a daily tactics trend chart.
4. **Refining motif accuracy**: if tuning any detector (e.g. tightening `free_piece` / `pin` or adding skewer/back-rank/promotion motifs), bump `TACTICS_RULES_VERSION` so `tactics_events` refreshes cleanly without re-running Stockfish on `reviewed_plies`.
5. **Pre-existing items carried from Stage 3**: `store.test.ts` (`should handle addAnalysis`) classification expectation from `02cd7578`, unused `btoi`/`lazy-regex` manifest warnings, and Windows build prerequisites (`aixchess.duckdb_extension` + `vcvars64.bat`, see `docs/stage-3-handoff.md`).

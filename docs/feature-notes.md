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

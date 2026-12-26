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

## Bulk review foundation (Stage 1)

- `src-tauri/src/advanced_stats.rs` owns schema version 1 for the separate SQLite review store. It keeps run configuration, source game fingerprints/status, and per-ply evaluation records outside the user's game database.
- `open_stats_database` creates or migrates the initial tables. `save_completed_game` writes a game's completion record and all its ply evaluations in one transaction.
- `src-tauri/src/chess.rs::review_positions` launches a fresh UCI process for one main line and analyzes each position at the requested depth. It does not borrow or mutate the regular analysis engine pool.
- Stage 1's review primitive accepts a starting FEN and UCI move sequence. PGN extraction, app command/UI wiring, batch resume controls, aggregation rules, and progress reporting are later stages. The current persistence test verifies schema creation and transactional game/ply storage; it does not launch a real engine binary.
- Review runs record engine path/name/options, budget kind/value, and rules version so results can be interpreted and invalidated deliberately when rules change.

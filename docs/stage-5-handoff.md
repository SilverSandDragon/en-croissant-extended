# Stage 5 Handoff Notes

This document summarizes the completed Stage 5 implementation (Openings, Endgames, Strategy, Brilliant Moves, plus related Game Review and UI fixes) on top of Stage 4 (`68c435cb`).

## What was completed in Stage 5

1. **O(1) ECO opening lookup by FEN** (`src-tauri/src/opening.rs`)
   - Added `lookup_opening_by_fen(fen)` backed by an `OPENING_MAP` keyed by the first 4 FEN fields across `a.tsv`–`e.tsv` and `frc.tsv`, matching transpositions cleanly.

2. **Derived insights engine & additive accumulators** (`src-tauri/src/advanced_stats_insights.rs`)
   - `INSIGHTS_RULES_VERSION = 3` (independent of `REVIEW_RULES_VERSION = 2` and `TACTICS_RULES_VERSION = 1` so rules can evolve without re-running Stockfish or recomputing tactics).
   - Stores additive `HarmonicAcc { count, sum_inv, sum_cpl }` per game so timeframe, opening-family, and pawn-structure filters stay mathematically exact.
   - **Openings**: consecutive book moves, opening mistakes (`>= 100 cp` or `>= 10%` win-chance loss within `book_plies + 2`), opening accuracy, and performance grouped by opening family (stripping `: variation`).
   - **Endgames**: outcomes from better/equal/worse starting eval (`|eval| >= 150 cp`) with win % and hold % (W+D), plus accuracy by material family (`king_and_pawn`, `rook_and_pawn`, `queen`, `other`).
   - **Strategy**: 6 transparent position-proxy indicators (`active_piece`, `attacking`, `defending`, `overall`, `pawn_structure`, `space_advantage`) with an `All / Open / Semi-Open / Closed` pawn-structure filter based on remaining central (`d`/`e`) pawns near move 10.
   - **Brilliant Moves & Underpromotions**:
     - `v2`: legal-capture Static Exchange Evaluation (`see_gain_on_square`, king sentinel `100`) so protected pieces (including next to the enemy king) are never flagged as sacrifices.
     - `v3`: detects engine-best underpromotions (`=N`, `=B`, `=R`, allowing checkmates and `prev_cp > 500` stalemate-avoiding moves) alongside piece sacrifices (`cpl <= 25`, `eval >= 0.00`, `-150 <= prev_cp <= 500`, `ply >= 8`).
     - `classify_sacrifice_type(fen, move_uci)` derives labels on the fly with zero schema migration: `Queen sacrifice`, `Rook sacrifice`, `Exchange sacrifice` (rook capturing knight/bishop), `Bishop sacrifice`, `Knight sacrifice`, `Pawn sacrifice`, `Underpromotion`.
     - `aggregate_insights` populates `brilliant_type_counts` across all unfiltered candidates in the active timeframe before applying `sacrifice_filter` and truncating to 60.

3. **Versioned SQLite cache & commands** (`src-tauri/src/advanced_stats.rs`, `src-tauri/src/db/mod.rs`, `src-tauri/src/main.rs`)
   - Added `game_insights` and `brilliant_candidates` tables keyed by `rules_version` (`INSIGHTS_RULES_VERSION`) plus `insights_rules_version` in `stats_meta`.
   - Added and registered `get_insights_summary`, `compute_insights_stats` (supporting `startDate`, `endDate`, `structureFilter`, `sacrificeFilter`), and `db::get_db_game` (returns full `NormalizedGame` for **View game**).

4. **Regular Game Review alignment** (`src-tauri/src/chess.rs`, `src/utils/score.ts`)
   - `run_analysis` now uses `detect_brilliant_sacrifice >= 2 || underpromo || prev_eval > cur_eval + 200` (raised from `100`).
   - `getAnnotation` guards `"!!"` with `is_sacrifice && nextCP >= 0 && prevEval.prevCP >= -150 && prevEval.prevCP <= 500`.

5. **UI connections & fixes**
   - `src/components/advanced-stats/AdvancedStatsPage.tsx` & `src/components/advanced-stats/BrilliantBoard.module.css`:
     - Connected **Openings**, **Endgames**, **Strategy**, and **Brilliant Moves** tabs, plus live brilliant sacrifice count on **Tactics**.
     - Added total brilliant badge, `Insights v3` + `Heuristic · MultiPV=1` badges, dynamic category filter buttons (hiding zero-count categories), color-coded sacrifice/underpromotion badges (`Promo =N/B/R` or `Sac ≥N`), and game date.
     - Native 2D/3D `Chessground` previews honoring the user's chosen board theme, piece set, and 3D mode (fixed 3D sizing bug caused by `.cg-wrap` `content-box` + inline `padding-bottom: 91%`). Shows the position **after** the move with teal `lastMove`, green origin→dest arrow, and `!!` `<MoveClassBadge />` on the destination square.
     - Added **View game** button opening the game in the Board tab at `Array(item.ply + 1).fill(0)`.
   - `src/components/common/EvalChart.tsx`: added a hover `<Tooltip>` on the disabled **WDL** segment explaining that `UCI_ShowWDL` must be enabled in engine settings.
   - `src/components/settings/FontSizeSlider.tsx`, `src/components/settings/SettingsSwitch.tsx`, `src/styles/global.css`, `index.html`: fixed Windows WebView2 Mantine v9 Switch thumb/label positioning (explicit `left`/`margin` rules overriding LightningCSS `:not(:lang(...))` logical-property rewrites), `withThumbIndicator={false}`, `lang="en"`, and non-overlapping Font Size slider labels.

## Key files map

| File | Role |
| --- | --- |
| `src-tauri/src/opening.rs` | O(1) `lookup_opening_by_fen` transposition lookup |
| `src-tauri/src/advanced_stats_insights.rs` | Stage 5 insights engine, SEE sacrifice detector, underpromotion detection, `classify_sacrifice_type`, unit tests |
| `src-tauri/src/advanced_stats.rs` | `game_insights` / `brilliant_candidates` cache tables, `get_insights_summary`, `compute_insights_stats` |
| `src-tauri/src/db/mod.rs` | `get_db_game` for opening reviewed games in the Board tab |
| `src-tauri/src/chess.rs` | Shared SEE + underpromotion flag in regular `run_analysis` |
| `src/utils/score.ts` | Tightened `"!!"` guard in regular Game Review |
| `src/components/advanced-stats/AdvancedStatsPage.tsx` | Live Openings, Endgames, Strategy, and Brilliant Moves tabs + filter bar + View game |
| `src/components/advanced-stats/BrilliantBoard.module.css` | 2D/3D `Chessground` sizing fix inside cards |
| `src/components/common/EvalChart.tsx` | Hover tooltip on disabled WDL button (`UCI_ShowWDL`) |
| `src/components/settings/FontSizeSlider.tsx`, `SettingsSwitch.tsx`, `src/styles/global.css`, `index.html` | Mantine v9 WebView2 Switch & Slider UI fixes |

## Verification completed

- **Rust tests** (`cargo test --manifest-path src-tauri/Cargo.toml advanced_stats`): **31 passed, 0 failed, 0 warnings** (`0.15s`), covering opening lookup, endgame families, pawn-structure buckets, additive harmonic accumulators, SEE protected-queen exclusion, sacrifice/exchange/underpromotion classification, underpromotion detection, and category filtering preserving unfiltered counts.
- **Frontend**: `npm.cmd run build-vite` (`tsc --noEmit && vite build`) passed cleanly.
- **Live dataset check** (`SilverMaxime_chesscom.duckdb`, `2,982` games, `All time` under `Insights v3`):
  - **88** total brilliant candidates: `Queen sacrifice (18)`, `Rook sacrifice (5)`, `Exchange sacrifice (15)`, `Bishop sacrifice (15)`, `Knight sacrifice (35)`, `Underpromotion (0)`, `Pawn sacrifice (0)`.
  - Verified visually: Settings Switch ON/OFF thumb & label, Font Size slider marks, 2D & 3D Brilliant preview boards with post-move `!!` badge & origin→dest arrow, category filter bar, **View game**, and Report WDL tooltip.
- **Installed binary**: Release build installed at `C:\Users\dragon\AppData\Local\en-croissant\en-croissant.exe` (`103,852,544` bytes; backup at `en-croissant.exe.before-underpromo-filter-20261228`).

## Known caveats & optional follow-ups

1. **MultiPV=2 uniqueness verification**: bulk review runs at `MultiPV=1`, so Brilliant Moves are explicitly labeled `Heuristic · MultiPV=1`. A targeted `MultiPV=2` re-search pass over only the ~88 candidate plies would verify true uniqueness against the 2nd-best move in a few seconds.
2. **Pawn sacrifices & promotion filtering**: `detect_brilliant_sacrifice` requires `piece_val >= 3`, so unpromoted pawn sacrifices are not flagged. Queen promotions onto attacked squares (e.g., `a7a8q`) can appear under `Queen sacrifice` when Stockfish rates losing the promoted queen as best.
3. **Report WDL graph**: Stockfish leaves `UCI_ShowWDL` disabled by default; turn it on in **Engines → Stockfish** to populate WDL data on future game reports.
4. **Pre-existing items carried from Stage 3**: `src/utils/tests/store.test.ts` (`should handle addAnalysis`) classification expectation from `02cd7578`, unused `btoi`/`lazy-regex` warnings in `src-tauri/Cargo.toml`, and Windows build prerequisites (`aixchess.duckdb_extension` + `vcvars64.bat`, see `docs/stage-3-handoff.md`).

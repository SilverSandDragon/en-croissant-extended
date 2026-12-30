import {
  Alert,
  Badge,
  Button,
  Card,
  Checkbox,
  Divider,
  Group,
  Loader,
  MultiSelect,
  Paper,
  Progress,
  ScrollArea,
  SegmentedControl,
  Select,
  SimpleGrid,
  Stack,
  Table,
  Tabs,
  Text,
  Title,
} from "@mantine/core";
import {
  IconArrowRight,
  IconBook,
  IconBulb,
  IconCalendarStats,
  IconCheck,
  IconChevronRight,
  IconExternalLink,
  IconEye,
  IconListNumbers,
  IconPuzzle,
  IconRefresh,
  IconSchool,
  IconSparkles,
  IconTargetArrow,
  IconX,
} from "@tabler/icons-react";
import { useNavigate } from "@tanstack/react-router";
import { invoke } from "@tauri-apps/api/core";
import { appDataDir, join } from "@tauri-apps/api/path";
import { parseUci } from "chessops";
import { makeFen } from "chessops/fen";
import { makeSan } from "chessops/san";
import { useAtom, useAtomValue } from "jotai";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import useSWR from "swr";
import { commands, type NormalizedGame, type PuzzleDatabaseInfo } from "@/bindings";
import { activeTabAtom, sessionsAtom, tabsAtom } from "@/state/atoms";
import { positionFromFen } from "@/utils/chessops";
import { getDatabases, type SuccessDatabaseInfo } from "@/utils/db";
import { getPuzzleDatabases } from "@/utils/puzzles";
import type { Session } from "@/utils/session";
import { createTab } from "@/utils/tabs";
import { InteractiveChessBoard, uciArrowShape } from "./InteractiveChessBoard";
import { OpeningCourseTrainer } from "./OpeningCourseTrainer";

interface LearningMotifWeakness {
  motif: string;
  label: string;
  lichessTheme: string | null;
  found: number;
  missed: number;
  allowed: number;
  opportunities: number;
  conversionPct: number;
}

interface LearningOpeningWeakness {
  family: string;
  games: number;
  wins: number;
  draws: number;
  losses: number;
  scorePct: number;
  accuracy: number | null;
  avgBookMoves: number;
  avgMistakes: number;
}

interface LearningPhaseSummary {
  phase: string;
  label: string;
  accuracy: number | null;
  avgCpl: number | null;
  moveCount: number;
}

interface LearningRecommendation {
  priority: number;
  category: string;
  title: string;
  reason: string;
  actionKind: string;
  actionTarget: string;
  lichessTheme: string | null;
}

interface LearningPlan {
  mode: string;
  timeControl: string;
  detectedPlayer: string | null;
  gamesConsidered: number;
  totalReviewedInFilter: number;
  dateRangeLabel: string;
  overallAccuracy: number | null;
  overallAvgCpl: number | null;
  phases: LearningPhaseSummary[];
  weakestMotifs: LearningMotifWeakness[];
  weakestOpenings: LearningOpeningWeakness[];
  allOpeningFamilies: string[];
  recommendations: LearningRecommendation[];
}

interface CustomPuzzleItem {
  gameId: number;
  ply: number;
  mover: string;
  motif: string;
  motifLabel: string;
  lichessTheme: string | null;
  outcome: string;
  fen: string;
  solutionUci: string;
  solutionSan: string;
  pvUci: string;
  cpSwing: number;
  gameDate: string | null;
}

interface OpeningPracticeLine {
  gameId: number;
  openingFamily: string;
  openingName: string;
  eco: string;
  deviationPly: number;
  mover: string;
  fenBefore: string;
  playedUci: string;
  playedSan: string;
  bestUci: string;
  bestSan: string;
  lineSan: string[];
  reason: string;
  cpLoss: number;
  occurrences: number;
  gameDate: string | null;
}

interface LichessPuzzleState {
  id: number;
  rating: number;
  themes: string[];
  initialFen: string;
  currentFen: string;
  moves: string[];
  stepIndex: number; // next move expected in `moves`
  orientation: "white" | "black";
  lastMove?: [string, string];
  status: "solving" | "wrong" | "solved" | "revealed";
  feedback: string | null;
}

const TIME_CONTROLS = [
  { value: "all", label: "All time controls" },
  { value: "bullet", label: "Bullet" },
  { value: "blitz", label: "Blitz" },
  { value: "rapid", label: "Rapid" },
  { value: "classical", label: "Classical" },
  { value: "daily", label: "Daily" },
];

const MOTIF_FILTER_OPTIONS = [
  { value: "all", label: "All missed tactics" },
  { value: "checkmate", label: "Checkmates" },
  { value: "fork", label: "Forks" },
  { value: "pawn_fork", label: "Pawn forks" },
  { value: "pin", label: "Pins" },
  { value: "absolute_pin", label: "Absolute pins" },
  { value: "relative_pin", label: "Relative pins" },
  { value: "skewer", label: "Skewers" },
  { value: "discovery", label: "Discoveries" },
  { value: "double_check", label: "Double checks" },
  { value: "free_piece", label: "Free pieces" },
  { value: "removes_defender", label: "Removes defender" },
  { value: "trapped_piece", label: "Trapped pieces" },
  { value: "weak_back_rank", label: "Weak back rank" },
  { value: "x_ray", label: "X-rays" },
  { value: "interference", label: "Interference" },
  { value: "deflection", label: "Deflection / decoy" },
  { value: "overloaded_defender", label: "Overloaded defender" },
  { value: "zwischenzug", label: "Zwischenzug" },
  { value: "discovered_check", label: "Discovered checks" },
];

const LICHESS_THEME_OPTIONS = [
  { value: "", label: "All themes" },
  { value: "fork", label: "Fork" },
  { value: "pin", label: "Pin" },
  { value: "skewer", label: "Skewer" },
  { value: "discoveredAttack", label: "Discovered attack" },
  { value: "doubleCheck", label: "Double check" },
  { value: "hangingPiece", label: "Hanging piece" },
  { value: "capturingDefender", label: "Capturing defender" },
  { value: "trappedPiece", label: "Trapped piece" },
  { value: "backRankMate", label: "Back-rank mate" },
  { value: "xRayAttack", label: "X-ray attack" },
  { value: "interference", label: "Interference" },
  { value: "mateIn1", label: "Mate in 1" },
  { value: "mateIn2", label: "Mate in 2" },
  { value: "sacrifice", label: "Sacrifice" },
  { value: "endgame", label: "Endgame" },
  { value: "advancedPawn", label: "Advanced pawn" },
  { value: "underPromotion", label: "Underpromotion" },
  { value: "clearance", label: "Clearance" },
  { value: "deflection", label: "Deflection" },
  { value: "overloading", label: "Overloaded defender" },
  { value: "intermezzo", label: "Zwischenzug (Intermezzo)" },
  { value: "discoveredCheck", label: "Discovered check" },
];

function getLast30DaysRange(): { startDate: string; endDate: string } {
  const end = new Date();
  const start = new Date();
  start.setDate(end.getDate() - 29);
  const fmt = (d: Date) => {
    const y = d.getFullYear();
    const m = String(d.getMonth() + 1).padStart(2, "0");
    const day = String(d.getDate()).padStart(2, "0");
    return `${y}-${m}-${day}`;
  };
  return { startDate: fmt(start), endDate: fmt(end) };
}

function resolveLinkedRating(
  sessions: Session[],
  filename: string | undefined,
  timeControl: string,
): { elo: number; label: string } | null {
  if (!filename) return null;
  const lowerFile = filename.toLowerCase();
  const pickBucket = (available: Partial<Record<string, number | undefined>>): string | null => {
    if (timeControl !== "all" && available[timeControl] != null) return timeControl;
    for (const fallback of ["rapid", "blitz", "bullet", "classical", "daily"]) {
      if (available[fallback] != null) return fallback;
    }
    return null;
  };
  for (const session of sessions) {
    if (session.chessCom?.username) {
      const expected = `${session.chessCom.username.toLowerCase()}_chesscom.duckdb`;
      if (lowerFile === expected) {
        const s = session.chessCom.stats;
        const map: Partial<Record<string, number | undefined>> = {
          bullet: s.chess_bullet?.last.rating,
          blitz: s.chess_blitz?.last.rating,
          rapid: s.chess_rapid?.last.rating,
          daily: s.chess_daily?.last.rating,
        };
        const bucket = pickBucket(map);
        const elo = bucket ? map[bucket] : undefined;
        if (elo != null && elo > 0) {
          return { elo, label: `${session.chessCom.username} · ${bucket} ${elo}` };
        }
      }
    }
    if (session.lichess?.account) {
      const expected = `${session.lichess.account.username.toLowerCase()}_lichess.duckdb`;
      if (lowerFile === expected) {
        const p = session.lichess.account.perfs;
        const map: Partial<Record<string, number | undefined>> = {
          bullet: p?.bullet?.rating,
          blitz: p?.blitz?.rating,
          rapid: p?.rapid?.rating,
          classical: p?.classical?.rating,
          daily: p?.correspondence?.rating,
        };
        const bucket = pickBucket(map);
        const elo = bucket ? map[bucket] : undefined;
        if (elo != null && elo > 0) {
          return { elo, label: `${session.lichess.account.username} · ${bucket} ${elo}` };
        }
      }
    }
  }
  return null;
}

function applyUciToFen(fen: string, uci: string): { fen: string; san: string } | null {
  const [pos] = positionFromFen(fen);
  if (!pos) return null;
  const mv = parseUci(uci);
  if (!mv) return null;
  try {
    const san = makeSan(pos, mv);
    pos.play(mv);
    return { fen: makeFen(pos.toSetup()), san };
  } catch {
    return null;
  }
}

function loadJsonSet(key: string): Set<string> {
  try {
    const raw = localStorage.getItem(key);
    if (!raw) return new Set();
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? new Set(parsed.filter((x) => typeof x === "string")) : new Set();
  } catch {
    return new Set();
  }
}

function loadJsonArray(key: string): string[] {
  try {
    const raw = localStorage.getItem(key);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed.filter((x) => typeof x === "string") : [];
  } catch {
    return [];
  }
}

export default function LearningPage() {
  const navigate = useNavigate();
  const sessions = useAtomValue(sessionsAtom);
  const [, setTabs] = useAtom(tabsAtom);
  const [, setActiveTab] = useAtom(activeTabAtom);
  const statsPathRef = useRef<string | null>(null);

  const { data: databases = [] } = useSWR("databases", getDatabases);
  const usableDatabases = useMemo(
    () => databases.filter((db): db is SuccessDatabaseInfo => db.type === "success"),
    [databases],
  );
  const { data: puzzleDbs = [] } = useSWR<PuzzleDatabaseInfo[]>(
    "learning-puzzle-dbs",
    getPuzzleDatabases,
  );

  const [selectedDbFile, setSelectedDbFile] = useState<string>(
    () => localStorage.getItem("advanced-stats-favorite-db") ?? "",
  );
  const [timeControl, setTimeControl] = useState<string>(
    () => localStorage.getItem("advanced-stats-time-control") ?? "all",
  );
  const [activeSubTab, setActiveSubTab] = useState<string>("plan");

  // Auto-select first usable database if favorite is absent.
  const database = useMemo(() => {
    if (!usableDatabases.length) return null;
    return usableDatabases.find((d) => d.file === selectedDbFile) ?? usableDatabases[0];
  }, [usableDatabases, selectedDbFile]);

  const linkedRating = useMemo(
    () => resolveLinkedRating(sessions, database?.filename, timeControl),
    [sessions, database?.filename, timeControl],
  );

  const getStatsPath = useCallback(async () => {
    if (!statsPathRef.current) {
      statsPathRef.current = await join(await appDataDir(), "advanced-stats.sqlite");
    }
    return statsPathRef.current;
  }, []);

  // --- Learn Plan state ---
  const [planMode, setPlanMode] = useState<"last_30_days" | "last_100_games">("last_100_games");
  const [plan, setPlan] = useState<LearningPlan | null>(null);
  const [planLoading, setPlanLoading] = useState(false);
  const [planError, setPlanError] = useState<string | null>(null);

  const loadPlan = useCallback(
    async (mode: "last_30_days" | "last_100_games") => {
      if (!database) return;
      setPlanMode(mode);
      setPlanLoading(true);
      setPlanError(null);
      try {
        const statsPath = await getStatsPath();
        const range: { startDate?: string; endDate?: string } =
          mode === "last_30_days" ? getLast30DaysRange() : {};
        const result = await invoke<LearningPlan>("get_learning_plan", {
          sourceDatabase: database.file,
          statsPath,
          mode,
          timeControl,
          startDate: range.startDate ?? null,
          endDate: range.endDate ?? null,
        });
        setPlan(result);
      } catch (err) {
        setPlanError(String(err));
      } finally {
        setPlanLoading(false);
      }
    },
    [database, getStatsPath, timeControl],
  );

  // Load initial plan on database/time-control ready so opening families & overview populate immediately.
  useEffect(() => {
    if (database) {
      void loadPlan(planMode);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [database?.file, timeControl]);

  // --- Open game helper ---
  const [openingGameKey, setOpeningGameKey] = useState<string | null>(null);
  const openGameAtPly = useCallback(
    async (gameId: number, ply: number) => {
      if (!database) return;
      const key = `${gameId}-${ply}`;
      setOpeningGameKey(key);
      try {
        const game = await invoke<NormalizedGame | null>("get_db_game", {
          file: database.file,
          gameId,
        });
        if (!game) return;
        await createTab({
          tab: {
            name: `${game.white} - ${game.black}`,
            type: "analysis",
          },
          setTabs,
          setActiveTab,
          pgn: game.moves,
          headers: game,
          gameOrigin: {
            kind: "database",
            database: database.file,
            gameId: game.id,
          },
          position: Array(Math.max(0, ply)).fill(0),
        });
        void navigate({ to: "/" });
      } finally {
        setOpeningGameKey(null);
      }
    },
    [database, navigate, setActiveTab, setTabs],
  );

  // --- Custom Puzzles state (Own games vs Lichess themed) ---
  const [puzzleSource, setPuzzleSource] = useState<"own" | "lichess">("own");
  const [motifFilter, setMotifFilter] = useState<string>("all");
  const [ownPuzzles, setOwnPuzzles] = useState<CustomPuzzleItem[]>([]);
  const [ownLoading, setOwnLoading] = useState(false);
  const [ownError, setOwnError] = useState<string | null>(null);
  const [ownIndex, setOwnIndex] = useState(0);
  const [ownStatus, setOwnStatus] = useState<"solving" | "wrong" | "solved" | "revealed">("solving");
  const [ownFeedback, setOwnFeedback] = useState<string | null>(null);
  const [ownShowHint, setOwnShowHint] = useState(false);
  const [ownSolvedKeys, setOwnSolvedKeys] = useState<Set<string>>(
    () => loadJsonSet("learning-solved-own-puzzles"),
  );

  const loadOwnPuzzles = useCallback(
    async (motif = motifFilter) => {
      if (!database) return;
      setOwnLoading(true);
      setOwnError(null);
      try {
        const statsPath = await getStatsPath();
        const range: { startDate?: string; endDate?: string } =
          planMode === "last_30_days" ? getLast30DaysRange() : {};
        const items = await invoke<CustomPuzzleItem[]>("get_custom_puzzles", {
          sourceDatabase: database.file,
          statsPath,
          motifFilter: motif,
          mode: planMode,
          timeControl,
          startDate: range.startDate ?? null,
          endDate: range.endDate ?? null,
          limit: 50,
        });
        setOwnPuzzles(items);
        setOwnIndex(0);
        setOwnStatus("solving");
        setOwnFeedback(null);
        setOwnShowHint(false);
      } catch (err) {
        setOwnError(String(err));
      } finally {
        setOwnLoading(false);
      }
    },
    [database, getStatsPath, motifFilter, planMode, timeControl],
  );

  useEffect(() => {
    if (activeSubTab === "puzzles" && puzzleSource === "own" && database) {
      void loadOwnPuzzles(motifFilter);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeSubTab, puzzleSource, motifFilter, database?.file, timeControl, planMode]);

  const currentOwnPuzzle = ownPuzzles[ownIndex] ?? null;

  const handleOwnMove = (uci: string): boolean => {
    if (!currentOwnPuzzle || ownStatus === "solved" || ownStatus === "revealed") return true;
    const expected = currentOwnPuzzle.solutionUci;
    const match =
      uci === expected ||
      (expected.length === 4 && uci.startsWith(expected)) ||
      (uci.length === 4 && expected.startsWith(uci));
    if (match) {
      setOwnStatus("solved");
      setOwnShowHint(false);
      setOwnFeedback(`Correct! ${currentOwnPuzzle.solutionSan} finds the ${currentOwnPuzzle.motifLabel.toLowerCase()}.`);
      const next = new Set(ownSolvedKeys);
      next.add(`${currentOwnPuzzle.gameId}-${currentOwnPuzzle.ply}`);
      setOwnSolvedKeys(next);
      localStorage.setItem("learning-solved-own-puzzles", JSON.stringify([...next]));
      return true;
    } else {
      setOwnStatus("wrong");
      setOwnFeedback("Not the best move here — try again or click Hint.");
      return false;
    }
  };

  // --- Lichess themed puzzles ---
  const [selectedPuzzleDb, setSelectedPuzzleDb] = useState<string>("");
  const [lichessTheme, setLichessTheme] = useState<string>("");
  const [lichessPuzzle, setLichessPuzzle] = useState<LichessPuzzleState | null>(null);
  const [lichessLoading, setLichessLoading] = useState(false);
  const [lichessError, setLichessError] = useState<string | null>(null);
  const [lichessShowHint, setLichessShowHint] = useState(false);
  const [lichessSolvedCount, setLichessSolvedCount] = useState(0);

  const activePuzzleDb = useMemo(() => {
    if (!puzzleDbs.length) return null;
    return puzzleDbs.find((d) => d.path === selectedPuzzleDb) ?? puzzleDbs[0];
  }, [puzzleDbs, selectedPuzzleDb]);

  const loadNextLichessPuzzle = useCallback(
    async (themeOverride?: string) => {
      if (!activePuzzleDb) return;
      const targetTheme = themeOverride !== undefined ? themeOverride : lichessTheme;
      setLichessLoading(true);
      setLichessError(null);
      setLichessShowHint(false);
      try {
        const baseElo = linkedRating?.elo ?? 1300;
        const minRating = Math.max(400, baseElo - 250);
        const maxRating = Math.min(3000, baseElo + 250);
        const res = await commands.getPuzzle(
          activePuzzleDb.path,
          minRating,
          maxRating,
          targetTheme || null,
        );
        if (res.status === "error") {
          setLichessError(res.error);
          setLichessPuzzle(null);
          return;
        }
        const p = res.data;
        const moves = p.moves.trim().split(/\s+/).filter(Boolean);
        if (!moves.length) {
          setLichessError("Puzzle has no moves.");
          return;
        }
        // In Lichess puzzle DBs, moves[0] is the opponent's blunder/setup move.
        const afterSetup = applyUciToFen(p.fen, moves[0]);
        if (!afterSetup) {
          setLichessError("Failed to apply puzzle setup move.");
          return;
        }
        const [posAfter] = positionFromFen(afterSetup.fen);
        const orientation = posAfter?.turn === "black" ? "black" : "white";
        setLichessPuzzle({
          id: p.id,
          rating: p.rating,
          themes: targetTheme ? [targetTheme] : [],
          initialFen: p.fen,
          currentFen: afterSetup.fen,
          moves,
          stepIndex: 1,
          orientation,
          lastMove: [moves[0].slice(0, 2), moves[0].slice(2, 4)],
          status: "solving",
          feedback: null,
        });
      } catch (err) {
        setLichessError(String(err));
      } finally {
        setLichessLoading(false);
      }
    },
    [activePuzzleDb, lichessTheme, linkedRating?.elo],
  );

  useEffect(() => {
    if (activeSubTab === "puzzles" && puzzleSource === "lichess" && activePuzzleDb && !lichessPuzzle && !lichessLoading) {
      void loadNextLichessPuzzle(lichessTheme);
    }
  }, [activeSubTab, puzzleSource, activePuzzleDb, lichessPuzzle, lichessLoading, lichessTheme, loadNextLichessPuzzle]);

  const handleLichessMove = (uci: string): boolean => {
    if (!lichessPuzzle || lichessPuzzle.status === "solved" || lichessPuzzle.status === "revealed") return true;
    const expected = lichessPuzzle.moves[lichessPuzzle.stepIndex];
    if (!expected) return true;
    if (uci !== expected) {
      setLichessPuzzle({
        ...lichessPuzzle,
        status: "wrong",
        feedback: "Not quite — try another move or ask for a hint.",
      });
      return false;
    }
    const afterPlayer = applyUciToFen(lichessPuzzle.currentFen, uci);
    if (!afterPlayer) return false;
    setLichessShowHint(false);
    const nextIdx = lichessPuzzle.stepIndex + 1;
    if (nextIdx >= lichessPuzzle.moves.length) {
      setLichessSolvedCount((c) => c + 1);
      setLichessPuzzle({
        ...lichessPuzzle,
        currentFen: afterPlayer.fen,
        stepIndex: nextIdx,
        lastMove: [uci.slice(0, 2), uci.slice(2, 4)],
        status: "solved",
        feedback: `Solved! (${afterPlayer.san})`,
      });
      return true;
    }
    // Auto-play opponent's reply.
    const oppUci = lichessPuzzle.moves[nextIdx];
    const afterOpp = applyUciToFen(afterPlayer.fen, oppUci);
    if (!afterOpp) {
      setLichessSolvedCount((c) => c + 1);
      setLichessPuzzle({
        ...lichessPuzzle,
        currentFen: afterPlayer.fen,
        stepIndex: nextIdx,
        status: "solved",
        feedback: `Solved! (${afterPlayer.san})`,
      });
      return true;
    }
    setLichessPuzzle({
      ...lichessPuzzle,
      currentFen: afterOpp.fen,
      stepIndex: nextIdx + 1,
      lastMove: [oppUci.slice(0, 2), oppUci.slice(2, 4)],
      status: "solving",
      feedback: `Good (${afterPlayer.san})! Keep going...`,
    });
    return true;
  };

  // --- Opening Practicer state ---
  const [openingMode, setOpeningMode] = useState<"courses" | "deviations">(
    () =>
      localStorage.getItem("learning-opening-mode") === "deviations"
        ? "deviations"
        : "courses",
  );
  const [courseJumpFamily, setCourseJumpFamily] = useState<string | null>(null);
  const [selectedOpenings, setSelectedOpenings] = useState<string[]>(() =>
    loadJsonArray("learning-selected-openings"),
  );
  const [practiceLines, setPracticeLines] = useState<OpeningPracticeLine[]>([]);
  const [practiceLoading, setPracticeLoading] = useState(false);
  const [practiceError, setPracticeError] = useState<string | null>(null);
  const [practiceIndex, setPracticeIndex] = useState(0);
  const [practiceStatus, setPracticeStatus] = useState<"solving" | "wrong" | "solved" | "revealed">("solving");
  const [practiceFeedback, setPracticeFeedback] = useState<string | null>(null);
  const [practiceShowHint, setPracticeShowHint] = useState(false);
  const [masteredLines, setMasteredLines] = useState<Set<string>>(() =>
    loadJsonSet("learning-mastered-openings"),
  );

  // Pre-seed selected openings with user's top 2 played families if empty.
  useEffect(() => {
    if (selectedOpenings.length === 0 && plan?.allOpeningFamilies?.length) {
      const defaults = plan.allOpeningFamilies.slice(0, 2);
      setSelectedOpenings(defaults);
      localStorage.setItem("learning-selected-openings", JSON.stringify(defaults));
    }
  }, [plan?.allOpeningFamilies, selectedOpenings.length]);

  const loadPracticeLines = useCallback(
    async (families = selectedOpenings) => {
      if (!database || families.length === 0) {
        setPracticeLines([]);
        return;
      }
      setPracticeLoading(true);
      setPracticeError(null);
      try {
        const statsPath = await getStatsPath();
        const lines = await invoke<OpeningPracticeLine[]>("get_opening_practice_lines", {
          sourceDatabase: database.file,
          statsPath,
          families,
          timeControl,
          limit: 60,
        });
        setPracticeLines(lines);
        setPracticeIndex(0);
        setPracticeStatus("solving");
        setPracticeFeedback(null);
        setPracticeShowHint(false);
      } catch (err) {
        setPracticeError(String(err));
      } finally {
        setPracticeLoading(false);
      }
    },
    [database, getStatsPath, selectedOpenings, timeControl],
  );

  useEffect(() => {
    if (activeSubTab === "openings" && database && selectedOpenings.length > 0) {
      void loadPracticeLines(selectedOpenings);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeSubTab, database?.file, selectedOpenings, timeControl]);

  const currentLine = practiceLines[practiceIndex] ?? null;
  const lineKey = (l: OpeningPracticeLine) => `${l.fenBefore}|${l.bestUci}`;

  const handlePracticeMove = (uci: string): boolean => {
    if (!currentLine || practiceStatus === "solved" || practiceStatus === "revealed") return true;
    if (uci === currentLine.bestUci) {
      setPracticeStatus("solved");
      setPracticeShowHint(false);
      setPracticeFeedback(
        `Nailed it! ${currentLine.bestSan} is the recommended move (instead of ${currentLine.playedSan}).`,
      );
      const next = new Set(masteredLines);
      next.add(lineKey(currentLine));
      setMasteredLines(next);
      localStorage.setItem("learning-mastered-openings", JSON.stringify([...next]));
      return true;
    } else {
      setPracticeStatus("wrong");
      setPracticeFeedback(
        uci === currentLine.playedUci
          ? `That's the exact move you played (${currentLine.playedSan})! Find the stronger alternative.`
          : "Not the recommended line here — try again or click Hint.",
      );
      return false;
    }
  };

  const toggleMastered = (l: OpeningPracticeLine) => {
    const key = lineKey(l);
    const next = new Set(masteredLines);
    if (next.has(key)) next.delete(key);
    else next.add(key);
    setMasteredLines(next);
    localStorage.setItem("learning-mastered-openings", JSON.stringify([...next]));
  };

  const handleRecommendationAction = (rec: LearningRecommendation) => {
    if (rec.actionKind === "custom_puzzles") {
      setPuzzleSource("own");
      setMotifFilter(rec.actionTarget || "all");
      setActiveSubTab("puzzles");
    } else if (rec.actionKind === "lichess_puzzles") {
      setPuzzleSource("lichess");
      setLichessTheme(rec.lichessTheme ?? "");
      setLichessPuzzle(null);
      setActiveSubTab("puzzles");
    } else if (rec.actionKind === "opening_practice") {
      const target = rec.actionTarget;
      if (target && !selectedOpenings.includes(target)) {
        const updated = [...new Set([target, ...selectedOpenings])];
        setSelectedOpenings(updated);
        localStorage.setItem("learning-selected-openings", JSON.stringify(updated));
      }
      setOpeningMode("deviations");
      localStorage.setItem("learning-opening-mode", "deviations");
      setActiveSubTab("openings");
    } else if (rec.actionKind === "endgames") {
      void navigate({ to: "/advanced-stats" });
    }
  };

  const masteredInQueue = useMemo(
    () => practiceLines.filter((l) => masteredLines.has(lineKey(l))).length,
    [practiceLines, masteredLines],
  );

  const ownSolvedInQueue = useMemo(
    () => ownPuzzles.filter((p) => ownSolvedKeys.has(`${p.gameId}-${p.ply}`)).length,
    [ownPuzzles, ownSolvedKeys],
  );

  // Shapes for active boards
  const ownShapes = useMemo(() => {
    if (!currentOwnPuzzle) return [];
    const shapes = [];
    if (ownShowHint || ownStatus === "revealed" || ownStatus === "solved") {
      const arrow = uciArrowShape(
        currentOwnPuzzle.solutionUci,
        ownStatus === "solved" ? "green" : "blue",
      );
      if (arrow) shapes.push(arrow);
    }
    return shapes;
  }, [currentOwnPuzzle, ownShowHint, ownStatus]);

  const lichessShapes = useMemo(() => {
    if (!lichessPuzzle) return [];
    const nextMove = lichessPuzzle.moves[lichessPuzzle.stepIndex];
    if (!nextMove) return [];
    if (lichessShowHint || lichessPuzzle.status === "revealed") {
      const arrow = uciArrowShape(nextMove, "blue");
      return arrow ? [arrow] : [];
    }
    return [];
  }, [lichessPuzzle, lichessShowHint]);

  const practiceShapes = useMemo(() => {
    if (!currentLine) return [];
    const shapes = [];
    if (practiceStatus === "revealed" || practiceStatus === "solved") {
      const played = uciArrowShape(currentLine.playedUci, "red");
      const best = uciArrowShape(currentLine.bestUci, "green");
      if (played) shapes.push(played);
      if (best) shapes.push(best);
    } else if (practiceShowHint) {
      const hint = uciArrowShape(currentLine.bestUci, "blue");
      if (hint) shapes.push(hint);
    }
    return shapes;
  }, [currentLine, practiceShowHint, practiceStatus]);

  const ownDisplayFen = useMemo(() => {
    if (!currentOwnPuzzle) return "";
    if (ownStatus === "solved" || ownStatus === "revealed") {
      return applyUciToFen(currentOwnPuzzle.fen, currentOwnPuzzle.solutionUci)?.fen ?? currentOwnPuzzle.fen;
    }
    return currentOwnPuzzle.fen;
  }, [currentOwnPuzzle, ownStatus]);

  const practiceDisplayFen = useMemo(() => {
    if (!currentLine) return "";
    if (practiceStatus === "solved" || practiceStatus === "revealed") {
      return applyUciToFen(currentLine.fenBefore, currentLine.bestUci)?.fen ?? currentLine.fenBefore;
    }
    return currentLine.fenBefore;
  }, [currentLine, practiceStatus]);

  return (
    <ScrollArea h="100vh" type="auto">
      <Stack p="lg" gap="md" maw={1320} mx="auto">
        <Group justify="space-between" align="flex-end" wrap="wrap" gap="sm">
          <Group gap="sm">
            <IconSchool size={28} />
            <div>
              <Title order={2} lh={1.1}>
                Learning Hub
              </Title>
              <Text size="sm" c="dimmed">
                Personalized training plan, tactical puzzles from your own games &amp; Lichess, and opening drills.
              </Text>
            </div>
          </Group>

          <Group gap="sm" wrap="wrap">
            <Select
              label="Database"
              size="xs"
              w={240}
              data={usableDatabases.map((d) => ({ value: d.file, label: d.title }))}
              value={database?.file ?? null}
              onChange={(val) => {
                if (!val) return;
                setSelectedDbFile(val);
                localStorage.setItem("advanced-stats-favorite-db", val);
              }}
              placeholder="Select database"
            />
            <Select
              label="Time control"
              size="xs"
              w={160}
              data={TIME_CONTROLS}
              value={timeControl}
              onChange={(val) => {
                if (!val) return;
                setTimeControl(val);
                localStorage.setItem("advanced-stats-time-control", val);
              }}
            />
            {linkedRating && (
              <Badge variant="light" color="grape" size="lg" mt={18}>
                {linkedRating.label}
              </Badge>
            )}
          </Group>
        </Group>

        {!database && (
          <Alert color="yellow" title="No game database selected">
            Add or open a player database in Databases, and analyze it in Advanced Stats to generate your learning plan.
          </Alert>
        )}

        <Tabs value={activeSubTab} onChange={(v) => v && setActiveSubTab(v)}>
          <Tabs.List>
            <Tabs.Tab value="plan" leftSection={<IconSparkles size={16} />}>
              Learn Plan
            </Tabs.Tab>
            <Tabs.Tab value="puzzles" leftSection={<IconPuzzle size={16} />}>
              Custom Puzzles
            </Tabs.Tab>
            <Tabs.Tab value="openings" leftSection={<IconBook size={16} />}>
              Opening Practicer
            </Tabs.Tab>
          </Tabs.List>

          {/* ======================== LEARN PLAN ======================== */}
          <Tabs.Panel value="plan" pt="md">
            <Stack gap="md">
              <Group justify="space-between" wrap="wrap" gap="sm">
                <Group gap="xs">
                  <Button
                    variant={planMode === "last_30_days" ? "filled" : "light"}
                    leftSection={<IconCalendarStats size={16} />}
                    loading={planLoading && planMode === "last_30_days"}
                    onClick={() => void loadPlan("last_30_days")}
                    disabled={!database}
                  >
                    Generate plan: Last 30 days
                  </Button>
                  <Button
                    variant={planMode === "last_100_games" ? "filled" : "light"}
                    leftSection={<IconListNumbers size={16} />}
                    loading={planLoading && planMode === "last_100_games"}
                    onClick={() => void loadPlan("last_100_games")}
                    disabled={!database}
                  >
                    Generate plan: Last 100 games
                  </Button>
                </Group>
                {plan && (
                  <Text size="xs" c="dimmed">
                    {plan.gamesConsidered} games analyzed ({plan.dateRangeLabel}) · {plan.totalReviewedInFilter} total in filter
                  </Text>
                )}
              </Group>

              {planError && (
                <Alert color="red" title="Could not build learning plan">
                  {planError}
                </Alert>
              )}

              {planLoading && !plan && (
                <Group justify="center" py="xl">
                  <Loader />
                </Group>
              )}

              {plan && plan.gamesConsidered === 0 && (
                <Alert color="blue" title="No reviewed games in this timeframe">
                  Try switching to &ldquo;Last 100 games&rdquo;, changing the time control filter, or running Analyze all in Advanced Stats.
                </Alert>
              )}

              {plan && plan.gamesConsidered > 0 && (
                <>
                  <SimpleGrid cols={{ base: 1, sm: 2, md: 4 }} spacing="sm">
                    <Paper withBorder p="sm" radius="md">
                      <Text size="xs" c="dimmed">
                        Overall accuracy
                      </Text>
                      <Text size="xl" fw={700}>
                        {plan.overallAccuracy != null ? `${plan.overallAccuracy.toFixed(1)}%` : "—"}
                      </Text>
                      <Text size="xs" c="dimmed">
                        {plan.overallAvgCpl != null ? `${plan.overallAvgCpl.toFixed(1)} ACPL` : "—"}
                      </Text>
                    </Paper>
                    {plan.phases.map((p) => (
                      <Paper withBorder p="sm" radius="md" key={p.phase}>
                        <Text size="xs" c="dimmed">
                          {p.label}
                        </Text>
                        <Text size="xl" fw={700}>
                          {p.accuracy != null ? `${p.accuracy.toFixed(1)}%` : "—"}
                        </Text>
                        <Text size="xs" c="dimmed">
                          {p.avgCpl != null ? `${p.avgCpl.toFixed(1)} ACPL` : "—"} · {p.moveCount} moves
                        </Text>
                      </Paper>
                    ))}
                  </SimpleGrid>

                  <Stack gap="xs">
                    <Title order={4}>Prioritized Study Plan</Title>
                    {plan.recommendations.length === 0 ? (
                      <Text size="sm" c="dimmed">
                        Not enough motif/opening data in this sample yet. Try &ldquo;Last 100 games&rdquo;.
                      </Text>
                    ) : (
                      <SimpleGrid cols={{ base: 1, md: 2 }} spacing="sm">
                        {plan.recommendations.map((rec) => (
                          <Card withBorder radius="md" p="md" key={rec.priority}>
                            <Stack gap="xs" justify="space-between" h="100%">
                              <div>
                                <Group justify="space-between" mb={4}>
                                  <Badge size="sm" variant="light">
                                    Priority {rec.priority} · {rec.category}
                                  </Badge>
                                </Group>
                                <Text fw={600}>{rec.title}</Text>
                                <Text size="sm" c="dimmed">
                                  {rec.reason}
                                </Text>
                              </div>
                              <Group gap="xs" mt="xs">
                                <Button
                                  size="xs"
                                  rightSection={<IconArrowRight size={14} />}
                                  onClick={() => handleRecommendationAction(rec)}
                                >
                                  {rec.actionKind === "custom_puzzles"
                                    ? "Drill my missed tactics"
                                    : rec.actionKind === "lichess_puzzles"
                                      ? "Open Lichess puzzles"
                                      : rec.actionKind === "opening_practice"
                                        ? `Practice ${rec.actionTarget}`
                                        : "Inspect endgames"}
                                </Button>
                                {rec.actionKind === "custom_puzzles" && rec.lichessTheme && (
                                  <Button
                                    size="xs"
                                    variant="subtle"
                                    onClick={() => {
                                      setPuzzleSource("lichess");
                                      setLichessTheme(rec.lichessTheme ?? "");
                                      setLichessPuzzle(null);
                                      setActiveSubTab("puzzles");
                                    }}
                                  >
                                    Lichess {rec.lichessTheme}
                                  </Button>
                                )}
                                {rec.actionKind === "opening_practice" && rec.actionTarget && (
                                  <Button
                                    size="xs"
                                    variant="subtle"
                                    onClick={() => {
                                      setCourseJumpFamily(rec.actionTarget);
                                      setOpeningMode("courses");
                                      localStorage.setItem("learning-opening-mode", "courses");
                                      setActiveSubTab("openings");
                                    }}
                                  >
                                    Learn course
                                  </Button>
                                )}
                              </Group>
                            </Stack>
                          </Card>
                        ))}
                      </SimpleGrid>
                    )}
                  </Stack>

                  <SimpleGrid cols={{ base: 1, lg: 2 }} spacing="md">
                    <Paper withBorder p="md" radius="md">
                      <Group justify="space-between" mb="xs">
                        <Title order={5}>Weakest Tactical Motifs</Title>
                        <Text size="xs" c="dimmed">
                          Click to drill
                        </Text>
                      </Group>
                      <Table highlightOnHover verticalSpacing="xs">
                        <Table.Thead>
                          <Table.Tr>
                            <Table.Th>Motif</Table.Th>
                            <Table.Th ta="right">Found</Table.Th>
                            <Table.Th ta="right">Missed</Table.Th>
                            <Table.Th ta="right">Conv.</Table.Th>
                          </Table.Tr>
                        </Table.Thead>
                        <Table.Tbody>
                          {plan.weakestMotifs.map((m) => (
                            <Table.Tr
                              key={m.motif}
                              style={{ cursor: "pointer" }}
                              onClick={() => {
                                setPuzzleSource("own");
                                setMotifFilter(m.motif);
                                setActiveSubTab("puzzles");
                              }}
                            >
                              <Table.Td>{m.label}</Table.Td>
                              <Table.Td ta="right">{m.found}</Table.Td>
                              <Table.Td ta="right" c="red">
                                {m.missed}
                              </Table.Td>
                              <Table.Td ta="right" fw={600}>
                                {m.conversionPct.toFixed(0)}%
                              </Table.Td>
                            </Table.Tr>
                          ))}
                          {plan.weakestMotifs.length === 0 && (
                            <Table.Tr>
                              <Table.Td colSpan={4}>
                                <Text size="sm" c="dimmed" ta="center">
                                  No missed tactical motifs in this sample.
                                </Text>
                              </Table.Td>
                            </Table.Tr>
                          )}
                        </Table.Tbody>
                      </Table>
                    </Paper>

                    <Paper withBorder p="md" radius="md">
                      <Group justify="space-between" mb="xs">
                        <Title order={5}>Weakest Openings</Title>
                        <Text size="xs" c="dimmed">
                          Click to practice
                        </Text>
                      </Group>
                      <Table highlightOnHover verticalSpacing="xs">
                        <Table.Thead>
                          <Table.Tr>
                            <Table.Th>Opening</Table.Th>
                            <Table.Th ta="right">Games</Table.Th>
                            <Table.Th ta="right">Score</Table.Th>
                            <Table.Th ta="right">Avg Book</Table.Th>
                          </Table.Tr>
                        </Table.Thead>
                        <Table.Tbody>
                          {plan.weakestOpenings.map((o) => (
                            <Table.Tr
                              key={o.family}
                              style={{ cursor: "pointer" }}
                              onClick={() => {
                                const updated = [...new Set([o.family, ...selectedOpenings])];
                                setSelectedOpenings(updated);
                                localStorage.setItem(
                                  "learning-selected-openings",
                                  JSON.stringify(updated),
                                );
                                setActiveSubTab("openings");
                              }}
                            >
                              <Table.Td>{o.family}</Table.Td>
                              <Table.Td ta="right">{o.games}</Table.Td>
                              <Table.Td ta="right" fw={600}>
                                {o.scorePct.toFixed(1)}%
                              </Table.Td>
                              <Table.Td ta="right">{o.avgBookMoves.toFixed(1)}</Table.Td>
                            </Table.Tr>
                          ))}
                          {plan.weakestOpenings.length === 0 && (
                            <Table.Tr>
                              <Table.Td colSpan={4}>
                                <Text size="sm" c="dimmed" ta="center">
                                  No repeated openings (2+ games) in this sample.
                                </Text>
                              </Table.Td>
                            </Table.Tr>
                          )}
                        </Table.Tbody>
                      </Table>
                    </Paper>
                  </SimpleGrid>
                </>
              )}
            </Stack>
          </Tabs.Panel>

          {/* ======================== CUSTOM PUZZLES ======================== */}
          <Tabs.Panel value="puzzles" pt="md">
            <Stack gap="md">
              <Group justify="space-between" wrap="wrap" gap="sm">
                <SegmentedControl
                  value={puzzleSource}
                  onChange={(v) => setPuzzleSource(v as "own" | "lichess")}
                  data={[
                    { value: "own", label: "From your games" },
                    { value: "lichess", label: "Lichess themed" },
                  ]}
                />

                {puzzleSource === "own" ? (
                  <Group gap="sm">
                    <Select
                      size="xs"
                      w={200}
                      data={MOTIF_FILTER_OPTIONS}
                      value={motifFilter}
                      onChange={(v) => v && setMotifFilter(v)}
                    />
                    <Badge variant="light" color="teal" size="lg">
                      Solved {ownSolvedInQueue} / {ownPuzzles.length}
                    </Badge>
                    <Button
                      size="xs"
                      variant="light"
                      leftSection={<IconRefresh size={14} />}
                      onClick={() => void loadOwnPuzzles(motifFilter)}
                    >
                      Reload
                    </Button>
                  </Group>
                ) : (
                  <Group gap="sm">
                    {puzzleDbs.length > 0 && (
                      <Select
                        size="xs"
                        w={190}
                        data={puzzleDbs.map((d) => ({ value: d.path, label: d.title }))}
                        value={activePuzzleDb?.path ?? null}
                        onChange={(v) => v && setSelectedPuzzleDb(v)}
                      />
                    )}
                    <Select
                      size="xs"
                      w={190}
                      data={LICHESS_THEME_OPTIONS}
                      value={lichessTheme}
                      onChange={(v) => {
                        const next = v ?? "";
                        setLichessTheme(next);
                        setLichessPuzzle(null);
                        void loadNextLichessPuzzle(next);
                      }}
                    />
                    <Badge variant="light" color="teal" size="lg">
                      Solved {lichessSolvedCount}
                    </Badge>
                  </Group>
                )}
              </Group>

              {puzzleSource === "own" ? (
                <>
                  {ownError && <Alert color="red">{ownError}</Alert>}
                  {ownLoading && (
                    <Group justify="center" py="xl">
                      <Loader />
                    </Group>
                  )}
                  {!ownLoading && ownPuzzles.length === 0 && (
                    <Alert color="blue" title="No missed tactic puzzles found">
                      Try changing the motif filter to &ldquo;All missed tactics&rdquo; or switching Learn Plan to &ldquo;Last 100 games&rdquo;.
                    </Alert>
                  )}
                  {!ownLoading && currentOwnPuzzle && (
                    <Group align="flex-start" gap="lg" wrap="wrap">
                      <InteractiveChessBoard
                        fen={ownDisplayFen}
                        orientation={currentOwnPuzzle.mover === "black" ? "black" : "white"}
                        interactive={ownStatus === "solving" || ownStatus === "wrong"}
                        onMove={handleOwnMove}
                        shapes={ownShapes}
                        maxWidth={440}
                      />
                      <Stack gap="sm" style={{ flex: 1, minWidth: 280 }}>
                        <Paper withBorder p="md" radius="md">
                          <Stack gap="xs">
                            <Group justify="space-between">
                              <Badge color="grape" variant="light">
                                {currentOwnPuzzle.motifLabel}
                              </Badge>
                              <Text size="xs" c="dimmed">
                                Puzzle {ownIndex + 1} / {ownPuzzles.length}
                                {currentOwnPuzzle.gameDate ? ` · ${currentOwnPuzzle.gameDate}` : ""}
                              </Text>
                            </Group>
                            <Text fw={600} size="lg">
                              {currentOwnPuzzle.mover === "white" ? "White" : "Black"} to move
                            </Text>
                            <Text size="sm" c="dimmed">
                              You missed a {currentOwnPuzzle.motifLabel.toLowerCase()} tactic here (approx.{" "}
                              {(currentOwnPuzzle.cpSwing / 100).toFixed(1)} pawn swing).
                            </Text>

                            {ownFeedback && (
                              <Alert
                                color={ownStatus === "solved" ? "teal" : ownStatus === "wrong" ? "red" : "blue"}
                                icon={
                                  ownStatus === "solved" ? (
                                    <IconCheck size={16} />
                                  ) : ownStatus === "wrong" ? (
                                    <IconX size={16} />
                                  ) : (
                                    <IconBulb size={16} />
                                  )
                                }
                              >
                                {ownFeedback}
                              </Alert>
                            )}

                            <Group gap="xs" mt="xs" wrap="wrap">
                              <Button
                                size="xs"
                                variant="light"
                                leftSection={<IconBulb size={14} />}
                                onClick={() => setOwnShowHint(true)}
                                disabled={ownStatus === "solved" || ownStatus === "revealed"}
                              >
                                Hint
                              </Button>
                              <Button
                                size="xs"
                                variant="light"
                                color="orange"
                                leftSection={<IconEye size={14} />}
                                onClick={() => {
                                  setOwnStatus("revealed");
                                  setOwnFeedback(
                                    `Best move: ${currentOwnPuzzle.solutionSan} (${currentOwnPuzzle.motifLabel}).`,
                                  );
                                }}
                                disabled={ownStatus === "solved" || ownStatus === "revealed"}
                              >
                                Show solution
                              </Button>
                              <Button
                                size="xs"
                                rightSection={<IconChevronRight size={14} />}
                                onClick={() => {
                                  setOwnIndex((i) => (i + 1) % ownPuzzles.length);
                                  setOwnStatus("solving");
                                  setOwnFeedback(null);
                                  setOwnShowHint(false);
                                }}
                              >
                                Next puzzle
                              </Button>
                              <Button
                                size="xs"
                                variant="subtle"
                                leftSection={<IconExternalLink size={14} />}
                                loading={openingGameKey === `${currentOwnPuzzle.gameId}-${currentOwnPuzzle.ply}`}
                                onClick={() =>
                                  void openGameAtPly(currentOwnPuzzle.gameId, currentOwnPuzzle.ply)
                                }
                              >
                                View game
                              </Button>
                            </Group>
                          </Stack>
                        </Paper>
                      </Stack>
                    </Group>
                  )}
                </>
              ) : (
                <>
                  {puzzleDbs.length === 0 ? (
                    <Alert color="yellow" title="No Lichess puzzle database installed">
                      Download a Lichess puzzle database in Databases (or the Puzzles tab) to drill themed Lichess puzzles here. You can still solve puzzles from your own games above.
                    </Alert>
                  ) : (
                    <>
                      {lichessError && <Alert color="red">{lichessError}</Alert>}
                      {lichessLoading && (
                        <Group justify="center" py="xl">
                          <Loader />
                        </Group>
                      )}
                      {!lichessLoading && lichessPuzzle && (
                        <Group align="flex-start" gap="lg" wrap="wrap">
                          <InteractiveChessBoard
                            fen={lichessPuzzle.currentFen}
                            orientation={lichessPuzzle.orientation}
                            interactive={
                              lichessPuzzle.status === "solving" || lichessPuzzle.status === "wrong"
                            }
                            onMove={handleLichessMove}
                            lastMove={lichessPuzzle.lastMove as [never, never] | undefined}
                            shapes={lichessShapes}
                            maxWidth={440}
                          />
                          <Stack gap="sm" style={{ flex: 1, minWidth: 280 }}>
                            <Paper withBorder p="md" radius="md">
                              <Stack gap="xs">
                                <Group justify="space-between">
                                  <Badge variant="light" color="blue">
                                    Rating {lichessPuzzle.rating}
                                  </Badge>
                                  <Text size="xs" c="dimmed">
                                    ID #{lichessPuzzle.id}
                                  </Text>
                                </Group>
                                <Text fw={600} size="lg">
                                  {lichessPuzzle.orientation === "white" ? "White" : "Black"} to move
                                </Text>
                                {lichessPuzzle.themes.length > 0 && (
                                  <Group gap={4}>
                                    {lichessPuzzle.themes.slice(0, 5).map((th) => (
                                      <Badge key={th} size="xs" variant="outline">
                                        {th}
                                      </Badge>
                                    ))}
                                  </Group>
                                )}

                                {lichessPuzzle.feedback && (
                                  <Alert
                                    color={
                                      lichessPuzzle.status === "solved"
                                        ? "teal"
                                        : lichessPuzzle.status === "wrong"
                                          ? "red"
                                          : "blue"
                                    }
                                  >
                                    {lichessPuzzle.feedback}
                                  </Alert>
                                )}

                                <Group gap="xs" mt="xs" wrap="wrap">
                                  <Button
                                    size="xs"
                                    variant="light"
                                    leftSection={<IconBulb size={14} />}
                                    onClick={() => setLichessShowHint(true)}
                                    disabled={
                                      lichessPuzzle.status === "solved" ||
                                      lichessPuzzle.status === "revealed"
                                    }
                                  >
                                    Hint
                                  </Button>
                                  <Button
                                    size="xs"
                                    variant="light"
                                    color="orange"
                                    leftSection={<IconEye size={14} />}
                                    onClick={() => {
                                      const nextUci = lichessPuzzle.moves[lichessPuzzle.stepIndex];
                                      const applied = nextUci
                                        ? applyUciToFen(lichessPuzzle.currentFen, nextUci)
                                        : null;
                                      setLichessPuzzle({
                                        ...lichessPuzzle,
                                        status: "revealed",
                                        feedback: applied
                                          ? `Next move: ${applied.san}`
                                          : `Next move: ${nextUci ?? "—"}`,
                                      });
                                    }}
                                    disabled={
                                      lichessPuzzle.status === "solved" ||
                                      lichessPuzzle.status === "revealed"
                                    }
                                  >
                                    Show move
                                  </Button>
                                  <Button
                                    size="xs"
                                    rightSection={<IconChevronRight size={14} />}
                                    onClick={() => void loadNextLichessPuzzle(lichessTheme)}
                                  >
                                    Next puzzle
                                  </Button>
                                </Group>
                              </Stack>
                            </Paper>
                          </Stack>
                        </Group>
                      )}
                    </>
                  )}
                </>
              )}
            </Stack>
          </Tabs.Panel>

          {/* ======================== OPENING PRACTICER ======================== */}
          <Tabs.Panel value="openings" pt="md">
            <Stack gap="md">
              <Group justify="space-between" wrap="wrap" gap="sm">
                <SegmentedControl
                  value={openingMode}
                  onChange={(v) => {
                    const next = v as "courses" | "deviations";
                    setOpeningMode(next);
                    localStorage.setItem("learning-opening-mode", next);
                  }}
                  data={[
                    { value: "courses", label: "Learn & Memorize Openings" },
                    { value: "deviations", label: "Fix My Game Deviations" },
                  ]}
                />
                <Text size="xs" c="dimmed">
                  {openingMode === "courses"
                    ? "Step 1: Coach explains each move with arrows · Step 2: Recall the line from memory twice"
                    : "Drill the exact positions where you left book or erred in your own games"}
                </Text>
              </Group>

              {openingMode === "courses" ? (
                <OpeningCourseTrainer initialFamily={courseJumpFamily} />
              ) : (
                <>
              <Paper withBorder p="md" radius="md">
                <Group justify="space-between" align="flex-end" wrap="wrap" gap="sm">
                  <Group style={{ flex: 1, minWidth: 280 }} align="flex-end" gap="xs">
                    <MultiSelect
                      label="Your main openings to drill"
                      placeholder="Choose one or more openings"
                      searchable
                      style={{ flex: 1 }}
                      data={(plan?.allOpeningFamilies ?? []).map((f) => ({ value: f, label: f }))}
                      value={selectedOpenings}
                      onChange={(vals) => {
                        setSelectedOpenings(vals);
                        localStorage.setItem("learning-selected-openings", JSON.stringify(vals));
                      }}
                    />
                    {selectedOpenings.length > 0 && (
                      <Button
                        size="xs"
                        variant="subtle"
                        color="gray"
                        mb={2}
                        onClick={() => {
                          setSelectedOpenings([]);
                          localStorage.setItem("learning-selected-openings", JSON.stringify([]));
                        }}
                      >
                        Clear
                      </Button>
                    )}
                  </Group>
                  <Stack gap={2} w={180}>
                    <Text size="xs" c="dimmed">
                      Mastered {masteredInQueue} / {practiceLines.length}
                    </Text>
                    <Progress
                      value={practiceLines.length ? (masteredInQueue / practiceLines.length) * 100 : 0}
                      color="teal"
                      size="sm"
                    />
                  </Stack>
                </Group>
              </Paper>

              {practiceError && <Alert color="red">{practiceError}</Alert>}
              {practiceLoading && (
                <Group justify="center" py="xl">
                  <Loader />
                </Group>
              )}
              {!practiceLoading && selectedOpenings.length === 0 && (
                <Alert color="blue">
                  Select one or more openings above to find where you left book or made opening mistakes.
                </Alert>
              )}
              {!practiceLoading && selectedOpenings.length > 0 && practiceLines.length === 0 && (
                <Alert color="teal">
                  No out-of-book deviations or opening mistakes found for these openings in the current filter.
                </Alert>
              )}

              {!practiceLoading && currentLine && (
                <Group align="flex-start" gap="lg" wrap="wrap">
                  <InteractiveChessBoard
                    fen={practiceDisplayFen}
                    orientation={currentLine.mover === "black" ? "black" : "white"}
                    interactive={practiceStatus === "solving" || practiceStatus === "wrong"}
                    onMove={handlePracticeMove}
                    shapes={practiceShapes}
                    maxWidth={440}
                  />

                  <Stack gap="sm" style={{ flex: 1, minWidth: 300 }}>
                    <Paper withBorder p="md" radius="md">
                      <Stack gap="xs">
                        <Group justify="space-between" wrap="wrap">
                          <Group gap="xs">
                            <Badge variant="light">{currentLine.eco}</Badge>
                            <Badge
                              color={currentLine.reason === "opening_mistake" ? "red" : "yellow"}
                              variant="light"
                            >
                              {currentLine.reason === "opening_mistake"
                                ? "Opening mistake"
                                : "Left book"}
                            </Badge>
                            <Badge variant="outline" color="gray">
                              Seen {currentLine.occurrences}×
                            </Badge>
                          </Group>
                          <Checkbox
                            size="xs"
                            label="Mastered"
                            checked={masteredLines.has(lineKey(currentLine))}
                            onChange={() => toggleMastered(currentLine)}
                          />
                        </Group>
                        <Text fw={600}>{currentLine.openingName || currentLine.openingFamily}</Text>
                        <Text size="xs" c="dimmed">
                          Move {Math.floor(currentLine.deviationPly / 2) + 1} (
                          {currentLine.mover === "white" ? "White" : "Black"})
                          {currentLine.cpLoss > 0
                            ? ` · approx. ${(currentLine.cpLoss / 100).toFixed(2)} pawn loss`
                            : ""}
                        </Text>
                        {currentLine.lineSan.length > 0 && (
                          <Paper withBorder p="xs" radius="sm">
                            <Text size="xs" ff="monospace">
                              {currentLine.lineSan
                                .map((san, idx) =>
                                  idx % 2 === 0 ? `${idx / 2 + 1}. ${san}` : san,
                                )
                                .join(" ")}
                            </Text>
                          </Paper>
                        )}

                        {practiceFeedback && (
                          <Alert
                            color={
                              practiceStatus === "solved"
                                ? "teal"
                                : practiceStatus === "wrong"
                                  ? "red"
                                  : "blue"
                            }
                          >
                            {practiceFeedback}
                          </Alert>
                        )}

                        <Group gap="xs" mt="xs" wrap="wrap">
                          <Button
                            size="xs"
                            variant="light"
                            leftSection={<IconBulb size={14} />}
                            onClick={() => setPracticeShowHint(true)}
                            disabled={practiceStatus === "solved" || practiceStatus === "revealed"}
                          >
                            Hint
                          </Button>
                          <Button
                            size="xs"
                            variant="light"
                            color="orange"
                            leftSection={<IconEye size={14} />}
                            onClick={() => {
                              setPracticeStatus("revealed");
                              setPracticeFeedback(
                                `Recommended: ${currentLine.bestSan} (you played ${currentLine.playedSan}).`,
                              );
                            }}
                            disabled={practiceStatus === "solved" || practiceStatus === "revealed"}
                          >
                            Show answer
                          </Button>
                          <Button
                            size="xs"
                            rightSection={<IconChevronRight size={14} />}
                            onClick={() => {
                              setPracticeIndex((i) => (i + 1) % practiceLines.length);
                              setPracticeStatus("solving");
                              setPracticeFeedback(null);
                              setPracticeShowHint(false);
                            }}
                          >
                            Next line
                          </Button>
                          <Button
                            size="xs"
                            variant="subtle"
                            leftSection={<IconExternalLink size={14} />}
                            loading={
                              openingGameKey === `${currentLine.gameId}-${currentLine.deviationPly}`
                            }
                            onClick={() =>
                              void openGameAtPly(currentLine.gameId, currentLine.deviationPly)
                            }
                          >
                            View game
                          </Button>
                        </Group>
                      </Stack>
                    </Paper>

                    <Paper withBorder p="xs" radius="md">
                      <Group justify="space-between" mb={4} px={4}>
                        <Group gap={6}>
                          <IconTargetArrow size={14} />
                          <Text size="xs" fw={600}>
                            Practice queue ({practiceLines.length})
                          </Text>
                        </Group>
                        <Text size="xs" c="dimmed">
                          Sorted by frequency
                        </Text>
                      </Group>
                      <ScrollArea h={220}>
                        <Table highlightOnHover verticalSpacing={4}>
                          <Table.Tbody>
                            {practiceLines.map((l, idx) => {
                              const done = masteredLines.has(lineKey(l));
                              const active = idx === practiceIndex;
                              return (
                                <Table.Tr
                                  key={lineKey(l)}
                                  style={{
                                    cursor: "pointer",
                                    background: active
                                      ? "var(--mantine-color-dark-5)"
                                      : undefined,
                                  }}
                                  onClick={() => {
                                    setPracticeIndex(idx);
                                    setPracticeStatus("solving");
                                    setPracticeFeedback(null);
                                    setPracticeShowHint(false);
                                  }}
                                >
                                  <Table.Td w={24}>
                                    {done && <IconCheck size={14} color="var(--mantine-color-teal-5)" />}
                                  </Table.Td>
                                  <Table.Td>
                                    <Text size="xs" fw={active ? 700 : 500} lineClamp={1}>
                                      {l.openingFamily} · move {Math.floor(l.deviationPly / 2) + 1}
                                    </Text>
                                  </Table.Td>
                                  <Table.Td ta="right">
                                    <Text size="xs" c="dimmed">
                                      {l.occurrences}×
                                    </Text>
                                  </Table.Td>
                                </Table.Tr>
                              );
                            })}
                          </Table.Tbody>
                        </Table>
                      </ScrollArea>
                    </Paper>
                  </Stack>
                </Group>
              )}

              <Divider />
              <Text size="xs" c="dimmed">
                Tip: Opening lines are extracted from your reviewed games in advanced-stats.sqlite. Positions where you left book or lost ≥0.80 pawns are grouped by exact board position and ranked by how often you reached them.
              </Text>
                </>
              )}
            </Stack>
          </Tabs.Panel>
        </Tabs>
      </Stack>
    </ScrollArea>
  );
}

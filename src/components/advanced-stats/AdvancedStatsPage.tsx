import {
  ActionIcon,
  Alert,
  Badge,
  Button,
  Card,
  Group,
  NavLink,
  Paper,
  Progress,
  SegmentedControl,
  Select,
  SimpleGrid,
  Stack,
  Table,
  Text,
  Title,
  Tooltip,
} from "@mantine/core";
import { AreaChart } from "@mantine/charts";
import {
  IconAlertCircle,
  IconBook2,
  IconCalendar,
  IconChevronDown,
  IconChevronUp,
  IconClock,
  IconInfoCircle,
  IconRefresh,
  IconStar,
  IconStarFilled,
  IconZoomCheck,
} from "@tabler/icons-react";
import {
  PEER_BENCHMARKS,
  findPeerBandForElo,
  gradeFromAcpl,
  gradeFromAccuracy,
  peerAccuracyForTimeControl,
  type PeerBand,
  type StatGrade,
} from "./peerBenchmarks";
import { useNavigate } from "@tanstack/react-router";
import { Fragment, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { appDataDir, join } from "@tauri-apps/api/path";
import { makeUci, parseUci } from "chessops";
import { makeFen } from "chessops/fen";
import { parsePgn } from "chessops/pgn";
import { parseSan } from "chessops/san";
import { useAtom, useAtomValue, useSetAtom } from "jotai";
import useSWR from "swr";
import { activeTabAtom, enginesAtom, is3dAtom, sessionsAtom, tabsAtom } from "@/state/atoms";
import type { Session } from "@/utils/session";
import type { NormalizedGame } from "@/bindings";
import { createTab } from "@/utils/tabs";
import { positionFromFen } from "@/utils/chessops";
import { getDatabases, query_games, type SuccessDatabaseInfo } from "@/utils/db";
import { Chessground } from "@/chessground/Chessground";
import { MoveClassBadge } from "@/components/common/MoveClassMarker";
import { CategoryIcon } from "./CategoryIcon";
import type { Key } from "@lichess-org/chessground/types";
import brilliantStyles from "./BrilliantBoard.module.css";

const REVIEW_CHUNK_SIZE = 20;
const SCAN_PAGE_SIZE = 200;
const REVIEW_DEPTH = 10;

type TimeframeKey = "7d" | "30d" | "90d" | "1y" | "all";

const TIMEFRAME_OPTIONS: { value: TimeframeKey; label: string; days: number | null }[] = [
  { value: "7d", label: "Last 7 days", days: 7 },
  { value: "30d", label: "Last 30 days", days: 30 },
  { value: "90d", label: "Last 90 days", days: 90 },
  { value: "1y", label: "Last 1 year", days: 365 },
  { value: "all", label: "All time", days: null },
];

function toIsoDate(date: Date): string {
  const year = date.getFullYear();
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  return `${year}-${month}-${day}`;
}

function getDateRange(timeframe: TimeframeKey): { startDate: string | null; endDate: string | null } {
  const option = TIMEFRAME_OPTIONS.find((item) => item.value === timeframe);
  if (!option || option.days === null) {
    return { startDate: null, endDate: null };
  }
  const end = new Date();
  const start = new Date();
  start.setDate(end.getDate() - (option.days - 1));
  return { startDate: toIsoDate(start), endDate: toIsoDate(end) };
}

function formatDayLabel(isoDate: string): string {
  const parts = isoDate.split("-").map(Number);
  if (parts.length !== 3 || parts.some((n) => !Number.isFinite(n))) return isoDate;
  const date = new Date(parts[0], parts[1] - 1, parts[2]);
  return date.toLocaleDateString("en-US", {
    month: "short",
    day: "numeric",
    year: "numeric",
  });
}

function computeChartDomain(values: (number | null)[]): [number, number] {
  const valid = values.filter((v): v is number => v !== null && Number.isFinite(v));
  if (valid.length === 0) return [0, 100];
  const min = Math.min(...valid);
  const max = Math.max(...valid);
  const low = Math.max(0, Math.floor((min - 5) / 5) * 5);
  const high = Math.min(100, Math.ceil((max + 5) / 5) * 5);
  if (high - low < 10) {
    return [Math.max(0, low - 5), Math.min(100, high + 5)];
  }
  return [low, high];
}

type SideMetric = {
  accuracy: number | null;
  avgCpl: number | null;
  moveCount: number;
};

type SplitMetrics = {
  white: SideMetric;
  black: SideMetric;
  combined: SideMetric;
};

type DailySummaryPoint = {
  date: string;
  gameCount: number;
  evaluatedMoves: number;
  whiteAccuracy: number | null;
  blackAccuracy: number | null;
  combinedAccuracy: number | null;
  whiteAvgCpl: number | null;
  blackAvgCpl: number | null;
  openingAccuracy: number | null;
  middlegameAccuracy: number | null;
  endgameAccuracy: number | null;
};

type DatabaseWdl = {
  totalGames: number;
  whiteWins: number;
  draws: number;
  blackWins: number;
  unknownResults: number;
};

type AdvancedStatsSummary = {
  sourceDatabase: string;
  statsPath: string;
  rulesVersion: number;
  metricsRulesVersion: number;
  scorePerspective: string;
  enginePath: string | null;
  budgetKind: string | null;
  budgetValue: number | null;
  startDate: string | null;
  endDate: string | null;
  earliestGameDate: string | null;
  latestGameDate: string | null;
  timeControlFilter: string;
  timeControlCounts: Record<string, number>;
  detectedPlayer: string | null;
  playerAvgElo: number | null;
  totalDatabaseGames: number;
  totalAnalyzedGames: number;
  databaseWdl: DatabaseWdl;
  analyzedGames: number;
  staleGames: number;
  failedGames: number;
  remainingGames: number;
  totalPlies: number;
  evaluatedMoves: number;
  lastReviewedAt: string | null;
  overall: SplitMetrics;
  phases: {
    opening: SplitMetrics;
    middlegame: SplitMetrics;
    endgame: SplitMetrics;
  };
  dailyTrend: DailySummaryPoint[];
};

type TacticalMotif =
  | "checkmate"
  | "fork"
  | "pin"
  | "skewer"
  | "discovery"
  | "double_check"
  | "free_piece"
  | "removes_defender"
  | "trapped_piece"
  | "weak_back_rank"
  | "x_ray"
  | "interference"
  | "other_tactic"
  | "pawn_fork"
  | "absolute_pin"
  | "relative_pin"
  | "cross_pin"
  | "battery"
  | "two_rooks_on_7th"
  | "f2_f7_weakness"
  | "greek_gift"
  | "advanced_pawn"
  | "underpromotion"
  | "clearance"
  | "deflection"
  | "overloaded_defender"
  | "zwischenzug"
  | "discovered_check";

type MotifStatsRow = {
  motif: TacticalMotif;
  isMajor: boolean;
  found: number;
  missed: number;
  allowed: number;
  opportunities: number;
  conversionPct: number | null;
  whiteFound: number;
  whiteMissed: number;
  whiteAllowed: number;
  blackFound: number;
  blackMissed: number;
  blackAllowed: number;
};

type TacticsSummary = {
  sourceDatabase: string;
  statsPath: string;
  tacticsRulesVersion: number;
  startDate: string | null;
  endDate: string | null;
  analyzedGames: number;
  totalReviewedGames: number;
  pendingGames: number;
  totalFound: number;
  totalMissed: number;
  totalAllowed: number;
  overallConversionPct: number | null;
  motifs: MotifStatsRow[];
};

const MOTIF_META: Record<TacticalMotif, { label: string; description: string }> = {
  checkmate: {
    label: "Checkmates",
    description: "Immediate checkmate delivered (or missed/allowed) compared with the engine best move.",
  },
  double_check: {
    label: "Double checks",
    description: "Two or more friendly pieces deliver check simultaneously (usually a discovered check).",
  },
  discovery: {
    label: "Discoveries",
    description: "Vacating a square uncovers a friendly slider attack onto a king, higher-value, or undefended piece.",
  },
  fork: {
    label: "Forks",
    description: "A safe piece newly attacks two or more royal, higher-value, or undefended enemy pieces.",
  },
  free_piece: {
    label: "Free pieces",
    description: "Captures an undefended non-pawn piece (or wins material >= +2 even after recapture).",
  },
  interference: {
    label: "Interference",
    description: "Non-capturing move steps onto a line between enemy pieces, severing defense or coordination.",
  },
  other_tactic: {
    label: "Other tactics",
    description: "Large tactical eval swings (>= 200 cp / >= 18% win chance or mate) without a simpler geometric motif.",
  },
  pin: {
    label: "Pins",
    description: "Creates a new absolute pin (to the king) or valuable relative pin with a safe slider.",
  },
  removes_defender: {
    label: "Removes defender",
    description: "Captures the defender of another attacked enemy piece, leaving that piece newly hanging.",
  },
  skewer: {
    label: "Skewers",
    description: "Safe slider attacks a high-value enemy piece (K/Q/R) with another valuable/undefended piece behind it.",
  },
  trapped_piece: {
    label: "Trapped pieces",
    description: "Attacks a non-pawn enemy piece that has no safe legal escape square remaining.",
  },
  weak_back_rank: {
    label: "Weak back rank",
    description: "Safe rook or queen checks an enemy king boxed in on its back rank with no escape off the rank.",
  },
  x_ray: {
    label: "X-rays",
    description: "Safe slider looks through an intervening piece onto a valuable enemy piece (K/Q/undefended R).",
  },
  // Specialized sub-motifs (hidden by default; excluded from headline KPI totals)
  absolute_pin: {
    label: "Absolute pins",
    description: "Pin directly against the enemy king (sub-category of Pins).",
  },
  advanced_pawn: {
    label: "Advanced pawns",
    description: "Safe pawn push reaching the 6th/7th rank (or 3rd/2nd rank for Black).",
  },
  battery: {
    label: "Batteries",
    description: "Safe slider aligns with another friendly slider (Q+B, Q+R, R+R) toward an enemy piece.",
  },
  clearance: {
    label: "Clearance",
    description: "Non-capturing move vacates a square so a friendly piece can step in with check.",
  },
  cross_pin: {
    label: "Cross-pins",
    description: "An enemy piece becomes pinned along two distinct rays simultaneously.",
  },
  f2_f7_weakness: {
    label: "f2 / f7 weakness",
    description: "Early tactical pressure or capture on the enemy f7/f2 square defended only by the king.",
  },
  greek_gift: {
    label: "Greek gift",
    description: "Bishop sacrifice Bxh7+/Bxh2+ against a castled enemy king with a queen still on the board.",
  },
  pawn_fork: {
    label: "Pawn forks",
    description: "Safe pawn attacking two or more non-pawn enemy pieces (sub-category of Forks).",
  },
  relative_pin: {
    label: "Relative pins",
    description: "Pin against a higher-value non-king enemy piece (sub-category of Pins).",
  },
  two_rooks_on_7th: {
    label: "Two rooks on 7th",
    description: "Second friendly rook safely joins another rook on the opponent's 7th (or 2nd) rank.",
  },
  underpromotion: {
    label: "Underpromotions",
    description: "Pawn promotion to a knight, bishop, or rook (=N, =B, =R).",
  },
  deflection: {
    label: "Deflection / decoy",
    description: "Forcing check or sacrifice that lures an enemy defender or king onto a vulnerable square for a 2-move tactical follow-up.",
  },
  overloaded_defender: {
    label: "Overloaded defender",
    description: "Exploits a single enemy piece tied down to defending two or more attacked targets.",
  },
  zwischenzug: {
    label: "Zwischenzug",
    description: "Inserts an intermediate check or stronger threat before completing an expected recapture.",
  },
  discovered_check: {
    label: "Discovered checks",
    description: "Moving a piece uncovers a direct slider check against the enemy king (sub-category of Discoveries).",
  },
};

const TACTIC_MAJOR_ORDER: TacticalMotif[] = [
  "checkmate",
  "double_check",
  "fork",
  "pin",
  "skewer",
  "discovery",
  "free_piece",
  "removes_defender",
  "trapped_piece",
  "weak_back_rank",
  "x_ray",
  "interference",
  "other_tactic",
];

const TACTIC_SPECIALIZED_ORDER: TacticalMotif[] = [
  "absolute_pin",
  "relative_pin",
  "cross_pin",
  "pawn_fork",
  "battery",
  "two_rooks_on_7th",
  "f2_f7_weakness",
  "greek_gift",
  "advanced_pawn",
  "underpromotion",
  "clearance",
  "deflection",
  "overloaded_defender",
  "zwischenzug",
  "discovered_check",
];

type OpeningPerformanceRow = {
  family: string;
  games: number;
  wins: number;
  draws: number;
  losses: number;
  winPct: number;
  scorePct: number;
  accuracy: number | null;
  avgBookMoves: number;
  avgOpeningMistakes: number;
};

type EndgameOutcomeBucket = {
  label: string;
  games: number;
  wins: number;
  draws: number;
  losses: number;
  winPct: number | null;
  holdPct: number | null;
};

type EndgameFamilyRow = {
  family: string;
  label: string;
  games: number;
  moveCount: number;
  accuracy: number | null;
  avgCpl: number | null;
};

type StrategyIndicatorRow = {
  key: string;
  label: string;
  description: string;
  accuracy: number | null;
  avgCpl: number | null;
  moveCount: number;
};

type BrilliantMoveItem = {
  gameId: number;
  ply: number;
  mover: string;
  fen: string;
  moveUci: string;
  pvUci: string;
  evalBeforeCp: number;
  evalAfterCp: number;
  sacrificeValue: number;
  sacrificeType: string;
  result: string;
  gameDate: string | null;
};

function sacrificeBadgeColor(sacrificeType: string): string {
  switch (sacrificeType) {
    case "Queen sacrifice":
      return "grape";
    case "Rook sacrifice":
      return "orange";
    case "Exchange sacrifice":
      return "yellow";
    case "Bishop sacrifice":
    case "Knight sacrifice":
      return "cyan";
    case "Underpromotion":
      return "pink";
    default:
      return "gray";
  }
}

const BRILLIANT_CATEGORY_ORDER = [
  "Queen sacrifice",
  "Rook sacrifice",
  "Exchange sacrifice",
  "Bishop sacrifice",
  "Knight sacrifice",
  "Pawn sacrifice",
  "Underpromotion",
];

type InsightsSummary = {
  sourceDatabase: string;
  statsPath: string;
  insightsRulesVersion: number;
  startDate: string | null;
  endDate: string | null;
  analyzedGames: number;
  totalReviewedGames: number;
  pendingGames: number;
  filteredGames: number;
  detectedPlayer: string | null;
  avgBookMoves: number | null;
  avgOpeningMistakes: number | null;
  openingAccuracy: number | null;
  openingsByFamily: OpeningPerformanceRow[];
  endgameGames: number;
  endgameOutcomes: EndgameOutcomeBucket[];
  endgameFamilies: EndgameFamilyRow[];
  structureFilter: string;
  structureCounts: Record<string, number>;
  strategyIndicators: StrategyIndicatorRow[];
  sacrificeFilter: string;
  brilliantCount: number;
  brilliantTypeCounts: Record<string, number>;
  brilliantMoves: BrilliantMoveItem[];
};

function squarePercentPosition(sq: string, orientation: "white" | "black"): { left: string; top: string } | null {
  if (sq.length < 2) return null;
  const file = sq.charCodeAt(0) - 97;
  const rank = Number(sq[1]) - 1;
  if (file < 0 || file > 7 || rank < 0 || rank > 7) return null;
  const col = orientation === "white" ? file : 7 - file;
  const row = orientation === "white" ? 7 - rank : rank;
  return {
    left: `${(col + 1) * 12.5}%`,
    top: `${row * 12.5}%`,
  };
}

function BrilliantPreviewBoard({
  fen,
  moveUci,
  mover,
  is3d,
}: {
  fen: string;
  moveUci: string;
  mover: string;
  is3d: boolean;
}) {
  const from = moveUci.slice(0, 2) as Key;
  const to = moveUci.slice(2, 4) as Key;
  const hasMove = from.length === 2 && to.length === 2;
  const orientation = mover === "black" ? "black" : "white";

  // Show the position AFTER the brilliant move with an arrow from origin -> destination
  // and the `!!` badge on the destination square (matching Chess.com style).
  const displayFen = useMemo(() => {
    try {
      const [pos] = positionFromFen(fen);
      const mv = parseUci(moveUci);
      if (pos && mv) {
        pos.play(mv);
        return makeFen(pos.toSetup());
      }
    } catch {
      // Fall back to original FEN if move cannot be applied
    }
    return fen;
  }, [fen, moveUci]);

  const badgePos = useMemo(
    () => (hasMove ? squarePercentPosition(to, orientation) : null),
    [hasMove, to, orientation],
  );

  return (
    <div
      className={`${brilliantStyles.boardWrap} ${is3d ? brilliantStyles.boardWrap3d : brilliantStyles.boardWrap2d}`}
    >
      <Chessground
        key={`${displayFen}-${moveUci}-${is3d ? "3d" : "2d"}`}
        fen={displayFen}
        orientation={orientation}
        coordinates={false}
        viewOnly={true}
        lastMove={hasMove ? [from, to] : undefined}
        animation={{ enabled: false }}
        drawable={{
          enabled: false,
          autoShapes: hasMove ? [{ orig: from, dest: to, brush: "green" }] : [],
        }}
      />
      {badgePos && (
        <div
          style={{
            position: "absolute",
            left: badgePos.left,
            top: badgePos.top,
            transform: "translate(-85%, -10%)",
            zIndex: 20,
            pointerEvents: "none",
          }}
        >
          <MoveClassBadge classification="brilliant" size={22} withTooltip={false} bordered />
        </div>
      )}
    </div>
  );
}

type ReviewGame = {
  id: number;
  fingerprint: string;
  fen: string;
  moves: string[];
  result: string;
};

const TIME_CONTROL_OPTIONS = [
  { value: "all", label: "All time controls", shortLabel: "All" },
  { value: "bullet", label: "Bullet (<3m)", shortLabel: "Bullet" },
  { value: "blitz", label: "Blitz (3–8m)", shortLabel: "Blitz" },
  { value: "rapid", label: "Rapid (10m+)", shortLabel: "Rapid" },
  { value: "classical", label: "Classical (25m+)", shortLabel: "Classical" },
  { value: "daily", label: "Daily", shortLabel: "Daily" },
  { value: "unknown", label: "Unknown", shortLabel: "Unknown" },
] as const;

type TimeControlKey = (typeof TIME_CONTROL_OPTIONS)[number]["value"];

type TimeDailyPoint = {
  date: string;
  games: number;
  timedGames: number;
  lowTimeMoves: number;
  lowTimeAccuracy: number | null;
  timeBlunderRate: number | null;
  fastLossRate: number | null;
};

type TimeStatsSummary = {
  sourceDatabase: string;
  timeControlFilter: string;
  detectedPlayer: string | null;
  gamesConsidered: number;
  timedGames: number;
  reviewedTimedGames: number;
  totalLosses: number;
  overallAccuracy: number | null;
  fastLossCount: number;
  fastLossRate: number | null;
  timeBlunderCount: number;
  lowTimeMoves: number;
  timeBlunderRate: number | null;
  flagCount: number;
  flagRate: number | null;
  lowTimeAccuracy: number | null;
  swindleWins: number;
  swindleOpportunities: number;
  swindleRate: number | null;
  timeAdvantageGames: number;
  timeAdvantageRate: number | null;
  timeUsageGames: number;
  timeUsagePct: number | null;
  avgTimePerMoveSecs: number | null;
  dailyTrend: TimeDailyPoint[];
};

const categories = [
  { id: "overview", label: "Overview" },
  { id: "openings", label: "Openings" },
  { id: "tactics", label: "Tactics" },
  { id: "strategy", label: "Strategy" },
  { id: "endgames", label: "Endgames" },
  { id: "time", label: "Time" },
  { id: "brilliant", label: "Brilliant Moves" },
] as const;

type CategoryId = (typeof categories)[number]["id"];

function fmtAccuracy(value: number | null | undefined): string {
  return value !== null && value !== undefined && Number.isFinite(value)
    ? `${value.toFixed(1)}%`
    : "—";
}

function fmtCpl(value: number | null | undefined): string {
  return value !== null && value !== undefined && Number.isFinite(value)
    ? `${value.toFixed(1)} ACPL`
    : "—";
}

function fmtPct(count: number, total: number): string {
  if (total <= 0) return "—";
  return `${((count / total) * 100).toFixed(1)}%`;
}

function DailyTooltip({
  label,
  payload,
}: {
  label?: string | number;
  payload?: readonly {
    name?: string | number;
    value?: number | string | readonly (string | number)[];
    color?: string;
    payload?: Record<string, unknown>;
  }[];
}) {
  if (!payload || payload.length === 0) return null;
  const raw = payload[0]?.payload;
  const gameCount = typeof raw?.gameCount === "number" ? raw.gameCount : null;
  const moveCount = typeof raw?.evaluatedMoves === "number" ? raw.evaluatedMoves : null;
  return (
    <Paper withBorder shadow="sm" p="xs" style={{ minWidth: 170 }}>
      <Stack gap={4}>
        <Text size="xs" fw={700}>
          {typeof label === "string" ? formatDayLabel(label) : String(label ?? "")}
        </Text>
        {(gameCount !== null || moveCount !== null) && (
          <Text size="xs" c="dimmed">
            {gameCount !== null ? `${gameCount.toLocaleString()} game${gameCount === 1 ? "" : "s"}` : ""}
            {gameCount !== null && moveCount !== null ? " · " : ""}
            {moveCount !== null ? `${moveCount.toLocaleString()} moves` : ""}
          </Text>
        )}
        {payload.map((entry) => (
          <Group key={String(entry.name)} justify="space-between" gap="sm">
            <Group gap={6}>
              <span
                aria-hidden
                style={{
                  width: 8,
                  height: 8,
                  borderRadius: "50%",
                  background: entry.color,
                }}
              />
              <Text size="xs">{String(entry.name)}</Text>
            </Group>
            <Text size="xs" fw={600}>
              {typeof entry.value === "number" ? `${entry.value.toFixed(1)}%` : "—"}
            </Text>
          </Group>
        ))}
      </Stack>
    </Paper>
  );
}

function AccuracySummaryCard({
  label,
  metric,
  swatch,
}: {
  label: string;
  metric: SideMetric | undefined;
  swatch?: "white" | "black";
}) {
  return (
    <Card withBorder p="sm">
      <Stack gap={4}>
        <Group gap={6}>
          {swatch && (
            <span
              aria-hidden
              style={{
                background: swatch,
                border: "1px solid var(--mantine-color-gray-6)",
                width: 11,
                height: 11,
                borderRadius: "50%",
              }}
            />
          )}
          <Text size="sm" fw={600}>
            {label}
          </Text>
        </Group>
        <Text size="xl" fw={700} lh={1.1} c={metric?.accuracy != null ? undefined : "dimmed"}>
          {fmtAccuracy(metric?.accuracy)}
        </Text>
        <Group justify="space-between" gap={4}>
          <Text size="xs" c="dimmed">
            {fmtCpl(metric?.avgCpl)}
          </Text>
          <Text size="xs" c="dimmed">
            {(metric?.moveCount ?? 0).toLocaleString()} moves
          </Text>
        </Group>
      </Stack>
    </Card>
  );
}

function resolveLinkedSessionRating(
  sessions: Session[],
  filename: string | undefined,
  timeControl: string,
  counts: Record<string, number>,
): { elo: number; label: string } | null {
  if (!filename) return null;
  const lowerFile = filename.toLowerCase();
  const pickBucket = (available: Partial<Record<string, number | undefined>>): string | null => {
    if (timeControl !== "all" && available[timeControl] != null) return timeControl;
    const ranked = Object.entries(counts)
      .filter(([tc, n]) => n > 0 && available[tc] != null)
      .sort((a, b) => b[1] - a[1]);
    if (ranked.length > 0) return ranked[0][0];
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
          return { elo, label: `${session.chessCom.username} ${bucket} ${elo}` };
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
          return { elo, label: `${session.lichess.account.username} ${bucket} ${elo}` };
        }
      }
    }
  }
  return null;
}

function GradeBadge({ grade }: { grade: StatGrade | null }) {
  if (!grade) {
    return (
      <Text size="xs" c="dimmed" ta="center">
        —
      </Text>
    );
  }
  return (
    <Tooltip label={grade.label} withArrow>
      <div style={{ display: "inline-flex", alignItems: "center", justifyContent: "center" }}>
        <MoveClassBadge classification={grade.classification} size={22} withTooltip={false} />
      </div>
    </Tooltip>
  );
}

function PhaseMetricTable({
  summary,
  peerBand,
}: {
  summary: AdvancedStatsSummary;
  peerBand: PeerBand;
}) {
  const rows: { label: string; split: SplitMetrics; peerAcpl: number }[] = [
    { label: "Opening", split: summary.phases.opening, peerAcpl: peerBand.openingAcpl },
    { label: "Middlegame", split: summary.phases.middlegame, peerAcpl: peerBand.middlegameAcpl },
    { label: "Endgame", split: summary.phases.endgame, peerAcpl: peerBand.endgameAcpl },
  ];
  return (
    <Paper withBorder>
      <Table highlightOnHover>
        <Table.Thead>
          <Table.Tr>
            <Table.Th>Phase</Table.Th>
            <Table.Th ta="center" w={68}>Grade</Table.Th>
            <Table.Th ta="right">Combined</Table.Th>
            <Table.Th ta="right">White</Table.Th>
            <Table.Th ta="right">Black</Table.Th>
            <Table.Th ta="right">ACPL</Table.Th>
            <Table.Th ta="right">Peer ACPL</Table.Th>
            <Table.Th ta="right">Moves</Table.Th>
          </Table.Tr>
        </Table.Thead>
        <Table.Tbody>
          {rows.map(({ label, split, peerAcpl }) => (
            <Table.Tr key={label}>
              <Table.Td fw={500}>{label}</Table.Td>
              <Table.Td ta="center">
                <GradeBadge grade={gradeFromAcpl(split.combined.avgCpl, peerAcpl)} />
              </Table.Td>
              <Table.Td ta="right" fw={600} c={split.combined.accuracy != null ? "cyan.3" : "dimmed"}>
                {fmtAccuracy(split.combined.accuracy)}
              </Table.Td>
              <Table.Td ta="right" c={split.white.accuracy != null ? undefined : "dimmed"}>
                {fmtAccuracy(split.white.accuracy)}
              </Table.Td>
              <Table.Td ta="right" c={split.black.accuracy != null ? undefined : "dimmed"}>
                {fmtAccuracy(split.black.accuracy)}
              </Table.Td>
              <Table.Td ta="right" c="dimmed">
                {split.combined.avgCpl != null ? split.combined.avgCpl.toFixed(1) : "—"}
              </Table.Td>
              <Table.Td ta="right" c="dimmed">
                ~{peerAcpl}
              </Table.Td>
              <Table.Td ta="right" c="dimmed">
                {split.combined.moveCount.toLocaleString()}
              </Table.Td>
            </Table.Tr>
          ))}
        </Table.Tbody>
      </Table>
    </Paper>
  );
}

function ExpandChevron({ expanded }: { expanded: boolean }) {
  return (
    <ActionIcon
      component="span"
      variant="subtle"
      color="gray"
      size="sm"
      aria-label={expanded ? "Collapse details" : "Expand details"}
      style={{ pointerEvents: "none" }}
    >
      {expanded ? <IconChevronUp size={16} /> : <IconChevronDown size={16} />}
    </ActionIcon>
  );
}

function LivePhaseRow({
  label,
  split,
  peerAcpl,
  expanded,
  onToggle,
}: {
  label: string;
  split: SplitMetrics;
  peerAcpl: number;
  expanded: boolean;
  onToggle: () => void;
}) {
  return (
    <>
      <Table.Tr onClick={onToggle} style={{ cursor: "pointer" }}>
        <Table.Td fw={500}>{label}</Table.Td>
        <Table.Td ta="center">
          <GradeBadge grade={gradeFromAcpl(split.combined.avgCpl, peerAcpl)} />
        </Table.Td>
        <Table.Td
          ta="right"
          c={split.combined.accuracy != null ? "cyan.3" : "dimmed"}
          fw={600}
          style={{ whiteSpace: "nowrap" }}
        >
          {fmtAccuracy(split.combined.accuracy)}
          {split.combined.avgCpl != null && (
            <Text span size="xs" c="dimmed" fw={400}>
              {" "}
              · {split.combined.avgCpl.toFixed(1)} ACPL
            </Text>
          )}
        </Table.Td>
        <Table.Td ta="right" c="dimmed">
          ~{peerAcpl} ACPL
        </Table.Td>
        <Table.Td ta="right" w={44}>
          <ExpandChevron expanded={expanded} />
        </Table.Td>
      </Table.Tr>
      {expanded && (
        <Table.Tr style={{ backgroundColor: "rgba(255, 255, 255, 0.025)" }}>
          <Table.Td colSpan={5} py="xs" px="md">
            {split.combined.moveCount > 0 ? (
              <Stack gap={4}>
                <Group gap="lg" wrap="wrap">
                  <Text size="xs">
                    <strong>White:</strong> {fmtAccuracy(split.white.accuracy)} (
                    {fmtCpl(split.white.avgCpl)}, {split.white.moveCount.toLocaleString()} moves)
                  </Text>
                  <Text size="xs">
                    <strong>Black:</strong> {fmtAccuracy(split.black.accuracy)} (
                    {fmtCpl(split.black.avgCpl)}, {split.black.moveCount.toLocaleString()} moves)
                  </Text>
                  <Text size="xs">
                    <strong>Combined:</strong> {fmtCpl(split.combined.avgCpl)} vs ~{peerAcpl} peer
                    ACPL
                  </Text>
                </Group>
                <Text size="xs" c="dimmed">
                  Computed from stored White-perspective evaluations using the report&apos;s phase
                  boundaries and harmonic-mean accuracy formula.
                </Text>
              </Stack>
            ) : (
              <Text size="xs" c="dimmed">
                Not enough evaluated moves in this phase for the selected timeframe.
              </Text>
            )}
          </Table.Td>
        </Table.Tr>
      )}
    </>
  );
}

export default function AdvancedStatsPage() {
  const [selected, setSelected] = useState<CategoryId>("overview");
  const [chartMode, setChartMode] = useState<"combined" | "sides">("combined");
  const [tacticsMode, setTacticsMode] = useState<"found" | "allowed">("found");
  const [showSpecializedMotifs, setShowSpecializedMotifs] = useState(false);
  const [tacticsSummary, setTacticsSummary] = useState<TacticsSummary | null>(null);
  const [tacticsLoading, setTacticsLoading] = useState(false);
  const [tacticsComputing, setTacticsComputing] = useState(false);
  const [tacticsError, setTacticsError] = useState<string | null>(null);
  const tacticsRequestSeq = useRef(0);
  const [structureFilter, setStructureFilter] = useState<string>("all");
  const [sacrificeFilter, setSacrificeFilter] = useState<string>("all");
  const [expandedRows, setExpandedRows] = useState<Record<string, boolean>>({});
  const toggleRow = (key: string) =>
    setExpandedRows((prev) => ({ ...prev, [key]: !prev[key] }));
  const [peerBandId, setPeerBandId] = useState<string>(
    () => localStorage.getItem("advanced-stats-peer-elo") ?? "auto",
  );
  const [showPeerTable, setShowPeerTable] = useState(false);
  const [insightsSummary, setInsightsSummary] = useState<InsightsSummary | null>(null);
  const [insightsLoading, setInsightsLoading] = useState(false);
  const [insightsComputing, setInsightsComputing] = useState(false);
  const [insightsError, setInsightsError] = useState<string | null>(null);
  const insightsRequestSeq = useRef(0);
  const [timeframe, setTimeframe] = useState<TimeframeKey>(() => {
    const saved = localStorage.getItem("advanced-stats-timeframe");
    if (saved && TIMEFRAME_OPTIONS.some((opt) => opt.value === saved)) {
      return saved as TimeframeKey;
    }
    return "90d";
  });
  const [timeControl, setTimeControl] = useState<TimeControlKey>(() => {
    const saved = localStorage.getItem("advanced-stats-time-control");
    if (saved && TIME_CONTROL_OPTIONS.some((opt) => opt.value === saved)) {
      return saved as TimeControlKey;
    }
    return "all";
  });
  const { startDate, endDate } = useMemo(() => getDateRange(timeframe), [timeframe]);

  const { data: databases = [], mutate, isLoading } = useSWR("databases", getDatabases);
  const usableDatabases = useMemo(
    () => databases.filter((db): db is SuccessDatabaseInfo => db.type === "success"),
    [databases],
  );
  const [favorite, setFavorite] = useState(
    () => localStorage.getItem("advanced-stats-favorite-db") ?? "",
  );
  const [databaseFile, setDatabaseFile] = useState("");
  useEffect(() => {
    if (usableDatabases.length === 0) {
      setDatabaseFile("");
      return;
    }
    const exists = usableDatabases.some((db) => db.file === databaseFile);
    if (!exists) {
      setDatabaseFile(
        usableDatabases.find((db) => db.file === favorite)?.file ?? usableDatabases[0].file,
      );
    }
  }, [usableDatabases, favorite, databaseFile]);
  const navigate = useNavigate();
  const [, setTabs] = useAtom(tabsAtom);
  const setActiveTab = useSetAtom(activeTabAtom);
  const [openingGameKey, setOpeningGameKey] = useState<string | null>(null);
  const database = usableDatabases.find((db) => db.file === databaseFile);
  const engines = useAtomValue(enginesAtom) ?? [];
  const sessions = useAtomValue(sessionsAtom);
  const is3d = useAtomValue(is3dAtom);
  const engine = engines.find((item) => item.type === "local" && item.enabled !== false);
  const [jobId, setJobId] = useState<string | null>(null);
  const [progress, setProgress] = useState<{
    done: number;
    total: number;
    state: string;
    currentGame?: number;
    error?: string;
  } | null>(null);
  const [busy, setBusy] = useState(false);
  const [failedGames, setFailedGames] = useState<ReviewGame[]>([]);
  const [summary, setSummary] = useState<AdvancedStatsSummary | null>(null);
  const [summaryLoading, setSummaryLoading] = useState(false);
  const [summaryError, setSummaryError] = useState<string | null>(null);
  const [timeSummary, setTimeSummary] = useState<TimeStatsSummary | null>(null);
  const [timeLoading, setTimeLoading] = useState(false);
  const [timeError, setTimeError] = useState<string | null>(null);
  const [timeViewMode, setTimeViewMode] = useState<"all" | "strengths">("all");
  const [timeChartMetric, setTimeChartMetric] = useState<"accuracy" | "blunders">("accuracy");
  const timeRequestSeq = useRef(0);
  const statsPathRef = useRef<string | null>(null);
  const jobIdRef = useRef<string | null>(null);
  const progressOffsetRef = useRef(0);
  const progressTotalRef = useRef(0);
  const cancelRequested = useRef(false);
  const pauseRequested = useRef(false);
  const summaryRequestSeq = useRef(0);

  const getStatsPath = useCallback(async () => {
    if (!statsPathRef.current) {
      statsPathRef.current = await join(await appDataDir(), "advanced-stats.sqlite");
    }
    return statsPathRef.current;
  }, []);

  const refreshSummary = useCallback(
    async (dbFile: string | undefined = database?.file) => {
      if (!dbFile) {
        setSummary(null);
        setSummaryError(null);
        return;
      }
      const seq = ++summaryRequestSeq.current;
      setSummaryLoading(true);
      setSummaryError(null);
      try {
        const statsPath = await getStatsPath();
        const enginePath = engine && engine.type === "local" ? engine.path : null;
        const result = await invoke<AdvancedStatsSummary>("get_advanced_stats_summary", {
          sourceDatabase: dbFile,
          statsPath,
          enginePath,
          depth: enginePath ? REVIEW_DEPTH : null,
          startDate,
          endDate,
          timeControl,
        });
        if (seq === summaryRequestSeq.current) {
          setSummary(result);
        }
      } catch (error) {
        if (seq === summaryRequestSeq.current) {
          setSummaryError(String(error));
        }
      } finally {
        if (seq === summaryRequestSeq.current) {
          setSummaryLoading(false);
        }
      }
    },
    [database?.file, engine, getStatsPath, startDate, endDate, timeControl],
  );

  useEffect(() => {
    void refreshSummary(database?.file);
  }, [database?.file, engine, refreshSummary]);

  const refreshTacticsSummary = useCallback(
    async (dbFile: string | undefined = database?.file) => {
      if (!dbFile) {
        setTacticsSummary(null);
        setTacticsError(null);
        return;
      }
      const seq = ++tacticsRequestSeq.current;
      setTacticsLoading(true);
      setTacticsError(null);
      try {
        const statsPath = await getStatsPath();
        const enginePath = engine && engine.type === "local" ? engine.path : null;
        const result = await invoke<TacticsSummary>("get_tactics_summary", {
          sourceDatabase: dbFile,
          statsPath,
          enginePath,
          depth: enginePath ? REVIEW_DEPTH : null,
          startDate,
          endDate,
          timeControl,
        });
        if (seq === tacticsRequestSeq.current) {
          setTacticsSummary(result);
        }
      } catch (error) {
        if (seq === tacticsRequestSeq.current) {
          setTacticsError(String(error));
        }
      } finally {
        if (seq === tacticsRequestSeq.current) {
          setTacticsLoading(false);
        }
      }
    },
    [database?.file, engine, getStatsPath, startDate, endDate, timeControl],
  );

  useEffect(() => {
    if (selected === "tactics" || selected === "overview") {
      void refreshTacticsSummary(database?.file);
    }
  }, [selected, database?.file, engine, refreshTacticsSummary]);

  const refreshInsightsSummary = useCallback(
    async (dbFile: string | undefined = database?.file) => {
      if (!dbFile) {
        setInsightsSummary(null);
        setInsightsError(null);
        return;
      }
      const seq = ++insightsRequestSeq.current;
      setInsightsLoading(true);
      setInsightsError(null);
      try {
        const statsPath = await getStatsPath();
        const enginePath = engine && engine.type === "local" ? engine.path : null;
        const result = await invoke<InsightsSummary>("get_insights_summary", {
          sourceDatabase: dbFile,
          statsPath,
          enginePath,
          depth: enginePath ? REVIEW_DEPTH : null,
          startDate,
          endDate,
          timeControl,
          structureFilter,
          sacrificeFilter,
        });
        if (seq === insightsRequestSeq.current) {
          setInsightsSummary(result);
        }
      } catch (error) {
        if (seq === insightsRequestSeq.current) {
          setInsightsError(String(error));
        }
      } finally {
        if (seq === insightsRequestSeq.current) {
          setInsightsLoading(false);
        }
      }
    },
    [
      database?.file,
      engine,
      getStatsPath,
      startDate,
      endDate,
      timeControl,
      structureFilter,
      sacrificeFilter,
    ],
  );

  const refreshTimeSummary = useCallback(
    async (dbFile: string | undefined = database?.file) => {
      if (!dbFile) {
        setTimeSummary(null);
        setTimeError(null);
        return;
      }
      const seq = ++timeRequestSeq.current;
      setTimeLoading(true);
      setTimeError(null);
      try {
        const statsPath = await getStatsPath();
        const result = await invoke<TimeStatsSummary>("get_time_stats", {
          sourceDatabase: dbFile,
          statsPath,
          timeControl,
          startDate,
          endDate,
        });
        if (seq === timeRequestSeq.current) {
          setTimeSummary(result);
        }
      } catch (error) {
        if (seq === timeRequestSeq.current) {
          setTimeError(String(error));
        }
      } finally {
        if (seq === timeRequestSeq.current) {
          setTimeLoading(false);
        }
      }
    },
    [database?.file, getStatsPath, startDate, endDate, timeControl],
  );

  useEffect(() => {
    if (
      selected === "overview" ||
      selected === "openings" ||
      selected === "endgames" ||
      selected === "strategy" ||
      selected === "brilliant" ||
      selected === "tactics"
    ) {
      void refreshInsightsSummary(database?.file);
    }
    if (selected === "time") {
      void refreshTimeSummary(database?.file);
    }
  }, [selected, database?.file, engine, refreshInsightsSummary, refreshTimeSummary]);

  async function openBrilliantGame(item: BrilliantMoveItem) {
    if (!database) return;
    const key = `${item.gameId}-${item.ply}`;
    setOpeningGameKey(key);
    try {
      const game = await invoke<NormalizedGame | null>("get_db_game", {
        file: database.file,
        gameId: item.gameId,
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
        position: Array(item.ply + 1).fill(0),
      });
      void navigate({ to: "/" });
    } catch (error) {
      setInsightsError(String(error));
    } finally {
      setOpeningGameKey(null);
    }
  }

  async function computeInsights() {
    if (!database) return;
    setInsightsComputing(true);
    setInsightsError(null);
    try {
      const statsPath = await getStatsPath();
      const enginePath = engine && engine.type === "local" ? engine.path : null;
      const result = await invoke<InsightsSummary>("compute_insights_stats", {
        sourceDatabase: database.file,
        statsPath,
        enginePath,
        depth: enginePath ? REVIEW_DEPTH : null,
        startDate,
        endDate,
        timeControl,
        structureFilter,
        sacrificeFilter,
      });
      setInsightsSummary(result);
    } catch (error) {
      setInsightsError(String(error));
    } finally {
      setInsightsComputing(false);
    }
  }

  async function computeTactics() {
    if (!database) return;
    setTacticsComputing(true);
    setTacticsError(null);
    try {
      const statsPath = await getStatsPath();
      const enginePath = engine && engine.type === "local" ? engine.path : null;
      const result = await invoke<TacticsSummary>("compute_tactics_stats", {
        sourceDatabase: database.file,
        statsPath,
        enginePath,
        depth: enginePath ? REVIEW_DEPTH : null,
        startDate,
        endDate,
        timeControl,
      });
      setTacticsSummary(result);
    } catch (error) {
      setTacticsError(String(error));
    } finally {
      setTacticsComputing(false);
    }
  }

  const autoTacticsKeyRef = useRef<string | null>(null);
  const autoInsightsKeyRef = useRef<string | null>(null);

  useEffect(() => {
    if (
      !database ||
      busy ||
      tacticsComputing ||
      tacticsLoading ||
      !tacticsSummary ||
      tacticsSummary.totalReviewedGames === 0 ||
      tacticsSummary.pendingGames <= 0
    ) {
      return;
    }
    const triggerKey = `${database.file}:${tacticsSummary.tacticsRulesVersion}:${tacticsSummary.totalReviewedGames}:${tacticsSummary.pendingGames}`;
    if (autoTacticsKeyRef.current === triggerKey) return;
    autoTacticsKeyRef.current = triggerKey;
    void computeTactics();
  }, [database, busy, tacticsComputing, tacticsLoading, tacticsSummary]);

  useEffect(() => {
    if (
      !database ||
      busy ||
      insightsComputing ||
      insightsLoading ||
      !insightsSummary ||
      insightsSummary.totalReviewedGames === 0 ||
      insightsSummary.pendingGames <= 0
    ) {
      return;
    }
    const triggerKey = `${database.file}:${insightsSummary.insightsRulesVersion}:${insightsSummary.totalReviewedGames}:${insightsSummary.pendingGames}`;
    if (autoInsightsKeyRef.current === triggerKey) return;
    autoInsightsKeyRef.current = triggerKey;
    void computeInsights();
  }, [database, busy, insightsComputing, insightsLoading, insightsSummary]);

  useEffect(() => {
    const onStatsUpdated = (ev: Event) => {
      const detail = (ev as CustomEvent<{ sourceDatabase?: string | null }>).detail;
      void mutate();
      if (!database?.file) return;
      if (!detail?.sourceDatabase || detail.sourceDatabase === database.file) {
        void refreshSummary(database.file);
        void refreshTacticsSummary(database.file);
        void refreshInsightsSummary(database.file);
        if (selected === "time") {
          void refreshTimeSummary(database.file);
        }
      }
    };
    window.addEventListener("advanced-stats-updated", onStatsUpdated);
    return () => window.removeEventListener("advanced-stats-updated", onStatsUpdated);
  }, [
    database?.file,
    mutate,
    refreshInsightsSummary,
    refreshSummary,
    refreshTacticsSummary,
    refreshTimeSummary,
    selected,
  ]);

  useEffect(() => {
    const unlisten = listen<{
      jobId: string;
      done: number;
      total: number;
      state: string;
      currentGame?: number;
      error?: string;
    }>("advanced-stats-progress", (event) => {
      if (event.payload.jobId === jobId) {
        setProgress({
          ...event.payload,
          done: progressOffsetRef.current + event.payload.done,
          total: progressTotalRef.current || event.payload.total,
        });
      }
    });
    return () => {
      void unlisten.then((off) => off());
    };
  }, [jobId]);

  async function waitWhilePaused() {
    while (pauseRequested.current && !cancelRequested.current) {
      await new Promise((resolve) => setTimeout(resolve, 150));
    }
  }

  async function runBatch() {
    if (!database || !engine || engine.type !== "local") return;
    cancelRequested.current = false;
    pauseRequested.current = false;
    jobIdRef.current = null;
    setJobId(null);
    setBusy(true);
    setProgress({ done: 0, total: database.game_count, state: "scanning" });
    try {
      const statsPath = await getStatsPath();
      setFailedGames([]);
      // Load already-reviewed keys once so unchanged games skip PGN parsing, IPC, and re-aggregation.
      const existingKeys = await invoke<{ gameId: number; gameFingerprint: string }[]>(
        "get_reviewed_game_keys",
        {
          sourceDatabase: database.file,
          statsPath,
          enginePath: engine.path,
          depth: REVIEW_DEPTH,
        },
      );
      const reviewedFingerprints = new Map<number, Set<string>>();
      for (const item of existingKeys) {
        let set = reviewedFingerprints.get(item.gameId);
        if (!set) {
          set = new Set<string>();
          reviewedFingerprints.set(item.gameId, set);
        }
        set.add(item.gameFingerprint);
      }

      let scanned = 0;
      let skipped = 0;
      let newlyAnalyzed = 0;
      const totalPages = Math.ceil(database.game_count / SCAN_PAGE_SIZE);
      for (let page = 1; page <= totalPages; page++) {
        await waitWhilePaused();
        if (cancelRequested.current) break;

        const result = await query_games(database.file, {
          options: {
            page,
            pageSize: SCAN_PAGE_SIZE,
            sort: "id",
            direction: "asc",
            skipCount: false,
          },
        });
        await waitWhilePaused();
        if (cancelRequested.current) break;

        const pendingGames: ReviewGame[] = [];
        for (const game of result.data) {
          const fingerprint = `${game.id}:${game.fen}:${game.moves}`;
          if (reviewedFingerprints.get(game.id)?.has(fingerprint)) {
            skipped += 1;
            continue;
          }
          try {
            const parsed = parsePgn(game.moves)[0];
            if (!parsed) continue;
            const [position] = positionFromFen(game.fen);
            if (!position) continue;
            const moves: string[] = [];
            for (const node of parsed.moves.mainline()) {
              const move = parseSan(position, node.san!);
              if (!move) continue;
              moves.push(makeUci(move));
              position.play(move);
            }
            pendingGames.push({
              id: game.id,
              fingerprint,
              fen: game.fen,
              moves,
              result: game.result,
            });
          } catch {
            // Skip unparseable game rows
          }
        }

        if (pendingGames.length === 0) {
          scanned += result.data.length;
          setProgress({ done: scanned, total: database.game_count, state: "scanning" });
          if (result.data.length < SCAN_PAGE_SIZE) break;
          continue;
        }

        let pageOffset = scanned + (result.data.length - pendingGames.length);
        for (let offset = 0; offset < pendingGames.length; offset += REVIEW_CHUNK_SIZE) {
          await waitWhilePaused();
          if (cancelRequested.current) break;

          const chunk = pendingGames.slice(offset, offset + REVIEW_CHUNK_SIZE);
          const chunkId = `${crypto.randomUUID()}-${page}-${offset}`;
          jobIdRef.current = chunkId;
          setJobId(chunkId);
          progressOffsetRef.current = pageOffset;
          progressTotalRef.current = database.game_count;
          const failedIds = await invoke<number[]>("review_game_batch", {
            jobId: chunkId,
            enginePath: engine.path,
            statsPath,
            sourceDatabase: database.file,
            games: chunk,
            depth: REVIEW_DEPTH,
          });
          jobIdRef.current = null;
          const failedSet = new Set(failedIds);
          if (failedIds.length) {
            setFailedGames((previous) => [
              ...previous,
              ...chunk.filter(
                (game) =>
                  failedSet.has(game.id) && !previous.some((item) => item.id === game.id),
              ),
            ]);
          }
          const succeeded = chunk.filter((game) => !failedSet.has(game.id));
          newlyAnalyzed += succeeded.length;
          pageOffset += chunk.length;
          setProgress({ done: pageOffset, total: database.game_count, state: "running" });
          if (succeeded.length > 0 && !cancelRequested.current) {
            await refreshSummary(database.file);
          }
        }

        scanned += result.data.length;
        if (cancelRequested.current) break;
        if (result.data.length < SCAN_PAGE_SIZE) break;
      }

      if (newlyAnalyzed > 0) {
        await refreshSummary(database.file);
      }
      if (!cancelRequested.current && (newlyAnalyzed > 0 || skipped > 0)) {
        setProgress({
          done: database.game_count,
          total: database.game_count,
          state: "calculating tactics & insights",
        });
        await Promise.all([computeTactics(), computeInsights()]);
        if (selected === "time") {
          await refreshTimeSummary(database.file);
        }
      }
      const summaryNote =
        newlyAnalyzed === 0 && skipped > 0
          ? `up to date (${skipped.toLocaleString()} skipped)`
          : cancelRequested.current
            ? "cancelled"
            : "complete";
      setProgress({
        done: cancelRequested.current ? scanned : database.game_count,
        total: database.game_count,
        state: summaryNote,
      });
    } catch (error) {
      setProgress((p) => (p ? { ...p, state: "failed", error: String(error) } : null));
    } finally {
      jobIdRef.current = null;
      pauseRequested.current = false;
      setBusy(false);
    }
  }

  async function retryFailed() {
    if (!database || !engine || engine.type !== "local" || busy || failedGames.length === 0) return;
    const statsPath = await getStatsPath();
    setBusy(true);
    cancelRequested.current = false;
    pauseRequested.current = false;
    const retryList = [...failedGames];
    setProgress({ done: 0, total: retryList.length, state: "retrying" });
    let remaining = retryList;
    let newlyAnalyzed = 0;
    try {
      for (let offset = 0; offset < retryList.length; offset += REVIEW_CHUNK_SIZE) {
        await waitWhilePaused();
        if (cancelRequested.current) break;
        const games = retryList.slice(offset, offset + REVIEW_CHUNK_SIZE);
        const chunkId = `${crypto.randomUUID()}-retry-${offset}`;
        jobIdRef.current = chunkId;
        setJobId(chunkId);
        progressOffsetRef.current = offset;
        progressTotalRef.current = retryList.length;
        const failedIds = await invoke<number[]>("review_game_batch", {
          jobId: chunkId,
          enginePath: engine.path,
          statsPath,
          sourceDatabase: database.file,
          games,
          depth: REVIEW_DEPTH,
        });
        jobIdRef.current = null;
        const failed = games.filter((game) => failedIds.includes(game.id));
        newlyAnalyzed += games.length - failed.length;
        remaining = [
          ...remaining.filter((game) => !games.some((item) => item.id === game.id)),
          ...failed,
        ];
        setFailedGames(remaining);
        setProgress({
          done: Math.min(offset + games.length, retryList.length),
          total: retryList.length,
          state: "retrying",
        });
        if (games.length - failed.length > 0 && !cancelRequested.current) {
          await refreshSummary(database.file);
        }
      }
      if (newlyAnalyzed > 0) {
        await refreshSummary(database.file);
        if (!cancelRequested.current) {
          await Promise.all([computeTactics(), computeInsights()]);
        }
      }
      setProgress({
        done: retryList.length - remaining.length,
        total: retryList.length,
        state: cancelRequested.current ? "cancelled" : "complete",
      });
    } catch (error) {
      setProgress((p) => (p ? { ...p, state: "failed", error: String(error) } : null));
    } finally {
      jobIdRef.current = null;
      pauseRequested.current = false;
      setBusy(false);
    }
  }

  async function controlJob(action: "pause" | "resume" | "cancel") {
    // Update refs first so Pause/Cancel ALWAYS take effect between chunks or during a scan,
    // even if no backend chunk is currently active.
    if (action === "cancel") {
      cancelRequested.current = true;
      pauseRequested.current = false;
      setProgress((p) => (p ? { ...p, state: "cancelling" } : p));
    } else if (action === "pause") {
      pauseRequested.current = true;
      setProgress((p) => (p ? { ...p, state: "paused" } : p));
    } else {
      pauseRequested.current = false;
      setProgress((p) => (p ? { ...p, state: "running" } : p));
    }
    const activeJobId = jobIdRef.current;
    if (!activeJobId) return;
    try {
      await invoke("set_review_job_state", { jobId: activeJobId, stateName: action });
    } catch {
      // Chunk may have just finished between click and IPC; refs above already handle the next iteration.
    }
  }

  const chooseFavorite = (file: string) => {
    setFavorite(file);
    localStorage.setItem("advanced-stats-favorite-db", file);
  };

  const chooseTimeframe = (value: string | null) => {
    if (!value) return;
    const next = value as TimeframeKey;
    setTimeframe(next);
    localStorage.setItem("advanced-stats-timeframe", next);
  };

  const chooseTimeControl = (value: string | null) => {
    if (!value) return;
    const next = value as TimeControlKey;
    setTimeControl(next);
    localStorage.setItem("advanced-stats-time-control", next);
  };

  const timeControlSelectData = useMemo(() => {
    const counts = summary?.timeControlCounts ?? {};
    const totalInRange = Object.values(counts).reduce((sum, c) => sum + c, 0);
    return TIME_CONTROL_OPTIONS.filter(
      (opt) =>
        opt.value === "all" ||
        opt.value === "bullet" ||
        opt.value === "blitz" ||
        opt.value === "rapid" ||
        (counts[opt.value] ?? 0) > 0 ||
        timeControl === opt.value,
    ).map((opt) => {
      const count = opt.value === "all" ? totalInRange : (counts[opt.value] ?? 0);
      return {
        value: opt.value,
        label: summary ? `${opt.label} (${count.toLocaleString()})` : opt.label,
      };
    });
  }, [summary, timeControl]);

  const current = categories.find((category) => category.id === selected)!;
  const wdl = summary?.databaseWdl;
  const totalDbGames = summary?.totalDatabaseGames ?? database?.game_count ?? 0;
  const totalAnalyzedGames = summary?.totalAnalyzedGames ?? 0;
  const dbCoveragePct = totalDbGames > 0 ? Math.min(100, (totalAnalyzedGames / totalDbGames) * 100) : 0;

  const analysisStatus: "none" | "stale" | "partial" | "complete" = useMemo(() => {
    if (!summary) return "none";
    if (summary.totalAnalyzedGames === 0 && summary.staleGames > 0) return "stale";
    if (summary.totalAnalyzedGames === 0) return "none";
    if (summary.totalDatabaseGames > 0 && summary.totalAnalyzedGames < summary.totalDatabaseGames) {
      return "partial";
    }
    return "complete";
  }, [summary]);

  const overviewChartData = useMemo(
    () =>
      (summary?.dailyTrend ?? []).map((point) => ({
        date: point.date,
        gameCount: point.gameCount,
        evaluatedMoves: point.evaluatedMoves,
        Combined:
          point.combinedAccuracy != null ? Number(point.combinedAccuracy.toFixed(1)) : null,
        White: point.whiteAccuracy != null ? Number(point.whiteAccuracy.toFixed(1)) : null,
        Black: point.blackAccuracy != null ? Number(point.blackAccuracy.toFixed(1)) : null,
      })),
    [summary?.dailyTrend],
  );

  const overviewChartDomain = useMemo(() => {
    const values =
      chartMode === "combined"
        ? overviewChartData.map((d) => d.Combined)
        : overviewChartData.flatMap((d) => [d.White, d.Black]);
    return computeChartDomain(values);
  }, [chartMode, overviewChartData]);

  const phaseChartData = useMemo(() => {
    if (selected !== "openings" && selected !== "endgames") return [];
    return (summary?.dailyTrend ?? [])
      .map((point) => {
        const value = selected === "openings" ? point.openingAccuracy : point.endgameAccuracy;
        return value != null
          ? {
              date: point.date,
              gameCount: point.gameCount,
              evaluatedMoves: point.evaluatedMoves,
              Accuracy: Number(value.toFixed(1)),
            }
          : null;
      })
      .filter(
        (
          item,
        ): item is { date: string; gameCount: number; evaluatedMoves: number; Accuracy: number } =>
          item !== null,
      );
  }, [selected, summary?.dailyTrend]);

  const phaseChartDomain = useMemo(
    () => computeChartDomain(phaseChartData.map((d) => d.Accuracy)),
    [phaseChartData],
  );

  const activeTimeframeLabel =
    TIMEFRAME_OPTIONS.find((opt) => opt.value === timeframe)?.label ?? "All time";
  const activeTimeControlShort =
    TIME_CONTROL_OPTIONS.find((opt) => opt.value === timeControl)?.shortLabel ?? "All";
  const linkedRating = useMemo(
    () =>
      resolveLinkedSessionRating(
        sessions,
        database?.filename,
        timeControl,
        summary?.timeControlCounts ?? {},
      ),
    [sessions, database?.filename, timeControl, summary?.timeControlCounts],
  );
  const activeAutoElo = linkedRating?.elo ?? summary?.playerAvgElo ?? null;
  const activeAutoLabel = linkedRating
    ? `Auto (${linkedRating.label})`
    : summary?.playerAvgElo != null
      ? `Auto (avg ${summary.playerAvgElo})`
      : "Auto (1200–1399)";
  const peerBand = useMemo(() => {
    if (peerBandId !== "auto") {
      return PEER_BENCHMARKS.find((b) => b.id === peerBandId) ?? findPeerBandForElo(activeAutoElo);
    }
    return findPeerBandForElo(activeAutoElo);
  }, [peerBandId, activeAutoElo]);
  const peerTargetAccuracy = peerAccuracyForTimeControl(peerBand, timeControl);
  const choosePeerBand = (value: string | null) => {
    if (!value) return;
    setPeerBandId(value);
    localStorage.setItem("advanced-stats-peer-elo", value);
  };

  return (
    <Group align="stretch" gap={0} h="100%" wrap="nowrap">
      <Stack
        w={200}
        p="sm"
        gap={4}
        style={{ borderRight: "1px solid var(--mantine-color-default-border)" }}
      >
        {categories.map((category) => (
          <NavLink
            key={category.id}
            active={selected === category.id}
            label={category.label}
            leftSection={
              <span
                style={{
                  width: 22,
                  height: 22,
                  display: "inline-flex",
                  alignItems: "center",
                  justifyContent: "center",
                }}
              >
                <CategoryIcon id={category.id} size={20} />
              </span>
            }
            onClick={() => setSelected(category.id)}
          />
        ))}
      </Stack>

      <div style={{ flex: 1, minWidth: 0, overflow: "auto", padding: "var(--mantine-spacing-lg)" }}>
        <Stack gap="md">
          <Group align="end" wrap="wrap">
            <Select
              label="Database"
              placeholder={isLoading ? "Loading databases…" : "Choose a database"}
              data={usableDatabases.map((db) => ({ value: db.file, label: db.title }))}
              value={databaseFile || null}
              onChange={(value) => value && setDatabaseFile(value)}
              leftSection={<IconBook2 size={16} />}
              style={{ minWidth: 260 }}
            />
            <Select
              label="Time control"
              data={timeControlSelectData}
              value={timeControl}
              onChange={chooseTimeControl}
              leftSection={<IconClock size={16} />}
              allowDeselect={false}
              style={{ minWidth: 205 }}
            />
            <Select
              label="Timeframe"
              data={TIMEFRAME_OPTIONS.map((opt) => ({ value: opt.value, label: opt.label }))}
              value={timeframe}
              onChange={chooseTimeframe}
              leftSection={<IconCalendar size={16} />}
              allowDeselect={false}
              style={{ minWidth: 165 }}
            />
            <Tooltip
              label={
                databaseFile && favorite === databaseFile
                  ? "Remove favorite"
                  : "Make default database favorite"
              }
            >
              <ActionIcon
                size="lg"
                variant="default"
                aria-label="Toggle favorite database"
                disabled={!databaseFile}
                onClick={() =>
                  databaseFile && chooseFavorite(favorite === databaseFile ? "" : databaseFile)
                }
              >
                {databaseFile && favorite === databaseFile ? (
                  <IconStarFilled size={18} color="gold" />
                ) : (
                  <IconStar size={18} />
                )}
              </ActionIcon>
            </Tooltip>
            <Tooltip label="Refresh database list and stats summary">
              <ActionIcon
                size="lg"
                variant="default"
                loading={isLoading || summaryLoading}
                onClick={() => {
                  void mutate();
                  void refreshSummary(database?.file);
                  void refreshTacticsSummary(database?.file);
                  void refreshInsightsSummary(database?.file);
                }}
                aria-label="Refresh databases and stats"
              >
                <IconRefresh size={18} />
              </ActionIcon>
            </Tooltip>
            {summary && (
              <Text size="sm" c="dimmed">
                {timeframe === "all"
                  ? `${summary.totalDatabaseGames.toLocaleString()} games`
                  : `${summary.databaseWdl.totalGames.toLocaleString()} of ${summary.totalDatabaseGames.toLocaleString()} games`}
                {summary.earliestGameDate && summary.latestGameDate
                  ? ` · ${formatDayLabel(summary.earliestGameDate)} – ${formatDayLabel(summary.latestGameDate)}`
                  : ""}
              </Text>
            )}
          </Group>

          {wdl && (
            <Group gap="xs" wrap="wrap">
              <Badge variant="light" color="green">
                White wins {wdl.whiteWins.toLocaleString()} ({fmtPct(wdl.whiteWins, wdl.totalGames)})
              </Badge>
              <Badge variant="light" color="gray">
                Draws {wdl.draws.toLocaleString()} ({fmtPct(wdl.draws, wdl.totalGames)})
              </Badge>
              <Badge variant="light" color="red">
                Black wins {wdl.blackWins.toLocaleString()} ({fmtPct(wdl.blackWins, wdl.totalGames)})
              </Badge>
              {wdl.unknownResults > 0 && (
                <Badge variant="light" color="yellow">
                  Unknown {wdl.unknownResults.toLocaleString()} (
                  {fmtPct(wdl.unknownResults, wdl.totalGames)})
                </Badge>
              )}
            </Group>
          )}

          <Group wrap="wrap" gap="sm">
            <Button disabled={!database || !engine || busy} onClick={() => void runBatch()}>
              Analyze all games
            </Button>
            {failedGames.length > 0 && (
              <Button
                variant="light"
                disabled={!database || !engine || busy}
                onClick={() => void retryFailed()}
              >
                Retry failed ({failedGames.length})
              </Button>
            )}
            {busy && (
              <>
                <Button
                  variant="default"
                  onClick={() =>
                    void controlJob(progress?.state === "paused" ? "resume" : "pause")
                  }
                >
                  {progress?.state === "paused" ? "Resume" : "Pause"}
                </Button>
                <Button color="red" variant="light" onClick={() => void controlJob("cancel")}>
                  Cancel
                </Button>
              </>
            )}
            {progress && (
              <Text size="sm">
                {progress.state}: {progress.done}/{progress.total}
                {progress.currentGame ? ` · game ${progress.currentGame}` : ""}
                {progress.error ? ` · ${progress.error}` : ""}
              </Text>
            )}
          </Group>

          {!engine && (
            <Alert icon={<IconAlertCircle size={16} />} color="yellow" variant="light">
              No enabled local UCI engine found. Install or enable a local engine to run bulk game
              reviews.
            </Alert>
          )}

          {summaryError && (
            <Alert icon={<IconAlertCircle size={16} />} color="red" variant="light">
              Failed to load stats summary: {summaryError}
            </Alert>
          )}

          {progress && (
            <Progress
              value={progress.total ? Math.min(100, (progress.done / progress.total) * 100) : 0}
              size="sm"
              aria-label="Game analysis progress"
            />
          )}

          {summary && (
            <Card withBorder p="sm">
              <Stack gap="xs">
                <Group justify="space-between" wrap="wrap" gap="xs">
                  <Group gap="xs">
                    <Badge
                      color={
                        analysisStatus === "complete"
                          ? "green"
                          : analysisStatus === "partial"
                            ? "blue"
                            : analysisStatus === "stale"
                              ? "yellow"
                              : "gray"
                      }
                      variant="light"
                    >
                      {analysisStatus === "complete"
                        ? "Analyzed"
                        : analysisStatus === "partial"
                          ? "Partial analysis"
                          : analysisStatus === "stale"
                            ? "Needs refresh (older rules)"
                            : "Not analyzed yet"}
                    </Badge>
                    <Text size="sm">
                      {summary.totalAnalyzedGames.toLocaleString()} /{" "}
                      {summary.totalDatabaseGames.toLocaleString()} games analyzed
                    </Text>
                    {summary.staleGames > 0 && (
                      <Text size="xs" c="yellow">
                        · {summary.staleGames.toLocaleString()} older review
                        {summary.staleGames === 1 ? "" : "s"}
                      </Text>
                    )}
                    {summary.failedGames > 0 && (
                      <Text size="xs" c="red">
                        · {summary.failedGames.toLocaleString()} failed
                      </Text>
                    )}
                  </Group>
                  <Group gap={6}>
                    <Badge variant="outline" size="xs">
                      Review v{summary.rulesVersion}
                    </Badge>
                    <Badge variant="outline" size="xs">
                      Metrics v{summary.metricsRulesVersion}
                    </Badge>
                    <Badge variant="outline" size="xs">
                      Depth {summary.budgetValue ?? REVIEW_DEPTH} · 1 worker
                    </Badge>
                    <Badge variant="outline" size="xs">
                      {summary.scorePerspective} perspective
                    </Badge>
                  </Group>
                </Group>
                {totalDbGames > 0 && (
                  <Progress value={dbCoveragePct} size="xs" aria-label="Database review coverage" />
                )}
                <Text size="xs" c="dimmed">
                  {analysisStatus === "none" &&
                    "No completed reviews match this database, engine, and rules version yet. Click Analyze all games to populate real metrics."}
                  {analysisStatus === "stale" &&
                    "Existing reviews came from an older rules version (without per-ply FENs). Click Analyze all games to refresh them."}
                  {analysisStatus === "partial" &&
                    `${(summary.totalDatabaseGames - summary.totalAnalyzedGames).toLocaleString()} game${summary.totalDatabaseGames - summary.totalAnalyzedGames === 1 ? "" : "s"} not yet reviewed in database. Showing ${summary.analyzedGames.toLocaleString()} reviewed game${summary.analyzedGames === 1 ? "" : "s"} (${summary.evaluatedMoves.toLocaleString()} moves) in ${activeTimeframeLabel.toLowerCase()}.`}
                  {analysisStatus === "complete" &&
                    `All ${summary.totalAnalyzedGames.toLocaleString()} games reviewed. Showing ${summary.analyzedGames.toLocaleString()} game${summary.analyzedGames === 1 ? "" : "s"} (${summary.evaluatedMoves.toLocaleString()} moves) in ${activeTimeframeLabel.toLowerCase()}. Adding new games and running Analyze all games skips unchanged reviews.`}
                  {summary.lastReviewedAt ? ` Last reviewed: ${summary.lastReviewedAt}.` : ""}
                </Text>
              </Stack>
            </Card>
          )}

          <Group justify="space-between" wrap="wrap" gap="xs">
            <Title order={2}>
              {selected === "overview" ? (
                "Advanced Stats"
              ) : (
                <Group gap={10} align="center" component="span" style={{ display: "inline-flex" }}>
                  <CategoryIcon id={current.id} size={26} />
                  <span>{current.label}</span>
                </Group>
              )}
            </Title>
            {selected === "overview" && summary && summary.overall.combined.accuracy != null && (
              <Badge variant="light" color="cyan" size="lg">
                {fmtAccuracy(summary.overall.combined.accuracy)} combined accuracy ·{" "}
                {timeControl === "all" ? activeTimeframeLabel : `${activeTimeControlShort} · ${activeTimeframeLabel}`}
              </Badge>
            )}
            {selected === "brilliant" && insightsSummary && insightsSummary.analyzedGames > 0 && (
              <Badge variant="light" color="teal" size="lg">
                {insightsSummary.brilliantCount.toLocaleString()} total brilliant{" "}
                {insightsSummary.brilliantCount === 1 ? "move" : "moves"}
              </Badge>
            )}
          </Group>

          {summary &&
            timeframe !== "all" &&
            summary.databaseWdl.totalGames === 0 &&
            summary.totalDatabaseGames > 0 && (
              <Alert icon={<IconInfoCircle size={16} />} color="blue" variant="light">
                <Group justify="space-between" wrap="wrap" gap="sm">
                  <Text size="sm">
                    No games found in {activeTimeframeLabel.toLowerCase()}
                    {summary.latestGameDate
                      ? ` (latest game in database: ${formatDayLabel(summary.latestGameDate)}).`
                      : "."}
                  </Text>
                  <Button size="xs" variant="light" onClick={() => chooseTimeframe("all")}>
                    View all time
                  </Button>
                </Group>
              </Alert>
            )}

          {selected === "overview" && summary && (
            <Stack gap="md">
              <SimpleGrid cols={{ base: 1, sm: 3 }} spacing="sm">
                <AccuracySummaryCard label="White" metric={summary.overall.white} swatch="white" />
                <AccuracySummaryCard label="Black" metric={summary.overall.black} swatch="black" />
                <AccuracySummaryCard label="Combined" metric={summary.overall.combined} />
              </SimpleGrid>

              <Card withBorder p="sm">
                <Stack gap="xs">
                  <Group justify="space-between" wrap="wrap" gap="xs">
                    <Stack gap={0}>
                      <Text size="sm" fw={600}>
                        Accuracy by Day
                      </Text>
                      <Text size="xs" c="dimmed">
                        Move-weighted daily harmonic mean · {activeTimeframeLabel} (
                        {overviewChartData.length}{" "}
                        {overviewChartData.length === 1 ? "day" : "days"})
                      </Text>
                    </Stack>
                    <SegmentedControl
                      size="xs"
                      value={chartMode}
                      onChange={(value) => setChartMode(value as "combined" | "sides")}
                      data={[
                        { value: "combined", label: "Combined" },
                        { value: "sides", label: "White & Black" },
                      ]}
                    />
                  </Group>
                  {overviewChartData.length > 0 ? (
                    <AreaChart
                      h={230}
                      data={overviewChartData}
                      dataKey="date"
                      xAxisProps={{
                        tickFormatter: formatDayLabel,
                        minTickGap: 64,
                      }}
                      yAxisProps={{ domain: overviewChartDomain, width: 38 }}
                      tooltipProps={{ content: ({ label, payload }) => <DailyTooltip label={label} payload={payload} /> }}
                      series={
                        chartMode === "combined"
                          ? [{ name: "Combined", color: "cyan.4" }]
                          : [
                              { name: "White", color: "gray.4" },
                              { name: "Black", color: "indigo.4" },
                            ]
                      }
                      curveType="monotone"
                      withDots={overviewChartData.length <= 2}
                      withLegend={chartMode === "sides"}
                    />
                  ) : (
                    <Text size="sm" c="dimmed" py="xl" ta="center">
                      No reviewed games in {activeTimeframeLabel.toLowerCase()}.
                    </Text>
                  )}
                </Stack>
              </Card>

              <Stack gap="xs">
                <Group justify="space-between" wrap="wrap" gap="xs">
                  <Group gap="xs" align="baseline">
                    <Title order={4}>Accuracy by Phase</Title>
                    <Text size="xs" c="dimmed">
                      Compared to {peerBand.label} Elo peers
                      {peerBandId === "auto" && linkedRating
                        ? ` (current ${linkedRating.label})`
                        : peerBandId === "auto" && summary.playerAvgElo != null
                          ? ` (avg ${summary.playerAvgElo})`
                          : ""}
                    </Text>
                  </Group>
                  <Group gap="xs">
                    <Select
                      size="xs"
                      aria-label="Peer Elo band"
                      value={peerBandId}
                      onChange={choosePeerBand}
                      allowDeselect={false}
                      style={{ minWidth: 215 }}
                      data={[
                        {
                          value: "auto",
                          label: activeAutoLabel,
                        },
                        ...PEER_BENCHMARKS.map((b) => ({ value: b.id, label: `Elo ${b.label}` })),
                      ]}
                    />
                    <Button
                      size="xs"
                      variant="light"
                      onClick={() => setShowPeerTable((v) => !v)}
                    >
                      {showPeerTable ? "Hide Elo table" : "Elo reference table"}
                    </Button>
                  </Group>
                </Group>
                <PhaseMetricTable summary={summary} peerBand={peerBand} />
                {showPeerTable && (
                  <Paper withBorder p="sm">
                    <Stack gap="xs">
                      <Group justify="space-between" wrap="wrap" gap="xs">
                        <Text size="sm" fw={600}>
                          Peer Benchmarks by Elo (Published Reference)
                        </Text>
                        <Badge size="xs" variant="light" color="gray">
                          Lichess Open DB studies (approx.)
                        </Badge>
                      </Group>
                      <Table highlightOnHover>
                        <Table.Thead>
                          <Table.Tr>
                            <Table.Th>Rating Band</Table.Th>
                            <Table.Th ta="right">Overall ACPL</Table.Th>
                            <Table.Th ta="right">Opening ACPL</Table.Th>
                            <Table.Th ta="right">Middlegame ACPL</Table.Th>
                            <Table.Th ta="right">Endgame ACPL</Table.Th>
                            <Table.Th ta="right">Rapid Acc.</Table.Th>
                            <Table.Th ta="right">Blitz Acc.</Table.Th>
                          </Table.Tr>
                        </Table.Thead>
                        <Table.Tbody>
                          {PEER_BENCHMARKS.map((b) => {
                            const active = b.id === peerBand.id;
                            return (
                              <Table.Tr
                                key={b.id}
                                onClick={() => choosePeerBand(b.id)}
                                style={{
                                  cursor: "pointer",
                                  backgroundColor: active
                                    ? "var(--mantine-primary-color-light)"
                                    : undefined,
                                }}
                              >
                                <Table.Td fw={active ? 700 : 500}>
                                  {b.label} {active ? "←" : ""}
                                </Table.Td>
                                <Table.Td ta="right">~{b.overallAcpl}</Table.Td>
                                <Table.Td ta="right">~{b.openingAcpl}</Table.Td>
                                <Table.Td ta="right">~{b.middlegameAcpl}</Table.Td>
                                <Table.Td ta="right">~{b.endgameAcpl}</Table.Td>
                                <Table.Td ta="right">~{b.rapidAccuracyPct}%</Table.Td>
                                <Table.Td ta="right">~{b.blitzAccuracyPct}%</Table.Td>
                              </Table.Tr>
                            );
                          })}
                        </Table.Tbody>
                      </Table>
                      <Text size="xs" c="dimmed">
                        Lower ACPL is better. Sources: published Lichess open-database ACPL tables
                        (blackboxchess.app, chessvox.com) and Rapid/Blitz accuracy summaries
                        (kingchess.io). Chess.com ratings typically sit ~150–300 points lower than
                        Lichess. No public peer tables exist for tactical motif conversion rates,
                        book lengths, or custom strategy proxies, so those show &ldquo;—&rdquo;
                        instead of estimates.
                      </Text>
                    </Stack>
                  </Paper>
                )}
              </Stack>

              <Alert icon={<IconInfoCircle size={16} />} color="gray" variant="light">
                All 5 stages implemented: database W/D/L, overall &amp; phase accuracy, daily
                timeframe charts, tactical motif detectors (`Tactics v{tacticsSummary?.tacticsRulesVersion ?? 2}`), opening-book stats,
                endgame material families, transparent strategy indicators, and heuristic brilliant
                candidates (`Insights v{insightsSummary?.insightsRulesVersion ?? 4}`).
              </Alert>
            </Stack>
          )}

          {selected === "tactics" && (
            <Stack gap="md">
              <Card withBorder p="sm">
                <Group justify="space-between" wrap="wrap" gap="sm">
                  <Stack gap={2}>
                    <Group gap="xs">
                      <Badge
                        color={
                          !tacticsSummary || tacticsSummary.analyzedGames === 0
                            ? "gray"
                            : tacticsSummary.pendingGames > 0
                              ? "blue"
                              : "green"
                        }
                        variant="light"
                      >
                        {!tacticsSummary || tacticsSummary.analyzedGames === 0
                          ? "Not calculated yet"
                          : tacticsSummary.pendingGames > 0
                            ? `${tacticsSummary.pendingGames.toLocaleString()} pending`
                            : "Up to date"}
                      </Badge>
                      <Badge variant="outline" size="xs">
                        Tactics v{tacticsSummary?.tacticsRulesVersion ?? 2}
                      </Badge>
                      <Badge variant="outline" size="xs">
                        Heuristic estimate
                      </Badge>
                    </Group>
                    <Text size="xs" c="dimmed">
                      {tacticsSummary
                        ? `${tacticsSummary.analyzedGames.toLocaleString()} / ${tacticsSummary.totalReviewedGames.toLocaleString()} reviewed games scanned (no Stockfish re-run required).`
                        : "Runs pure position detectors over saved engine evaluations."}
                    </Text>
                  </Stack>
                  <Button
                    size="xs"
                    loading={tacticsComputing || tacticsLoading}
                    disabled={!database || !tacticsSummary || tacticsSummary.totalReviewedGames === 0}
                    onClick={() => void computeTactics()}
                  >
                    {tacticsSummary && tacticsSummary.pendingGames > 0
                      ? `Calculate tactics (${tacticsSummary.pendingGames.toLocaleString()})`
                      : "Recalculate tactics"}
                  </Button>
                </Group>
              </Card>

              {tacticsError && (
                <Alert icon={<IconAlertCircle size={16} />} color="red" variant="light">
                  Failed to load tactics stats: {tacticsError}
                </Alert>
              )}

              {tacticsSummary && tacticsSummary.analyzedGames > 0 && (
                <SimpleGrid cols={{ base: 1, sm: 3 }} spacing="sm">
                  <Card withBorder p="sm">
                    <Stack gap={2}>
                      <Text size="sm" fw={600}>
                        Conversion Rate
                      </Text>
                      <Text size="xl" fw={700} c="cyan.3">
                        {fmtAccuracy(tacticsSummary.overallConversionPct)}
                      </Text>
                      <Text size="xs" c="dimmed">
                        {tacticsSummary.totalFound.toLocaleString()} found /{" "}
                        {(tacticsSummary.totalFound + tacticsSummary.totalMissed).toLocaleString()}{" "}
                        opportunities
                      </Text>
                    </Stack>
                  </Card>
                  <Card withBorder p="sm">
                    <Stack gap={2}>
                      <Text size="sm" fw={600}>
                        Missed Tactics
                      </Text>
                      <Text size="xl" fw={700}>
                        {tacticsSummary.totalMissed.toLocaleString()}
                      </Text>
                      <Text size="xs" c="dimmed">
                        Engine found a better tactical line in {activeTimeframeLabel.toLowerCase()}
                      </Text>
                    </Stack>
                  </Card>
                  <Card withBorder p="sm">
                    <Stack gap={2}>
                      <Text size="sm" fw={600}>
                        Allowed Tactics
                      </Text>
                      <Text size="xl" fw={700}>
                        {tacticsSummary.totalAllowed.toLocaleString()}
                      </Text>
                      <Text size="xs" c="dimmed">
                        Opponent tactical replies created by blunders
                      </Text>
                    </Stack>
                  </Card>
                </SimpleGrid>
              )}

              <Group justify="space-between" wrap="wrap" gap="xs">
                <Title order={4}>Tactics Stats</Title>
                <Group gap="xs">
                  <Button
                    size="xs"
                    variant={showSpecializedMotifs ? "filled" : "light"}
                    onClick={() => setShowSpecializedMotifs((v) => !v)}
                  >
                    {showSpecializedMotifs
                      ? "Hide specialized motifs"
                      : `Show specialized motifs (${TACTIC_SPECIALIZED_ORDER.length})`}
                  </Button>
                  <SegmentedControl
                    size="xs"
                    value={tacticsMode}
                    onChange={(value) => setTacticsMode(value as "found" | "allowed")}
                    data={[
                      { value: "found", label: "Found" },
                      { value: "allowed", label: "Allowed" },
                    ]}
                  />
                </Group>
              </Group>

              <Paper withBorder>
                <Table highlightOnHover>
                  <Table.Thead>
                    <Table.Tr>
                      <Table.Th>Motif</Table.Th>
                      <Table.Th w={90}>Status</Table.Th>
                      <Table.Th w={160}>
                        {tacticsMode === "found" ? "Conversion" : "Allowed"}
                      </Table.Th>
                      <Table.Th w={44} />
                    </Table.Tr>
                  </Table.Thead>
                  <Table.Tbody>
                    {(showSpecializedMotifs
                      ? [...TACTIC_MAJOR_ORDER, ...TACTIC_SPECIALIZED_ORDER]
                      : TACTIC_MAJOR_ORDER
                    ).map((motifKey) => {
                      const meta = MOTIF_META[motifKey];
                      const row = tacticsSummary?.motifs.find((m) => m.motif === motifKey);
                      const hasData =
                        row !== undefined &&
                        (tacticsMode === "found" ? row.opportunities > 0 : row.allowed > 0);
                      const rowKey = `tactic:${motifKey}`;
                      const isExpanded = !!expandedRows[rowKey];
                      return (
                        <Fragment key={motifKey}>
                          <Table.Tr
                            onClick={() => toggleRow(rowKey)}
                            style={{ cursor: "pointer" }}
                          >
                            <Table.Td fw={500}>{meta.label}</Table.Td>
                            <Table.Td>
                              <Badge
                                size="xs"
                                color={hasData ? "green" : "gray"}
                                variant="light"
                              >
                                {hasData ? "Est." : "—"}
                              </Badge>
                            </Table.Td>
                            <Table.Td c={hasData ? "cyan.3" : "dimmed"} fw={600}>
                              {tacticsMode === "found"
                                ? row && row.opportunities > 0
                                  ? `${fmtAccuracy(row.conversionPct)} (${row.found}/${row.opportunities})`
                                  : "—"
                                : row && row.allowed > 0
                                  ? row.allowed.toLocaleString()
                                  : row
                                    ? "0"
                                    : "—"}
                            </Table.Td>
                            <Table.Td ta="right" w={44}>
                              <ExpandChevron expanded={isExpanded} />
                            </Table.Td>
                          </Table.Tr>
                          {isExpanded && (
                            <Table.Tr style={{ backgroundColor: "rgba(255, 255, 255, 0.025)" }}>
                              <Table.Td colSpan={4} py="xs" px="md">
                                <Stack gap={4}>
                                  <Text size="xs">{meta.description}</Text>
                                  {row && (
                                    <Group gap="lg" wrap="wrap">
                                      <Text size="xs" c="dimmed">
                                        <strong>White:</strong> {row.whiteFound} found ·{" "}
                                        {row.whiteMissed} missed · {row.whiteAllowed} allowed
                                      </Text>
                                      <Text size="xs" c="dimmed">
                                        <strong>Black:</strong> {row.blackFound} found ·{" "}
                                        {row.blackMissed} missed · {row.blackAllowed} allowed
                                      </Text>
                                    </Group>
                                  )}
                                </Stack>
                              </Table.Td>
                            </Table.Tr>
                          )}
                        </Fragment>
                      );
                    })}
                    <Fragment>
                      <Table.Tr
                        onClick={() => toggleRow("tactic:brilliant_sacrifices")}
                        style={{ cursor: "pointer" }}
                      >
                        <Table.Td fw={500}>Brilliant sacrifices</Table.Td>
                        <Table.Td>
                          <Badge
                            size="xs"
                            color={insightsSummary && insightsSummary.analyzedGames > 0 ? "teal" : "gray"}
                            variant="light"
                          >
                            {insightsSummary && insightsSummary.analyzedGames > 0 ? "Est." : "—"}
                          </Badge>
                        </Table.Td>
                        <Table.Td c={insightsSummary && insightsSummary.brilliantCount > 0 ? "cyan.3" : "dimmed"} fw={600}>
                          {insightsSummary && insightsSummary.analyzedGames > 0
                            ? `${insightsSummary.brilliantCount.toLocaleString()} candidates`
                            : "—"}
                        </Table.Td>
                        <Table.Td ta="right" w={44}>
                          <ExpandChevron expanded={!!expandedRows["tactic:brilliant_sacrifices"]} />
                        </Table.Td>
                      </Table.Tr>
                      {expandedRows["tactic:brilliant_sacrifices"] && (
                        <Table.Tr style={{ backgroundColor: "rgba(255, 255, 255, 0.025)" }}>
                          <Table.Td colSpan={4} py="xs" px="md">
                            <Text size="xs" c="dimmed">
                              Heuristic engine-best sacrifices (`MultiPV=1` caveat). Open the
                              Brilliant Moves tab to inspect candidate positions.
                            </Text>
                          </Table.Td>
                        </Table.Tr>
                      )}
                    </Fragment>
                  </Table.Tbody>
                </Table>
              </Paper>

              <Alert icon={<IconInfoCircle size={16} />} color="gray" variant="light">
                Tactical motifs are deterministic heuristic estimates computed from saved Stockfish
                evaluations and principal variations (`Tactics v{tacticsSummary?.tacticsRulesVersion ?? 3}`).
                Found conversion = found / (found + missed).
              </Alert>
            </Stack>
          )}

          {selected === "time" && (
            <Stack gap="md">
              {timeError && (
                <Alert icon={<IconAlertCircle size={16} />} color="red" variant="light">
                  Failed to load time stats: {timeError}
                </Alert>
              )}

              <Card withBorder p="sm">
                <Stack gap="xs">
                  <Group justify="space-between" align="flex-start" wrap="wrap" gap="sm">
                    <Stack gap={0}>
                      <Group gap="xs">
                        <Text size="sm" fw={600}>
                          {timeChartMetric === "accuracy"
                            ? "Low Time Accuracy by Day"
                            : "Time Blunder Rate by Day"}
                        </Text>
                        <Badge variant="light" color="cyan" size="xs">
                          {timeSummary
                            ? `${timeSummary.timedGames.toLocaleString()} timed games`
                            : timeLoading
                              ? "Loading..."
                              : "No data"}
                        </Badge>
                      </Group>
                      <Text size="xs" c="dimmed">
                        Moves made with low clock (15% of base time, clamped 10s–60s) ·{" "}
                        {activeTimeframeLabel}
                        {timeSummary?.avgTimePerMoveSecs != null &&
                          ` · avg ${timeSummary.avgTimePerMoveSecs.toFixed(1)}s/move`}
                      </Text>
                    </Stack>
                    <Group gap="md" align="center">
                      <SegmentedControl
                        size="xs"
                        value={timeChartMetric}
                        onChange={(v) => setTimeChartMetric(v as "accuracy" | "blunders")}
                        data={[
                          { value: "accuracy", label: "Accuracy" },
                          { value: "blunders", label: "Blunder %" },
                        ]}
                      />
                      <Stack gap={0} align="flex-end">
                        <Text size="xs" c="dimmed">
                          Low Time Accuracy
                        </Text>
                        <Group gap={6} align="baseline">
                          <Text size="lg" fw={700} c="cyan.3" lh={1.1}>
                            {fmtAccuracy(timeSummary?.lowTimeAccuracy)}
                          </Text>
                          {(() => {
                            const pts = (timeSummary?.dailyTrend ?? []).filter(
                              (d) => d.lowTimeAccuracy != null,
                            );
                            if (pts.length < 2) return null;
                            const delta =
                              pts[pts.length - 1].lowTimeAccuracy! - pts[0].lowTimeAccuracy!;
                            if (!Number.isFinite(delta) || Math.abs(delta) < 0.1) return null;
                            return (
                              <Text
                                size="xs"
                                fw={600}
                                c={delta >= 0 ? "teal.4" : "red.4"}
                              >
                                {delta >= 0 ? "↑" : "↓"} {Math.abs(delta).toFixed(1)}%
                              </Text>
                            );
                          })()}
                        </Group>
                      </Stack>
                    </Group>
                  </Group>

                  {(() => {
                    const chartData = (timeSummary?.dailyTrend ?? [])
                      .map((d) => ({
                        date: d.date,
                        Value:
                          timeChartMetric === "accuracy"
                            ? d.lowTimeAccuracy != null
                              ? Number(d.lowTimeAccuracy.toFixed(1))
                              : null
                            : d.timeBlunderRate != null
                              ? Number(d.timeBlunderRate.toFixed(1))
                              : null,
                        games: d.timedGames,
                        moves: d.lowTimeMoves,
                      }))
                      .filter((d) => d.Value !== null);
                    if (chartData.length === 0) {
                      return (
                        <Text size="sm" c="dimmed" py="lg" ta="center">
                          {timeLoading
                            ? "Computing time statistics from game clocks..."
                            : "No low-time reviewed moves with clock data in this timeframe."}
                        </Text>
                      );
                    }
                    return (
                      <AreaChart
                        h={210}
                        data={chartData}
                        dataKey="date"
                        xAxisProps={{ tickFormatter: formatDayLabel, minTickGap: 64 }}
                        yAxisProps={{
                          domain: timeChartMetric === "accuracy" ? ["auto", 100] : [0, "auto"],
                          width: 42,
                        }}
                        tooltipProps={{
                          content: ({ label, payload }) => {
                            if (!payload || payload.length === 0) return null;
                            const row = payload[0]?.payload as {
                              Value: number;
                              games: number;
                              moves: number;
                            };
                            return (
                              <Paper withBorder p="xs" shadow="sm">
                                <Text size="xs" fw={600}>
                                  {formatDayLabel(String(label ?? ""))}
                                </Text>
                                <Text size="xs" c="cyan.3">
                                  {timeChartMetric === "accuracy" ? "Accuracy" : "Blunder rate"}:{" "}
                                  {row.Value.toFixed(1)}%
                                </Text>
                                <Text size="xs" c="dimmed">
                                  {row.moves} low-time moves · {row.games} timed games
                                </Text>
                              </Paper>
                            );
                          },
                        }}
                        series={[
                          {
                            name: "Value",
                            label:
                              timeChartMetric === "accuracy"
                                ? "Low Time Accuracy"
                                : "Time Blunder Rate",
                            color: timeChartMetric === "accuracy" ? "cyan.4" : "orange.5",
                          },
                        ]}
                        curveType="monotone"
                        withDots={chartData.length <= 2}
                        withLegend={false}
                      />
                    );
                  })()}
                </Stack>
              </Card>

              <Group justify="space-between" wrap="wrap" gap="sm">
                <SegmentedControl
                  size="xs"
                  value={timeViewMode}
                  onChange={(v) => setTimeViewMode(v as "all" | "strengths")}
                  data={[
                    { value: "all", label: "All Time Stats" },
                    { value: "strengths", label: "Strengths And Weaknesses" },
                  ]}
                />
                {timeSummary?.detectedPlayer && (
                  <Text size="xs" c="dimmed">
                    As {timeSummary.detectedPlayer} · {timeSummary.reviewedTimedGames.toLocaleString()}{" "}
                    reviewed timed games
                  </Text>
                )}
              </Group>

              {(() => {
                const overallAcc = timeSummary?.overallAccuracy ?? null;
                const lowAcc = timeSummary?.lowTimeAccuracy ?? null;
                const accDelta =
                  overallAcc != null && lowAcc != null ? lowAcc - overallAcc : null;

                type TimeStatRow = {
                  id: string;
                  label: string;
                  value: string;
                  color: string;
                  detail: string;
                  tag?: { label: string; color: string };
                  isStrength?: boolean;
                };

                const rows: TimeStatRow[] = [
                  {
                    id: "time:fast-loss",
                    label: "Fast Loss Rate",
                    value:
                      timeSummary?.fastLossRate != null
                        ? `${timeSummary.fastLossRate.toFixed(1)}%`
                        : "—",
                    color:
                      timeSummary?.fastLossRate == null
                        ? "dimmed"
                        : timeSummary.fastLossRate <= 5
                          ? "teal.4"
                          : timeSummary.fastLossRate <= 15
                            ? "yellow.4"
                            : "red.4",
                    detail: `${timeSummary?.fastLossCount ?? 0} fast losses out of ${timeSummary?.gamesConsidered ?? 0} games (lost with >= 50% of base clock remaining, or <= 20 moves if no clock data).`,
                    tag:
                      timeSummary?.fastLossRate == null
                        ? undefined
                        : timeSummary.fastLossRate <= 8
                          ? { label: "Strength", color: "teal" }
                          : { label: "Watch", color: "orange" },
                    isStrength:
                      timeSummary?.fastLossRate != null ? timeSummary.fastLossRate <= 8 : undefined,
                  },
                  {
                    id: "time:blunders",
                    label: "Time Blunders",
                    value:
                      timeSummary?.timeBlunderRate != null
                        ? `${timeSummary.timeBlunderRate.toFixed(1)}%`
                        : "—",
                    color:
                      timeSummary?.timeBlunderRate == null
                        ? "dimmed"
                        : timeSummary.timeBlunderRate <= 3
                          ? "teal.4"
                          : timeSummary.timeBlunderRate <= 8
                            ? "yellow.4"
                            : "red.4",
                    detail: `${timeSummary?.timeBlunderCount ?? 0} blunders (>= 200 cp loss) out of ${timeSummary?.lowTimeMoves ?? 0} moves played under low clock.`,
                    tag:
                      timeSummary?.timeBlunderRate == null
                        ? undefined
                        : timeSummary.timeBlunderRate <= 5
                          ? { label: "Strength", color: "teal" }
                          : { label: "Weakness", color: "red" },
                    isStrength:
                      timeSummary?.timeBlunderRate != null
                        ? timeSummary.timeBlunderRate <= 5
                        : undefined,
                  },
                  {
                    id: "time:flag-rate",
                    label: "Flag Rate",
                    value:
                      timeSummary?.flagRate != null ? `${timeSummary.flagRate.toFixed(1)}%` : "—",
                    color:
                      timeSummary?.flagRate == null
                        ? "dimmed"
                        : timeSummary.flagRate <= 5
                          ? "teal.4"
                          : timeSummary.flagRate <= 15
                            ? "yellow.4"
                            : "red.4",
                    detail: `${timeSummary?.flagCount ?? 0} losses finishing at <= increment + 1.5s without checkmate, out of ${timeSummary?.totalLosses ?? 0} losses with clock data.`,
                    tag:
                      timeSummary?.flagRate == null
                        ? undefined
                        : timeSummary.flagRate <= 5
                          ? { label: "Strength", color: "teal" }
                          : { label: "Weakness", color: "red" },
                    isStrength: timeSummary?.flagRate != null ? timeSummary.flagRate <= 5 : undefined,
                  },
                  {
                    id: "time:low-acc",
                    label: "Low Time Accuracy",
                    value: fmtAccuracy(lowAcc),
                    color:
                      lowAcc == null
                        ? "dimmed"
                        : accDelta != null && accDelta >= -3
                          ? "teal.4"
                          : "yellow.4",
                    detail:
                      accDelta != null
                        ? `Move-weighted harmonic mean over ${timeSummary?.lowTimeMoves ?? 0} low-time moves. Overall accuracy is ${overallAcc!.toFixed(1)}% (${accDelta >= 0 ? "+" : ""}${accDelta.toFixed(1)}% delta under pressure).`
                        : `Move-weighted harmonic mean over ${timeSummary?.lowTimeMoves ?? 0} moves played with low clock remaining.`,
                    tag:
                      accDelta == null
                        ? undefined
                        : accDelta >= -3
                          ? { label: "Strength", color: "teal" }
                          : { label: "Drops under pressure", color: "orange" },
                    isStrength: accDelta != null ? accDelta >= -3 : undefined,
                  },
                  {
                    id: "time:swindle",
                    label: "Swindle Rate",
                    value:
                      timeSummary?.swindleRate != null
                        ? `${timeSummary.swindleRate.toFixed(1)}%`
                        : "—",
                    color:
                      timeSummary?.swindleRate == null
                        ? "dimmed"
                        : timeSummary.swindleRate >= 10
                          ? "teal.4"
                          : "orange.4",
                    detail: `Won ${timeSummary?.swindleWins ?? 0} of ${timeSummary?.swindleOpportunities ?? 0} reviewed games after being down <= -2.00 pawns at move 10 or later.`,
                    tag:
                      timeSummary?.swindleRate == null
                        ? undefined
                        : timeSummary.swindleRate >= 10
                          ? { label: "Strength", color: "teal" }
                          : { label: "Growth area", color: "orange" },
                    isStrength:
                      timeSummary?.swindleRate != null ? timeSummary.swindleRate >= 10 : undefined,
                  },
                  {
                    id: "time:advantage",
                    label: "Time Advantage Rate",
                    value:
                      timeSummary?.timeAdvantageRate != null
                        ? `${timeSummary.timeAdvantageRate.toFixed(1)}%`
                        : "—",
                    color:
                      timeSummary?.timeAdvantageRate == null
                        ? "dimmed"
                        : timeSummary.timeAdvantageRate >= 50
                          ? "teal.4"
                          : "yellow.4",
                    detail: `Had >= 10% more average remaining clock than the opponent from move 8 onward in ${timeSummary?.timeAdvantageGames ?? 0} of ${timeSummary?.timedGames ?? 0} timed games.`,
                    tag:
                      timeSummary?.timeAdvantageRate == null
                        ? undefined
                        : timeSummary.timeAdvantageRate >= 50
                          ? { label: "Strength", color: "teal" }
                          : { label: "Weakness", color: "red" },
                    isStrength:
                      timeSummary?.timeAdvantageRate != null
                        ? timeSummary.timeAdvantageRate >= 50
                        : undefined,
                  },
                  {
                    id: "time:usage",
                    label: "Time Usage",
                    value:
                      timeSummary?.timeUsagePct != null
                        ? `${timeSummary.timeUsagePct.toFixed(1)}%`
                        : "—",
                    color:
                      timeSummary?.timeUsagePct == null
                        ? "dimmed"
                        : timeSummary.timeUsagePct >= 40 && timeSummary.timeUsagePct <= 85
                          ? "teal.4"
                          : "yellow.4",
                    detail: `Average share of starting clock used by the end of each game across ${timeSummary?.timeUsageGames ?? 0} timed games (clamped 0%–100%). Balanced range is ~40%–85%.`,
                    tag:
                      timeSummary?.timeUsagePct == null
                        ? undefined
                        : timeSummary.timeUsagePct >= 40 && timeSummary.timeUsagePct <= 85
                          ? { label: "Balanced", color: "teal" }
                          : timeSummary.timeUsagePct < 40
                            ? { label: "Playing too fast", color: "orange" }
                            : { label: "Heavy usage", color: "orange" },
                    isStrength:
                      timeSummary?.timeUsagePct != null
                        ? timeSummary.timeUsagePct >= 40 && timeSummary.timeUsagePct <= 85
                        : undefined,
                  },
                ];

                const visibleRows =
                  timeViewMode === "strengths"
                    ? [
                        ...rows.filter((r) => r.isStrength === true),
                        ...rows.filter((r) => r.isStrength === false),
                      ]
                    : rows;

                return (
                  <Stack gap="xs">
                    <Group justify="space-between" align="baseline">
                      <Title order={4}>
                        {timeViewMode === "all" ? "Time Stats" : "Strengths And Weaknesses"}
                      </Title>
                      <Text size="xs" c="dimmed">
                        Click any row for formula &amp; counts
                      </Text>
                    </Group>
                    <Paper withBorder>
                      <Table highlightOnHover>
                        <Table.Thead>
                          <Table.Tr>
                            <Table.Th>Stat</Table.Th>
                            <Table.Th ta="center" w={140}>
                              {timeViewMode === "strengths" ? "Signal" : "Status"}
                            </Table.Th>
                            <Table.Th ta="right" w={110}>
                              You
                            </Table.Th>
                            <Table.Th ta="right" w={90}>
                              Peers
                            </Table.Th>
                            <Table.Th w={44} />
                          </Table.Tr>
                        </Table.Thead>
                        <Table.Tbody>
                          {visibleRows.map((row) => {
                            const exp = !!expandedRows[row.id];
                            return (
                              <Fragment key={row.id}>
                                <Table.Tr
                                  onClick={() => toggleRow(row.id)}
                                  style={{ cursor: "pointer" }}
                                >
                                  <Table.Td fw={500}>{row.label}</Table.Td>
                                  <Table.Td ta="center">
                                    {row.tag ? (
                                      <Badge size="xs" variant="light" color={row.tag.color}>
                                        {row.tag.label}
                                      </Badge>
                                    ) : (
                                      <Text size="xs" c="dimmed">
                                        —
                                      </Text>
                                    )}
                                  </Table.Td>
                                  <Table.Td ta="right" fw={600} c={row.color}>
                                    {row.value}
                                  </Table.Td>
                                  <Table.Td
                                    ta="right"
                                    c="dimmed"
                                    title="No public Elo peer dataset exists for custom time-management metrics."
                                  >
                                    —
                                  </Table.Td>
                                  <Table.Td ta="right" w={44}>
                                    <ExpandChevron expanded={exp} />
                                  </Table.Td>
                                </Table.Tr>
                                {exp && (
                                  <Table.Tr style={{ backgroundColor: "rgba(255, 255, 255, 0.025)" }}>
                                    <Table.Td colSpan={5} py="xs" px="md">
                                      <Text size="xs" c="dimmed">
                                        {row.detail}
                                      </Text>
                                    </Table.Td>
                                  </Table.Tr>
                                )}
                              </Fragment>
                            );
                          })}
                          {visibleRows.length === 0 && (
                            <Table.Tr>
                              <Table.Td colSpan={5} ta="center" c="dimmed" py="md">
                                No timed stats available yet for this filter.
                              </Table.Td>
                            </Table.Tr>
                          )}
                        </Table.Tbody>
                      </Table>
                    </Paper>
                  </Stack>
                );
              })()}

              <Alert icon={<IconInfoCircle size={16} />} color="gray" variant="light">
                Time metrics are computed live from PGN `[%clk]` / `[%timestamp]` annotations in
                your database joined with saved Stockfish reviews—no engine re-run required.{" "}
                <strong>Peers</strong> shows &ldquo;—&rdquo; because no public Elo-stratified peer
                tables exist for these custom time metrics; statuses compare your own performance
                (e.g. Low Time Accuracy vs your Overall Accuracy).
              </Alert>
            </Stack>
          )}

          {selected !== "overview" && selected !== "tactics" && selected !== "time" && (
            <Stack gap="md">
              <Card withBorder p="sm">
                <Group justify="space-between" wrap="wrap" gap="sm">
                  <Stack gap={2}>
                    <Group gap="xs">
                      <Badge
                        color={
                          !insightsSummary || insightsSummary.analyzedGames === 0
                            ? "gray"
                            : insightsSummary.pendingGames > 0
                              ? "blue"
                              : "green"
                        }
                        variant="light"
                      >
                        {!insightsSummary || insightsSummary.analyzedGames === 0
                          ? "Not calculated yet"
                          : insightsSummary.pendingGames > 0
                            ? `${insightsSummary.pendingGames.toLocaleString()} pending`
                            : "Up to date"}
                      </Badge>
                      <Badge variant="outline" size="xs">
                        Insights v{insightsSummary?.insightsRulesVersion ?? 1}
                      </Badge>
                      <Badge variant="outline" size="xs">
                        {selected === "brilliant"
                          ? "Heuristic · MultiPV=1"
                          : selected === "strategy"
                            ? "Position proxies"
                            : "No Stockfish re-run"}
                      </Badge>
                    </Group>
                    <Text size="xs" c="dimmed">
                      {insightsSummary
                        ? `${insightsSummary.analyzedGames.toLocaleString()} / ${insightsSummary.totalReviewedGames.toLocaleString()} reviewed games analyzed · ${insightsSummary.filteredGames.toLocaleString()} in ${activeTimeframeLabel.toLowerCase()}.`
                        : "Computes opening-book, endgame family, strategy proxy, and brilliant candidate records from saved reviews."}
                    </Text>
                  </Stack>
                  <Button
                    size="xs"
                    loading={insightsComputing || insightsLoading}
                    disabled={!database || !insightsSummary || insightsSummary.totalReviewedGames === 0}
                    onClick={() => void computeInsights()}
                  >
                    {insightsSummary && insightsSummary.pendingGames > 0
                      ? `Calculate insights (${insightsSummary.pendingGames.toLocaleString()})`
                      : "Recalculate insights"}
                  </Button>
                </Group>
              </Card>

              {insightsError && (
                <Alert icon={<IconAlertCircle size={16} />} color="red" variant="light">
                  Failed to load insights: {insightsError}
                </Alert>
              )}

              {selected === "openings" && (
                <>
                  <Card withBorder p="sm">
                    <Stack gap="xs">
                      <Stack gap={0}>
                        <Text size="sm" fw={600}>
                          Opening Accuracy by Day
                        </Text>
                        <Text size="xs" c="dimmed">
                          Move-weighted daily harmonic mean · {activeTimeframeLabel} (
                          {phaseChartData.length} {phaseChartData.length === 1 ? "day" : "days"})
                        </Text>
                      </Stack>
                      {phaseChartData.length > 0 ? (
                        <AreaChart
                          h={210}
                          data={phaseChartData}
                          dataKey="date"
                          xAxisProps={{ tickFormatter: formatDayLabel, minTickGap: 64 }}
                          yAxisProps={{ domain: phaseChartDomain, width: 38 }}
                          tooltipProps={{
                            content: ({ label, payload }) => (
                              <DailyTooltip label={label} payload={payload} />
                            ),
                          }}
                          series={[{ name: "Accuracy", color: "cyan.4" }]}
                          curveType="monotone"
                          withDots={phaseChartData.length <= 2}
                          withLegend={false}
                        />
                      ) : (
                        <Text size="sm" c="dimmed" py="lg" ta="center">
                          No evaluated opening moves in {activeTimeframeLabel.toLowerCase()}.
                        </Text>
                      )}
                    </Stack>
                  </Card>

                  <Stack gap="xs">
                    <Group justify="space-between" align="baseline" wrap="wrap" gap="xs">
                      <Title order={4}>Opening Stats</Title>
                      <Text size="xs" c="dimmed">
                        Grades vs {peerBand.label} Elo peer ACPL (published Lichess study)
                      </Text>
                    </Group>
                    <Paper withBorder>
                      <Table highlightOnHover>
                        <Table.Thead>
                          <Table.Tr>
                            <Table.Th>Stat</Table.Th>
                            <Table.Th ta="center" w={72}>Grade</Table.Th>
                            <Table.Th ta="right" w={180}>You</Table.Th>
                            <Table.Th ta="right" w={110}>Peers</Table.Th>
                            <Table.Th w={44} />
                          </Table.Tr>
                        </Table.Thead>
                        <Table.Tbody>
                          {summary && (
                            <LivePhaseRow
                              label="Opening accuracy"
                              split={summary.phases.opening}
                              peerAcpl={peerBand.openingAcpl}
                              expanded={!!expandedRows["opening:accuracy"]}
                              onToggle={() => toggleRow("opening:accuracy")}
                            />
                          )}
                          <Table.Tr
                            onClick={() => toggleRow("opening:avg_book")}
                            style={{ cursor: "pointer" }}
                          >
                            <Table.Td fw={500}>Avg. number of book moves</Table.Td>
                            <Table.Td ta="center">
                              <GradeBadge grade={null} />
                            </Table.Td>
                            <Table.Td
                              ta="right"
                              c={insightsSummary?.avgBookMoves != null ? "cyan.3" : "dimmed"}
                              fw={600}
                            >
                              {insightsSummary?.avgBookMoves != null
                                ? insightsSummary.avgBookMoves.toFixed(1)
                                : "—"}
                            </Table.Td>
                            <Table.Td ta="right" c="dimmed">
                              —
                            </Table.Td>
                            <Table.Td ta="right" w={44}>
                              <ExpandChevron expanded={!!expandedRows["opening:avg_book"]} />
                            </Table.Td>
                          </Table.Tr>
                          {expandedRows["opening:avg_book"] && (
                            <Table.Tr style={{ backgroundColor: "rgba(255, 255, 255, 0.025)" }}>
                              <Table.Td colSpan={5} py="xs" px="md">
                                <Text size="xs" c="dimmed">
                                  Average consecutive full moves matching any position or prefix in
                                  En Croissant&apos;s embedded ECO opening tree (a.tsv–e.tsv + FRC).
                                  No global peer table is published for this database.
                                </Text>
                              </Table.Td>
                            </Table.Tr>
                          )}
                          <Table.Tr
                            onClick={() => toggleRow("opening:avg_mistakes")}
                            style={{ cursor: "pointer" }}
                          >
                            <Table.Td fw={500}>Avg. opening mistakes</Table.Td>
                            <Table.Td ta="center">
                              <GradeBadge grade={null} />
                            </Table.Td>
                            <Table.Td
                              ta="right"
                              c={insightsSummary?.avgOpeningMistakes != null ? "cyan.3" : "dimmed"}
                              fw={600}
                            >
                              {insightsSummary?.avgOpeningMistakes != null
                                ? insightsSummary.avgOpeningMistakes.toFixed(2)
                                : "—"}
                            </Table.Td>
                            <Table.Td ta="right" c="dimmed">
                              —
                            </Table.Td>
                            <Table.Td ta="right" w={44}>
                              <ExpandChevron expanded={!!expandedRows["opening:avg_mistakes"]} />
                            </Table.Td>
                          </Table.Tr>
                          {expandedRows["opening:avg_mistakes"] && (
                            <Table.Tr style={{ backgroundColor: "rgba(255, 255, 255, 0.025)" }}>
                              <Table.Td colSpan={5} py="xs" px="md">
                                <Text size="xs" c="dimmed">
                                  Moves within book length + 2 plies losing &gt;= 100 cp or &gt;=
                                  10% win chance.
                                </Text>
                              </Table.Td>
                            </Table.Tr>
                          )}
                        </Table.Tbody>
                      </Table>
                    </Paper>
                  </Stack>

                  <Stack gap="xs">
                    <Group justify="space-between" align="baseline" wrap="wrap" gap="xs">
                      <Title order={4}>Performance by Opening</Title>
                      <Text size="xs" c="dimmed">
                        {insightsSummary?.detectedPlayer
                          ? `As ${insightsSummary.detectedPlayer} (both colors)`
                          : "White perspective (mixed database)"}{" "}
                        · Grades vs ~{peerTargetAccuracy}% overall peer accuracy (3+ games)
                      </Text>
                    </Group>
                    <Paper withBorder>
                      <Table highlightOnHover>
                        <Table.Thead>
                          <Table.Tr>
                            <Table.Th>Opening</Table.Th>
                            <Table.Th ta="right">Games</Table.Th>
                            <Table.Th ta="right">
                              {insightsSummary?.detectedPlayer ? "Win %" : "White Win %"}
                            </Table.Th>
                            <Table.Th ta="right">
                              {insightsSummary?.detectedPlayer ? "Score %" : "White Score %"}
                            </Table.Th>
                            <Table.Th ta="center" w={68}>Grade</Table.Th>
                            <Table.Th ta="right">Avg Book</Table.Th>
                            <Table.Th ta="right">Accuracy</Table.Th>
                          </Table.Tr>
                        </Table.Thead>
                        <Table.Tbody>
                          {insightsSummary && insightsSummary.openingsByFamily.length > 0 ? (
                            insightsSummary.openingsByFamily.map((row) => (
                              <Table.Tr
                                key={row.family}
                                title={`${row.wins}W · ${row.draws}D · ${row.losses}L`}
                              >
                                <Table.Td fw={500}>{row.family}</Table.Td>
                                <Table.Td ta="right">{row.games.toLocaleString()}</Table.Td>
                                <Table.Td ta="right" fw={600}>
                                  {row.winPct.toFixed(1)}%
                                </Table.Td>
                                <Table.Td ta="right" c="dimmed">
                                  {row.scorePct.toFixed(1)}%
                                </Table.Td>
                                <Table.Td
                                  ta="center"
                                  title={row.games < 3 ? "Need 3+ games for grade" : undefined}
                                >
                                  {row.games >= 3 ? (
                                    <GradeBadge
                                      grade={gradeFromAccuracy(row.accuracy, peerTargetAccuracy)}
                                    />
                                  ) : (
                                    <Text size="xs" c="dimmed">
                                      —
                                    </Text>
                                  )}
                                </Table.Td>
                                <Table.Td ta="right" c="dimmed">
                                  {row.avgBookMoves.toFixed(1)}
                                </Table.Td>
                                <Table.Td ta="right" fw={600} c="cyan.3">
                                  {fmtAccuracy(row.accuracy)}
                                </Table.Td>
                              </Table.Tr>
                            ))
                          ) : (
                            <Table.Tr>
                              <Table.Td colSpan={7} ta="center" c="dimmed">
                                Click Calculate insights to populate opening-family stats.
                              </Table.Td>
                            </Table.Tr>
                          )}
                        </Table.Tbody>
                      </Table>
                    </Paper>
                  </Stack>
                </>
              )}

              {selected === "endgames" && (
                <>
                  <Card withBorder p="sm">
                    <Stack gap="xs">
                      <Stack gap={0}>
                        <Text size="sm" fw={600}>
                          Endgame Accuracy by Day
                        </Text>
                        <Text size="xs" c="dimmed">
                          Move-weighted daily harmonic mean · {activeTimeframeLabel} (
                          {phaseChartData.length} {phaseChartData.length === 1 ? "day" : "days"})
                        </Text>
                      </Stack>
                      {phaseChartData.length > 0 ? (
                        <AreaChart
                          h={210}
                          data={phaseChartData}
                          dataKey="date"
                          xAxisProps={{ tickFormatter: formatDayLabel, minTickGap: 64 }}
                          yAxisProps={{ domain: phaseChartDomain, width: 38 }}
                          tooltipProps={{
                            content: ({ label, payload }) => (
                              <DailyTooltip label={label} payload={payload} />
                            ),
                          }}
                          series={[{ name: "Accuracy", color: "cyan.4" }]}
                          curveType="monotone"
                          withDots={phaseChartData.length <= 2}
                          withLegend={false}
                        />
                      ) : (
                        <Text size="sm" c="dimmed" py="lg" ta="center">
                          No evaluated endgame moves in {activeTimeframeLabel.toLowerCase()}.
                        </Text>
                      )}
                    </Stack>
                  </Card>

                  <Stack gap="xs">
                    <Title order={4}>Endgame Win Percentage</Title>
                    <Paper withBorder>
                      <Table highlightOnHover>
                        <Table.Thead>
                          <Table.Tr>
                            <Table.Th>Starting evaluation (|eval| &gt;= 1.50)</Table.Th>
                            <Table.Th ta="right">Games</Table.Th>
                            <Table.Th ta="right">Win %</Table.Th>
                            <Table.Th ta="right">Hold % (W+D)</Table.Th>
                            <Table.Th ta="right">W / D / L</Table.Th>
                          </Table.Tr>
                        </Table.Thead>
                        <Table.Tbody>
                          {insightsSummary && insightsSummary.endgameGames > 0 ? (
                            insightsSummary.endgameOutcomes.map((bucket) => (
                              <Table.Tr key={bucket.label}>
                                <Table.Td fw={500}>{bucket.label}</Table.Td>
                                <Table.Td ta="right">{bucket.games.toLocaleString()}</Table.Td>
                                <Table.Td ta="right" fw={600} c="cyan.3">
                                  {fmtAccuracy(bucket.winPct)}
                                </Table.Td>
                                <Table.Td ta="right" c="dimmed">
                                  {fmtAccuracy(bucket.holdPct)}
                                </Table.Td>
                                <Table.Td ta="right" c="dimmed">
                                  {bucket.wins}/{bucket.draws}/{bucket.losses}
                                </Table.Td>
                              </Table.Tr>
                            ))
                          ) : (
                            <Table.Tr>
                              <Table.Td colSpan={5} ta="center" c="dimmed">
                                Click Calculate insights to populate endgame conversion outcomes.
                              </Table.Td>
                            </Table.Tr>
                          )}
                        </Table.Tbody>
                      </Table>
                    </Paper>
                  </Stack>

                  <Stack gap="xs">
                    <Group justify="space-between" align="baseline" wrap="wrap" gap="xs">
                      <Title order={4}>Endgame Accuracy by Theme</Title>
                      <Text size="xs" c="dimmed">
                        Grades vs {peerBand.label} Elo peer endgame ACPL (~{peerBand.endgameAcpl})
                      </Text>
                    </Group>
                    <Paper withBorder>
                      <Table highlightOnHover>
                        <Table.Thead>
                          <Table.Tr>
                            <Table.Th>Family</Table.Th>
                            <Table.Th ta="center" w={68}>Grade</Table.Th>
                            <Table.Th ta="right">Games</Table.Th>
                            <Table.Th ta="right">Moves</Table.Th>
                            <Table.Th ta="right">ACPL</Table.Th>
                            <Table.Th ta="right">Peer ACPL</Table.Th>
                            <Table.Th ta="right">Accuracy</Table.Th>
                          </Table.Tr>
                        </Table.Thead>
                        <Table.Tbody>
                          {summary && (
                            <Table.Tr>
                              <Table.Td fw={600}>Overall endgame accuracy</Table.Td>
                              <Table.Td ta="center">
                                <GradeBadge
                                  grade={gradeFromAcpl(
                                    summary.phases.endgame.combined.avgCpl,
                                    peerBand.endgameAcpl,
                                  )}
                                />
                              </Table.Td>
                              <Table.Td ta="right">
                                {insightsSummary ? insightsSummary.endgameGames.toLocaleString() : "—"}
                              </Table.Td>
                              <Table.Td ta="right">
                                {summary.phases.endgame.combined.moveCount.toLocaleString()}
                              </Table.Td>
                              <Table.Td ta="right" c="dimmed">
                                {summary.phases.endgame.combined.avgCpl != null
                                  ? summary.phases.endgame.combined.avgCpl.toFixed(1)
                                  : "—"}
                              </Table.Td>
                              <Table.Td ta="right" c="dimmed">
                                ~{peerBand.endgameAcpl}
                              </Table.Td>
                              <Table.Td ta="right" fw={700} c="cyan.3">
                                {fmtAccuracy(summary.phases.endgame.combined.accuracy)}
                              </Table.Td>
                            </Table.Tr>
                          )}
                          {insightsSummary?.endgameFamilies.map((fam) => (
                            <Table.Tr key={fam.family}>
                              <Table.Td>{fam.label}</Table.Td>
                              <Table.Td ta="center">
                                <GradeBadge
                                  grade={gradeFromAcpl(fam.avgCpl, peerBand.endgameAcpl)}
                                />
                              </Table.Td>
                              <Table.Td ta="right">{fam.games.toLocaleString()}</Table.Td>
                              <Table.Td ta="right" c="dimmed">
                                {fam.moveCount.toLocaleString()}
                              </Table.Td>
                              <Table.Td ta="right" c="dimmed">
                                {fam.avgCpl != null ? fam.avgCpl.toFixed(1) : "—"}
                              </Table.Td>
                              <Table.Td ta="right" c="dimmed">
                                ~{peerBand.endgameAcpl}
                              </Table.Td>
                              <Table.Td ta="right" fw={600} c={fam.accuracy != null ? "cyan.3" : "dimmed"}>
                                {fmtAccuracy(fam.accuracy)}
                              </Table.Td>
                            </Table.Tr>
                          ))}
                        </Table.Tbody>
                      </Table>
                    </Paper>
                  </Stack>
                </>
              )}

              {selected === "strategy" && (
                <Stack gap="xs">
                  <Group justify="space-between" wrap="wrap" gap="xs">
                    <Title order={4}>Strategy Indicators</Title>
                    <SegmentedControl
                      size="xs"
                      value={structureFilter}
                      onChange={setStructureFilter}
                      data={[
                        { value: "all", label: "All" },
                        { value: "open", label: "Open" },
                        { value: "semi_open", label: "Semi-Open" },
                        { value: "closed", label: "Closed" },
                      ]}
                    />
                  </Group>
                  <Paper withBorder>
                    <Table highlightOnHover>
                      <Table.Thead>
                        <Table.Tr>
                          <Table.Th>Indicator</Table.Th>
                          <Table.Th w={90}>Status</Table.Th>
                          <Table.Th ta="right" w={100}>Accuracy</Table.Th>
                          <Table.Th ta="right" w={90}>Moves</Table.Th>
                          <Table.Th w={44} />
                        </Table.Tr>
                      </Table.Thead>
                      <Table.Tbody>
                        {(insightsSummary?.strategyIndicators ?? []).map((row) => {
                          const rowKey = `strategy:${row.key}`;
                          const isExpanded = !!expandedRows[rowKey];
                          return (
                            <Fragment key={row.key}>
                              <Table.Tr
                                onClick={() => toggleRow(rowKey)}
                                style={{ cursor: "pointer" }}
                              >
                                <Table.Td fw={500}>{row.label}</Table.Td>
                                <Table.Td>
                                  <Badge
                                    size="xs"
                                    color={row.moveCount > 0 ? "teal" : "gray"}
                                    variant="light"
                                  >
                                    {row.moveCount > 0 ? "Proxy" : "—"}
                                  </Badge>
                                </Table.Td>
                                <Table.Td ta="right" fw={600} c={row.accuracy != null ? "cyan.3" : "dimmed"}>
                                  {fmtAccuracy(row.accuracy)}
                                </Table.Td>
                                <Table.Td ta="right" c="dimmed">
                                  {row.moveCount.toLocaleString()}
                                </Table.Td>
                                <Table.Td ta="right" w={44}>
                                  <ExpandChevron expanded={isExpanded} />
                                </Table.Td>
                              </Table.Tr>
                              {isExpanded && (
                                <Table.Tr style={{ backgroundColor: "rgba(255, 255, 255, 0.025)" }}>
                                  <Table.Td colSpan={5} py="xs" px="md">
                                    <Stack gap={4}>
                                      <Text size="xs">{row.description}</Text>
                                      <Text size="xs" c="dimmed">
                                        Average loss: {fmtCpl(row.avgCpl)}. Labeled as a proxy
                                        indicator, not a human-style strategic judgment.
                                      </Text>
                                    </Stack>
                                  </Table.Td>
                                </Table.Tr>
                              )}
                            </Fragment>
                          );
                        })}
                      </Table.Tbody>
                    </Table>
                  </Paper>
                  <Alert icon={<IconInfoCircle size={16} />} color="gray" variant="light">
                    Pawn structure filter uses remaining center (`d`/`e`) pawns near move 10:
                    Open (&lt;=2), Semi-Open (3), Closed (4).
                    {insightsSummary &&
                      ` Counts: Open ${insightsSummary.structureCounts.open ?? 0}, Semi-Open ${insightsSummary.structureCounts.semi_open ?? 0}, Closed ${insightsSummary.structureCounts.closed ?? 0}.`}
                  </Alert>
                </Stack>
              )}

              {selected === "brilliant" && (
                <Stack gap="md">
                  <Alert icon={<IconInfoCircle size={16} />} color="teal" variant="light">
                    Heuristic brilliant candidates (
                    <strong>Insights v{insightsSummary?.insightsRulesVersion ?? 4}</strong>): played
                    move matched engine #1 (`best_uci`) and is either a verified legal-capture
                    sacrifice (&gt;= 2 material points via SEE, protected pieces excluded, eval &gt;=
                    0.00, starting eval &lt;= +5.00) or an engine-best{" "}
                    <strong>underpromotion</strong> (`=N`, `=B`, `=R`). Uniqueness vs the 2nd-best
                    move requires <strong>MultiPV=2</strong>.
                    {insightsSummary &&
                      (() => {
                        const filteredTotal =
                          sacrificeFilter === "all"
                            ? insightsSummary.brilliantCount
                            : (insightsSummary.brilliantTypeCounts?.[sacrificeFilter] ?? 0);
                        return (
                          filteredTotal > insightsSummary.brilliantMoves.length &&
                          ` Showing top ${insightsSummary.brilliantMoves.length.toLocaleString()} of ${filteredTotal.toLocaleString()} matching candidates.`
                        );
                      })()}
                  </Alert>
                  {insightsSummary && insightsSummary.brilliantCount > 0 && (
                    <Group gap="xs" wrap="wrap">
                      <Button
                        size="xs"
                        variant={sacrificeFilter === "all" ? "filled" : "light"}
                        color="teal"
                        onClick={() => setSacrificeFilter("all")}
                      >
                        All ({insightsSummary.brilliantCount.toLocaleString()})
                      </Button>
                      {BRILLIANT_CATEGORY_ORDER.filter(
                        (cat) =>
                          (insightsSummary.brilliantTypeCounts?.[cat] ?? 0) > 0 ||
                          sacrificeFilter === cat,
                      ).map((cat) => {
                        const count = insightsSummary.brilliantTypeCounts?.[cat] ?? 0;
                        return (
                          <Button
                            key={cat}
                            size="xs"
                            variant={sacrificeFilter === cat ? "filled" : "light"}
                            color={sacrificeBadgeColor(cat)}
                            onClick={() => setSacrificeFilter(cat)}
                          >
                            {cat} ({count.toLocaleString()})
                          </Button>
                        );
                      })}
                    </Group>
                  )}
                  {insightsSummary && insightsSummary.brilliantMoves.length > 0 ? (
                    <SimpleGrid cols={{ base: 1, sm: 2, md: 3 }} spacing="sm">
                      {insightsSummary.brilliantMoves.map((item) => (
                        <Card
                          key={`${item.gameId}-${item.ply}`}
                          withBorder
                          p="xs"
                          style={{ overflow: "visible" }}
                        >
                          <Stack gap={6}>
                            <Group justify="space-between" gap={4}>
                              <Badge size="xs" color="teal" variant="light">
                                !! {item.moveUci}
                              </Badge>
                              <Text size="xs" c="dimmed">
                                Game #{item.gameId} · {item.mover}
                              </Text>
                            </Group>
                            <BrilliantPreviewBoard
                              fen={item.fen}
                              moveUci={item.moveUci}
                              mover={item.mover}
                              is3d={is3d}
                            />
                            <Group justify="space-between" gap={4} wrap="nowrap">
                              <Badge
                                size="xs"
                                color={sacrificeBadgeColor(item.sacrificeType)}
                                variant="light"
                              >
                                {item.sacrificeType}
                              </Badge>
                              <Text size="xs" c="dimmed" style={{ whiteSpace: "nowrap" }}>
                                {item.sacrificeType === "Underpromotion"
                                  ? `Promo =${item.moveUci.slice(-1).toUpperCase()} · ${item.result}`
                                  : `Sac ≥${item.sacrificeValue} · ${item.result}`}
                              </Text>
                            </Group>
                            <Group justify="space-between" gap={4} wrap="nowrap">
                              <Text size="xs" c="dimmed">
                                Eval {(item.evalBeforeCp / 100).toFixed(2)} →{" "}
                                {(item.evalAfterCp / 100).toFixed(2)}
                              </Text>
                              {item.gameDate && (
                                <Text size="xs" c="dimmed">
                                  {item.gameDate}
                                </Text>
                              )}
                            </Group>
                            <Button
                              size="xs"
                              variant="light"
                              fullWidth
                              loading={openingGameKey === `${item.gameId}-${item.ply}`}
                              leftSection={<IconZoomCheck size={14} stroke={1.5} />}
                              onClick={() => void openBrilliantGame(item)}
                            >
                              View game
                            </Button>
                          </Stack>
                        </Card>
                      ))}
                    </SimpleGrid>
                  ) : (
                    <Paper withBorder p="lg">
                      <Text size="sm" c="dimmed" ta="center">
                        {insightsSummary && insightsSummary.analyzedGames > 0
                          ? sacrificeFilter === "all"
                            ? `No brilliant candidates found in ${activeTimeframeLabel.toLowerCase()}.`
                            : `No ${sacrificeFilter.toLowerCase()} candidates found in ${activeTimeframeLabel.toLowerCase()}.`
                          : "Click Calculate insights above to scan for heuristic brilliant-move candidates."}
                      </Text>
                    </Paper>
                  )}
                </Stack>
              )}
            </Stack>
          )}
        </Stack>
      </div>
    </Group>
  );
}

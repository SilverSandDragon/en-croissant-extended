import {
  Accordion,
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
  IconInfoCircle,
  IconRefresh,
  IconStar,
  IconStarFilled,
  IconZoomCheck,
} from "@tabler/icons-react";
import { useNavigate } from "@tanstack/react-router";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { appDataDir, join } from "@tauri-apps/api/path";
import { makeUci, parseUci } from "chessops";
import { makeFen } from "chessops/fen";
import { parsePgn } from "chessops/pgn";
import { parseSan } from "chessops/san";
import { useAtom, useAtomValue, useSetAtom } from "jotai";
import useSWR from "swr";
import { activeTabAtom, enginesAtom, is3dAtom, tabsAtom } from "@/state/atoms";
import type { NormalizedGame } from "@/bindings";
import { createTab } from "@/utils/tabs";
import { positionFromFen } from "@/utils/chessops";
import { getDatabases, query_games, type SuccessDatabaseInfo } from "@/utils/db";
import { Chessground } from "@/chessground/Chessground";
import { MoveClassBadge } from "@/components/common/MoveClassMarker";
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
  | "clearance";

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
          <MoveClassBadge classification="brilliant" size={22} />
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

const categories = [
  { id: "overview", label: "Overview", icon: "▦" },
  { id: "openings", label: "Openings", icon: "📚" },
  { id: "tactics", label: "Tactics", icon: "🎯" },
  { id: "strategy", label: "Strategy", icon: "♞" },
  { id: "endgames", label: "Endgames", icon: "♟" },
  { id: "brilliant", label: "Brilliant Moves", icon: "‼" },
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

function PhaseMetricTable({ summary }: { summary: AdvancedStatsSummary }) {
  const rows: { label: string; split: SplitMetrics }[] = [
    { label: "Opening", split: summary.phases.opening },
    { label: "Middlegame", split: summary.phases.middlegame },
    { label: "Endgame", split: summary.phases.endgame },
  ];
  return (
    <Paper withBorder>
      <Table highlightOnHover>
        <Table.Thead>
          <Table.Tr>
            <Table.Th>Phase</Table.Th>
            <Table.Th ta="right">Combined</Table.Th>
            <Table.Th ta="right">White</Table.Th>
            <Table.Th ta="right">Black</Table.Th>
            <Table.Th ta="right">ACPL</Table.Th>
            <Table.Th ta="right">Moves</Table.Th>
          </Table.Tr>
        </Table.Thead>
        <Table.Tbody>
          {rows.map(({ label, split }) => (
            <Table.Tr key={label}>
              <Table.Td fw={500}>{label}</Table.Td>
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
                {split.combined.moveCount.toLocaleString()}
              </Table.Td>
            </Table.Tr>
          ))}
        </Table.Tbody>
      </Table>
    </Paper>
  );
}

function LivePhaseRow({ label, split }: { label: string; split: SplitMetrics }) {
  return (
    <Table.Tr>
      <Table.Td fw={500}>{label}</Table.Td>
      <Table.Td>
        <Badge size="xs" color={split.combined.accuracy != null ? "green" : "gray"} variant="light">
          {split.combined.accuracy != null ? "Real" : "—"}
        </Badge>
      </Table.Td>
      <Table.Td c={split.combined.accuracy != null ? "cyan.3" : "dimmed"} fw={600}>
        {fmtAccuracy(split.combined.accuracy)}
      </Table.Td>
      <Table.Td>
        <Accordion variant="default">
          <Accordion.Item value={label}>
            <Accordion.Control aria-label={`Details for ${label}`} />
            <Accordion.Panel>
              {split.combined.moveCount > 0 ? (
                <Stack gap={4}>
                  <Text size="xs">
                    White: {fmtAccuracy(split.white.accuracy)} ({fmtCpl(split.white.avgCpl)},{" "}
                    {split.white.moveCount.toLocaleString()} moves)
                  </Text>
                  <Text size="xs">
                    Black: {fmtAccuracy(split.black.accuracy)} ({fmtCpl(split.black.avgCpl)},{" "}
                    {split.black.moveCount.toLocaleString()} moves)
                  </Text>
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
            </Accordion.Panel>
          </Accordion.Item>
        </Accordion>
      </Table.Td>
    </Table.Tr>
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
    [database?.file, engine, getStatsPath, startDate, endDate],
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
    [database?.file, engine, getStatsPath, startDate, endDate],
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
    [database?.file, engine, getStatsPath, startDate, endDate, structureFilter, sacrificeFilter],
  );

  useEffect(() => {
    if (
      selected === "openings" ||
      selected === "endgames" ||
      selected === "strategy" ||
      selected === "brilliant" ||
      selected === "tactics"
    ) {
      void refreshInsightsSummary(database?.file);
    }
  }, [selected, database?.file, engine, refreshInsightsSummary]);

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
      });
      setTacticsSummary(result);
    } catch (error) {
      setTacticsError(String(error));
    } finally {
      setTacticsComputing(false);
    }
  }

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
            leftSection={<Text>{category.icon}</Text>}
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
                <>
                  {current.icon} {current.label}
                </>
              )}
            </Title>
            {selected === "overview" && summary && summary.overall.combined.accuracy != null && (
              <Badge variant="light" color="cyan" size="lg">
                {fmtAccuracy(summary.overall.combined.accuracy)} combined accuracy ·{" "}
                {activeTimeframeLabel}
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
                <Group justify="space-between">
                  <Title order={4}>Accuracy by Phase</Title>
                  <Text size="xs" c="dimmed">
                    Same phase boundaries and harmonic-mean formula as the Game Report
                  </Text>
                </Group>
                <PhaseMetricTable summary={summary} />
              </Stack>

              <Alert icon={<IconInfoCircle size={16} />} color="gray" variant="light">
                All 5 stages implemented: database W/D/L, overall &amp; phase accuracy, daily
                timeframe charts, tactical motif detectors (`Tactics v{tacticsSummary?.tacticsRulesVersion ?? 2}`), opening-book stats,
                endgame material families, transparent strategy indicators, and heuristic brilliant
                candidates (`Insights v{insightsSummary?.insightsRulesVersion ?? 3}`).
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
                      <Table.Th w={140}>
                        {tacticsMode === "found" ? "Conversion" : "Allowed"}
                      </Table.Th>
                      <Table.Th w={90}>Details</Table.Th>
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
                      return (
                        <Table.Tr key={motifKey}>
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
                          <Table.Td>
                            <Accordion variant="default">
                              <Accordion.Item value={motifKey}>
                                <Accordion.Control aria-label={`Details for ${meta.label}`} />
                                <Accordion.Panel>
                                  <Stack gap={4}>
                                    <Text size="xs">{meta.description}</Text>
                                    {row && (
                                      <>
                                        <Text size="xs" c="dimmed">
                                          White: {row.whiteFound} found · {row.whiteMissed} missed ·{" "}
                                          {row.whiteAllowed} allowed
                                        </Text>
                                        <Text size="xs" c="dimmed">
                                          Black: {row.blackFound} found · {row.blackMissed} missed ·{" "}
                                          {row.blackAllowed} allowed
                                        </Text>
                                      </>
                                    )}
                                  </Stack>
                                </Accordion.Panel>
                              </Accordion.Item>
                            </Accordion>
                          </Table.Td>
                        </Table.Tr>
                      );
                    })}
                    <Table.Tr>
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
                      <Table.Td>
                        <Accordion variant="default">
                          <Accordion.Item value="brilliant_sacrifices">
                            <Accordion.Control aria-label="Details for Brilliant sacrifices" />
                            <Accordion.Panel>
                              <Text size="xs" c="dimmed">
                                Heuristic engine-best sacrifices (`MultiPV=1` caveat). Open the
                                Brilliant Moves tab to inspect candidate positions.
                              </Text>
                            </Accordion.Panel>
                          </Accordion.Item>
                        </Accordion>
                      </Table.Td>
                    </Table.Tr>
                  </Table.Tbody>
                </Table>
              </Paper>

              <Alert icon={<IconInfoCircle size={16} />} color="gray" variant="light">
                Tactical motifs are deterministic heuristic estimates computed from saved Stockfish
                evaluations and best moves (`Tactics v{tacticsSummary?.tacticsRulesVersion ?? 1}`).
                Found conversion = found / (found + missed).
              </Alert>
            </Stack>
          )}

          {selected !== "overview" && selected !== "tactics" && (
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
                    <Title order={4}>Opening Stats</Title>
                    <Paper withBorder>
                      <Table highlightOnHover>
                        <Table.Thead>
                          <Table.Tr>
                            <Table.Th>Stat</Table.Th>
                            <Table.Th w={90}>Status</Table.Th>
                            <Table.Th w={110}>Value</Table.Th>
                            <Table.Th w={90}>Details</Table.Th>
                          </Table.Tr>
                        </Table.Thead>
                        <Table.Tbody>
                          {summary && (
                            <LivePhaseRow label="Opening accuracy" split={summary.phases.opening} />
                          )}
                          <Table.Tr>
                            <Table.Td fw={500}>Avg. number of book moves</Table.Td>
                            <Table.Td>
                              <Badge
                                size="xs"
                                color={insightsSummary?.avgBookMoves != null ? "green" : "gray"}
                                variant="light"
                              >
                                {insightsSummary?.avgBookMoves != null ? "Real" : "—"}
                              </Badge>
                            </Table.Td>
                            <Table.Td c={insightsSummary?.avgBookMoves != null ? "cyan.3" : "dimmed"} fw={600}>
                              {insightsSummary?.avgBookMoves != null
                                ? insightsSummary.avgBookMoves.toFixed(1)
                                : "—"}
                            </Table.Td>
                            <Table.Td>
                              <Accordion variant="default">
                                <Accordion.Item value="avg_book">
                                  <Accordion.Control aria-label="Details for Avg. book moves" />
                                  <Accordion.Panel>
                                    <Text size="xs" c="dimmed">
                                      Average consecutive full moves matching En Croissant&apos;s
                                      embedded ECO opening database (a.tsv–e.tsv + FRC).
                                    </Text>
                                  </Accordion.Panel>
                                </Accordion.Item>
                              </Accordion>
                            </Table.Td>
                          </Table.Tr>
                          <Table.Tr>
                            <Table.Td fw={500}>Avg. opening mistakes</Table.Td>
                            <Table.Td>
                              <Badge
                                size="xs"
                                color={insightsSummary?.avgOpeningMistakes != null ? "green" : "gray"}
                                variant="light"
                              >
                                {insightsSummary?.avgOpeningMistakes != null ? "Real" : "—"}
                              </Badge>
                            </Table.Td>
                            <Table.Td
                              c={insightsSummary?.avgOpeningMistakes != null ? "cyan.3" : "dimmed"}
                              fw={600}
                            >
                              {insightsSummary?.avgOpeningMistakes != null
                                ? insightsSummary.avgOpeningMistakes.toFixed(2)
                                : "—"}
                            </Table.Td>
                            <Table.Td>
                              <Accordion variant="default">
                                <Accordion.Item value="avg_mistakes">
                                  <Accordion.Control aria-label="Details for Avg. opening mistakes" />
                                  <Accordion.Panel>
                                    <Text size="xs" c="dimmed">
                                      Moves within book length + 2 plies losing &gt;= 100 cp or &gt;=
                                      10% win chance.
                                    </Text>
                                  </Accordion.Panel>
                                </Accordion.Item>
                              </Accordion>
                            </Table.Td>
                          </Table.Tr>
                        </Table.Tbody>
                      </Table>
                    </Paper>
                  </Stack>

                  <Stack gap="xs">
                    <Group justify="space-between" align="baseline">
                      <Title order={4}>Performance by Opening</Title>
                      <Text size="xs" c="dimmed">
                        {insightsSummary?.detectedPlayer
                          ? `As ${insightsSummary.detectedPlayer} (both colors)`
                          : "White perspective (mixed database)"}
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
                              <Table.Td colSpan={6} ta="center" c="dimmed">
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
                    <Title order={4}>Endgame Accuracy by Theme</Title>
                    <Paper withBorder>
                      <Table highlightOnHover>
                        <Table.Thead>
                          <Table.Tr>
                            <Table.Th>Family</Table.Th>
                            <Table.Th ta="right">Games</Table.Th>
                            <Table.Th ta="right">Moves</Table.Th>
                            <Table.Th ta="right">ACPL</Table.Th>
                            <Table.Th ta="right">Accuracy</Table.Th>
                          </Table.Tr>
                        </Table.Thead>
                        <Table.Tbody>
                          {summary && (
                            <Table.Tr>
                              <Table.Td fw={600}>Overall endgame accuracy</Table.Td>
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
                              <Table.Td ta="right" fw={700} c="cyan.3">
                                {fmtAccuracy(summary.phases.endgame.combined.accuracy)}
                              </Table.Td>
                            </Table.Tr>
                          )}
                          {insightsSummary?.endgameFamilies.map((fam) => (
                            <Table.Tr key={fam.family}>
                              <Table.Td>{fam.label}</Table.Td>
                              <Table.Td ta="right">{fam.games.toLocaleString()}</Table.Td>
                              <Table.Td ta="right" c="dimmed">
                                {fam.moveCount.toLocaleString()}
                              </Table.Td>
                              <Table.Td ta="right" c="dimmed">
                                {fam.avgCpl != null ? fam.avgCpl.toFixed(1) : "—"}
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
                          <Table.Th w={90}>Details</Table.Th>
                        </Table.Tr>
                      </Table.Thead>
                      <Table.Tbody>
                        {(insightsSummary?.strategyIndicators ?? []).map((row) => (
                          <Table.Tr key={row.key}>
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
                            <Table.Td>
                              <Accordion variant="default">
                                <Accordion.Item value={row.key}>
                                  <Accordion.Control aria-label={`Details for ${row.label}`} />
                                  <Accordion.Panel>
                                    <Stack gap={4}>
                                      <Text size="xs">{row.description}</Text>
                                      <Text size="xs" c="dimmed">
                                        Average loss: {fmtCpl(row.avgCpl)}. Labeled as a proxy
                                        indicator, not a human-style strategic judgment.
                                      </Text>
                                    </Stack>
                                  </Accordion.Panel>
                                </Accordion.Item>
                              </Accordion>
                            </Table.Td>
                          </Table.Tr>
                        ))}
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
                    <strong>Insights v{insightsSummary?.insightsRulesVersion ?? 3}</strong>): played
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

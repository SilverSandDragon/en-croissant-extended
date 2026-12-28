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
} from "@tabler/icons-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { appDataDir, join } from "@tauri-apps/api/path";
import { makeUci } from "chessops";
import { parsePgn } from "chessops/pgn";
import { parseSan } from "chessops/san";
import { useAtomValue } from "jotai";
import useSWR from "swr";
import { enginesAtom } from "@/state/atoms";
import { positionFromFen } from "@/utils/chessops";
import { getDatabases, query_games, type SuccessDatabaseInfo } from "@/utils/db";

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
  | "discovery"
  | "free_piece"
  | "removes_defender"
  | "trapped_piece"
  | "other_tactic";

type MotifStatsRow = {
  motif: TacticalMotif;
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
  trapped_piece: {
    label: "Trapped pieces",
    description: "Attacks a non-pawn enemy piece that has no safe legal escape square remaining.",
  },
};

const TACTIC_DISPLAY_ORDER: TacticalMotif[] = [
  "checkmate",
  "discovery",
  "fork",
  "free_piece",
  "other_tactic",
  "pin",
  "removes_defender",
  "trapped_piece",
];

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

const plannedSections: Record<
  Exclude<CategoryId, "overview">,
  { heading: string; stats: string[]; note: string }[]
> = {
  openings: [
    {
      heading: "Opening Stats",
      stats: ["Average book moves", "Average opening mistakes"],
      note: "Planned for opening book integration.",
    },
    {
      heading: "Performance by Opening",
      stats: ["Grouped by ECO / opening name"],
      note: "Planned for opening book integration.",
    },
  ],
  tactics: [
    {
      heading: "Tactics Stats",
      stats: ["Brilliant sacrifices"],
      note: "Planned for Stage 5 (requires MultiPV=2 sacrifice verification).",
    },
  ],
  strategy: [
    {
      heading: "Strategy Indicators",
      stats: [
        "Active piece accuracy",
        "Attacking accuracy",
        "Defending accuracy",
        "Overall strategic accuracy",
        "Pawn structure accuracy",
        "Space advantage accuracy",
      ],
      note: "Planned for Stage 5 transparent position indicators.",
    },
  ],
  endgames: [
    {
      heading: "Endgame Win Percentage",
      stats: ["From better position", "From worse position", "From equal position"],
      note: "Planned for endgame outcome tracking.",
    },
    {
      heading: "Endgame Accuracy by Theme",
      stats: ["King and pawn endgames", "Rook and pawn endgames", "Queen endgames", "Other endgames"],
      note: "Planned for material-family endgame grouping.",
    },
  ],
  brilliant: [
    {
      heading: "Brilliant Moves",
      stats: ["Brilliant sacrifices", "Only winning move"],
      note: "Planned heuristic detector (strictly stricter than best move).",
    },
  ],
};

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
  const [tacticsSummary, setTacticsSummary] = useState<TacticsSummary | null>(null);
  const [tacticsLoading, setTacticsLoading] = useState(false);
  const [tacticsComputing, setTacticsComputing] = useState(false);
  const [tacticsError, setTacticsError] = useState<string | null>(null);
  const tacticsRequestSeq = useRef(0);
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
  const database = usableDatabases.find((db) => db.file === databaseFile);
  const engines = useAtomValue(enginesAtom) ?? [];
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
                Stages 3–4 populate real database W/D/L, overall accuracy/ACPL, opening /
                middlegame / endgame accuracy, and heuristic tactical motifs (Found / Missed /
                Allowed). Strategy indicators, brilliant-move heuristics, opening-book stats, and
                rating estimates are planned for later stages.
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
                        Tactics v{tacticsSummary?.tacticsRulesVersion ?? 1}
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
                    {TACTIC_DISPLAY_ORDER.map((motifKey) => {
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
                      <Table.Td c="dimmed">Brilliant sacrifices</Table.Td>
                      <Table.Td>
                        <Badge size="xs" color="gray" variant="light">
                          Planned
                        </Badge>
                      </Table.Td>
                      <Table.Td c="dimmed">—</Table.Td>
                      <Table.Td>
                        <Accordion variant="default">
                          <Accordion.Item value="brilliant_sacrifices">
                            <Accordion.Control aria-label="Details for Brilliant sacrifices" />
                            <Accordion.Panel>
                              <Text size="xs" c="dimmed">
                                Planned for Stage 5 (requires MultiPV=2 sacrifice verification).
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
              {(selected === "openings" || selected === "endgames") && (
                <Card withBorder p="sm">
                  <Stack gap="xs">
                    <Stack gap={0}>
                      <Text size="sm" fw={600}>
                        {selected === "openings"
                          ? "Opening Accuracy by Day"
                          : "Endgame Accuracy by Day"}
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
                        xAxisProps={{
                          tickFormatter: formatDayLabel,
                          minTickGap: 64,
                        }}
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
                        No evaluated {selected === "openings" ? "opening" : "endgame"} moves in{" "}
                        {activeTimeframeLabel.toLowerCase()}.
                      </Text>
                    )}
                  </Stack>
                </Card>
              )}

              {plannedSections[selected].map((section, sectionIdx) => (
                <Stack key={section.heading} gap="xs">
                  <Group justify="space-between">
                    <Title order={4}>{section.heading}</Title>
                    {selected === "strategy" && (
                      <SegmentedControl
                        size="xs"
                        data={["All", "Open", "Semi-Open", "Closed"]}
                        disabled
                      />
                    )}
                  </Group>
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
                        {selected === "openings" && sectionIdx === 0 && summary && (
                          <LivePhaseRow label="Opening accuracy" split={summary.phases.opening} />
                        )}
                        {selected === "endgames" && sectionIdx === 1 && summary && (
                          <LivePhaseRow
                            label="Overall endgame accuracy"
                            split={summary.phases.endgame}
                          />
                        )}
                        {section.stats.map((stat) => (
                          <Table.Tr key={stat}>
                            <Table.Td c="dimmed">{stat}</Table.Td>
                            <Table.Td>
                              <Badge size="xs" color="gray" variant="light">
                                Planned
                              </Badge>
                            </Table.Td>
                            <Table.Td c="dimmed">—</Table.Td>
                            <Table.Td>
                              <Accordion variant="default">
                                <Accordion.Item value={stat}>
                                  <Accordion.Control aria-label={`Details for ${stat}`} />
                                  <Accordion.Panel>
                                    <Text size="xs" c="dimmed">
                                      Not calculated yet. {section.note}
                                    </Text>
                                  </Accordion.Panel>
                                </Accordion.Item>
                              </Accordion>
                            </Table.Td>
                          </Table.Tr>
                        ))}
                      </Table.Tbody>
                    </Table>
                  </Paper>
                </Stack>
              ))}
            </Stack>
          )}
        </Stack>
      </div>
    </Group>
  );
}

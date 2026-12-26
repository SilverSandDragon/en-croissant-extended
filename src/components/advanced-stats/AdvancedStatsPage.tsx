import {
  Accordion,
  Badge,
  Button,
  Card,
  Select,
  Group,
  NavLink,
  Paper,
  Progress,
  SegmentedControl,
  SimpleGrid,
  Stack,
  Table,
  Text,
  Title,
} from "@mantine/core";
import { AreaChart } from "@mantine/charts";
import { ActionIcon, Tooltip } from "@mantine/core";
import { IconBook2, IconRefresh, IconStar, IconStarFilled } from "@tabler/icons-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { appDataDir, join } from "@tauri-apps/api/path";
import { makeUci } from "chessops";
import { parsePgn } from "chessops/pgn";
import { parseSan } from "chessops/san";
import { positionFromFen } from "@/utils/chessops";
import { useAtomValue } from "jotai";
import { enginesAtom } from "@/state/atoms";
import { query_games } from "@/utils/db";
import useSWR from "swr";
import { getDatabases, type SuccessDatabaseInfo } from "@/utils/db";

const categories = [
  { id: "overview", label: "Overview", icon: "▦" },
  { id: "openings", label: "Openings", icon: "📚", rating: 1280, delta: 24 },
  { id: "tactics", label: "Tactics", icon: "🎯", rating: 1280, delta: 24 },
  { id: "strategy", label: "Strategy", icon: "♞", rating: 1280, delta: 24 },
  { id: "endgames", label: "Endgames", icon: "♟", rating: 1280, delta: 24 },
  { id: "brilliant", label: "Brilliant Moves", icon: "‼", rating: undefined, delta: undefined },
];

const rows: Record<string, { heading: string; stats: string[] }[]> = {
  openings: [
    { heading: "Opening Stats", stats: ["Average book moves", "Average opening mistakes", "Opening accuracy"] },
    { heading: "Performance by Opening", stats: ["Queen's Pawn Opening", "Sicilian Defense", "Queen's Gambit"] },
  ],
  tactics: [{ heading: "Tactics Stats", stats: ["Brilliant sacrifices", "Checkmates", "Discoveries", "Forks", "Free pieces", "Other tactics", "Pins", "Removes defender", "Trapped pieces"] }],
  strategy: [{ heading: "Strategy Stats", stats: ["Active piece accuracy", "Attacking accuracy", "Defending accuracy", "Overall strategic accuracy", "Pawn structure accuracy", "Space advantage accuracy"] }],
  endgames: [
    { heading: "Endgame Win Percentage", stats: ["From better position", "From worse position", "From equal position"] },
    { heading: "Endgame Accuracy by Theme", stats: ["King and pawn endgames", "Other endgames", "Overall endgame accuracy", "Rook and pawn endgames", "Queen endgames"] },
  ],
  brilliant: [{ heading: "Brilliant Moves", stats: ["Brilliant sacrifices", "Only winning move", "Find a brilliant move"] }],
};

const trend = Array.from({ length: 20 }, (_, i) => ({ day: `Game ${i + 1}`, rating: 1190 + Math.round(55 * Math.sin(i / 3) + i * 4) }));
type ReviewGame = { id: number; fingerprint: string; fen: string; moves: string[]; result: string };

export default function AdvancedStatsPage() {
  const [selected, setSelected] = useState("overview");
  const { data: databases = [], mutate, isLoading } = useSWR("databases", getDatabases);
  const usableDatabases = useMemo(() => databases.filter((db): db is SuccessDatabaseInfo => db.type === "success"), [databases]);
  const [favorite, setFavorite] = useState(() => localStorage.getItem("advanced-stats-favorite-db") ?? "");
  const [databaseFile, setDatabaseFile] = useState("");
  useEffect(() => {
    if (usableDatabases.length === 0) { setDatabaseFile(""); return; }
    const exists = usableDatabases.some((db) => db.file === databaseFile);
    if (!exists) setDatabaseFile(usableDatabases.find((db) => db.file === favorite)?.file ?? usableDatabases[0].file);
  }, [usableDatabases, favorite, databaseFile]);
  const database = usableDatabases.find((db) => db.file === databaseFile);
  const engines = useAtomValue(enginesAtom) ?? [];
  const engine = engines.find((item) => item.type === "local" && item.enabled !== false);
  const [jobId, setJobId] = useState<string | null>(null);
  const [progress, setProgress] = useState<{ done: number; total: number; state: string; currentGame?: number } | null>(null);
  const [busy, setBusy] = useState(false);
  const [failedGames, setFailedGames] = useState<ReviewGame[]>([]);
  const statsPathRef = useRef<string | null>(null);
  const progressOffsetRef = useRef(0);
  const progressTotalRef = useRef(0);
  const cancelRequested = useRef(false);
  useEffect(() => {
    const unlisten = listen<{jobId:string;done:number;total:number;state:string;currentGame?:number}>("advanced-stats-progress", (event) => {
      if (event.payload.jobId === jobId) {
        setProgress({...event.payload, done:progressOffsetRef.current + event.payload.done, total:progressTotalRef.current || event.payload.total});
      }
    });
    return () => { void unlisten.then((off) => off()); };
  }, [jobId]);
  async function runBatch() {
    if (!database || !engine || engine.type !== "local") return;
    cancelRequested.current = false; setBusy(true); setProgress({done:0,total:database.game_count,state:"preparing"});
    try {
      const statsPath = await join(await appDataDir(), "advanced-stats.sqlite");
      statsPathRef.current = statsPath;
      setFailedGames([]);
      let completed = 0;
      const chunkSize = 20;
      for (let page=1; page<=Math.ceil(database.game_count/chunkSize); page++) {
        const result = await query_games(database.file, { options:{page,pageSize:chunkSize,sort:"id",direction:"asc",skipCount:false} });
        const games: ReviewGame[] = result.data.flatMap((game) => {
          try {
            const parsed = parsePgn(game.moves)[0];
            if (!parsed) return [];
            const [position] = positionFromFen(game.fen);
            if (!position) return [];
            const moves: string[] = [];
            for (const node of parsed.moves.mainline()) {
              const move = parseSan(position, node.san!);
              if (!move) continue;
              moves.push(makeUci(move));
              position.play(move);
            }
            return [{ id:game.id, fingerprint:`${game.id}:${game.fen}:${game.moves}`, fen:game.fen, moves, result:game.result }];
          } catch { return []; }
        });
        if (games.length === 0) { completed += result.data.length; continue; }
        const chunkId = `${crypto.randomUUID()}-${page}`;
        setJobId(chunkId);
        progressOffsetRef.current = completed;
        progressTotalRef.current = database.game_count;
        const failedIds = await invoke<number[]>("review_game_batch", {jobId:chunkId,enginePath:engine.path,statsPath,sourceDatabase:database.file,games,depth:10});
        if (failedIds.length) setFailedGames((previous) => [...previous, ...games.filter((game) => failedIds.includes(game.id) && !previous.some((item) => item.id === game.id))]);
        completed += result.data.length;
        setProgress({done:completed,total:database.game_count,state:"running"});
        if (cancelRequested.current) break;
        if (result.data.length < chunkSize) break;
      }
      setProgress({done:completed,total:database.game_count,state:cancelRequested.current ? "cancelled" : "complete"}); setBusy(false);
    } catch (error) { setBusy(false); setProgress((p) => p ? {...p,state:"failed",error:String(error)} : null); }
  }
  async function retryFailed() {
    if (!database || !engine || engine.type !== "local" || busy || failedGames.length === 0) return;
    const statsPath = statsPathRef.current ?? await join(await appDataDir(), "advanced-stats.sqlite");
    setBusy(true); cancelRequested.current = false;
    const retryList = [...failedGames];
    setProgress({done:0,total:retryList.length,state:"retrying"});
    let remaining = retryList;
    try {
      for (let offset=0; offset<retryList.length; offset+=20) {
        if (cancelRequested.current) break;
        const games = retryList.slice(offset, offset+20);
        const chunkId = `${crypto.randomUUID()}-retry-${offset}`;
        setJobId(chunkId);
        progressOffsetRef.current = offset;
        progressTotalRef.current = retryList.length;
        const failedIds = await invoke<number[]>("review_game_batch", {jobId:chunkId,enginePath:engine.path,statsPath,sourceDatabase:database.file,games,depth:10});
        const failed = games.filter((game) => failedIds.includes(game.id));
        remaining = [...remaining.filter((game) => !games.some((item) => item.id === game.id)), ...failed];
        setFailedGames(remaining);
        setProgress({done:Math.min(offset+games.length,retryList.length),total:retryList.length,state:"retrying"});
      }
      setProgress({done:retryList.length-remaining.length,total:retryList.length,state:cancelRequested.current ? "cancelled" : "complete"});
    } catch (error) { setProgress((p) => p ? {...p,state:"failed",error:String(error)} : null); }
    finally { setBusy(false); }
  }
  async function controlJob(action: "pause" | "resume" | "cancel") { if (jobId) { await invoke("set_review_job_state", {jobId,stateName:action}); if(action === "cancel") cancelRequested.current = true; if(action !== "cancel") setProgress((p) => p ? {...p,state:action === "pause" ? "paused" : "running"} : p); } }
  const chooseFavorite = (file: string) => { setFavorite(file); localStorage.setItem("advanced-stats-favorite-db", file); };
  const current = categories.find((category) => category.id === selected)!;
  const sections = selected === "overview" ? categories.slice(1).map((category) => ({ heading: category.label, stats: rows[category.id]?.[0]?.stats ?? ["Brilliant moves"] })) : rows[selected];

  return (
    <Group align="stretch" gap={0} h="100%" wrap="nowrap">
      <Stack w={200} p="sm" gap={4} style={{ borderRight: "1px solid var(--mantine-color-default-border)" }}>
        {categories.map((category) => <NavLink key={category.id} active={selected === category.id} label={category.label} leftSection={<Text>{category.icon}</Text>} onClick={() => setSelected(category.id)} />)}
      </Stack>
      <Stack p="lg" gap="md" style={{ flex: 1, minWidth: 0, overflow: "auto" }}>
        <Group align="end" wrap="wrap">
          <Select label="Database" placeholder={isLoading ? "Loading databases…" : "Choose a database"} data={usableDatabases.map((db) => ({ value: db.file, label: db.title }))} value={databaseFile || null} onChange={(value) => value && setDatabaseFile(value)} leftSection={<IconBook2 size={16} />} style={{ minWidth: 260 }} />
          <Tooltip label={databaseFile && favorite === databaseFile ? "Remove favorite" : "Make default database favorite"}><ActionIcon size="lg" variant="default" aria-label="Toggle favorite database" disabled={!databaseFile} onClick={() => databaseFile && chooseFavorite(favorite === databaseFile ? "" : databaseFile)}>{databaseFile && favorite === databaseFile ? <IconStarFilled size={18} color="gold" /> : <IconStar size={18} />}</ActionIcon></Tooltip>
          <Tooltip label="Refresh database list"><ActionIcon size="lg" variant="default" loading={isLoading} onClick={() => void mutate()} aria-label="Refresh databases"><IconRefresh size={18} /></ActionIcon></Tooltip>
          {database && <Text size="sm" c="dimmed">{database.game_count.toLocaleString()} games</Text>}
        </Group>
        {database && <Group gap="xs"><Badge variant="light" color="green">Wins —</Badge><Badge variant="light" color="gray">Draws —</Badge><Badge variant="light" color="red">Losses —</Badge><Text size="xs" c="dimmed">W/D/L totals will be calculated when game review data is connected.</Text></Group>}
        <Group>
          <Button disabled={!database || !engine || busy} onClick={() => void runBatch()}>Analyze all games</Button>
          {failedGames.length > 0 && <Button variant="light" disabled={!database || !engine || busy} onClick={() => void retryFailed()}>Retry failed ({failedGames.length})</Button>}
          {busy && <><Button variant="default" onClick={() => void controlJob(progress?.state === "paused" ? "resume" : "pause")}>{progress?.state === "paused" ? "Resume" : "Pause"}</Button><Button color="red" variant="light" onClick={() => void controlJob("cancel")}>Cancel</Button></>}
          {progress && <Text size="sm">{progress.state}: {progress.done}/{progress.total}{progress.currentGame ? ` · game ${progress.currentGame}` : ""}{"error" in progress ? ` · ${progress.error}` : ""}</Text>}
        </Group>
        {progress && <Progress value={progress.total ? Math.min(100, (progress.done / progress.total) * 100) : 0} size="sm" aria-label="Game analysis progress" />}
        <Group justify="space-between">
          <Title order={2}>{selected === "overview" ? "Advanced Stats" : <>{current.icon} {current.label}</>}</Title>
          {current.rating !== undefined && <Group gap="xs"><Text fw={700} size="xl">{current.rating}</Text><Text c="green">↑ {current.delta}</Text></Group>}
          {selected === "brilliant" && <Badge variant="light">59 moves</Badge>}
        </Group>
        <Card withBorder p={0}>
          <AreaChart h={210} data={trend} dataKey="day" series={[{ name: "rating", color: "cyan.4" }]} curveType="natural" withDots={false} withLegend={false} withYAxis={false} />
          <Text px="md" pb="sm" size="xs" c="dimmed">Rating trend · illustrative placeholder</Text>
        </Card>
        {sections?.map((section) => <Stack key={section.heading} gap="xs">
          <Group justify="space-between"><Title order={4}>{section.heading}</Title>{selected === "tactics" && <SegmentedControl size="xs" data={["Found", "Allowed"]} />}{selected === "strategy" && <SegmentedControl size="xs" data={["All", "Open", "Semi-Open", "Closed"]} />}</Group>
          <Paper withBorder>
            <Table highlightOnHover>
              <Table.Thead><Table.Tr><Table.Th>Stat</Table.Th><Table.Th w={70}>Grade</Table.Th><Table.Th w={90}>Member</Table.Th><Table.Th w={90}>▾</Table.Th></Table.Tr></Table.Thead>
              <Table.Tbody>{section.stats.map((stat, index) => <Table.Tr key={stat}><Table.Td>{stat}</Table.Td><Table.Td><Badge size="xs" color={index === 0 ? "green" : "blue"}>{index === 0 ? "★" : "!"}</Badge></Table.Td><Table.Td c="cyan.3">{(58 + ((index * 17) % 38))}{stat.toLowerCase().includes("move") ? "" : "%"}</Table.Td><Table.Td><Accordion variant="default"><Accordion.Item value={stat}><Accordion.Control aria-label={`Details for ${stat}`} /><Accordion.Panel>Placeholder detail. Future reports can show this metric by game, date, and position.</Accordion.Panel></Accordion.Item></Accordion></Table.Td></Table.Tr>)}</Table.Tbody>
            </Table>
          </Paper>
        </Stack>)}
        <Text size="xs" c="dimmed">Sample UI only. Values are illustrative and are not calculated from your games.</Text>
      </Stack>
    </Group>
  );
}

import {
  Accordion,
  Badge,
  Button,
  Card,
  Select,
  Group,
  NavLink,
  Paper,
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
import { useEffect, useMemo, useState } from "react";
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

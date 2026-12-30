import { notifications } from "@mantine/notifications";
import { IconX } from "@tabler/icons-react";
import { resolve } from "@tauri-apps/api/path";
import { writeTextFile } from "@tauri-apps/plugin-fs";
import { fetch } from "@tauri-apps/plugin-http";
import { error, info } from "@tauri-apps/plugin-log";
import { Chess } from "chessops";
import { ChildNode, defaultGame, makePgn, type PgnNodeData } from "chessops/pgn";
import { makeSan } from "chessops/san";
import { z } from "zod";
import { events } from "@/bindings";
import { positionFromFen } from "@/utils/chessops";
import { apiHeaders } from "@/utils/http";
import { getDatabasesDir } from "../directories";
import { extractChesscomGameRef } from "../gameUrl";
import { decodeTCN } from "./tcn";

const baseURL = "https://api.chess.com";

const ChessComPerf = z.object({
  last: z.object({
    rating: z.number(),
    date: z.number(),
    rd: z.number().optional(),
  }),
  record: z.object({
    win: z.number(),
    loss: z.number(),
    draw: z.number(),
  }),
});

const ChessComStatsSchema = z.object({
  chess_daily: ChessComPerf.optional(),
  chess_rapid: ChessComPerf.optional(),
  chess_blitz: ChessComPerf.optional(),
  chess_bullet: ChessComPerf.optional(),
});
export type ChessComStats = z.infer<typeof ChessComStatsSchema>;

type Archive = {
  archives: string[];
};

const ChessComPlayer = z.object({
  rating: z.number(),
  result: z.string(),
  username: z.string(),
});

const ChessComGames = z.object({
  games: z.array(
    z.object({
      url: z.string(),
      pgn: z.string().nullish(),
      time_control: z.string(),
      end_time: z.number(),
      rated: z.boolean(),
      initial_setup: z.string(),
      fen: z.string(),
      rules: z.string(),
      white: ChessComPlayer,
      black: ChessComPlayer,
    }),
  ),
});

export async function getChessComAccount(
  player: string,
  options?: { silent?: boolean },
): Promise<ChessComStats | null> {
  const url = `${baseURL}/pub/player/${player.toLowerCase()}/stats`;
  const response = await fetch(url, { headers: apiHeaders(), method: "GET" });
  if (!response.ok) {
    error(`Failed to fetch Chess.com account: ${response.status} ${response.url}`);
    if (!options?.silent) {
      notifications.show({
        title: "Failed to fetch Chess.com account",
        message: `Could not find account "${player}" on chess.com`,
        color: "red",
        icon: <IconX />,
      });
    }
    return null;
  }
  const data = await response.json();
  const stats = ChessComStatsSchema.safeParse(data);
  if (!stats.success) {
    error(
      `Invalid response for Chess.com account: ${response.status} ${response.url}\n${stats.error}`,
    );
    if (!options?.silent) {
      notifications.show({
        title: "Failed to fetch Chess.com account",
        message: `Invalid response for "${player}" on chess.com`,
        color: "red",
        icon: <IconX />,
      });
    }
    return null;
  }
  return stats.data;
}

async function getGameArchives(player: string) {
  const url = `${baseURL}/pub/player/${player}/games/archives`;
  const response = await fetch(url, { headers: apiHeaders(), method: "GET" });
  return (await response.json()) as Archive;
}

export async function downloadChessCom(player: string, timestamp: number | null) {
  const timestampDate = new Date(timestamp ?? 0);
  const approximateDate = new Date(timestampDate.getFullYear(), timestampDate.getMonth(), 1);
  const archives = await getGameArchives(player);
  const file = await resolve(await getDatabasesDir(), `${player}_chesscom.pgn`);
  info(`Found ${archives.archives.length} archives for ${player}`);
  await writeTextFile(file, "", {
    append: false,
  });
  const filteredArchives = archives.archives.filter((archive) => {
    const [year, month] = archive.split("/").slice(-2);
    const archiveDate = new Date(Number.parseInt(year), Number.parseInt(month) - 1);
    return archiveDate >= approximateDate;
  });

  for (const archive of filteredArchives) {
    info(`Fetching games for ${player} from ${archive}`);
    const response = await fetch(archive, {
      headers: apiHeaders(),
      method: "GET",
    });
    const games = ChessComGames.safeParse(await response.json());

    if (!games.success) {
      error(`Failed to fetch Chess.com games: ${response.status} ${response.url}`);
      notifications.show({
        title: "Failed to fetch Chess.com games",
        message: `Could not find games for "${player}" on chess.com for ${archive}`,
        color: "red",
        icon: <IconX />,
      });
      return;
    }

    const pgnChunk = games.data.games
      .map((g) => g.pgn?.trim())
      .filter((p): p is string => Boolean(p))
      .join("\n\n");
    if (pgnChunk.length > 0) {
      await writeTextFile(file, `${pgnChunk}\n\n`, {
        append: true,
      });
    }
    events.progressEvent.emit({
      finished: false,
      id: `chesscom_${player}`,
      progress: (filteredArchives.indexOf(archive) / filteredArchives.length) * 100,
    });
  }
  events.progressEvent.emit({
    finished: false,
    id: `chesscom_${player}`,
    progress: 100,
  });
}

const chessComGameSchema = z.object({
  game: z.object({
    moveList: z.string(),
    pgnHeaders: z.record(z.string(), z.unknown()),
  }),
});

export async function getChesscomGame(gameURL: string) {
  const ref = extractChesscomGameRef(gameURL);

  if (!ref) {
    const eventRegex = /chess\.com\/events/;
    if (gameURL.match(eventRegex)) {
      error(`Event URLs are not supported: ${gameURL}`);
      notifications.show({
        title: "Event URLs not supported",
        message: "Event URLs cannot be imported directly. Please import the PGN instead.",
        color: "red",
        icon: <IconX />,
      });
      return null;
    }
    error(`Unsupported Chess.com URL format: ${gameURL}`);
    notifications.show({
      title: "Unsupported URL format",
      message:
        "The URL format is not recognized. Please use a direct game link like https://www.chess.com/game/live/12345",
      color: "red",
      icon: <IconX />,
    });
    return null;
  }

  const candidateTypes: ("live" | "daily")[] = ref.explicitType
    ? [ref.gameType]
    : [ref.gameType, ref.gameType === "live" ? "daily" : "live"];

  let response: Response | null = null;
  for (const candidateType of candidateTypes) {
    const res = await fetch(`https://www.chess.com/callback/${candidateType}/game/${ref.gameId}`, {
      headers: apiHeaders({ Accept: "application/json" }),
      method: "GET",
    });
    response = res;
    if (res.ok) break;
  }

  if (!response || !response.ok) {
    error(`Failed to fetch Chess.com game: ${response?.status} ${response?.url}`);
    notifications.show({
      title: "Failed to fetch Chess.com game",
      message: `Could not find game "${gameURL}" on chess.com`,
      color: "red",
      icon: <IconX />,
    });
    return null;
  }

  const apiData = await response.json();
  const gameData = chessComGameSchema.safeParse(apiData);
  if (!gameData.success) {
    error(
      `Invalid response for Chess.com game: ${response.status} ${response.url}\n${gameData.error}`,
    );
    notifications.show({
      title: "Failed to fetch Chess.com game",
      message: `Invalid response for "${gameURL}" on chess.com`,
      color: "red",
      icon: <IconX />,
    });
    return null;
  }

  const moveList = gameData.data.game.moveList;
  const rawHeaders = gameData.data.game.pgnHeaders;
  const stringHeaders: [string, string][] = [];
  for (const [k, v] of Object.entries(rawHeaders)) {
    if (v !== null && v !== undefined) {
      stringHeaders.push([k, String(v)]);
    }
  }
  const moves = moveList.match(/.{1,2}/g);
  if (!moves) {
    return makePgn(defaultGame<PgnNodeData>(() => new Map(stringHeaders)));
  }
  const headerMap = new Map(stringHeaders);
  const game = defaultGame<PgnNodeData>(() => new Map(stringHeaders));
  let chess = Chess.default();
  const initialFen = headerMap.get("FEN");
  if (initialFen) {
    const [customPos] = positionFromFen(initialFen);
    if (customPos) {
      chess = customPos;
    }
  }

  let lastNode = game.moves;
  for (const move of moves) {
    const m = decodeTCN(move);
    lastNode.children.push(
      new ChildNode({
        san: makeSan(chess, m),
      }),
    );
    chess.play(m);
    lastNode = lastNode.children[0];
  }

  return makePgn(game);
}

export function getStats(stats: ChessComStats) {
  const statsArray = [];
  if (stats.chess_bullet) {
    statsArray.push({
      value: stats.chess_bullet.last.rating,
      label: "Bullet",
    });
  }
  if (stats.chess_blitz) {
    statsArray.push({
      value: stats.chess_blitz.last.rating,
      label: "Blitz",
    });
  }
  if (stats.chess_rapid) {
    statsArray.push({
      value: stats.chess_rapid.last.rating,
      label: "Rapid",
    });
  }
  if (stats.chess_daily) {
    statsArray.push({
      value: stats.chess_daily.last.rating,
      label: "Daily",
    });
  }
  return statsArray;
}

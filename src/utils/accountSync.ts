import { notifications } from "@mantine/notifications";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { appDataDir, basename, join, resolve } from "@tauri-apps/api/path";
import { readTextFile } from "@tauri-apps/plugin-fs";
import { error, info } from "@tauri-apps/plugin-log";
import { makeUci } from "chessops";
import { parsePgn } from "chessops/pgn";
import { parseSan } from "chessops/san";
import { atom, getDefaultStore } from "jotai";
import { atomWithStorage } from "jotai/utils";
import { mutate } from "swr";
import { commands, type DatabaseInfo, events } from "@/bindings";
import {
  databaseConversionStateAtom,
  enginesAtom,
  sessionsAtom,
  storedDatabasesDirAtom,
} from "@/state/atoms";
import { downloadChessCom, getChessComAccount } from "@/utils/chess.com/api";
import { positionFromFen } from "@/utils/chessops";
import { getDatabases, query_games } from "@/utils/db";
import { getDatabasesDir, getEnginesDir } from "@/utils/directories";
import { type Engine, engineSchema } from "@/utils/engines";
import { downloadLichess, getLichessAccount } from "@/utils/lichess/api";
import type { Session } from "@/utils/session";
import { unwrap } from "@/utils/unwrap";

const AUTO_REVIEW_DEPTH = 10;
const AUTO_REVIEW_CHUNK_SIZE = 20;
const AUTO_SCAN_PAGE_SIZE = 200;
const ARCHIVE_RECHECK_INTERVAL_MS = 10 * 60 * 1000;

export type AccountSyncStage =
  | "idle"
  | "refreshing_elo"
  | "downloading_games"
  | "reviewing_games"
  | "calculating_tactics"
  | "done"
  | "error";

export type AccountSyncState = {
  running: boolean;
  stage: AccountSyncStage;
  accountKey: string | null;
  message: string;
  reviewedDone: number;
  reviewedTotal: number;
  newGamesDownloaded: number;
  newGamesReviewed: number;
  lastSyncedAt: number | null;
};

export const autoAccountSyncAtom = atomWithStorage<boolean>(
  "auto-account-sync-enabled",
  true,
  undefined,
  { getOnInit: true },
);

export const accountSyncStateAtom = atom<AccountSyncState>({
  running: false,
  stage: "idle",
  accountKey: null,
  message: "",
  reviewedDone: 0,
  reviewedTotal: 0,
  newGamesDownloaded: 0,
  newGamesReviewed: 0,
  lastSyncedAt: null,
});

type ReviewGameInput = {
  id: number;
  fingerprint: string;
  fen: string;
  moves: string[];
  result: string;
};

export function makeAccountKey(type: "chesscom" | "lichess", username: string): string {
  return `${type}:${username.trim().toLowerCase()}`;
}

export function notifyAdvancedStatsUpdated(sourceDatabase?: string) {
  if (typeof window !== "undefined") {
    window.dispatchEvent(
      new CustomEvent("advanced-stats-updated", {
        detail: { sourceDatabase: sourceDatabase ?? null },
      }),
    );
  }
}

function readSessionsFromStore(): Session[] {
  const store = getDefaultStore();
  const current = store.get(sessionsAtom);
  if (Array.isArray(current) && current.length > 0) {
    return current;
  }
  try {
    const raw = localStorage.getItem("sessions");
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (Array.isArray(parsed) && parsed.length > 0) {
      store.set(sessionsAtom, parsed as Session[]);
      return parsed as Session[];
    }
  } catch {
    // Ignore malformed localStorage fallback
  }
  return [];
}

async function resolveLocalEnginePath(): Promise<string | null> {
  const store = getDefaultStore();
  const inMemory = store.get(enginesAtom);
  if (Array.isArray(inMemory) && inMemory.length > 0) {
    const found = inMemory.find((item) => item.type === "local" && item.enabled !== false);
    if (found && found.type === "local") return found.path;
  }
  try {
    const enginesFile = await resolve(await getEnginesDir(), "engines.json");
    const raw = await readTextFile(enginesFile);
    const parsed = JSON.parse(raw);
    if (Array.isArray(parsed)) {
      const engines: Engine[] = [];
      for (const item of parsed) {
        const res = engineSchema.safeParse(item);
        if (res.success) engines.push(res.data);
      }
      const found = engines.find((item) => item.type === "local" && item.enabled !== false);
      if (found && found.type === "local") return found.path;
    }
  } catch {
    // No engines.json yet or unreadable
  }
  return null;
}

async function getLastGameDate(database: DatabaseInfo): Promise<number | null> {
  try {
    const games = await query_games(database.file, {
      options: {
        page: 1,
        pageSize: 1,
        sort: "date",
        direction: "desc",
        skipCount: false,
      },
    });
    if ((games.count ?? 0) > 0 && games.data[0]?.date && games.data[0]?.time) {
      const [year, month, day] = games.data[0].date.split(/[.-]/).map(Number);
      const [hour, minute, second] = games.data[0].time.split(":").map(Number);
      if (
        Number.isFinite(year) &&
        Number.isFinite(month) &&
        Number.isFinite(day) &&
        Number.isFinite(hour) &&
        Number.isFinite(minute) &&
        Number.isFinite(second)
      ) {
        return Date.UTC(year, month - 1, day, hour, minute, second);
      }
    }
  } catch (e) {
    error(`Failed to query last game date for ${database.file}: ${e}`);
  }
  return null;
}

async function convertDownloadedPgn({
  pgnPath,
  dbPath,
  dbTitle,
  timestamp,
  eventId,
}: {
  pgnPath: string;
  dbPath: string;
  dbTitle: string;
  timestamp: number | null;
  eventId: string;
}) {
  const store = getDefaultStore();
  const sourceFileName = await basename(pgnPath);
  store.set(databaseConversionStateAtom, (prev) => ({
    ...prev,
    inProgress: true,
    targetDatabasePath: dbPath,
    targetDatabaseTitle: dbTitle,
    sourceFileName,
  }));
  try {
    unwrap(
      await commands.convertPgn(
        [pgnPath],
        dbPath,
        timestamp ? Math.floor(timestamp / 1000) : null,
        dbTitle,
        null,
      ),
    );
    await commands.deleteEmptyGames(dbPath);
    events.progressEvent.emit({
      id: eventId,
      progress: 100,
      finished: true,
    });
  } finally {
    store.set(databaseConversionStateAtom, (prev) => ({
      ...prev,
      inProgress: false,
      totalGames: 0,
      elapsedSeconds: 0,
      targetDatabasePath: null,
      targetDatabaseTitle: null,
      sourceFileName: null,
    }));
  }
}

async function reviewNewGamesAndComputeTactics({
  database,
  accountKey,
  username,
}: {
  database: Extract<DatabaseInfo, { type: "success" }>;
  accountKey: string;
  username: string;
}): Promise<number> {
  const store = getDefaultStore();
  const statsPath = await join(await appDataDir(), "advanced-stats.sqlite");
  const enginePath = await resolveLocalEnginePath();
  let newlyReviewed = 0;

  if (enginePath && database.game_count > 0) {
    const summary = await invoke<{
      totalDatabaseGames: number;
      totalAnalyzedGames: number;
      staleGames: number;
    }>("get_advanced_stats_summary", {
      sourceDatabase: database.file,
      statsPath,
      enginePath,
      depth: AUTO_REVIEW_DEPTH,
      startDate: null,
      endDate: null,
      timeControl: "all",
    });

    const missingGames = Math.max(0, summary.totalDatabaseGames - summary.totalAnalyzedGames);
    if (missingGames > 0) {
      const existingKeys = await invoke<{ gameId: number; gameFingerprint: string }[]>(
        "get_reviewed_game_keys",
        {
          sourceDatabase: database.file,
          statsPath,
          enginePath,
          depth: AUTO_REVIEW_DEPTH,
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

      const pendingGames: ReviewGameInput[] = [];
      const totalPages = Math.ceil(database.game_count / AUTO_SCAN_PAGE_SIZE);
      for (let page = 1; page <= totalPages; page++) {
        const result = await query_games(database.file, {
          options: {
            page,
            pageSize: AUTO_SCAN_PAGE_SIZE,
            sort: "id",
            direction: "desc",
            skipCount: false,
          },
        });

        for (const game of result.data) {
          const fingerprint = `${game.id}:${game.fen}:${game.moves}`;
          if (reviewedFingerprints.get(game.id)?.has(fingerprint)) {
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
            // Skip malformed PGN game rows
          }
        }

        if (summary.staleGames === 0 && pendingGames.length >= missingGames) {
          break;
        }
        if (result.data.length < AUTO_SCAN_PAGE_SIZE) {
          break;
        }
      }

      pendingGames.reverse();

      if (pendingGames.length > 0) {
        store.set(accountSyncStateAtom, (prev) => ({
          ...prev,
          running: true,
          stage: "reviewing_games",
          accountKey,
          reviewedDone: 0,
          reviewedTotal: pendingGames.length,
          message: `Analyzing ${pendingGames.length} new ${pendingGames.length === 1 ? "game" : "games"} for ${username}…`,
        }));

        for (let offset = 0; offset < pendingGames.length; offset += AUTO_REVIEW_CHUNK_SIZE) {
          const chunk = pendingGames.slice(offset, offset + AUTO_REVIEW_CHUNK_SIZE);
          const jobId = `auto-sync-${crypto.randomUUID()}`;
          let unlisten: (() => void) | undefined;
          try {
            unlisten = await listen<{
              jobId: string;
              done: number;
              total: number;
            }>("advanced-stats-progress", (ev) => {
              if (ev.payload.jobId === jobId) {
                const done = Math.min(pendingGames.length, offset + ev.payload.done);
                store.set(accountSyncStateAtom, (prev) => ({
                  ...prev,
                  reviewedDone: done,
                  reviewedTotal: pendingGames.length,
                  message: `Analyzing new games for ${username} (${done}/${pendingGames.length})…`,
                }));
              }
            });

            const failedIds = await invoke<number[]>("review_game_batch", {
              jobId,
              enginePath,
              statsPath,
              sourceDatabase: database.file,
              games: chunk,
              depth: AUTO_REVIEW_DEPTH,
            });
            newlyReviewed += Math.max(0, chunk.length - failedIds.length);
          } finally {
            unlisten?.();
          }
        }
      }
    }
  }

  // Immediately compute tactics & insights whenever new games were reviewed OR any reviewed games have pending tactics/insights
  const [tacticsSummary, insightsSummary] = await Promise.all([
    invoke<{ pendingGames: number; totalReviewedGames: number }>("get_tactics_summary", {
      sourceDatabase: database.file,
      statsPath,
      enginePath,
      depth: enginePath ? AUTO_REVIEW_DEPTH : null,
      startDate: null,
      endDate: null,
      timeControl: "all",
    }),
    invoke<{ pendingGames: number; totalReviewedGames: number }>("get_insights_summary", {
      sourceDatabase: database.file,
      statsPath,
      enginePath,
      depth: enginePath ? AUTO_REVIEW_DEPTH : null,
      startDate: null,
      endDate: null,
      timeControl: "all",
      structureFilter: "all",
      sacrificeFilter: "all",
    }),
  ]);

  const needTactics =
    tacticsSummary.totalReviewedGames > 0 &&
    (newlyReviewed > 0 || tacticsSummary.pendingGames > 0);
  const needInsights =
    insightsSummary.totalReviewedGames > 0 &&
    (newlyReviewed > 0 || insightsSummary.pendingGames > 0);

  if (needTactics || needInsights) {
    store.set(accountSyncStateAtom, (prev) => ({
      ...prev,
      running: true,
      stage: "calculating_tactics",
      accountKey,
      message: `Calculating tactics & insights for ${username}…`,
    }));

    if (needTactics) {
      await invoke("compute_tactics_stats", {
        sourceDatabase: database.file,
        statsPath,
        enginePath,
        depth: enginePath ? AUTO_REVIEW_DEPTH : null,
        startDate: null,
        endDate: null,
        timeControl: "all",
      });
    }
    if (needInsights) {
      await invoke("compute_insights_stats", {
        sourceDatabase: database.file,
        statsPath,
        enginePath,
        depth: enginePath ? AUTO_REVIEW_DEPTH : null,
        startDate: null,
        endDate: null,
        timeControl: "all",
        structureFilter: "all",
        sacrificeFilter: "all",
      });
    }
    notifyAdvancedStatsUpdated(database.file);
  } else if (newlyReviewed > 0) {
    notifyAdvancedStatsUpdated(database.file);
  }

  return newlyReviewed;
}

let activeSyncPromise: Promise<void> | null = null;

export async function syncAllAccountsAndAnalyze(options?: {
  forceDownload?: boolean;
  silent?: boolean;
  targetAccountKey?: string;
}): Promise<void> {
  if (activeSyncPromise) {
    await activeSyncPromise;
    // If caller requested a specific manual sync after an ongoing startup sync, run it once the first completes
    if (!options?.forceDownload && !options?.targetAccountKey) {
      return;
    }
  }

  const run = async () => {
    const store = getDefaultStore();
    const sessions = readSessionsFromStore();
    if (sessions.length === 0) return;

    const databasesDir = store.get(storedDatabasesDirAtom) || (await getDatabasesDir());
    let totalNewDownloaded = 0;
    let totalNewReviewed = 0;

    try {
      for (const session of sessions) {
        if (session.chessCom) {
          const username = session.chessCom.username;
          const accountKey = makeAccountKey("chesscom", username);
          if (options?.targetAccountKey && options.targetAccountKey !== accountKey) {
            continue;
          }
          const previousUpdatedAt = session.updatedAt ?? 0;

          store.set(accountSyncStateAtom, (prev) => ({
            ...prev,
            running: true,
            stage: "refreshing_elo",
            accountKey,
            message: `Updating Elo for ${username}…`,
          }));

          const stats = await getChessComAccount(username, { silent: options?.silent });
          let remoteTotal = 0;
          if (stats) {
            for (const stat of Object.values(stats)) {
              if (stat?.record) {
                remoteTotal += stat.record.win + stat.record.loss + stat.record.draw;
              }
            }
            store.set(sessionsAtom, (prev) =>
              prev.map((s) =>
                s.chessCom?.username === username
                  ? {
                      ...s,
                      chessCom: { username, stats },
                      updatedAt: Date.now(),
                    }
                  : s,
              ),
            );
          } else {
            for (const stat of Object.values(session.chessCom.stats)) {
              if (stat?.record) {
                remoteTotal += stat.record.win + stat.record.loss + stat.record.draw;
              }
            }
          }

          const dbFilename = `${username}_chesscom.duckdb`;
          const dbTitle = `${username} Chess.com`;
          let databases = await getDatabases();
          let existingDb = databases.find((d) => d.filename === dbFilename) ?? null;
          const beforeCount = existingDb?.type === "success" ? existingDb.game_count : 0;

          const shouldDownload =
            Boolean(options?.forceDownload) ||
            (!existingDb && remoteTotal > 0) ||
            remoteTotal > beforeCount ||
            (existingDb !== null && Date.now() - previousUpdatedAt > ARCHIVE_RECHECK_INTERVAL_MS);

          if (shouldDownload) {
            store.set(accountSyncStateAtom, (prev) => ({
              ...prev,
              running: true,
              stage: "downloading_games",
              accountKey,
              message: `Checking new games for ${username}…`,
            }));

            const lastGameDate = existingDb ? await getLastGameDate(existingDb) : null;
            await downloadChessCom(username, lastGameDate);
            const pgnPath = await resolve(databasesDir, `${username}_chesscom.pgn`);
            const dbPath = await resolve(databasesDir, dbFilename);
            await convertDownloadedPgn({
              pgnPath,
              dbPath,
              dbTitle,
              timestamp: lastGameDate,
              eventId: `chesscom_${username}`,
            });

            databases = await getDatabases();
            await mutate("databases", databases, { revalidate: false });
            existingDb = databases.find((d) => d.filename === dbFilename) ?? null;
            const afterCount = existingDb?.type === "success" ? existingDb.game_count : 0;
            totalNewDownloaded += Math.max(0, afterCount - beforeCount);
          }

          if (existingDb && existingDb.type === "success") {
            const reviewed = await reviewNewGamesAndComputeTactics({
              database: existingDb,
              accountKey,
              username,
            });
            totalNewReviewed += reviewed;
          }
        }

        if (session.lichess) {
          const username = session.lichess.username;
          const token = session.lichess.accessToken;
          const accountKey = makeAccountKey("lichess", username);
          if (options?.targetAccountKey && options.targetAccountKey !== accountKey) {
            continue;
          }
          const previousUpdatedAt = session.updatedAt ?? 0;

          store.set(accountSyncStateAtom, (prev) => ({
            ...prev,
            running: true,
            stage: "refreshing_elo",
            accountKey,
            message: `Updating Elo for ${username}…`,
          }));

          const account = await getLichessAccount({
            token,
            username,
            silent: options?.silent,
          });
          const activeAccount = account ?? session.lichess.account;
          if (account) {
            store.set(sessionsAtom, (prev) =>
              prev.map((s) =>
                s.lichess?.username === username || s.lichess?.account?.id === account.id
                  ? {
                      ...s,
                      lichess: {
                        account,
                        username,
                        accessToken: token,
                      },
                      updatedAt: Date.now(),
                    }
                  : s,
              ),
            );
          }

          const remoteTotal =
            (activeAccount.perfs?.ultraBullet?.games ?? 0) +
            (activeAccount.perfs?.bullet?.games ?? 0) +
            (activeAccount.perfs?.blitz?.games ?? 0) +
            (activeAccount.perfs?.rapid?.games ?? 0) +
            (activeAccount.perfs?.classical?.games ?? 0) +
            (activeAccount.perfs?.correspondence?.games ?? 0);

          const dbFilename = `${activeAccount.username}_lichess.duckdb`;
          const dbTitle = `${activeAccount.username} Lichess`;
          let databases = await getDatabases();
          let existingDb = databases.find((d) => d.filename === dbFilename) ?? null;
          const beforeCount = existingDb?.type === "success" ? existingDb.game_count : 0;

          const shouldDownload =
            Boolean(options?.forceDownload) ||
            (!existingDb && remoteTotal > 0) ||
            remoteTotal > beforeCount ||
            (existingDb !== null && Date.now() - previousUpdatedAt > ARCHIVE_RECHECK_INTERVAL_MS);

          if (shouldDownload) {
            store.set(accountSyncStateAtom, (prev) => ({
              ...prev,
              running: true,
              stage: "downloading_games",
              accountKey,
              message: `Checking new games for ${activeAccount.username}…`,
            }));

            const lastGameDate = existingDb ? await getLastGameDate(existingDb) : null;
            await downloadLichess(
              activeAccount.username,
              lastGameDate,
              Math.max(0, remoteTotal - beforeCount),
              () => {},
              token,
            );
            const pgnPath = await resolve(databasesDir, `${activeAccount.username}_lichess.pgn`);
            const dbPath = await resolve(databasesDir, dbFilename);
            await convertDownloadedPgn({
              pgnPath,
              dbPath,
              dbTitle,
              timestamp: lastGameDate,
              eventId: `lichess_${activeAccount.username}`,
            });

            databases = await getDatabases();
            await mutate("databases", databases, { revalidate: false });
            existingDb = databases.find((d) => d.filename === dbFilename) ?? null;
            const afterCount = existingDb?.type === "success" ? existingDb.game_count : 0;
            totalNewDownloaded += Math.max(0, afterCount - beforeCount);
          }

          if (existingDb && existingDb.type === "success") {
            const reviewed = await reviewNewGamesAndComputeTactics({
              database: existingDb,
              accountKey,
              username: activeAccount.username,
            });
            totalNewReviewed += reviewed;
          }
        }
      }

      const summaryMsg =
        totalNewDownloaded > 0 || totalNewReviewed > 0
          ? `Synced ${totalNewDownloaded} new ${totalNewDownloaded === 1 ? "game" : "games"}, analyzed ${totalNewReviewed}, tactics ready`
          : "Ratings, games & tactics up to date";

      store.set(accountSyncStateAtom, {
        running: false,
        stage: "done",
        accountKey: null,
        message: summaryMsg,
        reviewedDone: totalNewReviewed,
        reviewedTotal: totalNewReviewed,
        newGamesDownloaded: totalNewDownloaded,
        newGamesReviewed: totalNewReviewed,
        lastSyncedAt: Date.now(),
      });

      info(`Account auto-sync completed: ${summaryMsg}`);

      if (!options?.silent || totalNewDownloaded > 0 || totalNewReviewed > 0) {
        notifications.show({
          title: "Account sync complete",
          message: summaryMsg,
          color: "teal",
          autoClose: 3500,
        });
      }
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e);
      error(`Account sync failed: ${msg}`);
      store.set(accountSyncStateAtom, (prev) => ({
        ...prev,
        running: false,
        stage: "error",
        accountKey: null,
        message: `Sync failed: ${msg}`,
      }));
      if (!options?.silent) {
        notifications.show({
          title: "Account sync failed",
          message: msg,
          color: "red",
        });
      }
    }
  };

  activeSyncPromise = run().finally(() => {
    activeSyncPromise = null;
  });

  await activeSyncPromise;
}

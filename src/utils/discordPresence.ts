import { useLocation } from "@tanstack/react-router";
import { invoke } from "@tauri-apps/api/core";
import { useAtomValue } from "jotai";
import { useEffect, useMemo, useRef } from "react";
import {
  currentTabAtom,
  discordClientIdAtom,
  discordLiveBrowserMatchAtom,
  discordPresenceEnabledAtom,
  discordShowRatingAtom,
  sessionsAtom,
} from "@/state/atoms";
import { accountSyncStateAtom } from "@/utils/accountSync";
import type { Session } from "@/utils/session";
import type { Tab } from "@/utils/tabs";

export type LiveMatchSummary = {
  site: string;
  details: string;
  stateText: string;
  watchUrl: string | null;
  isGameOver: boolean;
};

export type DiscordConnectionStatus = {
  enabled: boolean;
  liveMatchEnabled: boolean;
  connected: boolean;
  usingCustomClientId: boolean;
  bridgePort: number;
  logoUrl: string;
  activeLiveMatch: LiveMatchSummary | null;
  lastError: string | null;
};

export type DiscordActivitySnapshot = {
  modeKey: string;
  details: string;
  stateText: string;
};

function summarizePlayerRating(sessions: Session[]): string | null {
  for (const s of sessions) {
    if (s.chessCom?.stats) {
      const username = s.chessCom.username;
      const rapid = s.chessCom.stats.chess_rapid?.last?.rating;
      const blitz = s.chessCom.stats.chess_blitz?.last?.rating;
      const bullet = s.chessCom.stats.chess_bullet?.last?.rating;
      if (rapid) return `${username} · Rapid ${rapid}`;
      if (blitz) return `${username} · Blitz ${blitz}`;
      if (bullet) return `${username} · Bullet ${bullet}`;
      return username;
    }
    if (s.lichess?.account) {
      const username = s.lichess.account.username;
      const rapid = s.lichess.account.perfs?.rapid?.rating;
      const blitz = s.lichess.account.perfs?.blitz?.rating;
      const bullet = s.lichess.account.perfs?.bullet?.rating;
      if (rapid) return `${username} · Rapid ${rapid}`;
      if (blitz) return `${username} · Blitz ${blitz}`;
      if (bullet) return `${username} · Bullet ${bullet}`;
      return username;
    }
  }
  return null;
}

function cleanTabTitle(tab: Tab | undefined): string {
  if (!tab || !tab.name || tab.name === "Tab.NewTab") {
    return "Analysis Board";
  }
  return tab.name.trim();
}

export function describeDiscordActivity({
  pathname,
  currentTab,
  sessions,
  showRating,
  syncRunning,
  syncMessage,
}: {
  pathname: string;
  currentTab: Tab | undefined;
  sessions: Session[];
  showRating: boolean;
  syncRunning: boolean;
  syncMessage: string;
}): DiscordActivitySnapshot {
  const playerLabel = showRating ? summarizePlayerRating(sessions) : null;

  if (pathname.startsWith("/advanced-stats")) {
    if (syncRunning && syncMessage) {
      return {
        modeKey: "advanced-stats-sync",
        details: "Analyzing Games with Stockfish",
        stateText: syncMessage,
      };
    }
    return {
      modeKey: "advanced-stats",
      details: "Reviewing Advanced Stats",
      stateText: playerLabel ?? "Openings, Tactics & Time Insights",
    };
  }

  if (pathname.startsWith("/learning")) {
    return {
      modeKey: "learning",
      details: "Training in Learning Hub",
      stateText: playerLabel
        ? `${playerLabel} · Opening Courses & Puzzles`
        : "Opening Courses & Custom Puzzles",
    };
  }

  if (pathname.startsWith("/databases")) {
    return {
      modeKey: "databases",
      details: "Exploring Game Databases",
      stateText: playerLabel ?? "Searching Games & Openings",
    };
  }

  if (pathname.startsWith("/accounts")) {
    return {
      modeKey: "accounts",
      details: "Viewing Player Profile",
      stateText: syncRunning && syncMessage ? syncMessage : (playerLabel ?? "Chess Accounts"),
    };
  }

  if (pathname.startsWith("/engines")) {
    return {
      modeKey: "engines",
      details: "Managing Chess Engines",
      stateText: "UCI Engine Configuration",
    };
  }

  if (pathname.startsWith("/files")) {
    return {
      modeKey: "files",
      details: "Studying Repertoires & PGNs",
      stateText: playerLabel ?? "Files & Opening Studies",
    };
  }

  if (pathname.startsWith("/settings")) {
    return {
      modeKey: "settings",
      details: "Customizing En Croissant",
      stateText: "Application Settings",
    };
  }

  // Default route ("/"): Board tabs
  const tabType = currentTab?.type ?? "new";
  if (tabType === "play") {
    const title = cleanTabTitle(currentTab);
    return {
      modeKey: "board-play",
      details: "Playing a Chess Match",
      stateText: title !== "Analysis Board" ? title : (playerLabel ?? "Live Board Match"),
    };
  }

  if (tabType === "puzzles") {
    return {
      modeKey: "board-puzzles",
      details: "Solving Tactical Puzzles",
      stateText: playerLabel ?? "Tactical Puzzle Rush",
    };
  }

  if (tabType === "analysis") {
    const title = cleanTabTitle(currentTab);
    return {
      modeKey: "board-analysis",
      details: "Analyzing Game",
      stateText: title,
    };
  }

  return {
    modeKey: "board-home",
    details: "In Main Menu",
    stateText: playerLabel ?? "Ready to Analyze or Play",
  };
}

export function useDiscordActivityPreview(): DiscordActivitySnapshot {
  const location = useLocation();
  const currentTab = useAtomValue(currentTabAtom);
  const sessions = useAtomValue(sessionsAtom);
  const showRating = useAtomValue(discordShowRatingAtom);
  const syncState = useAtomValue(accountSyncStateAtom);

  return useMemo(
    () =>
      describeDiscordActivity({
        pathname: location.pathname,
        currentTab,
        sessions,
        showRating,
        syncRunning: syncState.running,
        syncMessage: syncState.message,
      }),
    [
      location.pathname,
      currentTab,
      sessions,
      showRating,
      syncState.running,
      syncState.message,
    ],
  );
}

export function useDiscordPresence() {
  const enabled = useAtomValue(discordPresenceEnabledAtom);
  const liveMatchEnabled = useAtomValue(discordLiveBrowserMatchAtom);
  const clientId = useAtomValue(discordClientIdAtom);
  const snapshot = useDiscordActivityPreview();
  const lastModeRef = useRef<string | null>(null);
  const lastEnabledRef = useRef<boolean>(enabled);

  useEffect(() => {
    const modeChanged = lastModeRef.current !== snapshot.modeKey;
    const justEnabled = enabled && !lastEnabledRef.current;
    const resetTimer = modeChanged || justEnabled;
    lastModeRef.current = snapshot.modeKey;
    lastEnabledRef.current = enabled;

    const timer = window.setTimeout(() => {
      void invoke<DiscordConnectionStatus>("update_discord_presence", {
        enabled,
        liveMatchEnabled,
        clientId: clientId.trim() ? clientId.trim() : null,
        details: snapshot.details,
        stateText: snapshot.stateText,
        resetTimer,
      }).catch(() => {
        // Ignore transient IPC errors while Discord is closed
      });
    }, 300);

    return () => window.clearTimeout(timer);
  }, [
    enabled,
    liveMatchEnabled,
    clientId,
    snapshot.modeKey,
    snapshot.details,
    snapshot.stateText,
  ]);
}

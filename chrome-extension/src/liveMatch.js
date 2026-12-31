(() => {
  "use strict";
  if (globalThis.__enCroissantLiveMatch) return;

  const { canonicalGameUrl } = globalThis.EnCroissantExtension || {};

  // Per-match state so time control ("Rapid" vs "Blitz" vs "Bullet") stays locked as the clock ticks down
  const lockedModeByMatch = new Map();
  const activeMatchesSeen = new Set();
  const finishedSentAt = new Map();
  let wasSendingActive = false;
  let lastFingerprint = "";
  let lastHeartbeatAt = 0;

  function inferTimeModeFromClock(clockText) {
    if (!clockText) return null;
    const clean = clockText.trim();
    // Formats: "10:00", "03:00", "1:00:00", "0:45.2"
    const parts = clean.split(":").map((p) => Number.parseFloat(p));
    if (parts.some((n) => Number.isNaN(n))) return null;
    let totalMinutes = 0;
    if (parts.length === 3) {
      totalMinutes = parts[0] * 60 + parts[1] + parts[2] / 60;
    } else if (parts.length === 2) {
      totalMinutes = parts[0] + parts[1] / 60;
    } else {
      return null;
    }
    if (totalMinutes < 3) return "Bullet";
    if (totalMinutes < 10) return "Blitz";
    return "Rapid";
  }

  function formatRatingText(raw) {
    if (!raw) return "";
    const digits = raw.replace(/[^\d]/g, "");
    return digits ? `(${digits})` : "";
  }

  function detectChessComExplicitMode(doc, pathname) {
    if (pathname.includes("/computer")) return "vs Bot";
    if (pathname.includes("/daily")) return "Daily";
    const badge = doc.querySelector(
      "[data-cy='time-control'], .time-selector-field-component, .game-time-control, [class*='time-control']",
    );
    if (badge?.textContent) {
      const t = badge.textContent.toLowerCase();
      if (t.includes("bullet")) return "Bullet";
      if (t.includes("blitz")) return "Blitz";
      if (t.includes("rapid")) return "Rapid";
      if (t.includes("daily")) return "Daily";
    }
    return null;
  }

  function readChessComMatch() {
    const pathname = location.pathname;
    // Never treat analysis, puzzles, lessons, explorer, or home pages as a live match
    if (
      /^\/(?:analysis|puzzles|daily_puzzle|learn|lessons|explorer|classroom|home|variants)(?:\/|$)/i.test(
        pathname,
      )
    ) {
      return null;
    }

    const board = document.querySelector("wc-chess-board, chess-board");
    if (!board) return null;

    const topPlayer = document.querySelector(
      ".board-layout-top, #board-layout-player-top, .player-top",
    );
    if (!topPlayer) return null;

    const nameEl = topPlayer.querySelector(
      "[data-test-element='user-tagline-username'], .cc-user-username-component, .user-username-component",
    );
    const opponentName = nameEl?.textContent?.trim() || "";
    if (!opponentName) return null;

    const ratingEl = topPlayer.querySelector("[class*='cc-user-rating'], .user-tagline-rating");
    const opponentRating = formatRatingText(ratingEl?.textContent?.trim() || "");
    const opponent = opponentRating ? `${opponentName} ${opponentRating}` : opponentName;

    const isBlack = board.classList.contains("flipped");
    const color = isBlack ? "Black" : "White";

    const bottomClock = document.querySelector(".clock-bottom");
    const topClock = document.querySelector(".clock-top");
    const myTimeEl = bottomClock?.querySelector(".clock-time-monospace");
    const oppTimeEl = topClock?.querySelector(".clock-time-monospace");
    const myTime = myTimeEl?.textContent?.trim() || "";
    const oppTime = oppTimeEl?.textContent?.trim() || "";

    const myTurn = Boolean(bottomClock?.classList.contains("clock-player-turn"));
    const oppTurn = Boolean(topClock?.classList.contains("clock-player-turn"));
    const anyClockActive = myTurn || oppTurn;

    const hasLiveControls = Boolean(
      document.querySelector(
        "[aria-label='Resign' i], [aria-label='Abort' i], [data-cy*='resign' i], .resign-button-component",
      ),
    );

    const gameOverModal = document.querySelector(
      ".board-modal-component .game-over-modal-shell-content, .game-over-modal-shell-container, .game-over-modal-content, [data-cy='game-over-modal']",
    );
    const resultTextEl = document.querySelector(
      ".game-controls-component .game-result, #live-game-tab-scroll-container .result-row .game-result",
    );
    const hasTerminalScore =
      resultTextEl &&
      /^(?:1\s*[-–]\s*0|0\s*[-–]\s*1|½\s*[-–]\s*½|1\/2\s*[-–]\s*1\/2)$/.test(
        resultTextEl.textContent.trim(),
      );

    const isBot = pathname.includes("/computer");
    const isGameOver = Boolean(gameOverModal || hasTerminalScore);

    const canonical = canonicalGameUrl ? canonicalGameUrl(location.href) : null;
    const matchKey = canonical || `${pathname}:${opponentName}:${color}`;

    const maxInitialClock =
      inferTimeModeFromClock(myTime) === "Rapid" || inferTimeModeFromClock(oppTime) === "Rapid"
        ? "Rapid"
        : inferTimeModeFromClock(myTime) === "Blitz" || inferTimeModeFromClock(oppTime) === "Blitz"
          ? "Blitz"
          : inferTimeModeFromClock(myTime) || inferTimeModeFromClock(oppTime);

    if (!lockedModeByMatch.has(matchKey)) {
      const detected =
        detectChessComExplicitMode(document, pathname) || maxInitialClock || "Live Match";
      lockedModeByMatch.set(matchKey, detected);
    }
    const mode = lockedModeByMatch.get(matchKey) || "Live Match";

    const isActivelyPlaying =
      !isGameOver && (anyClockActive || hasLiveControls || (isBot && Boolean(opponentName)));

    if (isActivelyPlaying) {
      activeMatchesSeen.add(matchKey);
      return {
        active: true,
        matchKey,
        site: "chess.com",
        mode,
        color,
        opponent,
        myTime: myTime || null,
        isMyTurn: anyClockActive ? myTurn : null,
        isBot,
        isGameOver: false,
        gameResult: null,
        watchUrl: canonical,
        justFinished: false,
      };
    }

    // Only emit a Game Over card if we actually observed this game live while it was in progress
    if (isGameOver && activeMatchesSeen.has(matchKey)) {
      const firstFinish = !finishedSentAt.has(matchKey);
      const now = Date.now();
      if (firstFinish) {
        finishedSentAt.set(matchKey, now);
      }
      const elapsedSinceFinish = now - (finishedSentAt.get(matchKey) || now);
      if (elapsedSinceFinish > 16000) {
        return null;
      }

      let gameResult = "";
      if (gameOverModal) {
        const title =
          gameOverModal
            .querySelector(
              ".header-title-component, .game-over-header-title, .game-over-modal-title-component, h2, h3",
            )
            ?.textContent?.trim() || "";
        const sub =
          gameOverModal
            .querySelector(
              ".header-subrow-component, .game-over-header-subtitle, .game-over-modal-subtitle-component",
            )
            ?.textContent?.trim() || "";
        gameResult = title && sub ? `${title} (${sub})` : title || sub;
      }
      if (!gameResult && hasTerminalScore) {
        gameResult = `Result: ${resultTextEl.textContent.trim()}`;
      }

      return {
        active: true,
        matchKey,
        site: "chess.com",
        mode,
        color,
        opponent,
        myTime: null,
        isMyTurn: null,
        isBot,
        isGameOver: true,
        gameResult: gameResult || "Match Finished",
        watchUrl: canonical,
        justFinished: firstFinish,
      };
    }

    return null;
  }

  function readLichessMatch() {
    const roundApp = document.querySelector(".round__app");
    if (!roundApp) return null;

    const resultEl = roundApp.querySelector(".result");
    const isGameOver = Boolean(
      resultEl &&
        /^(?:1\s*[-–]\s*0|0\s*[-–]\s*1|½\s*[-–]\s*½|1\/2\s*[-–]\s*1\/2)$/.test(
          resultEl.textContent.trim(),
        ),
    );

    const topUser = roundApp.querySelector(".ruser-top .user-link, .ruser-top .name");
    const opponentName = topUser?.textContent?.trim() || "";
    if (!opponentName) return null;

    const ratingEl = roundApp.querySelector(".ruser-top rating");
    const opponentRating = formatRatingText(ratingEl?.textContent?.trim() || "");
    const opponent = opponentRating ? `${opponentName} ${opponentRating}` : opponentName;

    const cgWrap = roundApp.querySelector(".cg-wrap");
    const color = cgWrap?.classList.contains("orientation-black") ? "Black" : "White";

    const bottomClock = roundApp.querySelector(".rclock-bottom");
    const topClock = roundApp.querySelector(".rclock-top");
    const myTime = bottomClock?.querySelector(".time")?.textContent?.trim() || "";
    const myTurn = Boolean(bottomClock?.classList.contains("rclock-turn"));
    const oppTurn = Boolean(topClock?.classList.contains("rclock-turn"));
    const anyClockActive = myTurn || oppTurn;

    const canonical = canonicalGameUrl ? canonicalGameUrl(location.href) : null;
    const matchKey = canonical || `${location.pathname}:${opponentName}`;

    if (!lockedModeByMatch.has(matchKey)) {
      const metaText =
        document.querySelector(".game__meta .setup")?.textContent?.toLowerCase() || "";
      let mode = "Live Match";
      if (metaText.includes("ultrabullet") || metaText.includes("bullet")) mode = "Bullet";
      else if (metaText.includes("blitz")) mode = "Blitz";
      else if (metaText.includes("rapid")) mode = "Rapid";
      else if (metaText.includes("classical")) mode = "Classical";
      else mode = inferTimeModeFromClock(myTime) || "Live Match";
      lockedModeByMatch.set(matchKey, mode);
    }
    const mode = lockedModeByMatch.get(matchKey) || "Live Match";

    if (!isGameOver && anyClockActive) {
      activeMatchesSeen.add(matchKey);
      return {
        active: true,
        matchKey,
        site: "lichess.org",
        mode,
        color,
        opponent,
        myTime: myTime || null,
        isMyTurn: myTurn,
        isBot: opponentName.toLowerCase().includes("stockfish"),
        isGameOver: false,
        gameResult: null,
        watchUrl: canonical,
        justFinished: false,
      };
    }

    if (isGameOver && activeMatchesSeen.has(matchKey)) {
      const firstFinish = !finishedSentAt.has(matchKey);
      const now = Date.now();
      if (firstFinish) finishedSentAt.set(matchKey, now);
      if (now - (finishedSentAt.get(matchKey) || now) > 16000) return null;

      const statusText = roundApp.querySelector(".status")?.textContent?.trim() || "Match Finished";
      return {
        active: true,
        matchKey,
        site: "lichess.org",
        mode,
        color,
        opponent,
        myTime: null,
        isMyTurn: null,
        isBot: false,
        isGameOver: true,
        gameResult: statusText,
        watchUrl: canonical,
        justFinished: firstFinish,
      };
    }

    return null;
  }

  function sendPayload(payload) {
    try {
      chrome.runtime?.sendMessage?.({ type: "LIVE_MATCH_UPDATE", payload }, () => {
        void chrome.runtime?.lastError;
      });
    } catch {
      // Ignore extension context reload
    }
  }

  function tick() {
    if (document.hidden && !wasSendingActive) return;
    const host = location.hostname.replace(/^www\./, "");
    const match =
      host === "chess.com"
        ? readChessComMatch()
        : host === "lichess.org"
          ? readLichessMatch()
          : null;

    if (match) {
      wasSendingActive = true;
      const fp = JSON.stringify(match);
      const now = Date.now();
      // Send immediately on state change or every 6s as a keepalive heartbeat
      if (fp !== lastFingerprint || now - lastHeartbeatAt >= 6000) {
        lastFingerprint = fp;
        lastHeartbeatAt = now;
        sendPayload(match);
      }
    } else if (wasSendingActive) {
      wasSendingActive = false;
      lastFingerprint = "";
      sendPayload({ active: false });
    }
  }

  setInterval(tick, 1200);
  addEventListener("pagehide", () => {
    if (wasSendingActive) {
      wasSendingActive = false;
      sendPayload({ active: false });
    }
  });
  globalThis.__enCroissantLiveMatch = { tick };
  setTimeout(tick, 400);
})();

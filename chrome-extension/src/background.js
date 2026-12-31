const CANDIDATE_PORTS = [42539, 42540, 42541, 42542];
let cachedPort = 42539;
let activeStreamingTabId = null;
let lastLiveState = null;

async function postToBridge(path, body) {
  const ports = [cachedPort, ...CANDIDATE_PORTS.filter((p) => p !== cachedPort)];
  for (const port of ports) {
    try {
      const controller = new AbortController();
      const timeout = setTimeout(() => controller.abort(), 1500);
      const res = await fetch(`http://127.0.0.1:${port}${path}`, {
        method: body ? "POST" : "GET",
        headers: body ? { "Content-Type": "application/json" } : undefined,
        body: body ? JSON.stringify(body) : undefined,
        signal: controller.signal,
      });
      clearTimeout(timeout);
      if (res.ok) {
        cachedPort = port;
        return await res.json().catch(() => ({ ok: true }));
      }
    } catch {
      // Try next port if desktop app is not listening on this one
    }
  }
  return null;
}

chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {
  if (!message || typeof message !== "object") return false;

  if (message.type === "LIVE_MATCH_UPDATE") {
    const tabId = sender.tab?.id ?? null;
    const payload = message.payload;
    if (payload?.active) {
      activeStreamingTabId = tabId;
      lastLiveState = payload;
      postToBridge("/live-match", payload).then((resp) => {
        sendResponse({ ok: Boolean(resp) });
      });
      return true;
    }

    // Only clear if the clearing message comes from the tab that owned the live match (or if no tab owns it)
    if (activeStreamingTabId === null || activeStreamingTabId === tabId) {
      activeStreamingTabId = null;
      lastLiveState = null;
      postToBridge("/live-match", { active: false }).then((resp) => {
        sendResponse({ ok: Boolean(resp) });
      });
      return true;
    }

    sendResponse({ ok: true, ignored: true });
    return false;
  }

  if (message.type === "GET_BRIDGE_STATUS") {
    postToBridge("/health", null).then((health) => {
      sendResponse({
        bridgeConnected: Boolean(health?.ok),
        discordConnected: Boolean(health?.discordConnected),
        liveMatchEnabled: health?.liveMatchEnabled !== false,
        port: cachedPort,
        lastLiveState,
      });
    });
    return true;
  }

  return false;
});

chrome.tabs.onRemoved.addListener((tabId) => {
  if (activeStreamingTabId !== null && tabId === activeStreamingTabId) {
    activeStreamingTabId = null;
    lastLiveState = null;
    void postToBridge("/live-match", { active: false });
  }
});

chrome.tabs.onUpdated.addListener((tabId, changeInfo) => {
  if (
    activeStreamingTabId !== null &&
    tabId === activeStreamingTabId &&
    typeof changeInfo.url === "string" &&
    !changeInfo.url.includes("chess.com") &&
    !changeInfo.url.includes("lichess.org")
  ) {
    activeStreamingTabId = null;
    lastLiveState = null;
    void postToBridge("/live-match", { active: false });
  }
});

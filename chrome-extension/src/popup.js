chrome.runtime.sendMessage({ type: "GET_BRIDGE_STATUS" }, (res) => {
  const appEl = document.getElementById("app-status");
  const discordEl = document.getElementById("discord-status");
  const matchBox = document.getElementById("live-match-box");

  if (!res || !res.bridgeConnected) {
    appEl.textContent = "Not Running";
    appEl.className = "badge warn";
    discordEl.textContent = "Offline";
    discordEl.className = "badge warn";
    return;
  }

  appEl.textContent = "Connected";
  appEl.className = "badge ok";

  if (res.discordConnected) {
    discordEl.textContent = "Active";
    discordEl.className = "badge ok";
  } else {
    discordEl.textContent = "Waiting for Discord";
    discordEl.className = "badge warn";
  }

  if (res.lastLiveState && res.lastLiveState.active) {
    const st = res.lastLiveState;
    matchBox.style.display = "block";
    matchBox.textContent = `Streaming: ${st.site} ${st.mode || ""} vs ${st.opponent || "Opponent"}`;
  }
});

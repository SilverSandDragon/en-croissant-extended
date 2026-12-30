(() => {
  "use strict";
  const key = "__enCroissantExtendedContentScript";
  if (globalThis[key]) return;
  const { getContext, deepLink } = globalThis.EnCroissantExtension;
  const label = "Analyze in En Croissant";
  const buttons = new Map();
  let timer = null;
  let interval = null;
  let observer = null;
  let running = false;

  function removeAll() {
    for (const btn of buttons.values()) {
      btn.remove();
    }
    buttons.clear();
  }

  function createButton(site) {
    const btn = document.createElement("a");
    btn.dataset.enCroissant = "analyze";
    const dot = document.createElement("span");
    dot.className = "ec-analyze__dot";
    dot.setAttribute("aria-hidden", "true");
    const text = document.createElement("span");
    text.className = "ec-analyze__label";
    text.textContent = label;
    btn.append(dot, text);
    btn.title = "Open this game in En Croissant";
    btn.setAttribute("aria-label", label);
    btn.className =
      site === "lichess"
        ? "ec-analyze ec-analyze--lichess button button-metal"
        : "ec-analyze ec-analyze--chess cc-button-component cc-button-secondary";

    const activate = (event) => {
      const current = getContext(document, location.href);
      if (!current || !event.isTrusted) {
        event.preventDefault();
        if (!current) reconcile();
        return;
      }
      const nextHref = deepLink(current.gameUrl);
      if (nextHref) btn.href = nextHref;
      event.stopPropagation();
    };
    btn.addEventListener("click", activate);
    btn.addEventListener("auxclick", activate);
    return btn;
  }

  function reconcile() {
    timer = null;
    const context = getContext(document, location.href);
    if (!context) {
      removeAll();
      return;
    }
    const href = deepLink(context.gameUrl);
    if (!href) {
      removeAll();
      return;
    }

    const activeTargets = new Set(context.targets);
    for (const [target, btn] of buttons.entries()) {
      if (!activeTargets.has(target) || !target.isConnected) {
        btn.remove();
        buttons.delete(target);
      }
    }

    for (const target of context.targets) {
      let btn = buttons.get(target);
      if (!btn) {
        btn = createButton(context.site);
        buttons.set(target, btn);
      }
      if (btn.getAttribute("href") !== href) {
        btn.setAttribute("href", href);
      }
      if (btn.parentElement !== target) {
        target.append(btn);
      }
    }
  }

  function schedule() {
    if (running && timer === null) timer = setTimeout(reconcile, 100);
  }

  function start() {
    if (running) return;
    running = true;
    observer = new MutationObserver((records) => {
      if (
        records.some((record) => {
          for (const btn of buttons.values()) {
            if (btn.contains(record.target)) return false;
          }
          return true;
        })
      ) {
        schedule();
      }
    });
    observer.observe(document.documentElement, {
      childList: true,
      subtree: true,
      characterData: true,
      attributes: true,
      attributeFilter: ["class", "hidden", "aria-hidden", "href", "style"],
    });
    interval = setInterval(() => {
      if (!document.hidden) schedule();
    }, 1000);
    reconcile();
  }

  function stop() {
    running = false;
    observer?.disconnect();
    clearInterval(interval);
    clearTimeout(timer);
    timer = null;
    removeAll();
  }

  addEventListener("popstate", schedule);
  addEventListener("hashchange", schedule);
  addEventListener("pagehide", stop);
  addEventListener("pageshow", start);
  document.addEventListener("visibilitychange", schedule);
  globalThis[key] = { stop };
  start();
})();

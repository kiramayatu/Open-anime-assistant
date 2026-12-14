const invoke = window.__TAURI__?.core?.invoke;
const listen = window.__TAURI__?.event?.listen;

const dotEl = document.getElementById("sub-dot");
const titleEl = document.getElementById("sub-title");
const origEl = document.getElementById("sub-original");
const transEl = document.getElementById("sub-translated");
const btnToggleOrig = document.getElementById("btn-toggle-orig");
const btnCopy = document.getElementById("btn-copy");
const btnResnip = document.getElementById("btn-resnip");
const btnPause = document.getElementById("btn-pause");
const btnClose = document.getElementById("btn-close");

let showOrig = false;
let paused = false;
let lastTranslated = "";
let currentMode = "screen"; // "screen" (Pin & Watch) | "audio" (Live Desktop Audio)

function modePrefix() {
  return currentMode === "audio" ? "🔊 Live Audio" : "📌 Live Subtitles";
}

function syncResnipVisibility() {
  if (btnResnip) {
    btnResnip.style.display = currentMode === "audio" ? "none" : "";
  }
}

function render(p) {
  if (!p) return;
  if (p.mode === "audio" || p.mode === "screen") {
    currentMode = p.mode;
    syncResnipVisibility();
  }
  if (p.status === "listening") {
    paused = false;
    btnPause.textContent = "⏸";
    dotEl.className = "dot live";
    titleEl.textContent = `${modePrefix()} — Listening (${p.targetLang || "English"})`;
    if (p.translatedText && !lastTranslated) {
      transEl.textContent = p.translatedText;
    }
    return;
  }
  if (p.status === "translating") {
    dotEl.className = "dot busy";
    titleEl.textContent = `${modePrefix()} — Translating…`;
    return;
  }
  if (p.status === "paused") {
    paused = true;
    dotEl.className = "dot paused";
    titleEl.textContent = `${modePrefix()} (Paused)`;
    btnPause.textContent = "▶";
    return;
  }
  if (p.status === "error") {
    dotEl.className = "dot paused";
    titleEl.textContent = `${modePrefix()} (Retrying)`;
    transEl.textContent = p.error || "Translation error";
    return;
  }

  paused = false;
  btnPause.textContent = "⏸";
  dotEl.className = "dot live";
  titleEl.textContent = `${modePrefix()} (${p.targetLang || "English"})`;

  const orig = String(p.originalText || "").trim();
  const trans = String(p.translatedText || "").trim();
  if (trans) {
    lastTranslated = trans;
    transEl.textContent = trans;
  }
  origEl.textContent = orig;
  origEl.classList.toggle("hidden", !showOrig || !orig);
}

btnToggleOrig.addEventListener("click", () => {
  showOrig = !showOrig;
  origEl.classList.toggle("hidden", !showOrig || !origEl.textContent.trim());
});

btnCopy.addEventListener("click", async () => {
  if (!lastTranslated) return;
  try {
    await navigator.clipboard.writeText(lastTranslated);
    btnCopy.textContent = "✓";
    setTimeout(() => (btnCopy.textContent = "📋"), 1200);
  } catch (_) {}
});

btnResnip.addEventListener("click", () => {
  invoke?.("start_pin_watch_region").catch(() => {});
});

btnPause.addEventListener("click", async () => {
  paused = !paused;
  if (currentMode === "audio") {
    await invoke?.("set_live_audio_paused", { paused }).catch(() => {});
  } else {
    await invoke?.("set_pin_watch_paused", { paused }).catch(() => {});
  }
  dotEl.className = paused ? "dot paused" : "dot live";
  titleEl.textContent = paused ? `${modePrefix()} (Paused)` : modePrefix();
  btnPause.textContent = paused ? "▶" : "⏸";
});

btnClose.addEventListener("click", () => {
  invoke?.("stop_pin_watch").catch(() => {});
  invoke?.("stop_live_audio_subtitles").catch(() => {});
});

if (listen) {
  listen("desktop:subtitle-updated", (ev) => render(ev.payload));
}

invoke?.("pin_watch_status")
  .then((st) => {
    if (st?.mode) {
      currentMode = st.mode;
      syncResnipVisibility();
    }
    if (st?.lastPayload) render(st.lastPayload);
  })
  .catch(() => {});


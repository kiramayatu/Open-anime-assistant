const invoke = window.__TAURI__?.core?.invoke;
const listen = window.__TAURI__?.event?.listen;

const dotEl = document.getElementById("sub-dot");
const titleEl = document.getElementById("sub-title");
const origEl = document.getElementById("sub-original");
const romEl = document.getElementById("sub-romaji");
const transEl = document.getElementById("sub-translated");
const histEl = document.getElementById("sub-history");
const seriesSel = document.getElementById("sub-series");
const btnToggleOrig = document.getElementById("btn-toggle-orig");
const btnToggleRomaji = document.getElementById("btn-toggle-romaji");
const btnToggleTts = document.getElementById("btn-toggle-tts");
const btnFontDn = document.getElementById("btn-font-dn");
const btnFontUp = document.getElementById("btn-font-up");
const btnHistory = document.getElementById("btn-history");
const btnCopy = document.getElementById("btn-copy");
const btnResnip = document.getElementById("btn-resnip");
const btnPause = document.getElementById("btn-pause");
const btnClose = document.getElementById("btn-close");

let showOrig = false;
let showRomaji = true;
let ttsEnabled = false;
let showHistory = false;
let fontSizePx = 16;
let paused = false;
let lastTranslated = "";
let currentMode = "screen"; // "screen" (Pin & Watch) | "audio" (Live Desktop Audio)
const historyLines = []; // ring buffer up to 30 entries

function modePrefix() {
  return currentMode === "audio" ? "🔊 Live Audio" : "📌 Live Subtitles";
}

function syncResnipVisibility() {
  if (btnResnip) btnResnip.style.display = currentMode === "audio" ? "none" : "";
  if (seriesSel) seriesSel.style.display = currentMode === "audio" ? "none" : "";
}

function renderHistory() {
  if (!histEl) return;
  histEl.classList.toggle("hidden", !showHistory);
  if (!showHistory) return;
  histEl.textContent = "";
  if (!historyLines.length) {
    const empty = document.createElement("div");
    empty.className = "sub-original";
    empty.textContent = "No recent subtitle lines yet.";
    histEl.appendChild(empty);
    return;
  }
  for (let i = historyLines.length - 1; i >= 0; i--) {
    const item = historyLines[i];
    const row = document.createElement("div");
    row.className = "sub-hrow";
    row.title = "Click to copy";
    const span = document.createElement("span");
    span.textContent = item.romaji ? `${item.translated} (${item.romaji})` : item.translated;
    row.appendChild(span);
    row.addEventListener("click", () => {
      navigator.clipboard?.writeText(item.translated).catch(() => {});
    });
    histEl.appendChild(row);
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
  const romaji = String(p.romanization || "").trim();
  const trans = String(p.translatedText || "").trim();
  if (trans) {
    const isNew = trans !== lastTranslated;
    lastTranslated = trans;
    transEl.textContent = trans;
    if (isNew) {
      historyLines.push({ original: orig, romaji, translated: trans });
      if (historyLines.length > 30) historyLines.shift();
      renderHistory();
      if (ttsEnabled && invoke) {
        invoke("pet_speak_reaction", { text: trans.slice(0, 180) }).catch(() => {});
      }
    }
  }
  origEl.textContent = orig;
  origEl.classList.toggle("hidden", !showOrig || !orig);
  if (romEl) {
    romEl.textContent = romaji;
    romEl.classList.toggle("hidden", !showRomaji || !romaji);
  }
}

async function loadSeriesList(selectedId) {
  if (!seriesSel || !invoke) return;
  try {
    const data = await invoke("pin_watch_list_series");
    const items = Array.isArray(data?.series) ? data.series : [];
    seriesSel.textContent = "";
    const noneOpt = document.createElement("option");
    noneOpt.value = "";
    noneOpt.textContent = "Glossary: None";
    seriesSel.appendChild(noneOpt);
    for (const s of items) {
      const opt = document.createElement("option");
      opt.value = s.series_id;
      opt.textContent = `Glossary: ${s.name}`;
      seriesSel.appendChild(opt);
    }
    seriesSel.value = selectedId || "";
  } catch (_) {}
}

seriesSel?.addEventListener("change", () => {
  invoke?.("set_pin_watch_options", { seriesId: seriesSel.value }).catch(() => {});
});

btnToggleOrig.addEventListener("click", () => {
  showOrig = !showOrig;
  btnToggleOrig.classList.toggle("on", showOrig);
  origEl.classList.toggle("hidden", !showOrig || !origEl.textContent.trim());
});

btnToggleRomaji?.addEventListener("click", () => {
  showRomaji = !showRomaji;
  btnToggleRomaji.classList.toggle("on", showRomaji);
  if (romEl) romEl.classList.toggle("hidden", !showRomaji || !romEl.textContent.trim());
  invoke?.("set_pin_watch_options", { includeRomaji: showRomaji }).catch(() => {});
});

btnToggleTts?.addEventListener("click", () => {
  ttsEnabled = !ttsEnabled;
  btnToggleTts.classList.toggle("on", ttsEnabled);
  btnToggleTts.textContent = ttsEnabled ? "🔊" : "🔇";
});

btnFontDn?.addEventListener("click", () => {
  fontSizePx = Math.max(12, fontSizePx - 2);
  transEl.style.fontSize = `${fontSizePx}px`;
});

btnFontUp?.addEventListener("click", () => {
  fontSizePx = Math.min(28, fontSizePx + 2);
  transEl.style.fontSize = `${fontSizePx}px`;
});

btnHistory?.addEventListener("click", () => {
  showHistory = !showHistory;
  btnHistory.classList.toggle("on", showHistory);
  renderHistory();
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
    if (typeof st?.includeRomaji === "boolean") {
      showRomaji = st.includeRomaji;
      btnToggleRomaji?.classList.toggle("on", showRomaji);
    }
    loadSeriesList(st?.seriesId || "");
    if (st?.lastPayload) render(st.lastPayload);
  })
  .catch(() => {});

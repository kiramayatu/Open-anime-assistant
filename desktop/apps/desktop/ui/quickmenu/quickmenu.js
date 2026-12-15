const invoke = window.__TAURI__?.core?.invoke;

const packsEl = document.getElementById("qm-packs");
const lblWatch = document.getElementById("lbl-watch");
const lblAudioSub = document.getElementById("lbl-audio-sub");
const lblStealth = document.getElementById("lbl-stealth");
const lblFocus = document.getElementById("lbl-focus");

let watchActive = false;
let audioSubActive = false;
let stealthActive = false;
let activeFocusId = "";

async function closeMenu() {
  await invoke?.("quickmenu_close").catch(() => {});
}

async function init() {
  if (!invoke) return;
  try {
    const [packs, watchSt, audioSt, stealthSt, timers] = await Promise.all([
      invoke("pet_list_sprite_packs").catch(() => []),
      invoke("pin_watch_status").catch(() => ({ active: false })),
      invoke("live_audio_status").catch(() => ({ active: false })),
      invoke("stealth_status").catch(() => ({ active: false })),
      invoke("timer_list").catch(() => []),
    ]);

    audioSubActive = Boolean(audioSt?.active);
    watchActive = Boolean(watchSt?.active) && watchSt?.mode !== "audio";
    stealthActive = Boolean(stealthSt?.active);
    const focusTmr = Array.isArray(timers) ? timers.find((t) => t.kind === "focus") : null;
    activeFocusId = focusTmr ? focusTmr.id : "";
    if (lblWatch) {
      lblWatch.textContent = watchActive ? "Stop Screen Subtitles" : "Pin & Watch Subtitles";
    }
    if (lblAudioSub) {
      lblAudioSub.textContent = audioSubActive ? "Stop Live Audio Subtitles" : "Live Audio Subtitles";
    }
    if (lblFocus) {
      lblFocus.textContent = activeFocusId ? "Stop Focus Timer" : "Start 25m Focus Timer";
    }
    if (lblStealth) {
      lblStealth.textContent = stealthActive ? "Disarm Stealth Mode" : "Arm Stealth Mode";
    }

    if (packsEl && Array.isArray(packs)) {
      packsEl.innerHTML = "";
      if (packs.length === 0) {
        const empty = document.createElement("div");
        empty.style.cssText = "font-size:11px;opacity:0.6;padding:3px 8px;";
        empty.textContent = "No packs found";
        packsEl.appendChild(empty);
      } else {
        for (const pack of packs.slice(0, 6)) {
          const btn = document.createElement("button");
          btn.className = `qm-item${pack.active ? " active" : ""}`;
          const icon = document.createElement("span");
          icon.textContent = pack.active ? "✓" : "🎭";
          const label = document.createElement("span");
          label.textContent = pack.displayName;
          btn.append(icon, label);
          btn.addEventListener("click", async () => {
            await invoke("pet_apply_sprite_pack", { packId: pack.id }).catch(() => {});
            await closeMenu();
          });
          packsEl.appendChild(btn);
        }
      }
    }
  } catch (_) {}
}

document.querySelectorAll(".qm-item[data-act]").forEach((btn) => {
  btn.addEventListener("click", async () => {
    const act = btn.getAttribute("data-act");
    await closeMenu();
    if (!invoke) return;
    if (act === "bubble") await invoke("bubble_toggle").catch(() => {});
    else if (act === "translate") await invoke("start_region_translate").catch(() => {});
    else if (act === "watch") {
      if (watchActive) await invoke("stop_pin_watch").catch(() => {});
      else await invoke("start_pin_watch_region").catch(() => {});
    } else if (act === "audio-sub") {
      await invoke("toggle_live_audio_subtitles").catch(() => {});
    } else if (act === "clipboard") await invoke("ask_clipboard_now").catch(() => {});
    else if (act === "focus") {
      if (activeFocusId) await invoke("timer_cancel", { id: activeFocusId }).catch(() => {});
      else await invoke("timer_start", { kind: "focus", label: "Focus Session", durationSecs: 25 * 60 }).catch(() => {});
    } else if (act === "ptt") await invoke("ptt_toggle_command").catch(() => {});
    else if (act === "screen") await invoke("trigger_screen_ask_now").catch(() => {});
    else if (act === "walk") await invoke("pet_toggle_walk").catch(() => {});
    else if (act === "studio") await invoke("studio_open").catch(() => {});
    else if (act === "stealth") {
      if (stealthActive) await invoke("stealth_disarm").catch(() => {});
      else await invoke("stealth_arm", { durationMinutes: 30 }).catch(() => {});
    } else if (act === "settings") await invoke("settings_open").catch(() => {});
    else if (act === "quit") await invoke("app_quit").catch(() => {});
  });
});

window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") closeMenu();
});

window.addEventListener("blur", () => {
  closeMenu();
});

init();


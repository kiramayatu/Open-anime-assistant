const invoke = window.__TAURI__?.core?.invoke;

const $ = (id) => document.getElementById(id);

// Tab switching
document.querySelectorAll(".tab").forEach((btn) => {
  btn.addEventListener("click", () => {
    document.querySelectorAll(".tab").forEach((b) => b.classList.remove("active"));
    document.querySelectorAll(".panel").forEach((p) => p.classList.remove("active"));
    btn.classList.add("active");
    $(`tab-${btn.dataset.tab}`).classList.add("active");
  });
});

$("spriteSize").addEventListener("input", () => {
  $("spriteSizeVal").textContent = $("spriteSize").value;
});
$("walkSpeed").addEventListener("input", () => {
  $("walkSpeedVal").textContent = $("walkSpeed").value;
});
$("opacity").addEventListener("input", () => {
  $("opacityVal").textContent = $("opacity").value;
});

let activeSpritePackId = "default-chibi";
let spritePackPersonas = {};
let backendCharacterConfigs = [];
const PROCEDURAL_PACK_IDS = new Set(["default-chibi", "pink-chibi", "neko-chibi"]);

function populate(cfg, apiKey) {
  $("serverUrl").value = cfg.connection.serverUrl;
  $("apiKey").value = apiKey || "";
  $("acceptSelfSignedTls").checked = cfg.connection.acceptSelfSignedTls;
  $("autoStartBackend").checked = cfg.connection.autoStartBackend;

  $("avatarMode").value = cfg.companion.avatarMode;
  activeSpritePackId = cfg.companion.spritePack || "default-chibi";
  spritePackPersonas = { ...(cfg.companion.spritePackPersonas || {}) };
  $("spritePack").value = PROCEDURAL_PACK_IDS.has(activeSpritePackId)
    ? activeSpritePackId
    : "default-chibi";
  $("monitorIndex").value =
    cfg.companion.monitorIndex === null || cfg.companion.monitorIndex === undefined
      ? ""
      : String(cfg.companion.monitorIndex);
  $("walkEnabled").checked = cfg.companion.walkEnabled;
  if ($("windowPerchEnabled")) $("windowPerchEnabled").checked = cfg.companion.windowPerchEnabled !== false;
  $("pauseOnHover").checked = cfg.companion.pauseOnHover;
  $("startVisible").checked = cfg.companion.startVisible;
  $("voiceReactions").checked = cfg.companion.voiceReactions !== false;
  if ($("headpatEnabled")) $("headpatEnabled").checked = cfg.companion.headpatEnabled !== false;
  if ($("musicNotesEnabled")) $("musicNotesEnabled").checked = cfg.companion.musicNotesEnabled !== false;
  if ($("breakReminderMinutes")) $("breakReminderMinutes").value = cfg.companion.breakReminderMinutes ?? 0;
  $("walkSpeed").value = cfg.companion.walkSpeed;
  $("walkSpeedVal").textContent = cfg.companion.walkSpeed;
  const sizePx = Math.round(192 * Math.max(0.6, Math.min(2.2, cfg.companion.scale ?? 1.0)));
  $("spriteSize").value = sizePx;
  $("spriteSizeVal").textContent = sizePx;
  const opPct = Math.round((cfg.companion.opacity ?? 1) * 100);
  $("opacity").value = opPct;
  $("opacityVal").textContent = opPct;
  $("afkSleepSecs").value = cfg.companion.afkSleepSecs ?? 60;

  $("bubbleTheme").value = cfg.bubble.theme;
  $("bubbleFontSize").value = cfg.bubble.fontSize;
  $("autoOpenOnReminder").checked = cfg.bubble.autoOpenOnReminder;
  if ($("persistHistory")) $("persistHistory").checked = cfg.bubble.persistHistory !== false;
  $("autoDismissSecs").value = cfg.bubble.autoDismissSecs;

  $("cronEnabled").checked = cfg.screenRead.cronEnabled;
  $("proactiveComment").checked = cfg.screenRead.proactiveComment ?? false;
  $("intervalMinutes").value = cfg.screenRead.intervalMinutes;
  $("cacheFrames").value = cfg.screenRead.cacheFrames ?? 3;
  $("includeRunningApps").checked = cfg.screenRead.includeRunningApps !== false;
  $("includeNowPlaying").checked = cfg.screenRead.includeNowPlaying !== false;
  $("cronExpression").value = cfg.screenRead.cronExpression;
  $("skipIfUnchanged").checked = cfg.screenRead.skipIfUnchanged;
  $("windowTitleOnly").checked = cfg.screenRead.windowTitleOnly;
  $("maxResolution").value = cfg.screenRead.maxResolution;
  if ($("translateTargetLang")) $("translateTargetLang").value = cfg.screenRead.translateTargetLang || "English";
  if ($("translateReadAloud")) $("translateReadAloud").checked = cfg.screenRead.translateReadAloud ?? false;

  $("stealthEnabled").checked = cfg.stealth.enabled;
  $("stealthDuration").value = cfg.stealth.durationMinutes;
  $("meetingAutoHide").checked = cfg.stealth.meetingAutoHide;
  if ($("fullscreenAutoStealth")) $("fullscreenAutoStealth").checked = cfg.stealth.fullscreenAutoStealth !== false;
  if ($("autoHideOverlayOnDnd")) $("autoHideOverlayOnDnd").checked = Boolean(cfg.stealth.autoHideOverlayOnDnd);
  if ($("dndAppKeywords")) {
    $("dndAppKeywords").value = Array.isArray(cfg.stealth.dndAppKeywords)
      ? cfg.stealth.dndAppKeywords.join(", ")
      : "";
  }

  $("hkToggleBubble").value = cfg.hotkeys.toggleBubble;
  $("hkCaptureScreen").value = cfg.hotkeys.captureScreen;
  if ($("hkTranslateRegion")) $("hkTranslateRegion").value = cfg.hotkeys.translateRegion || "Alt+T";
  if ($("hkAskClipboard")) $("hkAskClipboard").value = cfg.hotkeys.askClipboard || "Alt+C";
  $("hkPushToTalk").value = cfg.hotkeys.pushToTalk;
  if ($("hkPushToTalkMode")) $("hkPushToTalkMode").value = cfg.hotkeys.pushToTalkMode || "toggle";
  $("hkBossKey").value = cfg.hotkeys.bossKey;
  $("launchAtLogin").checked = cfg.hotkeys.launchAtLogin;

  const mood = cfg.mood || {};
  if ($("moodEnabled")) $("moodEnabled").checked = mood.enabled !== false;
  if ($("moodLaunchGreeting")) $("moodLaunchGreeting").checked = mood.launchGreeting !== false;
  if ($("moodPreset")) $("moodPreset").value = mood.preset || "cheerful";
  if ($("moodCustomMorning")) $("moodCustomMorning").value = mood.customMorning || "";
  if ($("moodCustomAfternoon")) $("moodCustomAfternoon").value = mood.customAfternoon || "";
  if ($("moodCustomEvening")) $("moodCustomEvening").value = mood.customEvening || "";
  if ($("moodCustomNight")) $("moodCustomNight").value = mood.customNight || "";
  if ($("moodCustomHeadpat")) {
    $("moodCustomHeadpat").value = Array.isArray(mood.customHeadpatLines)
      ? mood.customHeadpatLines.join("\n")
      : "";
  }
  if ($("moodCustomFocusDone")) $("moodCustomFocusDone").value = mood.customFocusDoneLine || "";
  if ($("moodCustomAlarm")) $("moodCustomAlarm").value = mood.customAlarmLine || "";

  cachedAlarms = Array.isArray(cfg.alarms) ? cfg.alarms : [];
  cachedFirstRunCompleted = Boolean(cfg.firstRunCompleted);

  const voice = cfg.voice || {};
  if ($("voiceHandsFreeEnabled")) $("voiceHandsFreeEnabled").checked = Boolean(voice.handsFreeEnabled);
  if ($("voiceWakeWords")) {
    $("voiceWakeWords").value = Array.isArray(voice.wakeWords) ? voice.wakeWords.join(", ") : "";
  }
  const vt = Number(voice.vadThreshold ?? 0.025);
  if ($("voiceVadThreshold")) $("voiceVadThreshold").value = String(vt);
  if ($("vadThreshVal")) $("vadThreshVal").textContent = vt.toFixed(3);
  if ($("voiceSilenceMs")) $("voiceSilenceMs").value = String(voice.silenceMs ?? 1200);
}

let cachedAlarms = [];
let cachedFirstRunCompleted = false;
let cachedSpritePacks = [];

function collect() {
  const headpatLines = ($("moodCustomHeadpat")?.value || "")
    .split(/\r?\n/)
    .map((s) => s.trim())
    .filter(Boolean);
  return {
    connection: {
      serverUrl: $("serverUrl").value.trim(),
      autoStartBackend: $("autoStartBackend").checked,
      acceptSelfSignedTls: $("acceptSelfSignedTls").checked,
    },
    companion: {
      avatarMode: $("avatarMode").value,
      spritePack: PROCEDURAL_PACK_IDS.has(activeSpritePackId)
        ? ($("spritePack").value || "default-chibi")
        : activeSpritePackId,
      scale: Number($("spriteSize").value) / 192,
      opacity: Number($("opacity").value) / 100,
      walkEnabled: $("walkEnabled").checked,
      windowPerchEnabled: $("windowPerchEnabled") ? $("windowPerchEnabled").checked : true,
      walkSpeed: Number($("walkSpeed").value),
      pauseOnHover: $("pauseOnHover").checked,
      startVisible: $("startVisible").checked,
      voiceReactions: $("voiceReactions").checked,
      headpatEnabled: $("headpatEnabled") ? $("headpatEnabled").checked : true,
      musicNotesEnabled: $("musicNotesEnabled") ? $("musicNotesEnabled").checked : true,
      breakReminderMinutes: $("breakReminderMinutes") ? Math.max(0, Math.min(240, Number($("breakReminderMinutes").value) || 0)) : 0,
      afkSleepSecs: Math.max(0, Number($("afkSleepSecs").value) || 0),
      monitorIndex: $("monitorIndex").value === "" ? null : Number($("monitorIndex").value),
      spritePackPersonas: { ...spritePackPersonas },
    },
    bubble: {
      theme: $("bubbleTheme").value,
      fontSize: Number($("bubbleFontSize").value) || 13,
      autoOpenOnReminder: $("autoOpenOnReminder").checked,
      persistHistory: $("persistHistory") ? $("persistHistory").checked : true,
      autoDismissSecs: Number($("autoDismissSecs").value) || 0,
    },
    screenRead: {
      cronEnabled: $("cronEnabled").checked,
      proactiveComment: $("proactiveComment").checked,
      intervalMinutes: Math.max(1, Number($("intervalMinutes").value) || 5),
      cacheFrames: Math.min(5, Math.max(1, Number($("cacheFrames").value) || 3)),
      includeRunningApps: $("includeRunningApps").checked,
      includeNowPlaying: $("includeNowPlaying").checked,
      cronExpression: $("cronExpression").value.trim(),
      skipIfUnchanged: $("skipIfUnchanged").checked,
      maxResolution: Number($("maxResolution").value) || 1280,
      windowTitleOnly: $("windowTitleOnly").checked,
      translateTargetLang: ($("translateTargetLang")?.value || "English").trim() || "English",
      translateReadAloud: $("translateReadAloud") ? $("translateReadAloud").checked : false,
    },
    stealth: {
      enabled: $("stealthEnabled").checked,
      durationMinutes: Number($("stealthDuration").value) || 0,
      meetingAutoHide: $("meetingAutoHide").checked,
      fullscreenAutoStealth: $("fullscreenAutoStealth") ? $("fullscreenAutoStealth").checked : true,
      autoHideOverlayOnDnd: $("autoHideOverlayOnDnd") ? $("autoHideOverlayOnDnd").checked : false,
      dndAppKeywords: ($("dndAppKeywords")?.value || "")
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean)
        .slice(0, 32),
    },
    hotkeys: {
      toggleBubble: $("hkToggleBubble").value.trim(),
      captureScreen: $("hkCaptureScreen").value.trim(),
      translateRegion: ($("hkTranslateRegion")?.value || "Alt+T").trim() || "Alt+T",
      askClipboard: ($("hkAskClipboard")?.value || "Alt+C").trim() || "Alt+C",
      pushToTalk: $("hkPushToTalk").value.trim(),
      pushToTalkMode: $("hkPushToTalkMode")?.value || "toggle",
      bossKey: $("hkBossKey").value.trim(),
      launchAtLogin: $("launchAtLogin").checked,
    },
    mood: {
      enabled: $("moodEnabled") ? $("moodEnabled").checked : true,
      preset: $("moodPreset")?.value || "cheerful",
      launchGreeting: $("moodLaunchGreeting") ? $("moodLaunchGreeting").checked : true,
      customMorning: ($("moodCustomMorning")?.value || "").trim(),
      customAfternoon: ($("moodCustomAfternoon")?.value || "").trim(),
      customEvening: ($("moodCustomEvening")?.value || "").trim(),
      customNight: ($("moodCustomNight")?.value || "").trim(),
      customHeadpatLines: headpatLines,
      customFocusDoneLine: ($("moodCustomFocusDone")?.value || "").trim(),
      customAlarmLine: ($("moodCustomAlarm")?.value || "").trim(),
    },
    voice: {
      handsFreeEnabled: $("voiceHandsFreeEnabled") ? $("voiceHandsFreeEnabled").checked : false,
      wakeWords: ($("voiceWakeWords")?.value || "")
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean),
      vadThreshold: Number($("voiceVadThreshold")?.value) || 0.025,
      silenceMs: Math.max(400, Math.min(4000, Number($("voiceSilenceMs")?.value) || 1200)),
    },
    alarms: cachedAlarms,
    firstRunCompleted: cachedFirstRunCompleted,
  };
}

$("btn-test-conn").addEventListener("click", async () => {
  const status = $("test-status");
  status.className = "status-text";
  status.textContent = "Testing…";
  try {
    const res = await invoke("settings_test_connection", {
      serverUrl: $("serverUrl").value.trim(),
      apiKey: $("apiKey").value.trim(),
      acceptSelfSignedTls: $("acceptSelfSignedTls").checked,
    });
    status.className = `status-text ${res.ok ? "ok" : "err"}`;
    status.textContent = res.message;
  } catch (e) {
    status.className = "status-text err";
    status.textContent = String(e);
  }
});

$("btn-save").addEventListener("click", async () => {
  const status = $("save-status");
  status.className = "status-text";
  status.textContent = "Saving…";
  try {
    const saved = await invoke("settings_save", { settings: collect() });
    await invoke("api_key_set", { apiKey: $("apiKey").value.trim() });
    populate(saved, $("apiKey").value.trim());
    status.className = "status-text ok";
    status.textContent = "Settings saved!";
  } catch (e) {
    status.className = "status-text err";
    status.textContent = `Save failed: ${e}`;
  }
});

let lastHyprlandRule = "";

function renderStealthStatus(st) {
  if (!st) return;
  lastHyprlandRule = st.hyprlandRule || "";
  const el = $("stealth-live-status");
  if (!el) return;
  if (st.active) {
    const mins = st.remainingSecs != null ? ` (${Math.max(1, Math.ceil(st.remainingSecs / 60))}m left)` : " (manual)";
    el.className = "status-text ok";
    el.textContent = `Armed${mins} • ${st.platformMode}`;
  } else {
    el.className = "status-text";
    el.textContent = `Inactive • ${st.platformMode}`;
  }
}

$("btn-stealth-arm").addEventListener("click", async () => {
  const mins = Number($("stealthDuration").value) || 0;
  const st = await invoke?.("stealth_arm", { durationMinutes: mins });
  $("stealthEnabled").checked = true;
  renderStealthStatus(st);
});

$("btn-stealth-disarm").addEventListener("click", async () => {
  const st = await invoke?.("stealth_disarm");
  $("stealthEnabled").checked = false;
  renderStealthStatus(st);
});

$("btn-copy-hyprland").addEventListener("click", async () => {
  if (!lastHyprlandRule) return;
  try {
    await navigator.clipboard.writeText(lastHyprlandRule);
    $("stealth-live-status").textContent = "Copied Hyprland rule to clipboard!";
  } catch (_) {
    $("stealth-live-status").textContent = lastHyprlandRule;
  }
});

const SPRITE_SLOTS = [
  { key: "idle", title: "Idle", icon: "✨", desc: "Standing, blinking & breathing", clearLabel: "Reset" },
  { key: "walk", title: "Walk", icon: "🚶", desc: "Roaming left & right along desktop", clearLabel: "Clear" },
  { key: "sit", title: "Sit & Watch", icon: "👀", desc: "Sits & stares curiously while you browse or game", clearLabel: "Clear" },
  { key: "talk", title: "Speaking / Talking", icon: "💬", desc: "Mouth opens while speaking replies or reactions", clearLabel: "Clear" },
  { key: "sleep", title: "Sleep (AFK)", icon: "💤", desc: "Auto-triggers when away from keyboard", clearLabel: "Clear" },
  { key: "drag", title: "Being Grabbed", icon: "✋", desc: "Dangling while held or dragged", clearLabel: "Clear" },
  { key: "fall", title: "Drop / Fall", icon: "🪂", desc: "Falling through mid-air after release", clearLabel: "Clear" },
];

function renderSpriteInventory(inv) {
  const grid = $("sprite-grid");
  if (!grid) return;
  let activeCount = 0;
  grid.innerHTML = "";

  for (const slot of SPRITE_SLOTS) {
    const info = inv?.[slot.key] || { active: false, fileName: "", sizeKb: 0, dataUrl: "" };
    if (info.active) activeCount += 1;

    const card = document.createElement("div");
    card.className = `sprite-card${info.active ? " active" : ""}`;

    const thumb = document.createElement("div");
    thumb.className = "sprite-thumb";
    if (info.active && info.dataUrl) {
      const img = document.createElement("img");
      img.src = info.dataUrl;
      img.alt = slot.title;
      thumb.appendChild(img);
    } else {
      const sp = document.createElement("span");
      sp.className = "empty-icon";
      sp.textContent = slot.icon;
      thumb.appendChild(sp);
    }

    const body = document.createElement("div");
    body.className = "sprite-info";

    const titleRow = document.createElement("div");
    titleRow.className = "sprite-title-row";
    const titleEl = document.createElement("span");
    titleEl.className = "sprite-title";
    titleEl.textContent = slot.title;
    const badge = document.createElement("span");
    badge.className = `sprite-badge ${info.active ? "on" : "off"}`;
    badge.textContent = info.active ? "Active" : "Default";
    titleRow.append(titleEl, badge);

    const desc = document.createElement("div");
    desc.className = "sprite-desc";
    desc.textContent = slot.desc;

    const meta = document.createElement("div");
    meta.className = "sprite-meta";
    meta.title = info.active ? `${info.fileName} (${info.sizeKb} KB)` : "Using built-in default";
    meta.textContent = info.active
      ? `${info.fileName} · ${info.sizeKb} KB`
      : "No custom file loaded";

    const actions = document.createElement("div");
    actions.className = "sprite-actions";

    const hiddenInput = document.createElement("input");
    hiddenInput.type = "file";
    hiddenInput.accept = "image/png,image/webp,image/gif";
    hiddenInput.style.display = "none";

    const chooseBtn = document.createElement("button");
    chooseBtn.type = "button";
    chooseBtn.className = "sprite-btn primary";
    chooseBtn.textContent = info.active ? "Change…" : "Choose…";
    chooseBtn.addEventListener("click", () => hiddenInput.click());

    const clearBtn = document.createElement("button");
    clearBtn.type = "button";
    clearBtn.className = "sprite-btn";
    clearBtn.textContent = slot.clearLabel;
    clearBtn.disabled = !info.active;
    clearBtn.addEventListener("click", async () => {
      await invoke?.("pet_save_custom_sprite", { slot: slot.key, dataUrl: "", fileName: "" });
      const fresh = await invoke?.("pet_sprite_inventory");
      renderSpriteInventory(fresh);
    });

    hiddenInput.addEventListener("change", (e) => {
      const file = e.target.files?.[0];
      if (!file) return;
      const reader = new FileReader();
      reader.onload = async () => {
        try {
          await invoke?.("pet_save_custom_sprite", {
            slot: slot.key,
            dataUrl: String(reader.result || ""),
            fileName: file.name,
          });
          const fresh = await invoke?.("pet_sprite_inventory");
          renderSpriteInventory(fresh);
        } catch (err) {
          meta.textContent = String(err);
        }
      };
      reader.readAsDataURL(file);
      hiddenInput.value = "";
    });

    actions.append(chooseBtn, clearBtn, hiddenInput);
    body.append(titleRow, desc, meta, actions);
    card.append(thumb, body);
    grid.appendChild(card);
  }

  const pill = $("anim-summary-pill");
  if (pill) pill.textContent = `${activeCount} / ${SPRITE_SLOTS.length} active`;
}

function renderSpritePacks(packs) {
  const grid = $("sprite-pack-grid");
  const statusEl = $("pack-status");
  if (!grid) return;
  grid.innerHTML = "";

  if (!Array.isArray(packs) || packs.length === 0) {
    grid.innerHTML = '<div class="hint">No sprite packs found yet. Click "Import Folder…" to add a folder of animated sprites.</div>';
    return;
  }

  for (const pack of packs) {
    const card = document.createElement("div");
    card.className = `pack-card${pack.active ? " active" : ""}`;

    const thumb = document.createElement("div");
    thumb.className = "pack-thumb";
    if (pack.previewDataUrl) {
      const img = document.createElement("img");
      img.src = pack.previewDataUrl;
      img.alt = pack.displayName;
      thumb.appendChild(img);
    } else {
      thumb.textContent = "✨";
    }

    const info = document.createElement("div");
    info.className = "pack-info";

    const name = document.createElement("div");
    name.className = "pack-name";
    name.title = pack.path || pack.displayName;
    name.textContent = pack.displayName;

    const meta = document.createElement("div");
    meta.className = "pack-meta";
    meta.textContent = `${pack.poseCount} / 7 poses · ${pack.source}`;

    // Optional persona / voice linking dropdown
    const personaSelect = document.createElement("select");
    personaSelect.className = "pack-persona-select";
    personaSelect.title = "Optionally switch backend persona & voice when applying this sprite pack";
    const noneOpt = document.createElement("option");
    noneOpt.value = "";
    noneOpt.textContent = "Persona: Visuals Only";
    personaSelect.appendChild(noneOpt);
    const seen = new Set([""]);
    for (const c of backendCharacterConfigs) {
      const fname = typeof c === "string" ? c : (c.filename || c.file || c.name || "");
      const label = typeof c === "string" ? c : (c.name || fname);
      if (!fname || seen.has(fname)) continue;
      seen.add(fname);
      const opt = document.createElement("option");
      opt.value = fname;
      opt.textContent = `Persona: ${label}`;
      personaSelect.appendChild(opt);
    }
    const curLinked = pack.linkedPersona || spritePackPersonas[pack.id] || "";
    if (curLinked && !seen.has(curLinked)) {
      const opt = document.createElement("option");
      opt.value = curLinked;
      opt.textContent = `Persona: ${curLinked}`;
      personaSelect.appendChild(opt);
    }
    personaSelect.value = curLinked;
    personaSelect.addEventListener("change", async () => {
      const val = personaSelect.value;
      if (val) spritePackPersonas[pack.id] = val;
      else delete spritePackPersonas[pack.id];
      try {
        await invoke?.("pet_set_sprite_pack_persona", { packId: pack.id, confFile: val });
        if (statusEl) {
          statusEl.textContent = val
            ? `Linked "${pack.displayName}" → ${val}`
            : `Unlinked persona for "${pack.displayName}"`;
        }
      } catch (err) {
        if (statusEl) statusEl.textContent = `Could not save persona link: ${err}`;
      }
    });

    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = pack.active ? "sprite-btn" : "sprite-btn primary";
    btn.textContent = pack.active ? "Active ✓" : "Apply Pack";
    btn.addEventListener("click", async () => {
      if (!invoke) return;
      btn.disabled = true;
      btn.textContent = "Applying…";
      if (statusEl) statusEl.textContent = `Applying ${pack.displayName}…`;
      try {
        const res = await invoke("pet_apply_sprite_pack", { packId: pack.id });
        activeSpritePackId = res.packId || pack.id;
        const [freshPacks, freshInv] = await Promise.all([
          invoke("pet_list_sprite_packs"),
          invoke("pet_sprite_inventory"),
        ]);
        renderSpritePacks(freshPacks);
        renderSpriteInventory(freshInv);
        if (statusEl) {
          const personaNote = res.linkedPersona ? ` + persona (${res.linkedPersona})` : "";
          statusEl.textContent = `Switched to ${res.displayName} (${res.appliedPoses} poses${personaNote}).`;
        }
      } catch (err) {
        if (statusEl) statusEl.textContent = `Failed to apply pack: ${err}`;
        btn.disabled = false;
        btn.textContent = "Apply Pack";
      }
    });

    const btnRow = document.createElement("div");
    btnRow.style.cssText = "display:flex;gap:5px;flex-wrap:wrap;";
    btnRow.appendChild(btn);

    const renameBtn = document.createElement("button");
    renameBtn.type = "button";
    renameBtn.className = "sprite-btn";
    renameBtn.title = "Rename character preset";
    renameBtn.textContent = "✏️";
    renameBtn.addEventListener("click", async () => {
      if (!invoke) return;
      const entered = window.prompt("Rename character preset:", pack.displayName || pack.id);
      if (entered == null) return;
      const trimmed = entered.trim();
      if (!trimmed || trimmed === pack.displayName) return;
      renameBtn.disabled = true;
      try {
        const res = await invoke("pet_rename_sprite_pack", {
          packId: pack.id,
          newName: trimmed,
        });
        const freshPacks = await invoke("pet_list_sprite_packs");
        cachedSpritePacks = Array.isArray(freshPacks) ? freshPacks : [];
        renderSpritePacks(cachedSpritePacks);
        if (statusEl) {
          statusEl.textContent = `Renamed preset to "${res.displayName || trimmed}".`;
        }
      } catch (err) {
        if (statusEl) statusEl.textContent = `Rename failed: ${err}`;
      } finally {
        renameBtn.disabled = false;
      }
    });
    btnRow.appendChild(renameBtn);

    const zipBtn = document.createElement("button");
    zipBtn.type = "button";
    zipBtn.className = "sprite-btn";
    zipBtn.title = "Export sprite pack as a shareable .zip";
    zipBtn.textContent = "📦 ZIP";
    zipBtn.addEventListener("click", async () => {
      if (!invoke) return;
      zipBtn.disabled = true;
      try {
        const res = await invoke("pet_export_sprite_pack_zip", { packId: pack.id });
        const bin = atob(res.base64);
        const bytes = new Uint8Array(bin.length);
        for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
        const blob = new Blob([bytes], { type: "application/zip" });
        const url = URL.createObjectURL(blob);
        const a = document.createElement("a");
        a.href = url;
        a.download = res.fileName || `${pack.id}.zip`;
        a.click();
        setTimeout(() => URL.revokeObjectURL(url), 4000);
        if (statusEl) statusEl.textContent = `Exported ${a.download} (${Math.round((res.byteLen || 0) / 1024)} KB).`;
      } catch (err) {
        if (statusEl) statusEl.textContent = `Export failed: ${err}`;
      } finally {
        zipBtn.disabled = false;
      }
    });
    btnRow.appendChild(zipBtn);

    if (pack.source === "imported") {
      const delBtn = document.createElement("button");
      delBtn.type = "button";
      delBtn.className = "sprite-btn";
      delBtn.title = "Delete imported sprite pack";
      delBtn.textContent = "🗑";
      delBtn.addEventListener("click", async () => {
        if (!invoke) return;
        try {
          await invoke("pet_delete_sprite_pack", { packId: pack.id });
          const freshPacks = await invoke("pet_list_sprite_packs");
          cachedSpritePacks = Array.isArray(freshPacks) ? freshPacks : [];
          renderSpritePacks(cachedSpritePacks);
          if (statusEl) statusEl.textContent = `Deleted custom pack "${pack.displayName}".`;
        } catch (err) {
          if (statusEl) statusEl.textContent = `Delete failed: ${err}`;
        }
      });
      btnRow.appendChild(delBtn);
    }

    info.append(name, meta, personaSelect, btnRow);
    card.append(thumb, info);
    grid.appendChild(card);
  }
}

$("btn-refresh-packs")?.addEventListener("click", async () => {
  if (!invoke) return;
  const packs = await invoke("pet_list_sprite_packs").catch(() => []);
  cachedSpritePacks = Array.isArray(packs) ? packs : [];
  renderSpritePacks(cachedSpritePacks);
});

$("btn-new-pack")?.addEventListener("click", async () => {
  if (!invoke) return;
  const statusEl = $("pack-status");
  const entered = window.prompt("New character preset name (e.g. Hana Casual):", "");
  if (entered == null) return;
  const trimmed = entered.trim();
  if (!trimmed) {
    if (statusEl) statusEl.textContent = "Character preset name cannot be empty.";
    return;
  }
  const btn = $("btn-new-pack");
  if (btn) btn.disabled = true;
  if (statusEl) statusEl.textContent = `Creating character preset "${trimmed}"…`;
  try {
    const res = await invoke("pet_create_sprite_pack", {
      name: trimmed,
      copyCurrent: false,
    });
    activeSpritePackId = res.packId || activeSpritePackId;
    const [freshPacks, freshInv] = await Promise.all([
      invoke("pet_list_sprite_packs"),
      invoke("pet_sprite_inventory"),
    ]);
    cachedSpritePacks = Array.isArray(freshPacks) ? freshPacks : [];
    renderSpritePacks(cachedSpritePacks);
    renderSpriteInventory(freshInv);
    if (statusEl) {
      statusEl.textContent = `Created & selected "${res.displayName || trimmed}". Assign poses below using Change….`;
    }
  } catch (err) {
    if (statusEl) statusEl.textContent = `Create failed: ${err}`;
  } finally {
    if (btn) btn.disabled = false;
  }
});

$("btn-import-pack")?.addEventListener("click", () => {
  $("import-pack-input")?.click();
});

$("import-pack-input")?.addEventListener("change", async (e) => {
  const fileList = Array.from(e.target.files || []);
  e.target.value = "";
  if (!fileList.length || !invoke) return;
  const statusEl = $("pack-status");
  if (statusEl) statusEl.textContent = "Reading sprite folder…";

  const firstRel = fileList[0].webkitRelativePath || "";
  const folderName = firstRel.split("/")[0] || "custom_pack";
  const slotMap = {};

  const readAsDataUrl = (file) =>
    new Promise((resolve, reject) => {
      const r = new FileReader();
      r.onload = () => resolve(String(r.result || ""));
      r.onerror = reject;
      r.readAsDataURL(file);
    });

  // Prefer *_animated.webp > *_animated.gif > *.webp > *.png
  const scoreFile = (name) => {
    const low = name.toLowerCase();
    if (low.endsWith("_animated.webp")) return 5;
    if (low.endsWith("_animated.gif")) return 4;
    if (low.endsWith(".webp")) return 3;
    if (low.endsWith(".gif")) return 2;
    if (low.endsWith(".png")) return 1;
    return 0;
  };

  const bestPerSlot = {};
  for (const file of fileList) {
    const low = file.name.toLowerCase();
    const sc = scoreFile(low);
    if (sc === 0) continue;
    for (const s of SPRITE_SLOTS) {
      if (low.startsWith(s.key + "_") || low.startsWith(s.key + ".")) {
        if (!bestPerSlot[s.key] || sc > bestPerSlot[s.key].sc) {
          bestPerSlot[s.key] = { file, sc };
        }
      }
    }
  }

  for (const [slotKey, entry] of Object.entries(bestPerSlot)) {
    try {
      slotMap[slotKey] = await readAsDataUrl(entry.file);
    } catch (_) {}
  }

  try {
    const res = await invoke("pet_import_sprite_pack", { packName: folderName, files: slotMap });
    activeSpritePackId = res.packId || activeSpritePackId;
    const [freshPacks, freshInv] = await Promise.all([
      invoke("pet_list_sprite_packs"),
      invoke("pet_sprite_inventory"),
    ]);
    renderSpritePacks(freshPacks);
    renderSpriteInventory(freshInv);
    if (statusEl) {
      statusEl.textContent = `Imported & applied "${res.displayName}" (${res.appliedPoses} poses).`;
    }
  } catch (err) {
    if (statusEl) statusEl.textContent = `Import failed: ${err}`;
  }
});

$("btn-test-translate")?.addEventListener("click", async () => {
  if (!invoke) return;
  try {
    await invoke("start_region_translate");
  } catch (err) {
    const el = $("screen-cache-status");
    if (el) el.textContent = `Region translator error: ${err}`;
  }
});

$("btn-live-audio-sub")?.addEventListener("click", async () => {
  if (!invoke) return;
  const el = $("screen-cache-status");
  try {
    const on = await invoke("toggle_live_audio_subtitles");
    if (el) el.textContent = on ? "🔊 Live Desktop Audio Subtitles ON." : "🔇 Live Desktop Audio Subtitles stopped.";
  } catch (err) {
    if (el) el.textContent = `Live audio error: ${err}`;
  }
});

let latestUpdateInfo = null;
let updateDownloaded = false;
$("btn-check-updates")?.addEventListener("click", async () => {
  if (!invoke) return;
  const stEl = $("update-status");
  const dlBtn = $("btn-download-update");
  updateDownloaded = false;
  if (stEl) stEl.textContent = "Checking GitHub Releases…";
  try {
    const info = await invoke("check_for_updates");
    latestUpdateInfo = info;
    const verLine = $("update-version-line");
    if (verLine) {
      verLine.textContent = `Installed: v${info.currentVersion} · Latest: v${info.latestVersion || info.currentVersion}`;
    }
    if (info.updateAvailable && (info.assetUrl || info.releaseUrl)) {
      if (dlBtn) {
        dlBtn.style.display = "inline-flex";
        dlBtn.textContent = info.assetUrl && info.checksumsUrl
          ? `Download Verified Update (${info.assetName})`
          : "Open Release Page";
      }
      if (stEl) stEl.textContent = `Update available: ${info.releaseName || "v" + info.latestVersion}`;
    } else {
      if (dlBtn) dlBtn.style.display = "none";
      if (stEl) stEl.textContent = "You are on the latest version ✓";
    }
  } catch (err) {
    if (stEl) stEl.textContent = `Update check failed: ${err}`;
  }
});

$("btn-download-update")?.addEventListener("click", async () => {
  if (!latestUpdateInfo || !invoke) return;
  const stEl = $("update-status");
  const dlBtn = $("btn-download-update");
  if (updateDownloaded) {
    await invoke("open_downloads_folder").catch(() => {});
    return;
  }
  if (latestUpdateInfo.assetUrl && latestUpdateInfo.checksumsUrl) {
    if (dlBtn) dlBtn.disabled = true;
    if (stEl) stEl.textContent = `Downloading & verifying SHA-256 for ${latestUpdateInfo.assetName}…`;
    try {
      const res = await invoke("download_and_verify_update", {
        assetUrl: latestUpdateInfo.assetUrl,
        assetName: latestUpdateInfo.assetName,
        checksumsUrl: latestUpdateInfo.checksumsUrl,
      });
      updateDownloaded = true;
      if (stEl) stEl.textContent = `✓ SHA-256 verified! Saved to ${res.savedPath}`;
      if (dlBtn) dlBtn.textContent = "Open Downloads Folder";
    } catch (err) {
      if (stEl) stEl.textContent = `Verified download failed: ${err}`;
    } finally {
      if (dlBtn) dlBtn.disabled = false;
    }
    return;
  }
  if (latestUpdateInfo.releaseUrl) {
    await invoke("open_external_url", { url: latestUpdateInfo.releaseUrl }).catch(() => {});
  }
});

function renderScreenCacheStatus(snap) {
  const el = $("screen-cache-status");
  if (!el || !snap) return;
  const count = Array.isArray(snap.frames) ? snap.frames.length : 0;
  const kb = Math.round((snap.totalBytes || 0) / 1024);
  const apps = Array.isArray(snap.runningApps) && snap.runningApps.length
    ? ` • ${snap.runningApps.length} apps`
    : "";
  const media = snap.nowPlaying?.title
    ? ` • ♪ ${snap.nowPlaying.title}${snap.nowPlaying.artist ? " — " + snap.nowPlaying.artist : ""}`
    : "";
  el.textContent = count > 0
    ? `RAM cache: ${count} frame(s) (~${kb} KB, 0 B on disk)${apps}${media}`
    : `RAM cache empty (0 B on disk)${apps}${media}`;
}

$("btn-test-proactive")?.addEventListener("click", async () => {
  if (!invoke) return;
  const el = $("screen-cache-status");
  if (el) el.textContent = "Triggering proactive speak…";
  try {
    const msg = await invoke("proactive_trigger_now");
    if (el) el.textContent = msg;
  } catch (err) {
    if (el) el.textContent = `Proactive trigger failed: ${err}`;
  }
});

$("btn-clear-screen-cache")?.addEventListener("click", async () => {
  if (!invoke) return;
  const cleared = await invoke("screen_cache_clear");
  const snap = await invoke("screen_cache_get").catch(() => null);
  renderScreenCacheStatus(snap);
  const el = $("screen-cache-status");
  if (el && cleared > 0) {
    el.textContent = `Cleared ${cleared} cached frame(s) from RAM.`;
  }
});

$("btn-open-studio").addEventListener("click", () => {
  invoke?.("studio_open");
});

// ---------------------------------------------------------------------------
// Timers, Alarm Clock, Mood Stats & First-Run Setup Wizard
// ---------------------------------------------------------------------------
function renderMoodStats(ms) {
  if (!ms) return;
  if ($("mood-stat-label")) $("mood-stat-label").textContent = ms.moodLabel || "Happy 😊";
  if ($("mood-stat-score")) $("mood-stat-score").textContent = `${ms.moodScore ?? 72} / 100`;
  if ($("mood-stat-pats")) $("mood-stat-pats").textContent = String(ms.headpatsToday ?? 0);
  if ($("mood-stat-focus")) $("mood-stat-focus").textContent = `${ms.focusMinutesToday ?? 0}m · ${ms.tasksDoneToday ?? 0}✓`;
}

$("voiceVadThreshold")?.addEventListener("input", () => {
  if ($("vadThreshVal")) $("vadThreshVal").textContent = Number($("voiceVadThreshold").value).toFixed(3);
});

async function previewAlarmChime(style) {
  if (style === "custom" && invoke) {
    try {
      const loaded = await invoke("alarm_load_custom_sound");
      if (loaded?.dataUrl) {
        const audio = new Audio(loaded.dataUrl);
        audio.volume = 0.85;
        await audio.play();
        setTimeout(() => audio.pause(), 5000);
        return;
      }
    } catch (_) {}
  }
  try {
    const AudioCtx = window.AudioContext || window.webkitAudioContext;
    if (!AudioCtx) return;
    const ctx = new AudioCtx();
    const presets = {
      music_box: { type: "sine", notes: [523.25, 659.25, 783.99, 1046.5], step: 0.16, dur: 0.42 },
      morning_bell: { type: "triangle", notes: [659.25, 880.0, 1174.66, 880.0, 1318.5], step: 0.14, dur: 0.36 },
      soft_chime: { type: "sine", notes: [440.0, 554.37, 659.25], step: 0.24, dur: 0.65 },
      retro_8bit: { type: "square", notes: [523.25, 659.25, 783.99, 659.25, 1046.5], step: 0.10, dur: 0.14 },
    };
    const p = presets[style] || presets.music_box;
    let t = ctx.currentTime + 0.04;
    for (const freq of p.notes) {
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      osc.type = p.type;
      osc.frequency.setValueAtTime(freq, t);
      const peak = p.type === "square" ? 0.06 : 0.14;
      gain.gain.setValueAtTime(0.0001, t);
      gain.gain.exponentialRampToValueAtTime(peak, t + 0.025);
      gain.gain.exponentialRampToValueAtTime(0.0001, t + p.dur);
      osc.connect(gain);
      gain.connect(ctx.destination);
      osc.start(t);
      osc.stop(t + p.dur + 0.04);
      t += p.step;
    }
    setTimeout(() => ctx.close().catch(() => {}), 2200);
  } catch (_) {}
}

$("btn-alarm-preview")?.addEventListener("click", () => {
  previewAlarmChime($("alarmChimeStyleInput")?.value || "music_box");
});

$("btn-alarm-upload")?.addEventListener("click", () => {
  $("customAlarmAudioInput")?.click();
});

$("customAlarmAudioInput")?.addEventListener("change", (e) => {
  const file = e.target.files?.[0];
  e.target.value = "";
  if (!file || !invoke) return;
  const reader = new FileReader();
  reader.onload = async () => {
    try {
      const res = await invoke("alarm_save_custom_sound", {
        dataUrl: String(reader.result || ""),
        fileName: file.name,
      });
      if ($("alarmChimeStyleInput")) $("alarmChimeStyleInput").value = "custom";
      if ($("custom-alarm-status")) $("custom-alarm-status").textContent = `Custom ringtone saved: ${res.fileName} ✓`;
    } catch (err) {
      if ($("custom-alarm-status")) $("custom-alarm-status").textContent = `Upload failed: ${err}`;
    }
  };
  reader.readAsDataURL(file);
});

function renderTodos(items) {
  const listEl = $("todo-list");
  if (!listEl) return;
  listEl.innerHTML = "";
  if (!Array.isArray(items) || items.length === 0) {
    listEl.innerHTML = '<div class="hint">No tasks yet. Add one above or use <code>/todo add</code> in Bubble Chat.</div>';
    return;
  }
  for (const item of items) {
    const row = document.createElement("div");
    row.className = "alarm-item";

    const cb = document.createElement("input");
    cb.type = "checkbox";
    cb.checked = Boolean(item.done);
    cb.addEventListener("change", async () => {
      const updated = await invoke?.("todo_toggle", { id: item.id }).catch(() => null);
      if (updated) renderTodos(updated);
      const ms = await invoke?.("mood_get_state").catch(() => null);
      if (ms) renderMoodStats(ms);
    });

    const txt = document.createElement("div");
    txt.className = "alarm-meta";
    txt.textContent = item.text;
    if (item.done) {
      txt.style.textDecoration = "line-through";
      txt.style.opacity = "0.55";
    }

    const del = document.createElement("button");
    del.type = "button";
    del.className = "sprite-btn";
    del.textContent = "✕";
    del.addEventListener("click", async () => {
      const updated = await invoke?.("todo_delete", { id: item.id }).catch(() => null);
      if (updated) renderTodos(updated);
    });

    row.append(cb, txt, del);
    listEl.appendChild(row);
  }
}

$("btn-todo-add")?.addEventListener("click", async () => {
  const inp = $("todoNewInput");
  const text = (inp?.value || "").trim();
  if (!text || !invoke) return;
  const updated = await invoke("todo_add", { text }).catch(() => null);
  if (updated) {
    renderTodos(updated);
    inp.value = "";
  }
});

$("todoNewInput")?.addEventListener("keydown", (e) => {
  if (e.key === "Enter") {
    e.preventDefault();
    $("btn-todo-add")?.click();
  }
});

$("btn-todo-clear")?.addEventListener("click", async () => {
  if (!invoke) return;
  const updated = await invoke("todo_clear_done").catch(() => null);
  if (updated) renderTodos(updated);
});

$("btn-export-backup")?.addEventListener("click", async () => {
  if (!invoke) return;
  try {
    const jsonStr = await invoke("settings_export_backup");
    const blob = new Blob([jsonStr], { type: "application/json" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = `open-anime-assistant-backup-${new Date().toISOString().slice(0, 10)}.json`;
    a.click();
    setTimeout(() => URL.revokeObjectURL(url), 4000);
    if ($("backup-status")) $("backup-status").textContent = "Backup exported (API key excluded) ✓";
  } catch (err) {
    if ($("backup-status")) $("backup-status").textContent = `Export failed: ${err}`;
  }
});

$("btn-import-backup")?.addEventListener("click", () => {
  $("import-backup-input")?.click();
});

$("import-backup-input")?.addEventListener("change", (e) => {
  const file = e.target.files?.[0];
  e.target.value = "";
  if (!file || !invoke) return;
  const reader = new FileReader();
  reader.onload = async () => {
    try {
      const saved = await invoke("settings_import_backup", { jsonStr: String(reader.result || "") });
      const key = await invoke("api_key_get").catch(() => "");
      const todos = await invoke("todo_list").catch(() => []);
      populate(saved, key);
      renderAlarms(saved.alarms || []);
      renderTodos(todos);
      if ($("backup-status")) $("backup-status").textContent = "Settings & To-Do backup restored ✓";
    } catch (err) {
      if ($("backup-status")) $("backup-status").textContent = `Import failed: ${err}`;
    }
  };
  reader.readAsText(file);
});

function renderAlarms(alarms) {
  cachedAlarms = Array.isArray(alarms) ? alarms : [];
  const listEl = $("alarm-list");
  if (!listEl) return;
  listEl.innerHTML = "";
  if (cachedAlarms.length === 0) {
    listEl.innerHTML = '<div class="hint">No alarms set yet. Add a time above or type <code>/alarm 07:30 Wake up</code> in Bubble Chat.</div>';
    return;
  }
  for (const alm of cachedAlarms) {
    const row = document.createElement("div");
    row.className = "alarm-item";

    const time = document.createElement("div");
    time.className = "alarm-time";
    time.textContent = `${String(alm.hour).padStart(2, "0")}:${String(alm.minute).padStart(2, "0")}`;

    const meta = document.createElement("div");
    meta.className = "alarm-meta";
    const lbl = document.createElement("div");
    lbl.style.fontWeight = "600";
    lbl.textContent = alm.label || "Alarm";
    const sub = document.createElement("div");
    sub.className = "hint";
    sub.textContent = `${alm.repeat || "daily"} · ${alm.playChime !== false ? "Chime" : "Silent"}${alm.speakWakeup !== false ? " + Voice" : ""}`;
    meta.append(lbl, sub);

    const toggle = document.createElement("input");
    toggle.type = "checkbox";
    toggle.checked = Boolean(alm.enabled);
    toggle.title = "Enable / Disable alarm";
    toggle.addEventListener("change", async () => {
      const updated = await invoke?.("alarm_upsert", { alarm: { ...alm, enabled: toggle.checked } }).catch(() => null);
      if (updated) renderAlarms(updated);
    });

    const delBtn = document.createElement("button");
    delBtn.type = "button";
    delBtn.className = "sprite-btn";
    delBtn.textContent = "Delete";
    delBtn.addEventListener("click", async () => {
      const updated = await invoke?.("alarm_delete", { id: alm.id }).catch(() => null);
      if (updated) renderAlarms(updated);
    });

    row.append(time, meta, toggle, delBtn);
    listEl.appendChild(row);
  }
}

$("btn-focus-25")?.addEventListener("click", async () => {
  await invoke?.("timer_start", { kind: "focus", label: "25m Focus Session", durationSecs: 25 * 60 }).catch(() => {});
  if ($("timer-live-status")) $("timer-live-status").textContent = "Started 25m Focus timer ✓";
});
$("btn-focus-50")?.addEventListener("click", async () => {
  await invoke?.("timer_start", { kind: "focus", label: "50m Deep Focus", durationSecs: 50 * 60 }).catch(() => {});
  if ($("timer-live-status")) $("timer-live-status").textContent = "Started 50m Focus timer ✓";
});
$("btn-timer-stop")?.addEventListener("click", async () => {
  await invoke?.("timer_cancel", { id: null }).catch(() => {});
  if ($("timer-live-status")) $("timer-live-status").textContent = "Active timers cleared.";
});

$("btn-alarm-add")?.addEventListener("click", async () => {
  if (!invoke) return;
  const val = ($("alarmTimeInput")?.value || "07:30").split(":");
  const hour = Math.min(23, Math.max(0, parseInt(val[0] || "7", 10) || 0));
  const minute = Math.min(59, Math.max(0, parseInt(val[1] || "30", 10) || 0));
  const label = ($("alarmLabelInput")?.value || "").trim() || "Alarm";
  const repeat = $("alarmRepeatInput")?.value || "daily";
  const playChime = $("alarmChimeInput") ? $("alarmChimeInput").checked : true;
  const chimeStyle = $("alarmChimeStyleInput")?.value || "music_box";
  const speakWakeup = $("alarmVoiceInput") ? $("alarmVoiceInput").checked : true;
  try {
    const updated = await invoke("alarm_upsert", {
      alarm: {
        id: "",
        label,
        hour,
        minute,
        repeat,
        enabled: true,
        playChime,
        chimeStyle,
        speakWakeup,
        lastFiredDate: null,
      },
    });
    renderAlarms(updated);
    if ($("alarmLabelInput")) $("alarmLabelInput").value = "";
  } catch (err) {
    if ($("timer-live-status")) $("timer-live-status").textContent = `Alarm error: ${err}`;
  }
});

// 3-Step First-Run Setup Wizard
let wizStep = 1;
function showWizardStep(step) {
  wizStep = Math.max(1, Math.min(3, step));
  const titles = {
    1: "Step 1 of 3 — Connect to your backend server",
    2: "Step 2 of 3 — Choose your starter sprite pack",
    3: "Step 3 of 3 — Mood preset & quick hotkeys",
  };
  if ($("wizard-step-sub")) $("wizard-step-sub").textContent = titles[wizStep];
  for (let i = 1; i <= 3; i++) {
    $(`wiz-step-${i}`)?.classList.toggle("hidden", i !== wizStep);
  }
  if ($("btn-wiz-back")) $("btn-wiz-back").style.visibility = wizStep > 1 ? "visible" : "hidden";
  if ($("btn-wiz-next")) $("btn-wiz-next").textContent = wizStep === 3 ? "Finish Setup ✓" : "Next →";
}

function openWizard() {
  if ($("wizServerUrl")) $("wizServerUrl").value = $("serverUrl")?.value || "http://127.0.0.1:12393";
  if ($("wizApiKey")) $("wizApiKey").value = $("apiKey")?.value || "";
  if ($("wizMoodPreset")) $("wizMoodPreset").value = $("moodPreset")?.value || "cheerful";

  const grid = $("wiz-pack-grid");
  if (grid) {
    grid.innerHTML = "";
    for (const pack of cachedSpritePacks) {
      const card = document.createElement("div");
      card.className = `pack-card${pack.active ? " active" : ""}`;
      const thumb = document.createElement("div");
      thumb.className = "pack-thumb";
      if (pack.previewDataUrl) {
        const img = document.createElement("img");
        img.src = pack.previewDataUrl;
        img.alt = pack.displayName;
        thumb.appendChild(img);
      } else {
        thumb.textContent = "✨";
      }
      const info = document.createElement("div");
      info.className = "pack-info";
      const nm = document.createElement("div");
      nm.className = "pack-name";
      nm.textContent = pack.displayName;
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = pack.active ? "sprite-btn" : "sprite-btn primary";
      btn.textContent = pack.active ? "Selected ✓" : "Choose";
      btn.addEventListener("click", async () => {
        btn.disabled = true;
        btn.textContent = "Applying…";
        try {
          await invoke?.("pet_apply_sprite_pack", { packId: pack.id });
          cachedSpritePacks = await invoke?.("pet_list_sprite_packs").catch(() => cachedSpritePacks);
          renderSpritePacks(cachedSpritePacks);
          openWizard();
          showWizardStep(2);
        } catch (_) {
          btn.disabled = false;
          btn.textContent = "Choose";
        }
      });
      info.append(nm, btn);
      card.append(thumb, info);
      grid.appendChild(card);
    }
  }
  $("wizard-backdrop")?.classList.remove("hidden");
  showWizardStep(1);
}

async function finishWizard() {
  if ($("wizServerUrl")?.value?.trim()) $("serverUrl").value = $("wizServerUrl").value.trim();
  if ($("wizApiKey")) $("apiKey").value = $("wizApiKey").value;
  if ($("wizMoodPreset") && $("moodPreset")) $("moodPreset").value = $("wizMoodPreset").value;
  cachedFirstRunCompleted = true;
  $("wizard-backdrop")?.classList.add("hidden");
  try {
    await invoke?.("api_key_set", { apiKey: $("apiKey").value.trim() });
    await invoke?.("settings_save", { settings: collect() });
    await invoke?.("wizard_complete");
  } catch (_) {}
}

$("btn-rerun-wizard")?.addEventListener("click", () => openWizard());
$("btn-wizard-skip")?.addEventListener("click", () => finishWizard());
$("btn-wiz-back")?.addEventListener("click", () => showWizardStep(wizStep - 1));
$("btn-wiz-next")?.addEventListener("click", () => {
  if (wizStep < 3) showWizardStep(wizStep + 1);
  else finishWizard();
});
$("btn-wiz-test")?.addEventListener("click", async () => {
  const st = $("wiz-test-status");
  if (st) st.textContent = "Testing…";
  try {
    const res = await invoke("settings_test_connection", {
      serverUrl: ($("wizServerUrl")?.value || "http://127.0.0.1:12393").trim(),
      apiKey: ($("wizApiKey")?.value || "").trim(),
      acceptSelfSignedTls: $("acceptSelfSignedTls")?.checked || false,
    });
    if (st) st.textContent = res.ok ? `Connected (${res.latencyMs} ms) ✓` : res.message;
  } catch (err) {
    if (st) st.textContent = String(err);
  }
});

async function init() {
  if (!invoke) return;
  const [cfg, key, st, inv, packs, mons, cacheSnap, charRes, moodSt, todos, customAudio] = await Promise.all([
    invoke("settings_get"),
    invoke("api_key_get"),
    invoke("stealth_status"),
    invoke("pet_sprite_inventory"),
    invoke("pet_list_sprite_packs").catch(() => []),
    invoke("os_list_monitors").catch(() => []),
    invoke("screen_cache_get").catch(() => null),
    invoke("backend_list_character_configs").catch(() => null),
    invoke("mood_get_state").catch(() => null),
    invoke("todo_list").catch(() => []),
    invoke("alarm_load_custom_sound").catch(() => null),
  ]);
  backendCharacterConfigs = Array.isArray(charRes?.configs) ? charRes.configs : [];
  cachedSpritePacks = Array.isArray(packs) ? packs : [];
  const sel = $("monitorIndex");
  if (sel && Array.isArray(mons)) {
    sel.innerHTML = '<option value="">Auto (Drag Between Monitors)</option>';
    for (const m of mons) {
      const opt = document.createElement("option");
      opt.value = String(m.index);
      opt.textContent = m.name;
      sel.appendChild(opt);
    }
  }
  populate(cfg, key);
  renderStealthStatus(st);
  renderSpritePacks(packs);
  renderSpriteInventory(inv);
  renderScreenCacheStatus(cacheSnap);
  renderMoodStats(moodSt);
  renderAlarms(cfg.alarms || []);
  renderTodos(todos);
  if (customAudio?.fileName && $("custom-alarm-status")) {
    $("custom-alarm-status").textContent = `Custom ringtone loaded: ${customAudio.fileName}`;
  }
  const verLine = $("update-version-line");
  if (verLine) {
    invoke("get_app_version")
      .then((v) => {
        verLine.textContent = `Installed: v${v}`;
      })
      .catch(() => {});
  }
  if (!cfg.firstRunCompleted) {
    openWizard();
  }
  loadDesktopCustomCommands();
}

// ---------------------------------------------------------------------------
// Cross-Platform Custom Voice & App Commands (synced with backend + local check)
// ---------------------------------------------------------------------------
async function cmdBackendFetch(path, method = "GET", body = undefined) {
  const base = ($("serverUrl")?.value || "http://127.0.0.1:12393").trim().replace(/\/+$/, "");
  const key = ($("apiKey")?.value || "").trim();
  const headers = {};
  if (key) headers.Authorization = `Bearer ${key}`;
  if (body !== undefined) headers["Content-Type"] = "application/json";
  const resp = await fetch(`${base}${path}`, {
    method,
    headers,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  });
  let data = null;
  try {
    data = await resp.json();
  } catch (_) {}
  if (!resp.ok) {
    throw new Error(data?.detail || `HTTP ${resp.status}`);
  }
  return data;
}

function syncCmdActionFields() {
  const t = $("cmdActionType")?.value || "launch_app";
  if ($("cmd-app-fields")) $("cmd-app-fields").style.display = t === "launch_app" ? "block" : "none";
  if ($("cmd-url-field")) $("cmd-url-field").style.display = t === "open_url" ? "block" : "none";
  if ($("cmd-media-field")) $("cmd-media-field").style.display = t === "media_control" ? "block" : "none";
  if ($("cmd-slash-field")) $("cmd-slash-field").style.display = t === "assistant_action" ? "block" : "none";
}

$("cmdActionType")?.addEventListener("change", syncCmdActionFields);
$("btn-cmd-toggle-new")?.addEventListener("click", () => {
  const box = $("cmd-new-box");
  if (box) box.style.display = box.style.display === "none" ? "block" : "none";
});
$("btn-cmd-refresh")?.addEventListener("click", () => loadDesktopCustomCommands());

$("btn-cmd-create")?.addEventListener("click", async () => {
  const statusEl = $("cmd-status");
  const triggers = ($("cmdTriggers")?.value || "")
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean);
  const action_type = $("cmdActionType")?.value || "launch_app";
  const hasQuery = triggers.some((t) => t.toLowerCase().includes("{query}"));
  const payload = {
    name: ($("cmdName")?.value || "").trim(),
    triggers,
    match_mode: hasQuery ? "prefix" : "contains",
    action_type,
    reply_text: ($("cmdReplyText")?.value || "").trim(),
    target: {
      windows: action_type === "launch_app" ? ($("cmdWinTarget")?.value || "").trim() : "",
      linux: action_type === "launch_app" ? ($("cmdLinTarget")?.value || "").trim() : "",
      url: action_type === "open_url" ? ($("cmdUrlTarget")?.value || "").trim() : "",
      media_action: action_type === "media_control" ? $("cmdMediaTarget")?.value || "play_pause" : "",
      slash_command: action_type === "assistant_action" ? ($("cmdSlashTarget")?.value || "").trim() : "",
    },
  };
  try {
    await cmdBackendFetch("/api/commands", "POST", payload);
    if ($("cmdName")) $("cmdName").value = "";
    if ($("cmdTriggers")) $("cmdTriggers").value = "";
    if ($("cmdWinTarget")) $("cmdWinTarget").value = "";
    if ($("cmdLinTarget")) $("cmdLinTarget").value = "";
    if ($("cmdUrlTarget")) $("cmdUrlTarget").value = "";
    if ($("cmdSlashTarget")) $("cmdSlashTarget").value = "";
    if ($("cmdReplyText")) $("cmdReplyText").value = "";
    if ($("cmd-new-box")) $("cmd-new-box").style.display = "none";
    if (statusEl) statusEl.textContent = "✓ Saved voice command!";
    loadDesktopCustomCommands();
  } catch (err) {
    if (statusEl) statusEl.textContent = `Save failed: ${err.message || err}`;
  }
});

async function loadDesktopCustomCommands() {
  const listEl = $("cmd-list");
  const statusEl = $("cmd-status");
  if (!listEl) return;
  try {
    const res = await cmdBackendFetch("/api/commands", "GET");
    const cmds = Array.isArray(res?.commands) ? res.commands : [];
    listEl.textContent = "";
    for (const cmd of cmds) {
      let localInstalled = cmd.availability?.installed !== false;
      let localPath = cmd.availability?.resolved_path || "";
      if (invoke && cmd.action_type === "launch_app") {
        try {
          const chk = await invoke("command_check_installed", { target: cmd.target || {} });
          localInstalled = Boolean(chk?.installed);
          localPath = chk?.resolvedPath || "";
        } catch (_) {}
      }

      const card = document.createElement("div");
      card.className = "update-card";
      card.style.cssText = "display:flex;justify-content:space-between;align-items:center;gap:12px;flex-wrap:wrap;";

      const info = document.createElement("div");
      const title = document.createElement("div");
      title.style.cssText = "font-weight:700;font-size:13.5px;";
      title.textContent = `${cmd.name} [${cmd.action_type}] `;
      if (cmd.action_type === "launch_app") {
        const badge = document.createElement("span");
        badge.style.cssText = localInstalled
          ? "font-size:11px;padding:2px 7px;border-radius:999px;background:rgba(34,197,94,0.2);color:#86efac;"
          : "font-size:11px;padding:2px 7px;border-radius:999px;background:rgba(245,158,11,0.22);color:#fde68a;";
        badge.textContent = localInstalled ? "Installed ✓" : "Not Found ⚠";
        if (localPath) badge.title = localPath;
        title.appendChild(badge);
      }

      const trigs = document.createElement("div");
      trigs.className = "hint";
      trigs.textContent = `Triggers: ${(cmd.triggers || []).map((t) => `"${t}"`).join(", ")}`;

      info.append(title, trigs);

      const btns = document.createElement("div");
      btns.className = "actions-inline";

      const tog = document.createElement("button");
      tog.type = "button";
      tog.className = cmd.enabled ? "primary-btn" : "secondary-btn";
      tog.textContent = cmd.enabled ? "Enabled" : "Off";
      tog.addEventListener("click", async () => {
        try {
          await cmdBackendFetch(`/api/commands/${encodeURIComponent(cmd.id)}`, "PUT", {
            enabled: !cmd.enabled,
          });
          loadDesktopCustomCommands();
        } catch (err) {
          if (statusEl) statusEl.textContent = `Update failed: ${err.message}`;
        }
      });

      const testBtn = document.createElement("button");
      testBtn.type = "button";
      testBtn.className = "secondary-btn";
      testBtn.textContent = "▶ Test";
      testBtn.addEventListener("click", async () => {
        if (invoke && (cmd.action_type === "launch_app" || cmd.action_type === "media_control" || cmd.action_type === "open_url")) {
          const target = { ...(cmd.target || {}) };
          if (cmd.action_type === "open_url" && target.url) {
            target.url = target.url.replace(/\{query\}/gi, "lofi+beats");
          }
          const r = await invoke("command_execute_local", {
            actionType: cmd.action_type,
            target,
            name: cmd.name,
          }).catch((e) => ({ ok: false, message: String(e) }));
          if (statusEl) statusEl.textContent = r?.message || "Executed.";
        } else {
          const r = await cmdBackendFetch(`/api/commands/${encodeURIComponent(cmd.id)}/test`, "POST", {}).catch(
            (e) => ({ spoken_reply: e.message })
          );
          if (statusEl) statusEl.textContent = r?.spoken_reply || "Executed.";
        }
      });

      const delBtn = document.createElement("button");
      delBtn.type = "button";
      delBtn.className = "secondary-btn";
      delBtn.textContent = "🗑";
      delBtn.addEventListener("click", async () => {
        try {
          await cmdBackendFetch(`/api/commands/${encodeURIComponent(cmd.id)}`, "DELETE");
          loadDesktopCustomCommands();
        } catch (err) {
          if (statusEl) statusEl.textContent = `Delete failed: ${err.message}`;
        }
      });

      btns.append(tog, testBtn, delBtn);
      card.append(info, btns);
      listEl.appendChild(card);
    }
  } catch (err) {
    if (statusEl) statusEl.textContent = `Connect to backend server to manage synced voice commands (${err.message || err}).`;
  }
}

init();


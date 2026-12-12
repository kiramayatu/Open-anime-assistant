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

  $("hkToggleBubble").value = cfg.hotkeys.toggleBubble;
  $("hkCaptureScreen").value = cfg.hotkeys.captureScreen;
  if ($("hkTranslateRegion")) $("hkTranslateRegion").value = cfg.hotkeys.translateRegion || "Alt+T";
  $("hkPushToTalk").value = cfg.hotkeys.pushToTalk;
  if ($("hkPushToTalkMode")) $("hkPushToTalkMode").value = cfg.hotkeys.pushToTalkMode || "toggle";
  $("hkBossKey").value = cfg.hotkeys.bossKey;
  $("launchAtLogin").checked = cfg.hotkeys.launchAtLogin;
}

function collect() {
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
    },
    hotkeys: {
      toggleBubble: $("hkToggleBubble").value.trim(),
      captureScreen: $("hkCaptureScreen").value.trim(),
      translateRegion: ($("hkTranslateRegion")?.value || "Alt+T").trim() || "Alt+T",
      pushToTalk: $("hkPushToTalk").value.trim(),
      pushToTalkMode: $("hkPushToTalkMode")?.value || "toggle",
      bossKey: $("hkBossKey").value.trim(),
      launchAtLogin: $("launchAtLogin").checked,
    },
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

    info.append(name, meta, personaSelect, btn);
    card.append(thumb, info);
    grid.appendChild(card);
  }
}

$("btn-refresh-packs")?.addEventListener("click", async () => {
  if (!invoke) return;
  const packs = await invoke("pet_list_sprite_packs").catch(() => []);
  renderSpritePacks(packs);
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

let latestReleaseUrl = "";
$("btn-check-updates")?.addEventListener("click", async () => {
  if (!invoke) return;
  const stEl = $("update-status");
  const dlBtn = $("btn-download-update");
  if (stEl) stEl.textContent = "Checking GitHub Releases…";
  try {
    const info = await invoke("check_for_updates");
    const verLine = $("update-version-line");
    if (verLine) {
      verLine.textContent = `Installed: v${info.currentVersion} · Latest: v${info.latestVersion || info.currentVersion}`;
    }
    if (info.updateAvailable && info.releaseUrl) {
      latestReleaseUrl = info.releaseUrl;
      if (dlBtn) dlBtn.style.display = "inline-flex";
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
  if (latestReleaseUrl && invoke) {
    await invoke("open_external_url", { url: latestReleaseUrl }).catch(() => {});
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

async function init() {
  if (!invoke) return;
  const [cfg, key, st, inv, packs, mons, cacheSnap, charRes] = await Promise.all([
    invoke("settings_get"),
    invoke("api_key_get"),
    invoke("stealth_status"),
    invoke("pet_sprite_inventory"),
    invoke("pet_list_sprite_packs").catch(() => []),
    invoke("os_list_monitors").catch(() => []),
    invoke("screen_cache_get").catch(() => null),
    invoke("backend_list_character_configs").catch(() => null),
  ]);
  backendCharacterConfigs = Array.isArray(charRes?.configs) ? charRes.configs : [];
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
  const verLine = $("update-version-line");
  if (verLine) {
    invoke("get_app_version")
      .then((v) => {
        verLine.textContent = `Installed: v${v}`;
      })
      .catch(() => {});
  }
}

init();


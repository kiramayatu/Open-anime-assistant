// Open Anime Assistant — Fixed-Size 2D Chibi Pet / Compact Live2D Overlay
// Clicking opens the separate `bubble` window so this pet window NEVER resizes or teleports!

const tauri = window.__TAURI__;
const invoke = tauri?.core?.invoke;
const listen = tauri?.event?.listen;

const petAnchor = document.getElementById("pet-anchor");
const petHitbox = document.getElementById("pet-hitbox");
const canvas = document.getElementById("pet-canvas");
const customSpriteEl = document.getElementById("custom-sprite");
const live2dFrame = document.getElementById("live2d-frame");
const ctx = canvas.getContext("2d");

const state = {
  settings: null,
  apiKey: "",
  customSpriteUrl: "",
  customWalkSpriteUrl: "",
  customSitSpriteUrl: "",
  customTalkSpriteUrl: "",
  customSleepSpriteUrl: "",
  customDragSpriteUrl: "",
  customFallSpriteUrl: "",
  activeSpriteKind: "",
  afkSleeping: false,
  userActive: false,
  speaking: false,
  reactionSpeaking: false,
  grabbed: false,
  grabHoldTimer: null,
  dragTiltDeg: 0,
  lastDragX: 0,
  landSquashTimer: 0,
  bubbleVisible: false,
  reactionAudio: null,
  reactionCache: new Map(),
  lastReactionTs: 0,
  lastReactionLine: "",
  pokeTimes: [],
  grabReactedThisDrag: false,
  hovering: false,
  dragging: false,
  dragStartScreenX: 0,
  dragStartScreenY: 0,
  dragStartPetX: 0,
  dragStartPetY: 0,
  movedDuringDrag: false,
  monitors: [],
  workArea: { x: 0, y: 0, width: 1920, height: 1036 },
  windowRects: [],
  perchedWindow: null,
  lastWindowPollTs: 0,
  x: 1700,
  y: 912,
  lastPosKey: "",
  lastRectKey: "",
  lastPosSyncTs: 0,
  lastDrawTs: 0,
  vy: 0,
  facingRight: false,
  action: "idle",
  stateTimer: 3.0,
  idleElapsed: 0,
  animTime: 0,
};

function currentPetDimensions() {
  const mode = state.settings?.companion?.avatarMode || "chibi_sprite";
  if (mode === "compact_live2d") return { w: 280, h: 320 };
  if (mode === "full_live2d") return { w: 380, h: 440 };
  const scale = Math.max(0.6, Math.min(2.2, Number(state.settings?.companion?.scale ?? 1.0) || 1.0));
  const sz = Math.round(192 * scale);
  return { w: sz, h: sz };
}

function applyAvatarMode(settings) {
  const mode = settings?.companion?.avatarMode || "chibi_sprite";
  petAnchor.classList.remove("mode-compact-live2d", "mode-full-live2d");
  const { w, h } = currentPetDimensions();
  if (mode === "compact_live2d" || mode === "full_live2d") {
    petAnchor.classList.add(mode === "compact_live2d" ? "mode-compact-live2d" : "mode-full-live2d");
    canvas.classList.add("hidden");
    customSpriteEl.classList.add("hidden");
    live2dFrame.classList.remove("hidden");
    const base = (settings?.connection?.serverUrl || "http://127.0.0.1:12393").replace(/\/+$/, "");
    const keyParam = state.apiKey ? `&api_key=${encodeURIComponent(state.apiKey)}` : "";
    const targetSrc = `${base}/?desktopOverlay=1${keyParam}`;
    if (live2dFrame.dataset.loadedSrc !== targetSrc) {
      live2dFrame.dataset.loadedSrc = targetSrc;
      live2dFrame.src = targetSrc;
    }
    const maxX = Math.max(state.workArea.x, state.workArea.x + state.workArea.width - (w + 12));
    state.x = Math.max(state.workArea.x, Math.min(maxX, state.x));
    state.y = Math.max(state.workArea.y, state.workArea.y + state.workArea.height - (h + 12));
    const rectKey = `${w + 12}x${h + 12}`;
    state.lastRectKey = rectKey;
    invoke?.("pet_set_window_rect", {
      x: Math.round(state.x),
      y: Math.round(state.y),
      width: w + 12,
      height: h + 12,
    });
  } else {
    document.documentElement.style.setProperty("--pet-size", `${w}px`);
    live2dFrame.classList.add("hidden");
    if (live2dFrame.dataset.loadedSrc) {
      live2dFrame.dataset.loadedSrc = "";
      live2dFrame.src = "about:blank";
    }
    const rectKey = `${w + 12}x${h}`;
    if (state.lastRectKey !== rectKey) {
      state.lastRectKey = rectKey;
      const maxX = Math.max(state.workArea.x, state.workArea.x + state.workArea.width - (w + 12));
      state.x = Math.max(state.workArea.x, Math.min(maxX, state.x));
      state.y = Math.max(state.workArea.y, state.workArea.y + state.workArea.height - h);
      invoke?.("pet_set_window_rect", {
        x: Math.round(state.x),
        y: Math.round(state.y),
        width: w + 12,
        height: h,
      });
    }
    if (state.customSpriteUrl || state.customWalkSpriteUrl || state.customSitSpriteUrl || state.customTalkSpriteUrl || state.customSleepSpriteUrl || state.customDragSpriteUrl || state.customFallSpriteUrl) {
      canvas.classList.add("hidden");
      customSpriteEl.classList.remove("hidden");
      syncCustomSpriteSrc();
    } else {
      customSpriteEl.classList.add("hidden");
      canvas.classList.remove("hidden");
    }
  }
}

function syncCustomSpriteSrc() {
  const dragged = state.dragging && (state.movedDuringDrag || state.grabbed);
  const falling = !state.dragging && state.action === "fall";
  const talking = !dragged && !falling && (state.speaking || state.reactionSpeaking);
  const sleeping = !dragged && !falling && !talking && (state.action === "sleep" || state.afkSleeping);
  const sitting = !dragged && !falling && !talking && !sleeping && state.action === "sit";
  const walking = !dragged && !falling && !talking && !sleeping && !sitting && (state.action === "walk_left" || state.action === "walk_right");
  let desiredKind = "idle";
  let desiredUrl = state.customSpriteUrl || state.customWalkSpriteUrl || state.customSitSpriteUrl || state.customTalkSpriteUrl || state.customSleepSpriteUrl || state.customDragSpriteUrl || state.customFallSpriteUrl;
  if (dragged && state.customDragSpriteUrl) {
    desiredKind = "drag";
    desiredUrl = state.customDragSpriteUrl;
  } else if (falling && (state.customFallSpriteUrl || state.customDragSpriteUrl)) {
    desiredKind = state.customFallSpriteUrl ? "fall" : "drag";
    desiredUrl = state.customFallSpriteUrl || state.customDragSpriteUrl;
  } else if (talking && state.customTalkSpriteUrl) {
    desiredKind = "talk";
    desiredUrl = state.customTalkSpriteUrl;
  } else if (sleeping && state.customSleepSpriteUrl) {
    desiredKind = "sleep";
    desiredUrl = state.customSleepSpriteUrl;
  } else if (sitting && state.customSitSpriteUrl) {
    desiredKind = "sit";
    desiredUrl = state.customSitSpriteUrl;
  } else if (walking && state.customWalkSpriteUrl) {
    desiredKind = "walk";
    desiredUrl = state.customWalkSpriteUrl;
  }
  if (!desiredUrl) return;
  if (state.activeSpriteKind !== desiredKind || customSpriteEl.src !== desiredUrl) {
    state.activeSpriteKind = desiredKind;
    customSpriteEl.src = desiredUrl;
  }
}

function virtualDesktopBounds() {
  if (!state.monitors || state.monitors.length === 0) {
    return {
      minX: state.workArea.x,
      minY: state.workArea.y,
      maxX: state.workArea.x + state.workArea.width,
      maxY: state.workArea.y + state.workArea.height,
    };
  }
  let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
  for (const m of state.monitors) {
    const wa = m.workArea;
    if (!wa) continue;
    minX = Math.min(minX, wa.x);
    minY = Math.min(minY, wa.y);
    maxX = Math.max(maxX, wa.x + wa.width);
    maxY = Math.max(maxY, wa.y + wa.height);
  }
  return { minX, minY, maxX, maxY };
}

function findMonitorWorkArea(cx, cy) {
  if (!state.monitors || state.monitors.length === 0) return state.workArea;
  for (const m of state.monitors) {
    const wa = m.workArea;
    if (cx >= wa.x && cx <= wa.x + wa.width && cy >= wa.y && cy <= wa.y + wa.height) {
      return wa;
    }
  }
  // Fallback: nearest monitor horizontally
  let best = state.monitors[0].workArea;
  let bestDist = Infinity;
  for (const m of state.monitors) {
    const wa = m.workArea;
    const d = Math.hypot(cx - (wa.x + wa.width / 2), cy - (wa.y + wa.height / 2));
    if (d < bestDist) {
      bestDist = d;
      best = wa;
    }
  }
  return best;
}

function applySettings(settings) {
  if (!settings) return;
  const prevMonIdx = state.settings?.companion?.monitorIndex ?? null;
  const nextMonIdx = settings.companion?.monitorIndex ?? null;
  state.settings = settings;
  petAnchor.style.opacity = String(settings.companion?.opacity ?? 1.0);
  if (nextMonIdx !== null && state.monitors[nextMonIdx]?.workArea) {
    const wa = state.monitors[nextMonIdx].workArea;
    const changedMonitor = prevMonIdx !== nextMonIdx;
    state.workArea = wa;
    if (changedMonitor) {
      const { w, h } = currentPetDimensions();
      state.x = Math.max(wa.x, wa.x + wa.width - (w + 12) - 80);
      state.y = Math.max(wa.y, wa.y + wa.height - h);
      syncPosition(true);
    }
  }
  applyAvatarMode(settings);
}

const REACTION_LINES = {
  touch: [
    "Hehe, hey! That tickles!",
    "Eek! You surprised me!",
    "Poke, poke! Do you need something?",
    "I'm right here, you know!",
    "Hey! That really tickles me!",
  ],
  touchSpam: [
    "Hey! Please stop touching me like that!",
    "Stop poking me, that tickles way too much!",
    "Okay, okay! You got my attention, please stop poking me!",
  ],
  grab: [
    "Whoa! Hey, put me down!",
    "Eek! Why are you picking me up?!",
    "Careful! I'm dangling up here!",
    "Where are you taking me?!",
  ],
  drop: [
    "Whoa, oof! That was a bumpy landing!",
    "Kyaa! Don't just drop me like that!",
    "Phew, safe landing!",
    "Hey! Be gentler when you put me down!",
  ],
};

function pickReactionLine(kind) {
  let pool = REACTION_LINES[kind] || REACTION_LINES.touch;
  if (kind === "touch") {
    const now = Date.now();
    state.pokeTimes = state.pokeTimes.filter((t) => now - t < 14000);
    state.pokeTimes.push(now);
    if (state.pokeTimes.length >= 3) {
      pool = REACTION_LINES.touchSpam;
    }
  }
  const choices = pool.filter((l) => l !== state.lastReactionLine);
  const picked = (choices.length ? choices : pool)[Math.floor(Math.random() * (choices.length || pool.length))];
  state.lastReactionLine = picked;
  return picked;
}

async function triggerVoiceReaction(kind) {
  if (!invoke || state.settings?.companion?.voiceReactions === false) return;
  const now = Date.now();
  const minCooldownMs = kind === "drop" ? 1600 : 3200;
  if (now - state.lastReactionTs < minCooldownMs) return;
  state.lastReactionTs = now;

  const line = pickReactionLine(kind);
  try {
    let dataUrl = state.reactionCache.get(line);
    if (!dataUrl) {
      dataUrl = await invoke("pet_speak_reaction", { text: line });
      if (!dataUrl) return;
      state.reactionCache.set(line, dataUrl);
    }
    if (state.reactionAudio) {
      try {
        state.reactionAudio.pause();
        state.reactionAudio.currentTime = 0;
      } catch (_) {}
    }
    const audio = new Audio(dataUrl);
    audio.volume = 0.85;
    state.reactionAudio = audio;
    const stopSpeak = () => {
      if (state.reactionAudio === audio) {
        state.reactionSpeaking = false;
        syncCustomSpriteSrc();
      }
    };
    audio.onplaying = () => {
      if (state.reactionAudio === audio) {
        state.reactionSpeaking = true;
        syncCustomSpriteSrc();
      }
    };
    audio.onended = stopSpeak;
    audio.onerror = stopSpeak;
    audio.onpause = stopSpeak;
    audio.play().catch(stopSpeak);
  } catch (_) {}
}

function syncPosition(force = false) {
  if (!invoke) return;
  const now = performance.now();
  if (!force && now - state.lastPosSyncTs < 32) return;
  const rx = Math.round(state.x);
  const ry = Math.round(state.y);
  const key = `${rx},${ry}`;
  if (!force && key === state.lastPosKey) return;
  state.lastPosKey = key;
  state.lastPosSyncTs = now;
  invoke("pet_set_position", { x: rx, y: ry }).catch(() => {});
}

// Hover pauses walking
petHitbox.addEventListener("mouseenter", () => {
  state.hovering = true;
});
petHitbox.addEventListener("mouseleave", () => {
  state.hovering = false;
});

// Right-click opens the sleek glass Quick Action Menu beside the companion (left-click toggles Bubble Chat)
petHitbox.addEventListener("contextmenu", (e) => {
  e.preventDefault();
  invoke?.("quickmenu_open").catch(() => invoke?.("bubble_toggle"));
});

// Left-click toggles the separate Bubble Chat window; press-and-hold (>=320ms) or drag (>12px) grabs & moves her
petHitbox.addEventListener("mousedown", (e) => {
  if (e.button !== 0) return;
  state.dragging = true;
  state.grabbed = false;
  state.grabReactedThisDrag = false;
  state.movedDuringDrag = false;
  state.afkSleeping = false;
  state.dragStartScreenX = e.screenX;
  state.dragStartScreenY = e.screenY;
  state.lastDragX = e.screenX;
  state.dragTiltDeg = 0;
  state.dragStartPetX = state.x;
  state.dragStartPetY = state.y;
  state.perchedWindow = null;
  refreshWindowRects(true);
  if (state.grabHoldTimer) clearTimeout(state.grabHoldTimer);
  state.grabHoldTimer = setTimeout(() => {
    if (state.dragging) {
      state.grabbed = true;
      state.action = "dragged";
      syncCustomSpriteSrc();
      if (!state.grabReactedThisDrag) {
        state.grabReactedThisDrag = true;
        triggerVoiceReaction("grab");
      }
    }
  }, 320);
});

window.addEventListener("mousemove", (e) => {
  if (!state.dragging) return;
  const dx = e.screenX - state.dragStartScreenX;
  const dy = e.screenY - state.dragStartScreenY;
  const stepDx = e.screenX - state.lastDragX;
  state.lastDragX = e.screenX;
  if (Math.hypot(dx, dy) > 12) {
    state.movedDuringDrag = true;
    state.grabbed = true;
    state.action = "dragged";
    if (!state.grabReactedThisDrag) {
      state.grabReactedThisDrag = true;
      triggerVoiceReaction("grab");
    }
    // Smooth inertia pendulum tilt opposite mouse movement direction!
    const targetTilt = Math.max(-16, Math.min(16, -stepDx * 0.85));
    state.dragTiltDeg = state.dragTiltDeg * 0.65 + targetTilt * 0.35;
  }
  if (!state.movedDuringDrag) return;
  const { w: petW, h: petH } = currentPetDimensions();
  // Allow dragging freely across ALL connected monitors!
  const v = virtualDesktopBounds();
  const minX = v.minX;
  const maxX = Math.max(minX, v.maxX - (petW + 12));
  const minY = v.minY;
  const maxY = Math.max(minY, v.maxY - petH);
  state.x = Math.max(minX, Math.min(maxX, state.dragStartPetX + dx));
  state.y = Math.max(minY, Math.min(maxY, state.dragStartPetY + dy));
  // Switch active workArea to whichever monitor she's currently dragged over!
  state.workArea = findMonitorWorkArea(state.x + petW / 2, state.y + petH / 2);
  syncPosition(true);
});

window.addEventListener("mouseup", () => {
  if (!state.dragging) return;
  if (state.grabHoldTimer) {
    clearTimeout(state.grabHoldTimer);
    state.grabHoldTimer = null;
  }
  const wasTap = !state.movedDuringDrag && !state.grabbed;
  state.dragging = false;
  state.grabbed = false;
  state.dragTiltDeg = 0;
  const { w: petW, h: petH } = currentPetDimensions();
  const floorY = Math.max(state.workArea.y, state.workArea.y + state.workArea.height - petH);
  if (state.movedDuringDrag) {
    const snapped = trySnapToWindowTop(petW, petH, 42);
    if (snapped) {
      state.action = "sit";
      state.vy = 0;
      state.stateTimer = 4.0;
      state.landSquashTimer = 0.22;
      syncPosition(true);
    } else if (state.y < floorY - 4) {
      state.action = "fall";
      state.vy = 0;
    } else {
      state.action = "idle";
      state.stateTimer = 2.5;
    }
  } else {
    state.action = "idle";
    state.stateTimer = 2.5;
  }
  if (wasTap) {
    triggerVoiceReaction("touch");
  }
});

let windowPollInFlight = false;
function refreshWindowRects(force = false) {
  if (!invoke || windowPollInFlight) return;
  if (state.settings?.companion?.windowPerchEnabled === false) {
    state.perchedWindow = null;
    state.windowRects = [];
    return;
  }
  const now = performance.now();
  if (!force && now - state.lastWindowPollTs < 750) return;
  state.lastWindowPollTs = now;
  windowPollInFlight = true;
  invoke("os_list_window_rects")
    .then((rects) => {
      state.windowRects = Array.isArray(rects) ? rects : [];
      reconcilePerchedWindow();
    })
    .catch(() => {})
    .finally(() => {
      windowPollInFlight = false;
    });
}

function trySnapToWindowTop(petW, petH, toleranceY = 32) {
  if (state.settings?.companion?.windowPerchEnabled === false) return false;
  if (!Array.isArray(state.windowRects) || state.windowRects.length === 0) return false;
  const centerX = state.x + (petW + 12) * 0.5;
  const feetY = state.y + petH;
  let best = null;
  let bestDy = Infinity;
  for (const r of state.windowRects) {
    if (!r || r.width < petW * 0.9 || r.y < state.workArea.y + 24) continue;
    if (centerX >= r.x && centerX <= r.x + r.width) {
      const dy = Math.abs(feetY - r.y);
      if (dy <= toleranceY && dy < bestDy) {
        best = r;
        bestDy = dy;
      }
    }
  }
  if (!best) return false;
  state.perchedWindow = { ...best };
  const pMinX = best.x;
  const pMaxX = Math.max(pMinX, best.x + best.width - (petW + 12));
  state.x = Math.max(pMinX, Math.min(pMaxX, state.x));
  state.y = Math.max(state.workArea.y, best.y - petH + 6);
  return true;
}

function reconcilePerchedWindow() {
  if (!state.perchedWindow) return;
  if (state.settings?.companion?.windowPerchEnabled === false) {
    state.perchedWindow = null;
    return;
  }
  const updated = state.windowRects.find((r) => r && r.id === state.perchedWindow.id);
  if (!updated) {
    state.perchedWindow = null;
    return;
  }
  const dx = updated.x - state.perchedWindow.x;
  const dy = updated.y - state.perchedWindow.y;
  if (Math.abs(dx) > 260 || Math.abs(dy) > 260) {
    state.perchedWindow = null;
    return;
  }
  const { w: petW, h: petH } = currentPetDimensions();
  state.perchedWindow = { ...updated };
  const pMinX = updated.x;
  const pMaxX = Math.max(pMinX, updated.x + updated.width - (petW + 12));
  state.x = Math.max(pMinX, Math.min(pMaxX, state.x + dx));
  state.y = Math.max(state.workArea.y, updated.y - petH + 6);
}

// Procedural 2D Chibi Hana sprite
function drawChibi(t) {
  ctx.clearRect(0, 0, 112, 112);
  ctx.save();
  const walking = state.action === "walk_left" || state.action === "walk_right";
  const bounce = walking ? Math.abs(Math.sin(t * 10)) * 5 : Math.sin(t * 2.5) * 1.5;
  const sitOffset = state.action === "sit" || state.action === "sleep" ? 6 : 0;

  ctx.translate(56, 58 - bounce + sitOffset);
  if (state.facingRight) ctx.scale(-1, 1);

  ctx.fillStyle = "rgba(0, 0, 0, 0.22)";
  ctx.beginPath();
  ctx.ellipse(0, 40 + bounce - sitOffset, 24, 6, 0, 0, Math.PI * 2);
  ctx.fill();

  const legSwing = walking ? Math.sin(t * 10) * 5 : 0;
  ctx.fillStyle = "#3b2c4a";
  ctx.fillRect(-12 + legSwing, 24, 8, 13);
  ctx.fillRect(4 - legSwing, 24, 8, 13);

  const pack = state.settings?.companion?.spritePack || "default-chibi";
  const palette =
    pack === "pink-chibi"
      ? { hoodie: "#a855f7", hair: "#f9a8d4", hat: "#be185d", ribbon: "#fde047" }
      : pack === "neko-chibi"
      ? { hoodie: "#38bdf8", hair: "#1e293b", hat: "#0f172a", ribbon: "#f472b6" }
      : { hoodie: "#f472b6", hair: "#fb923c", hat: "#312e81", ribbon: "#f472b6" };

  ctx.fillStyle = palette.hoodie;
  ctx.beginPath();
  ctx.roundRect(-20, 4, 40, 24, 10);
  ctx.fill();
  ctx.fillStyle = "#fdf2f8";
  ctx.fillRect(-6, 6, 12, 20);

  ctx.fillStyle = palette.hair;
  ctx.beginPath();
  ctx.arc(0, -10, 27, 0, Math.PI * 2);
  ctx.fill();

  ctx.fillStyle = "#ffe4d6";
  ctx.beginPath();
  ctx.arc(0, -6, 21, 0, Math.PI * 2);
  ctx.fill();

  ctx.fillStyle = palette.hair;
  ctx.beginPath();
  ctx.arc(0, -14, 22, Math.PI, Math.PI * 2);
  ctx.fill();

  ctx.fillStyle = palette.hat;
  ctx.beginPath();
  ctx.ellipse(0, -28, 30, 7, 0, 0, Math.PI * 2);
  ctx.fill();
  ctx.beginPath();
  ctx.moveTo(-18, -29);
  ctx.lineTo(4, -54);
  ctx.lineTo(20, -29);
  ctx.closePath();
  ctx.fill();
  ctx.fillStyle = palette.ribbon;
  ctx.fillRect(-16, -32, 32, 4);

  const blink = Math.sin(t * 1.7) > 0.96;
  ctx.strokeStyle = "#2b1d38";
  ctx.fillStyle = "#2b1d38";
  ctx.lineWidth = 2.4;
  if (state.action === "sleep" || blink) {
    ctx.beginPath();
    ctx.moveTo(-12, -5);
    ctx.lineTo(-5, -5);
    ctx.moveTo(5, -5);
    ctx.lineTo(12, -5);
    ctx.stroke();
  } else {
    ctx.beginPath();
    ctx.arc(-8, -6, 3.2, 0, Math.PI * 2);
    ctx.arc(8, -6, 3.2, 0, Math.PI * 2);
    ctx.fill();
    ctx.fillStyle = "#fff";
    ctx.beginPath();
    ctx.arc(-9, -7, 1.2, 0, Math.PI * 2);
    ctx.arc(7, -7, 1.2, 0, Math.PI * 2);
    ctx.fill();
  }

  ctx.fillStyle = "rgba(244, 114, 182, 0.45)";
  ctx.beginPath();
  ctx.ellipse(-13, 0, 4, 2, 0, 0, Math.PI * 2);
  ctx.ellipse(13, 0, 4, 2, 0, 0, Math.PI * 2);
  ctx.fill();

  ctx.beginPath();
  ctx.arc(0, 3, 3, 0, Math.PI);
  ctx.stroke();
  ctx.restore();

  if (state.action === "sleep") {
    ctx.fillStyle = "#c084fc";
    ctx.font = "bold 13px sans-serif";
    ctx.fillText("Zzz", 78, 22 + Math.sin(t * 2) * 3);
  }
}

let lastTs = performance.now();
function loop(now) {
  const dt = Math.min(0.1, (now - lastTs) / 1000);
  lastTs = now;
  state.animTime += dt;

  const { w: petW, h: petH } = currentPetDimensions();
  const perchEnabled = state.settings?.companion?.windowPerchEnabled !== false;
  if (!perchEnabled && state.perchedWindow) {
    state.perchedWindow = null;
  }
  if (state.perchedWindow || state.action === "fall") {
    refreshWindowRects(false);
  }
  const perched = perchEnabled ? state.perchedWindow : null;
  const minX = perched ? Math.max(state.workArea.x, perched.x) : state.workArea.x;
  const maxX = perched
    ? Math.max(minX, Math.min(state.workArea.x + state.workArea.width, perched.x + perched.width) - (petW + 12))
    : Math.max(minX, state.workArea.x + state.workArea.width - (petW + 12));
  const floorY = perched
    ? Math.max(state.workArea.y, perched.y - petH + 6)
    : Math.max(state.workArea.y, state.workArea.y + state.workArea.height - petH);

  if (!state.dragging) {
    if (state.y < floorY - 0.5) {
      const prevFeetY = state.y + petH;
      state.action = "fall";
      state.vy += 1180 * dt;
      state.y = Math.min(floorY, state.y + state.vy * dt);
      const nextFeetY = state.y + petH;
      // Catch a window top edge mid-fall if Shimeji perching is enabled
      if (perchEnabled && !state.perchedWindow && Array.isArray(state.windowRects)) {
        const centerX = state.x + (petW + 12) * 0.5;
        for (const r of state.windowRects) {
          if (!r || r.width < petW * 0.9 || r.y < state.workArea.y + 24) continue;
          if (centerX >= r.x && centerX <= r.x + r.width && prevFeetY <= r.y + 8 && nextFeetY >= r.y) {
            state.perchedWindow = { ...r };
            state.y = Math.max(state.workArea.y, r.y - petH + 6);
            state.vy = 0;
            state.action = "sit";
            state.stateTimer = 4.0;
            state.landSquashTimer = 0.22;
            triggerVoiceReaction("drop");
            break;
          }
        }
      }
      if (!state.perchedWindow && state.y >= floorY) {
        state.vy = 0;
        state.action = "idle";
        state.stateTimer = 2.0;
        state.landSquashTimer = 0.22; // cute squishy landing bounce!
        triggerVoiceReaction("drop");
      }
    } else {
      state.y = floorY;
      state.vy = 0;
      if (state.action === "fall") {
        state.action = "idle";
        state.stateTimer = 2.0;
      }
    }
    if (state.landSquashTimer > 0) {
      state.landSquashTimer = Math.max(0, state.landSquashTimer - dt);
    }

    const walkEnabled = state.settings?.companion?.walkEnabled !== false;
    const walkSpeed = state.settings?.companion?.walkSpeed ?? 55;
    const pauseOnHover = state.settings?.companion?.pauseOnHover !== false;
    const paused = (state.hovering && pauseOnHover) || state.bubbleVisible || state.afkSleeping;

    if (state.afkSleeping) {
      state.action = "sleep";
    } else if (!paused && walkEnabled) {
      if (state.action === "walk_left") {
        state.facingRight = false;
        state.x -= walkSpeed * dt;
        if (state.x <= minX) {
          state.x = minX;
          state.action = "walk_right";
          state.facingRight = true;
        }
      } else if (state.action === "walk_right") {
        state.facingRight = true;
        state.x += walkSpeed * dt;
        if (state.x >= maxX) {
          state.x = maxX;
          state.action = "walk_left";
          state.facingRight = false;
        }
      } else {
        state.idleElapsed += dt;
      }

      state.stateTimer -= dt;
      if (state.stateTimer <= 0) {
        const r = Math.random();
        if (state.idleElapsed > 60 && r < 0.3) {
          state.action = "sleep";
          state.stateTimer = 4.0 + Math.random() * 4.0;
        } else if (state.userActive && state.customSitSpriteUrl && r < 0.52) {
          // User is actively browsing/gaming/working -> sit down and curiously watch them!
          state.action = "sit";
          state.stateTimer = 7.0 + Math.random() * 9.0;
        } else if (r < 0.34) {
          state.action = "walk_left";
          state.stateTimer = 2.5 + Math.random() * 4.5;
          state.idleElapsed = 0;
        } else if (r < 0.68) {
          state.action = "walk_right";
          state.stateTimer = 2.5 + Math.random() * 4.5;
          state.idleElapsed = 0;
        } else if (r < 0.84) {
          state.action = "idle";
          state.stateTimer = 2.5 + Math.random() * 3.5;
        } else {
          state.action = "sit";
          state.stateTimer = 5.0 + Math.random() * 6.0;
        }
      }
    } else if (paused && (state.action === "walk_left" || state.action === "walk_right")) {
      state.action = "idle";
    }
  }

  const walking = state.action === "walk_left" || state.action === "walk_right";
  const falling = state.action === "fall";
  const frameIntervalMs = walking || falling || state.dragging || state.landSquashTimer > 0 ? 33 : 100;
  if (now - state.lastDrawTs >= frameIntervalMs) {
    state.lastDrawTs = now;
    syncPosition(false);
    if (state.customSpriteUrl || state.customWalkSpriteUrl || state.customSitSpriteUrl || state.customTalkSpriteUrl || state.customSleepSpriteUrl || state.customDragSpriteUrl || state.customFallSpriteUrl) {
      syncCustomSpriteSrc();
      if (state.dragging && (state.movedDuringDrag || state.grabbed)) {
        state.dragTiltDeg *= 0.88; // gently settle toward 0 when mouse holds still
        customSpriteEl.style.transformOrigin = "50% 15%";
        customSpriteEl.style.transform = `rotate(${state.dragTiltDeg.toFixed(1)}deg)`;
      } else if (state.landSquashTimer > 0) {
        const s = Math.sin((state.landSquashTimer / 0.22) * Math.PI);
        const sx = 1 + 0.12 * s;
        const sy = 1 - 0.11 * s;
        customSpriteEl.style.transformOrigin = "50% 100%";
        customSpriteEl.style.transform = `scale(${sx.toFixed(3)}, ${sy.toFixed(3)})`;
      } else {
        customSpriteEl.style.transformOrigin = "50% 100%";
        const noFlip = state.activeSpriteKind === "sleep" || state.activeSpriteKind === "drag" || state.activeSpriteKind === "fall" || state.activeSpriteKind === "talk" || state.activeSpriteKind === "sit";
        customSpriteEl.style.transform = noFlip ? "scaleX(1)" : (state.facingRight ? "scaleX(-1)" : "scaleX(1)");
      }
    } else {
      drawChibi(state.animTime);
    }
  }
  requestAnimationFrame(loop);
}

async function init() {
  if (invoke) {
    try {
      const [boot, customIdleUrl, customWalkUrl, customSitUrl, customTalkUrl, customSleepUrl, customDragUrl, customFallUrl] = await Promise.all([
        invoke("desktop_bootstrap"),
        invoke("pet_load_custom_sprite", { slot: "idle" }),
        invoke("pet_load_custom_sprite", { slot: "walk" }),
        invoke("pet_load_custom_sprite", { slot: "sit" }),
        invoke("pet_load_custom_sprite", { slot: "talk" }),
        invoke("pet_load_custom_sprite", { slot: "sleep" }),
        invoke("pet_load_custom_sprite", { slot: "drag" }),
        invoke("pet_load_custom_sprite", { slot: "fall" }),
      ]);
      state.apiKey = boot.apiKey || "";
      state.stealthActive = Boolean(boot.stealth?.active);
      state.customSpriteUrl = customIdleUrl || "";
      state.customWalkSpriteUrl = customWalkUrl || "";
      state.customSitSpriteUrl = customSitUrl || "";
      state.customTalkSpriteUrl = customTalkUrl || "";
      state.customSleepSpriteUrl = customSleepUrl || "";
      state.customDragSpriteUrl = customDragUrl || "";
      state.customFallSpriteUrl = customFallUrl || "";
      if (Array.isArray(boot.monitors)) {
        state.monitors = boot.monitors;
      }
      if (boot.workArea) {
        state.workArea = boot.workArea;
        state.x = Math.max(boot.workArea.x, boot.workArea.x + boot.workArea.width - 204 - 80);
        state.y = Math.max(boot.workArea.y, boot.workArea.y + boot.workArea.height - 192);
      }
      applySettings(boot.settings);
      syncPosition(true);
    } catch (_) {}
  }

  if (listen) {
    listen("desktop:toggle-walk", () => invoke?.("pet_toggle_walk"));
    listen("desktop:settings-updated", (ev) => applySettings(ev.payload));
    listen("desktop:ws-url-updated", async () => {
      try {
        state.apiKey = (await invoke?.("api_key_get")) || "";
        applyAvatarMode(state.settings);
      } catch (_) {}
    });
    listen("desktop:bubble-visibility", (ev) => {
      state.bubbleVisible = Boolean(ev.payload);
    });
    listen("desktop:speaking-state", (ev) => {
      state.speaking = Boolean(ev.payload);
      if (state.speaking) state.afkSleeping = false;
      syncCustomSpriteSrc();
    });
    listen("desktop:custom-sprite-updated", (ev) => {
      const p = ev.payload;
      if (typeof p === "string") {
        state.customSpriteUrl = p;
      } else if (p && typeof p === "object") {
        const slot = p.slot || "idle";
        const url = typeof p.dataUrl === "string" ? p.dataUrl : "";
        if (slot === "walk") state.customWalkSpriteUrl = url;
        else if (slot === "sit") state.customSitSpriteUrl = url;
        else if (slot === "talk") state.customTalkSpriteUrl = url;
        else if (slot === "sleep") state.customSleepSpriteUrl = url;
        else if (slot === "drag") state.customDragSpriteUrl = url;
        else if (slot === "fall") state.customFallSpriteUrl = url;
        else state.customSpriteUrl = url;
      }
      state.activeSpriteKind = "";
      applyAvatarMode(state.settings);
    });
    listen("desktop:ptt-start", () => setPttIndicator(true));
    listen("desktop:ptt-stop", () => setPttIndicator(false));
    listen("desktop:timer-tick", (ev) => updateTimerPill(ev.payload));
    listen("desktop:stealth-updated", (ev) => {
      state.stealthActive = Boolean(ev.payload?.active);
    });
    listen("desktop:file-drag-hover", (ev) => setDropIndicator(Boolean(ev.payload)));
    listen("desktop:file-dropped", (ev) => {
      if (ev.payload?.ok) {
        state.landSquashTimer = 0.22;
        if (state.settings?.companion?.voiceReactions !== false && invoke) {
          invoke("pet_speak_reaction", { text: "Ooh, let me take a look!" }).catch(() => {});
        }
      }
    });
  }

  // Phase 3 & 4: Floating particles (headpat hearts, music notes) + PTT indicator pill
  setupInteractiveEffects();

  // Poll OS-wide keyboard/mouse AFK idle seconds every 2s to auto-trigger sleep!
  if (invoke) {
    setInterval(async () => {
      try {
        const threshold = Number(state.settings?.companion?.afkSleepSecs ?? 60);
        if (!threshold || threshold <= 0 || state.bubbleVisible || state.dragging) {
          if (state.afkSleeping) {
            state.afkSleeping = false;
            state.action = "idle";
          }
          return;
        }
        const idleSecs = Number(await invoke("os_idle_seconds")) || 0;
        state.userActive = idleSecs < 12;
        if (idleSecs >= threshold) {
          state.afkSleeping = true;
          state.action = "sleep";
        } else if (state.afkSleeping && idleSecs < 2) {
          state.afkSleeping = false;
          state.action = state.customSitSpriteUrl ? "sit" : "idle";
          state.stateTimer = 5.0;
        }
      } catch (_) {}
    }, 2000);
  }

  requestAnimationFrame(loop);
}

let pttPillEl = null;
function setPttIndicator(active) {
  if (active) {
    if (!pttPillEl) {
      pttPillEl = document.createElement("div");
      pttPillEl.className = "ptt-pill";
      pttPillEl.textContent = "🎤 Listening…";
      document.body.appendChild(pttPillEl);
    }
    pttPillEl.style.display = "block";
  } else if (pttPillEl) {
    pttPillEl.style.display = "none";
  }
}

let dropPillEl = null;
function setDropIndicator(active) {
  petHitbox.classList.toggle("file-drop-hover", active);
  if (active) {
    if (!dropPillEl) {
      dropPillEl = document.createElement("div");
      dropPillEl.className = "drop-pill";
      dropPillEl.textContent = "📎 Drop to ask!";
      document.body.appendChild(dropPillEl);
    }
    dropPillEl.style.display = "block";
  } else if (dropPillEl) {
    dropPillEl.style.display = "none";
  }
}

let timerPillEl = null;
let timerRemSecs = 0;
let timerKind = "focus";
let timerTickerId = null;

function formatMmSs(totalSecs) {
  const s = Math.max(0, Math.floor(totalSecs));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = s % 60;
  if (h > 0) return `${h}:${String(m).padStart(2, "0")}:${String(sec).padStart(2, "0")}`;
  return `${String(m).padStart(2, "0")}:${String(sec).padStart(2, "0")}`;
}

function renderTimerPillText() {
  if (!timerPillEl) return;
  const icon = timerKind === "focus" ? "🍅" : timerKind === "snooze" ? "⏰" : "⏱";
  timerPillEl.textContent = `${icon} ${formatMmSs(timerRemSecs)}`;
}

function updateTimerPill(payload) {
  if (!payload || typeof payload.remainingSecs !== "number" || payload.remainingSecs <= 0) {
    timerRemSecs = 0;
    if (timerTickerId) {
      clearInterval(timerTickerId);
      timerTickerId = null;
    }
    if (timerPillEl) timerPillEl.style.display = "none";
    return;
  }
  timerRemSecs = payload.remainingSecs;
  timerKind = payload.kind || "focus";
  if (!timerPillEl) {
    timerPillEl = document.createElement("div");
    timerPillEl.className = "timer-pill";
    timerPillEl.title = "Active timer — click companion to open chat";
    document.body.appendChild(timerPillEl);
  }
  timerPillEl.style.display = "block";
  renderTimerPillText();
  if (!timerTickerId) {
    timerTickerId = setInterval(() => {
      if (timerRemSecs > 0) {
        timerRemSecs -= 1;
        renderTimerPillText();
      } else {
        clearInterval(timerTickerId);
        timerTickerId = null;
        if (timerPillEl) timerPillEl.style.display = "none";
      }
    }, 1000);
  }
}

function spawnFxParticle(kind, symbol, x, y) {
  const el = document.createElement("span");
  el.className = `fx-particle ${kind}`;
  el.textContent = symbol;
  el.style.left = `${Math.round(x)}px`;
  el.style.top = `${Math.round(y)}px`;
  el.style.setProperty("--fx-dx", `${Math.round((Math.random() - 0.5) * 28)}px`);
  document.body.appendChild(el);
  setTimeout(() => el.remove(), 1650);
}

function setupInteractiveEffects() {
  // 1. Headpat / petting detector (rub horizontally over top 38% of sprite or double-click head)
  let lastPatX = null;
  let patStroke = 0;
  let lastPatVoiceTs = 0;
  let lastHeartTs = 0;

  const triggerHeadpat = (clientX, clientY, forceVoice = false) => {
    if (state.settings?.companion?.headpatEnabled === false) return;
    if (state.dragging) return;
    const now = Date.now();
    if (now - lastHeartTs > 220) {
      lastHeartTs = now;
      const hearts = ["♥", "♡", "💕"];
      spawnFxParticle("fx-heart", hearts[Math.floor(Math.random() * hearts.length)], clientX - 8, clientY - 10);
      state.landSquashTimer = 0.18;
    }
    if ((forceVoice || patStroke > 160) && now - lastPatVoiceTs > 15000) {
      lastPatVoiceTs = now;
      patStroke = 0;
      if (invoke) {
        invoke("mood_record_event", { kind: "headpat" }).catch(() => {});
      }
      if (state.settings?.companion?.voiceReactions !== false && invoke) {
        invoke("mood_pick_line", { slot: "headpat" })
          .then((line) => {
            if (line) return invoke("pet_speak_reaction", { text: line });
          })
          .catch(() => {});
      }
    }
  };

  window.addEventListener("mousemove", (e) => {
    if (state.dragging || e.buttons !== 0) {
      lastPatX = null;
      patStroke = 0;
      return;
    }
    const inHeadZone = e.clientY >= 0 && e.clientY <= window.innerHeight * 0.40;
    if (!inHeadZone) {
      lastPatX = null;
      patStroke = Math.max(0, patStroke - 20);
      return;
    }
    if (lastPatX !== null) {
      const dx = Math.abs(e.clientX - lastPatX);
      if (dx >= 2 && dx <= 40) {
        patStroke += dx;
        if (patStroke >= 55) {
          triggerHeadpat(e.clientX, e.clientY, false);
        }
      }
    }
    lastPatX = e.clientX;
  });

  window.addEventListener("dblclick", (e) => {
    if (e.clientY <= window.innerHeight * 0.45) {
      triggerHeadpat(e.clientX, e.clientY, true);
    }
  });

  // 2. Music-reactive floating notes (♪ ♫) while Now Playing status is Playing
  let musicPlaying = false;
  if (invoke) {
    setInterval(async () => {
      if (state.settings?.companion?.musicNotesEnabled === false || state.afkSleeping || state.stealthActive) {
        musicPlaying = false;
        return;
      }
      try {
        const np = await invoke("os_now_playing");
        musicPlaying = Boolean(np && np.title && String(np.status || "").toLowerCase() === "playing");
      } catch (_) {
        musicPlaying = false;
      }
    }, 6000);

    setInterval(() => {
      if (!musicPlaying || state.afkSleeping || state.dragging || state.stealthActive) return;
      if (state.settings?.companion?.musicNotesEnabled === false) return;
      const notes = ["♪", "♫", "♩"];
      const x = window.innerWidth * (0.25 + Math.random() * 0.5);
      const y = window.innerHeight * (0.22 + Math.random() * 0.25);
      spawnFxParticle("fx-note", notes[Math.floor(Math.random() * notes.length)], x, y);
    }, 2400);
  }
}

init();

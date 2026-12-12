const invoke = window.__TAURI__?.core?.invoke;

const bgShot = document.getElementById("bg-shot");
const dimLayer = document.getElementById("dim-layer");
const selBox = document.getElementById("selection-box");
const hintPill = document.getElementById("hint-pill");
const modeOnceBtn = document.getElementById("mode-once");
const modeWatchBtn = document.getElementById("mode-watch");

let snipMode = "once";
let dragging = false;
let startX = 0;
let startY = 0;
let curX = 0;
let curY = 0;

function setMode(m) {
  snipMode = m === "watch" ? "watch" : "once";
  modeOnceBtn.classList.toggle("active", snipMode === "once");
  modeWatchBtn.classList.toggle("active", snipMode === "watch");
}

modeOnceBtn.addEventListener("mousedown", (e) => e.stopPropagation());
modeWatchBtn.addEventListener("mousedown", (e) => e.stopPropagation());
modeOnceBtn.addEventListener("click", (e) => {
  e.stopPropagation();
  setMode("once");
});
modeWatchBtn.addEventListener("click", (e) => {
  e.stopPropagation();
  setMode("watch");
});

async function init() {
  if (!invoke) return;
  try {
    const info = await invoke("snip_get_session");
    if (info?.dataUrl) bgShot.src = info.dataUrl;
    if (info?.mode) setMode(info.mode);
  } catch (_) {}
}

function updateBox() {
  const x = Math.min(startX, curX);
  const y = Math.min(startY, curY);
  const w = Math.abs(curX - startX);
  const h = Math.abs(curY - startY);
  selBox.style.display = "block";
  selBox.style.left = `${x}px`;
  selBox.style.top = `${y}px`;
  selBox.style.width = `${w}px`;
  selBox.style.height = `${h}px`;
  dimLayer.style.display = "none";
}

window.addEventListener("mousedown", (e) => {
  if (hintPill.contains(e.target)) return;
  if (e.button === 2) {
    invoke?.("snip_cancel").catch(() => {});
    return;
  }
  if (e.button !== 0) return;
  dragging = true;
  startX = curX = e.clientX;
  startY = curY = e.clientY;
  updateBox();
});

window.addEventListener("mousemove", (e) => {
  if (!dragging) return;
  curX = e.clientX;
  curY = e.clientY;
  updateBox();
});

window.addEventListener("mouseup", async (e) => {
  if (!dragging || e.button !== 0) return;
  dragging = false;
  curX = e.clientX;
  curY = e.clientY;

  const x = Math.min(startX, curX);
  const y = Math.min(startY, curY);
  const w = Math.abs(curX - startX);
  const h = Math.abs(curY - startY);

  if (w < 12 || h < 12) {
    await invoke?.("snip_cancel").catch(() => {});
    return;
  }

  const vw = Math.max(window.innerWidth, 1);
  const vh = Math.max(window.innerHeight, 1);
  const cmd = snipMode === "watch" ? "submit_pin_watch_region" : "submit_region_translate";
  await invoke?.(cmd, {
    nx: x / vw,
    ny: y / vh,
    nw: w / vw,
    nh: h / vh,
  }).catch(() => {});
});

window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    invoke?.("snip_cancel").catch(() => {});
  }
});

window.addEventListener("contextmenu", (e) => {
  e.preventDefault();
  invoke?.("snip_cancel").catch(() => {});
});

init();

//! Open Anime Assistant — Rust + Tauri v2 Desktop Companion (Phases 1–4).
//!
//! Windows:
//! - `overlay`: Transparent, frameless, always-on-top, click-through 2D Chibi pet + Interactive Bubble Chat.
//! - `settings`: Dedicated Desktop Settings Manager UI (destroyed on close to keep RAM low).
//! - `studio`: On-demand Full Web Studio loading the live Python server URL (destroyed on close).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use chrono::{DateTime, Datelike, Local, Timelike, Weekday};
use oa_client::{build_ws_url, test_connection, ClientConfig, ConnectionTestResult};
use oa_os::backend::{find_backend_root, is_local_server_url, BackendProcess};
use oa_os::clipboard::{classify_clipboard_text, read_clipboard_text};
use oa_os::foreground::{read_active_window, read_running_apps, ActiveWindowInfo};
use oa_os::media::{read_now_playing, NowPlayingInfo};
use oa_os::scheduler::is_screen_read_due;
use oa_os::screenshot::{
    capture_screen, crop_data_url_region, is_screen_changed, CaptureRegion, CapturedScreen,
};
use oa_os::stealth::{detect_active_meeting_or_screenshare, StealthController, StealthStatus};
use oa_pet::bubble::BubbleState;
use oa_pet::walker::{WalkerState, WorkArea};
use oa_settings::{AlarmEntry, DesktopSettings, MoodSettings, SettingsStore};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, State, WebviewUrl,
    WebviewWindowBuilder,
};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt as AutostartExt};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

struct AppState {
    store: SettingsStore,
    settings: Mutex<DesktopSettings>,
    walker: Mutex<WalkerState>,
    bubble: Mutex<BubbleState>,
    stealth: Mutex<StealthController>,
    backend: Mutex<BackendProcess>,
    boss_hidden: Mutex<bool>,
    last_dhash: Mutex<Option<u64>>,
    last_context_sig: Mutex<String>,
    last_screen_run: Mutex<Option<DateTime<Local>>>,
    screen_cache: Mutex<VecDeque<CachedScreenEntry>>,
    frozen_snip: Mutex<Option<String>>,
    snip_mode: Mutex<String>,
    snip_monitor_region: Mutex<Option<CaptureRegion>>,
    last_snip_region: Mutex<Option<CaptureRegion>>,
    pin_watch_gen: Arc<AtomicU64>,
    pin_watch_active: Arc<AtomicBool>,
    pin_watch_paused: Arc<AtomicBool>,
    pin_watch_last: Mutex<Option<serde_json::Value>>,
    ptt_active: Mutex<bool>,
    active_streak_secs: Mutex<u64>,
    active_timers: Mutex<Vec<ActiveTimer>>,
    mood_state: Mutex<CompanionMoodState>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ActiveTimer {
    id: String,
    kind: String, // "focus" | "reminder" | "snooze"
    label: String,
    duration_secs: u64,
    ends_at_ts: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompanionMoodState {
    date: String,
    headpats_today: u32,
    focus_minutes_today: u32,
    chats_today: u32,
    mood_score: u32, // 0..100
    last_greeting_slot: String,
}

impl Default for CompanionMoodState {
    fn default() -> Self {
        Self {
            date: Local::now().format("%Y-%m-%d").to_string(),
            headpats_today: 0,
            focus_minutes_today: 0,
            chats_today: 0,
            mood_score: 72,
            last_greeting_slot: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CachedScreenEntry {
    captured_at: String,
    window: ActiveWindowInfo,
    running_apps: Vec<String>,
    image: Option<CapturedScreen>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScreenCacheSnapshot {
    frames: Vec<CachedScreenEntry>,
    active_window: ActiveWindowInfo,
    running_apps: Vec<String>,
    now_playing: Option<NowPlayingInfo>,
    total_bytes: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct MonitorInfo {
    index: usize,
    name: String,
    primary: bool,
    work_area: WorkArea,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct BootstrapPayload {
    settings: DesktopSettings,
    api_key: String,
    ws_url: String,
    walker: WalkerState,
    bubble: BubbleState,
    stealth: StealthStatus,
    work_area: WorkArea,
    monitors: Vec<MonitorInfo>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScreenCapturePayload {
    prompt: String,
    window: ActiveWindowInfo,
    running_apps: Vec<String>,
    now_playing: Option<NowPlayingInfo>,
    image: Option<CapturedScreen>,
    scheduled: bool,
}

fn push_ram_screen_cache(
    cache: &Mutex<VecDeque<CachedScreenEntry>>,
    entry: CachedScreenEntry,
    max_frames: u32,
) {
    let cap = max_frames.clamp(1, 5) as usize;
    let mut guard = cache.lock().unwrap();
    guard.push_back(entry);
    while guard.len() > cap {
        guard.pop_front();
    }
}

fn list_monitors(app: &AppHandle) -> Vec<MonitorInfo> {
    let primary_pos = app
        .primary_monitor()
        .ok()
        .flatten()
        .map(|m| (m.position().x, m.position().y));
    let mut out = Vec::new();
    if let Ok(mons) = app.available_monitors() {
        for (idx, mon) in mons.into_iter().enumerate() {
            let scale = mon.scale_factor().max(1.0);
            let wa = mon.work_area();
            let pos = mon.position();
            let is_primary = primary_pos
                .map(|(px, py)| px == pos.x && py == pos.y)
                .unwrap_or(idx == 0);
            let raw_name = mon.name().cloned().unwrap_or_else(|| format!("Monitor {}", idx + 1));
            let w = (wa.size.width as f64 / scale) as f32;
            let h = (wa.size.height as f64 / scale) as f32;
            out.push(MonitorInfo {
                index: idx,
                name: format!(
                    "Monitor {} ({}) — {}×{}{}",
                    idx + 1,
                    raw_name,
                    w.round() as i32,
                    h.round() as i32,
                    if is_primary { " [Primary]" } else { "" }
                ),
                primary: is_primary,
                work_area: WorkArea {
                    x: (wa.position.x as f64 / scale) as f32,
                    y: (wa.position.y as f64 / scale) as f32,
                    width: w,
                    height: h,
                },
            });
        }
    }
    if out.is_empty() {
        out.push(MonitorInfo {
            index: 0,
            name: "Monitor 1 [Primary]".to_string(),
            primary: true,
            work_area: WorkArea::default(),
        });
    }
    out
}

fn current_work_area(app: &AppHandle) -> WorkArea {
    let monitors = list_monitors(app);
    if let Some(state) = app.try_state::<AppState>() {
        if let Ok(cfg) = state.settings.lock() {
            if let Some(idx) = cfg.companion.monitor_index {
                if let Some(m) = monitors.get(idx) {
                    return m.work_area;
                }
            }
        }
    }
    monitors
        .iter()
        .find(|m| m.primary)
        .or_else(|| monitors.first())
        .map(|m| m.work_area)
        .unwrap_or_default()
}

fn work_area_for_point(app: &AppHandle, x: f64, y: f64) -> WorkArea {
    let monitors = list_monitors(app);
    for m in &monitors {
        let wa = &m.work_area;
        if x >= wa.x as f64
            && x <= (wa.x + wa.width) as f64
            && y >= wa.y as f64
            && y <= (wa.y + wa.height) as f64
        {
            return *wa;
        }
    }
    current_work_area(app)
}

fn apply_content_protection_all(app: &AppHandle, protected: bool) {
    for label in ["overlay", "bubble", "settings", "studio"] {
        if let Some(win) = app.get_webview_window(label) {
            let _ = win.set_content_protected(protected);
        }
    }
}

fn position_bubble_above_pet(app: &AppHandle) {
    let Some(bubble) = app.get_webview_window("bubble") else {
        return;
    };
    let default_area = current_work_area(app);
    let bw = 400.0_f64;
    let bh = 320.0_f64;
    let (pet_cx, pet_top_y) = if let Some(pet) = app.get_webview_window("overlay") {
        let scale = pet.scale_factor().unwrap_or(1.0).max(1.0);
        let pos = pet.outer_position().ok();
        let size = pet.inner_size().ok();
        match (pos, size) {
            (Some(p), Some(s)) => (
                p.x as f64 / scale + (s.width as f64 / scale) / 2.0,
                p.y as f64 / scale,
            ),
            _ => (
                default_area.x as f64 + default_area.width as f64 - 140.0,
                default_area.y as f64 + default_area.height as f64 - 124.0,
            ),
        }
    } else {
        (
            default_area.x as f64 + default_area.width as f64 - 140.0,
            default_area.y as f64 + default_area.height as f64 - 124.0,
        )
    };
    let area = work_area_for_point(app, pet_cx, pet_top_y + 40.0);

    let min_x = area.x as f64 + 8.0;
    let max_x = (area.x as f64 + area.width as f64 - bw - 8.0).max(min_x);
    let min_y = area.y as f64 + 8.0;
    let max_y = (area.y as f64 + area.height as f64 - bh - 8.0).max(min_y);
    let bx = (pet_cx - bw / 2.0).clamp(min_x, max_x);
    let by = (pet_top_y - bh - 8.0).clamp(min_y, max_y);
    let _ = bubble.set_position(LogicalPosition::new(bx, by));
}

fn ensure_bubble_window(app: &AppHandle, show_and_focus: bool) -> tauri::Result<()> {
    if let Some(win) = app.get_webview_window("bubble") {
        position_bubble_above_pet(app);
        if show_and_focus {
            let _ = win.show();
            let _ = win.set_focus();
        }
        return Ok(());
    }
    let win = WebviewWindowBuilder::new(
        app,
        "bubble",
        WebviewUrl::App("bubble/index.html".into()),
    )
    .title("Hana Bubble Chat")
    .inner_size(400.0, 320.0)
    .transparent(true)
    .decorations(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .resizable(false)
    .shadow(false)
    .visible(show_and_focus)
    .build()?;

    if let Some(state) = app.try_state::<AppState>() {
        if state.stealth.lock().unwrap().is_active() {
            let _ = win.set_content_protected(true);
        }
    }
    position_bubble_above_pet(app);
    if show_and_focus {
        let _ = win.set_focus();
    }
    Ok(())
}

#[tauri::command]
fn bubble_toggle(app: AppHandle) -> Result<bool, String> {
    if let Some(win) = app.get_webview_window("bubble") {
        if win.is_visible().unwrap_or(false) {
            let _ = win.hide();
            let _ = app.emit("desktop:bubble-visibility", false);
            return Ok(false);
        }
        position_bubble_above_pet(&app);
        let _ = win.show();
        let _ = win.set_focus();
        let _ = app.emit("desktop:bubble-visibility", true);
        return Ok(true);
    }
    ensure_bubble_window(&app, true).map_err(|e| e.to_string())?;
    let _ = app.emit("desktop:bubble-visibility", true);
    Ok(true)
}

#[tauri::command]
fn bubble_open(app: AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("bubble") {
        if win.is_visible().unwrap_or(false) {
            return Ok(());
        }
    }
    ensure_bubble_window(&app, true).map_err(|e| e.to_string())?;
    let _ = app.emit("desktop:bubble-visibility", true);
    Ok(())
}

#[tauri::command]
fn bubble_close(app: AppHandle) {
    if let Some(win) = app.get_webview_window("bubble") {
        let _ = win.hide();
    }
    let _ = app.emit("desktop:bubble-visibility", false);
}

#[tauri::command]
fn pet_set_position(app: AppHandle, x: i32, y: i32) {
    if let Some(win) = app.get_webview_window("overlay") {
        let _ = win.set_position(LogicalPosition::new(x as f64, y as f64));
    }
    if let Some(bubble) = app.get_webview_window("bubble") {
        if bubble.is_visible().unwrap_or(false) {
            position_bubble_above_pet(&app);
        }
    }
}

fn ensure_overlay_window(app: &AppHandle) -> tauri::Result<()> {
    if let Some(win) = app.get_webview_window("overlay") {
        let _ = win.show();
        return Ok(());
    }
    let area = current_work_area(app);
    let (init_w, init_h) = if let Some(state) = app.try_state::<AppState>() {
        let cfg = state.settings.lock().unwrap().clone();
        match cfg.companion.avatar_mode {
            oa_settings::AvatarMode::CompactLive2d => (292.0_f32, 332.0_f32),
            oa_settings::AvatarMode::FullLive2d => (392.0_f32, 452.0_f32),
            oa_settings::AvatarMode::ChibiSprite => {
                let sc = cfg.companion.scale.clamp(0.55, 2.2);
                let sz = (192.0 * sc).round();
                (sz + 12.0, sz)
            }
        }
    } else {
        (204.0_f32, 192.0_f32)
    };
    let init_x = (area.x + area.width - init_w - 80.0).max(area.x);
    let init_y = (area.y + area.height - init_h).max(area.y);

    let win = WebviewWindowBuilder::new(
        app,
        "overlay",
        WebviewUrl::App("overlay/index.html".into()),
    )
    .title("Open Anime Assistant Companion")
    .inner_size(init_w as f64, init_h as f64)
    .position(init_x as f64, init_y as f64)
    .transparent(true)
    .decorations(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .resizable(true)
    .shadow(false)
    .build()?;

    let _ = win.set_ignore_cursor_events(false);
    let _ = win.set_position(LogicalPosition::new(init_x as f64, init_y as f64));
    let app_for_drop = app.clone();
    win.on_window_event(move |event| {
        if let tauri::WindowEvent::DragDrop(dd) = event {
            match dd {
                tauri::DragDropEvent::Enter { .. } | tauri::DragDropEvent::Over { .. } => {
                    let _ = app_for_drop.emit("desktop:file-drag-hover", true);
                }
                tauri::DragDropEvent::Leave => {
                    let _ = app_for_drop.emit("desktop:file-drag-hover", false);
                }
                tauri::DragDropEvent::Drop { paths, .. } => {
                    let _ = app_for_drop.emit("desktop:file-drag-hover", false);
                    if let Some(first) = paths.first().cloned() {
                        let handle = app_for_drop.clone();
                        tauri::async_runtime::spawn(async move {
                            if let Err(err) = handle_dropped_file_path(&handle, first).await {
                                tracing::warn!("Dropped file handling failed: {err}");
                                let _ = ensure_bubble_window(&handle, true);
                                let _ = handle.emit(
                                    "desktop:file-dropped",
                                    serde_json::json!({ "ok": false, "error": err }),
                                );
                            }
                        });
                    }
                }
                _ => {}
            }
        }
    });
    if let Some(state) = app.try_state::<AppState>() {
        if state.stealth.lock().unwrap().is_active() {
            let _ = win.set_content_protected(true);
        }
    }
    Ok(())
}

fn open_settings_window(app: &AppHandle) -> tauri::Result<()> {
    if let Some(win) = app.get_webview_window("settings") {
        let _ = win.show();
        let _ = win.set_focus();
        return Ok(());
    }
    let win = WebviewWindowBuilder::new(
        app,
        "settings",
        WebviewUrl::App("settings/index.html".into()),
    )
    .title("Open Anime Assistant — Desktop Settings")
    .inner_size(760.0, 620.0)
    .min_inner_size(640.0, 500.0)
    .center()
    .build()?;
    if let Some(state) = app.try_state::<AppState>() {
        if state.stealth.lock().unwrap().is_active() {
            let _ = win.set_content_protected(true);
        }
    }
    Ok(())
}

fn open_studio_window(_app: &AppHandle, state: &AppState) -> tauri::Result<()> {
    let cfg = state.settings.lock().unwrap().clone();
    let api_key = state.store.load_api_key();
    let base = cfg.connection.server_url.trim().trim_end_matches('/');
    let mut parsed = match url::Url::parse(base) {
        Ok(u) if matches!(u.scheme(), "http" | "https") => u,
        _ => {
            tracing::warn!("Refusing to open invalid or non-HTTP(S) Studio URL");
            return Ok(());
        }
    };
    if !api_key.is_empty() {
        parsed.query_pairs_mut().append_pair("api_key", api_key.trim());
    }
    let url = parsed.to_string();
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("xdg-open").arg(&url).spawn();
    }
    #[cfg(windows)]
    {
        // Use rundll32 FileProtocolHandler instead of `cmd /C start` so shell metacharacters
        // like `&` in URLs/query strings cannot be interpreted as shell commands.
        let _ = std::process::Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", &url])
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(&url).spawn();
    }
    Ok(())
}

fn custom_sprite_path(store: &SettingsStore, slot: Option<&str>) -> std::path::PathBuf {
    let fname = match slot.unwrap_or("idle") {
        "walk" => "custom_sprite_walk.txt",
        "sit" => "custom_sprite_sit.txt",
        "sleep" => "custom_sprite_sleep.txt",
        "drag" => "custom_sprite_drag.txt",
        "fall" => "custom_sprite_fall.txt",
        "talk" => "custom_sprite_talk.txt",
        _ => "custom_sprite.txt",
    };
    store.settings_path().with_file_name(fname)
}

fn custom_sprite_meta_path(store: &SettingsStore) -> std::path::PathBuf {
    store.settings_path().with_file_name("custom_sprite_meta.json")
}

fn read_sprite_meta(store: &SettingsStore) -> std::collections::HashMap<String, String> {
    std::fs::read_to_string(custom_sprite_meta_path(store))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn write_sprite_meta(
    store: &SettingsStore,
    meta: &std::collections::HashMap<String, String>,
) {
    let path = custom_sprite_meta_path(store);
    if let Ok(json) = serde_json::to_string_pretty(meta) {
        let _ = std::fs::write(path, json);
    }
}

#[tauri::command]
fn pet_save_custom_sprite(
    app: AppHandle,
    state: State<'_, AppState>,
    data_url: String,
    slot: Option<String>,
    file_name: Option<String>,
) -> Result<(), String> {
    let slot_name = slot.as_deref().unwrap_or("idle").to_string();
    let path = custom_sprite_path(&state.store, Some(&slot_name));
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let trimmed = data_url.trim();
    let mut meta = read_sprite_meta(&state.store);
    if trimmed.is_empty() {
        let _ = std::fs::remove_file(&path);
        meta.remove(&slot_name);
    } else {
        if trimmed.len() > 16 * 1024 * 1024 {
            return Err("Sprite image exceeds 16 MB limit.".to_string());
        }
        std::fs::write(&path, trimmed).map_err(|e| e.to_string())?;
        let fname = file_name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("{slot_name}_sprite"));
        meta.insert(slot_name.clone(), fname);
    }
    write_sprite_meta(&state.store, &meta);
    let _ = app.emit(
        "desktop:custom-sprite-updated",
        serde_json::json!({ "slot": slot_name, "dataUrl": trimmed }),
    );
    Ok(())
}

#[tauri::command]
fn pet_load_custom_sprite(
    state: State<'_, AppState>,
    slot: Option<String>,
) -> String {
    let path = custom_sprite_path(&state.store, slot.as_deref());
    std::fs::read_to_string(path).unwrap_or_default()
}

#[tauri::command]
fn pet_sprite_inventory(state: State<'_, AppState>) -> serde_json::Value {
    let meta = read_sprite_meta(&state.store);
    let mut map = serde_json::Map::new();
    for slot in ["idle", "walk", "sit", "talk", "sleep", "drag", "fall"] {
        let path = custom_sprite_path(&state.store, Some(slot));
        let data_url = std::fs::read_to_string(&path).unwrap_or_default();
        let active = !data_url.trim().is_empty();
        let file_name = if active {
            meta.get(slot)
                .cloned()
                .unwrap_or_else(|| format!("custom_{slot}"))
        } else {
            String::new()
        };
        let size_kb = if active {
            // Base64 payload is ~4/3 of raw bytes
            (data_url.len() * 3 / 4) / 1024
        } else {
            0
        };
        map.insert(
            slot.to_string(),
            serde_json::json!({
                "active": active,
                "fileName": file_name,
                "sizeKb": size_kb,
                "dataUrl": data_url,
            }),
        );
    }
    serde_json::Value::Object(map)
}

const SPRITE_SLOTS: [&str; 7] = ["idle", "walk", "sit", "talk", "sleep", "drag", "fall"];

fn user_sprite_packs_dir(store: &SettingsStore) -> std::path::PathBuf {
    store.settings_path().with_file_name("sprite_packs")
}

fn locate_builtin_sprites_dir() -> Option<std::path::PathBuf> {
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("desktop").join("assets").join("sprites"));
        candidates.push(cwd.join("assets").join("sprites"));
        if let Some(p) = cwd.parent() {
            candidates.push(p.join("desktop").join("assets").join("sprites"));
            candidates.push(p.join("assets").join("sprites"));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors().skip(1).take(5) {
            candidates.push(ancestor.join("assets").join("sprites"));
            candidates.push(ancestor.join("desktop").join("assets").join("sprites"));
        }
    }
    candidates.into_iter().find(|p| p.is_dir())
}

fn find_pose_file_in_dir(dir: &std::path::Path, slot: &str) -> Option<std::path::PathBuf> {
    let patterns = [
        format!("{slot}_animated.webp"),
        format!("{slot}_animated.gif"),
        format!("{slot}.webp"),
        format!("{slot}.gif"),
        format!("{slot}.png"),
    ];
    for name in patterns {
        let candidate = dir.join(&name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn encode_sprite_data_url(path: &std::path::Path) -> Result<String, String> {
    use base64::Engine as _;
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    if bytes.len() > 12 * 1024 * 1024 {
        return Err("Sprite image exceeds 12 MB limit.".to_string());
    }
    let mime = match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        _ => "application/octet-stream",
    };
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(format!("data:{mime};base64,{b64}"))
}

fn humanize_pack_name(raw: &str) -> String {
    raw.split(['_', '-'])
        .filter(|s| !s.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn sanitize_pack_id(raw: &str) -> String {
    let clean: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = clean.trim_matches('_').to_string();
    if trimmed.is_empty() {
        "custom_pack".to_string()
    } else {
        trimmed
    }
}

struct DiscoveredSpritePack {
    id: String,
    display_name: String,
    source: &'static str,
    dir: std::path::PathBuf,
    poses: std::collections::HashMap<String, std::path::PathBuf>,
}

fn discover_sprite_packs(store: &SettingsStore) -> Vec<DiscoveredSpritePack> {
    let mut packs = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();

    if let Some(root) = locate_builtin_sprites_dir() {
        // 1. Root directory itself (Hana Default)
        let mut root_poses = std::collections::HashMap::new();
        for slot in SPRITE_SLOTS {
            if let Some(p) = find_pose_file_in_dir(&root, slot) {
                root_poses.insert(slot.to_string(), p);
            }
        }
        if !root_poses.is_empty() {
            seen_ids.insert("hana_default".to_string());
            packs.push(DiscoveredSpritePack {
                id: "hana_default".to_string(),
                display_name: "Hana (Default)".to_string(),
                source: "builtin",
                dir: root.clone(),
                poses: root_poses,
            });
        }

        // 2. Subfolders under desktop/assets/sprites/ (e.g. isekaijoucho_sunflower)
        if let Ok(entries) = std::fs::read_dir(&root) {
            let mut subdirs: Vec<std::path::PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            subdirs.sort();
            for sub in subdirs {
                let Some(name) = sub.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                if name.eq_ignore_ascii_case("frames") || name.starts_with('.') {
                    continue;
                }
                let mut poses = std::collections::HashMap::new();
                for slot in SPRITE_SLOTS {
                    if let Some(p) = find_pose_file_in_dir(&sub, slot) {
                        poses.insert(slot.to_string(), p);
                    }
                }
                if !poses.is_empty() {
                    let id = sanitize_pack_id(name);
                    if seen_ids.insert(id.clone()) {
                        packs.push(DiscoveredSpritePack {
                            id,
                            display_name: humanize_pack_name(name),
                            source: "local",
                            dir: sub,
                            poses,
                        });
                    }
                }
            }
        }
    }

    // 3. User-imported packs in <config_dir>/sprite_packs/
    let user_dir = user_sprite_packs_dir(store);
    if let Ok(entries) = std::fs::read_dir(&user_dir) {
        let mut subdirs: Vec<std::path::PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        subdirs.sort();
        for sub in subdirs {
            let Some(name) = sub.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let mut poses = std::collections::HashMap::new();
            for slot in SPRITE_SLOTS {
                if let Some(p) = find_pose_file_in_dir(&sub, slot) {
                    poses.insert(slot.to_string(), p);
                }
            }
            if !poses.is_empty() {
                let id = format!("user_{}", sanitize_pack_id(name));
                if seen_ids.insert(id.clone()) {
                    packs.push(DiscoveredSpritePack {
                        id,
                        display_name: humanize_pack_name(name),
                        source: "imported",
                        dir: sub,
                        poses,
                    });
                }
            }
        }
    }

    packs
}

#[tauri::command]
fn pet_list_sprite_packs(state: State<'_, AppState>) -> serde_json::Value {
    let (active_pack, persona_map) = state
        .settings
        .lock()
        .map(|s| {
            (
                s.companion.sprite_pack.clone(),
                s.companion.sprite_pack_personas.clone(),
            )
        })
        .unwrap_or_default();
    let packs = discover_sprite_packs(&state.store);
    let items: Vec<serde_json::Value> = packs
        .into_iter()
        .map(|p| {
            let preview_path = p
                .poses
                .get("idle")
                .or_else(|| p.poses.values().next());
            let preview_url = preview_path
                .and_then(|path| encode_sprite_data_url(path).ok())
                .unwrap_or_default();
            let mut pose_names: Vec<String> = p.poses.keys().cloned().collect();
            pose_names.sort();
            let linked_persona = persona_map.get(&p.id).cloned().unwrap_or_default();
            serde_json::json!({
                "id": p.id,
                "displayName": p.display_name,
                "source": p.source,
                "path": p.dir.to_string_lossy(),
                "poseCount": p.poses.len(),
                "poses": pose_names,
                "previewDataUrl": preview_url,
                "active": p.id == active_pack,
                "linkedPersona": linked_persona,
            })
        })
        .collect();
    serde_json::Value::Array(items)
}

#[tauri::command]
fn pet_set_sprite_pack_persona(
    app: AppHandle,
    state: State<'_, AppState>,
    pack_id: String,
    conf_file: String,
) -> Result<(), String> {
    let clean_pack = pack_id.trim().to_string();
    let clean_conf = conf_file.trim().to_string();
    if let Ok(mut cfg) = state.settings.lock() {
        if clean_conf.is_empty() {
            cfg.companion.sprite_pack_personas.remove(&clean_pack);
        } else {
            cfg.companion
                .sprite_pack_personas
                .insert(clean_pack, clean_conf);
        }
        state.store.save(&cfg).map_err(|e| e.to_string())?;
        let _ = app.emit("desktop:settings-updated", &*cfg);
    }
    Ok(())
}

#[tauri::command]
async fn backend_list_character_configs(
    state: State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let cfg = state.settings.lock().unwrap().clone();
    let api_key = state.store.load_api_key();
    let base = cfg.connection.server_url.trim().trim_end_matches('/').to_string();
    let accept_invalid = cfg.connection.accept_self_signed_tls && is_local_server_url(&base);
    let client = reqwest::Client::builder()
        .danger_accept_invalid_certs(accept_invalid)
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    let mut req = client.get(format!("{base}/api/characters/configs"));
    if !api_key.trim().is_empty() {
        req = req.header("Authorization", format!("Bearer {}", api_key.trim()));
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("Failed to fetch character configs: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Backend returned HTTP {}", resp.status()));
    }
    resp.json::<serde_json::Value>()
        .await
        .map_err(|e| format!("Invalid character config response: {e}"))
}

#[tauri::command]
fn pet_apply_sprite_pack(
    app: AppHandle,
    state: State<'_, AppState>,
    pack_id: String,
) -> Result<serde_json::Value, String> {
    let packs = discover_sprite_packs(&state.store);
    let pack = packs
        .into_iter()
        .find(|p| p.id == pack_id)
        .ok_or_else(|| format!("Sprite pack '{pack_id}' not found."))?;

    let mut meta = read_sprite_meta(&state.store);
    let mut applied = 0usize;

    for slot in SPRITE_SLOTS {
        let dest = custom_sprite_path(&state.store, Some(slot));
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        if let Some(src_path) = pack.poses.get(slot) {
            let data_url = encode_sprite_data_url(src_path)?;
            std::fs::write(&dest, &data_url).map_err(|e| e.to_string())?;
            let fname = src_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(slot)
                .to_string();
            meta.insert(slot.to_string(), format!("{}/{}", pack.display_name, fname));
            let _ = app.emit(
                "desktop:custom-sprite-updated",
                serde_json::json!({ "slot": slot, "dataUrl": data_url }),
            );
            applied += 1;
        } else {
            let _ = std::fs::remove_file(&dest);
            meta.remove(slot);
            let _ = app.emit(
                "desktop:custom-sprite-updated",
                serde_json::json!({ "slot": slot, "dataUrl": "" }),
            );
        }
    }
    write_sprite_meta(&state.store, &meta);

    // Persist selected pack ID in settings and auto-switch linked backend persona if configured
    let mut linked_persona = String::new();
    if let Ok(mut cfg) = state.settings.lock() {
        cfg.companion.sprite_pack = pack.id.clone();
        if let Some(p_file) = cfg.companion.sprite_pack_personas.get(&pack.id) {
            linked_persona = p_file.trim().to_string();
        }
        let _ = state.store.save(&cfg);
        let _ = app.emit("desktop:settings-updated", &*cfg);
    }

    if !linked_persona.is_empty() {
        let _ = ensure_bubble_window(&app, false);
        let _ = app.emit(
            "desktop:switch-character-config",
            serde_json::json!({ "file": linked_persona, "packName": pack.display_name }),
        );
    }

    Ok(serde_json::json!({
        "ok": true,
        "packId": pack.id,
        "displayName": pack.display_name,
        "appliedPoses": applied,
        "linkedPersona": linked_persona,
    }))
}

#[tauri::command]
fn pet_import_sprite_pack(
    app: AppHandle,
    state: State<'_, AppState>,
    pack_name: String,
    files: std::collections::HashMap<String, String>,
) -> Result<serde_json::Value, String> {
    use base64::Engine as _;
    let clean_name = sanitize_pack_id(&pack_name);
    let target_dir = user_sprite_packs_dir(&state.store).join(&clean_name);
    std::fs::create_dir_all(&target_dir).map_err(|e| e.to_string())?;

    let mut saved = 0usize;
    for (slot, data_url) in &files {
        if !SPRITE_SLOTS.contains(&slot.as_str()) {
            continue;
        }
        let Some((header, b64)) = data_url.split_once(",") else {
            continue;
        };
        let ext = if header.contains("image/webp") {
            "webp"
        } else if header.contains("image/gif") {
            "gif"
        } else if header.contains("image/png") {
            "png"
        } else {
            continue;
        };
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64.trim())
            .map_err(|e| format!("Invalid base64 for {slot}: {e}"))?;
        if bytes.len() > 12 * 1024 * 1024 {
            return Err(format!("Sprite '{slot}' exceeds 12 MB limit."));
        }
        let dest = target_dir.join(format!("{slot}_animated.{ext}"));
        std::fs::write(&dest, &bytes).map_err(|e| e.to_string())?;
        saved += 1;
    }

    if saved == 0 {
        let _ = std::fs::remove_dir_all(&target_dir);
        return Err("No valid sprite files (idle/walk/sit/talk/sleep/drag/fall) found in folder.".to_string());
    }

    let pack_id = format!("user_{clean_name}");
    pet_apply_sprite_pack(app, state, pack_id)
}

#[tauri::command]
fn os_idle_seconds() -> u64 {
    oa_os::idle::system_idle_seconds()
}

#[tauri::command]
fn pet_set_speaking(app: AppHandle, speaking: bool) {
    let _ = app.emit("desktop:speaking-state", speaking);
}

#[tauri::command]
async fn pet_speak_reaction(
    state: State<'_, AppState>,
    text: String,
) -> Result<String, String> {
    let cfg = state.settings.lock().map_err(|e| e.to_string())?.clone();
    if !cfg.companion.voice_reactions {
        return Ok(String::new());
    }
    let api_key = state.store.load_api_key();
    let client_cfg = ClientConfig {
        server_url: cfg.connection.server_url,
        api_key,
        accept_self_signed_tls: cfg.connection.accept_self_signed_tls,
    };
    oa_client::synthesize_reaction_audio(&client_cfg, &text).await
}

/// Return the physical bounding rectangle of the monitor where the mouse cursor is currently located.
fn cursor_monitor_region(app: &AppHandle) -> Option<CaptureRegion> {
    if let (Ok(cursor), Ok(mons)) = (app.cursor_position(), app.available_monitors()) {
        let cx = cursor.x.round() as i32;
        let cy = cursor.y.round() as i32;
        for mon in mons {
            let pos = mon.position();
            let size = mon.size();
            let right = pos.x + size.width as i32;
            let bottom = pos.y + size.height as i32;
            if cx >= pos.x && cx < right && cy >= pos.y && cy < bottom {
                return Some(CaptureRegion {
                    x: pos.x,
                    y: pos.y,
                    width: size.width,
                    height: size.height,
                });
            }
        }
    }
    app.primary_monitor().ok().flatten().map(|mon| {
        let pos = mon.position();
        let size = mon.size();
        CaptureRegion {
            x: pos.x,
            y: pos.y,
            width: size.width,
            height: size.height,
        }
    })
}

/// Capture only the monitor currently focused by the mouse cursor without hiding/blinking the companion.
async fn perform_screen_capture(
    app: &AppHandle,
    max_resolution: u32,
    window_title_only: bool,
) -> Result<(ActiveWindowInfo, Option<CapturedScreen>), String> {
    let win_info = tokio::task::spawn_blocking(read_active_window)
        .await
        .unwrap_or_default();

    if window_title_only {
        return Ok((win_info, None));
    }

    let region = cursor_monitor_region(app);
    let res = tokio::task::spawn_blocking(move || capture_screen(max_resolution, region))
        .await
        .map_err(|e| format!("Capture task failed: {e}"))?;

    let frame = res?;
    Ok((win_info, Some(frame)))
}

#[tauri::command]
fn desktop_bootstrap(app: AppHandle, state: State<'_, AppState>) -> BootstrapPayload {
    let settings = state.settings.lock().unwrap().clone();
    let api_key = state.store.load_api_key();
    let ws_url = build_ws_url(&settings.connection.server_url, &api_key)
        .unwrap_or_else(|_| "ws://127.0.0.1:12393/client-ws".to_string());
    let walker = state.walker.lock().unwrap().clone();
    let bubble = state.bubble.lock().unwrap().clone();
    let stealth = state.stealth.lock().unwrap().status();
    let work_area = current_work_area(&app);
    let monitors = list_monitors(&app);
    BootstrapPayload {
        settings,
        api_key,
        ws_url,
        walker,
        bubble,
        stealth,
        work_area,
        monitors,
    }
}

#[tauri::command]
fn os_list_monitors(app: AppHandle) -> Vec<MonitorInfo> {
    list_monitors(&app)
}

#[tauri::command]
fn settings_get(state: State<'_, AppState>) -> DesktopSettings {
    state.settings.lock().unwrap().clone()
}

fn sync_autostart_and_shortcuts(app: &AppHandle, cfg: &DesktopSettings) {
    // 1. Sync Launch-at-Login
    let autolaunch = app.autolaunch();
    if cfg.hotkeys.launch_at_login {
        let _ = autolaunch.enable();
    } else {
        let _ = autolaunch.disable();
    }

    // 2. Re-register global shortcuts (best-effort; skips invalid/conflicting bindings)
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();

    let toggle_hk = cfg.hotkeys.toggle_bubble.trim().to_string();
    if !toggle_hk.is_empty() {
        let _ = gs.on_shortcut(toggle_hk.as_str(), |app, _shortcut, event| {
            if event.state == ShortcutState::Pressed {
                let _ = ensure_overlay_window(app);
                let _ = bubble_toggle(app.clone());
            }
        });
    }

    let screen_hk = cfg.hotkeys.capture_screen.trim().to_string();
    if !screen_hk.is_empty() {
        let _ = gs.on_shortcut(screen_hk.as_str(), |app, _shortcut, event| {
            if event.state == ShortcutState::Pressed {
                let _ = ensure_overlay_window(app);
                let _ = app.emit("desktop:trigger-screen-capture", ());
            }
        });
    }

    let boss_hk = cfg.hotkeys.boss_key.trim().to_string();
    if !boss_hk.is_empty() {
        let _ = gs.on_shortcut(boss_hk.as_str(), |app, _shortcut, event| {
            if event.state == ShortcutState::Pressed {
                if let Some(state) = app.try_state::<AppState>() {
                    let _ = stealth_boss_toggle(app.clone(), state);
                }
            }
        });
    }

    let translate_hk = cfg.hotkeys.translate_region.trim().to_string();
    if !translate_hk.is_empty() {
        let _ = gs.on_shortcut(translate_hk.as_str(), |app, _shortcut, event| {
            if event.state == ShortcutState::Pressed {
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(err) = trigger_region_translate_internal(&handle).await {
                        tracing::warn!("Region translate hotkey failed: {err}");
                    }
                });
            }
        });
    }

    let clip_hk = cfg.hotkeys.ask_clipboard.trim().to_string();
    if !clip_hk.is_empty() {
        let _ = gs.on_shortcut(clip_hk.as_str(), |app, _shortcut, event| {
            if event.state == ShortcutState::Pressed {
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = trigger_clipboard_ask_internal(&handle).await;
                });
            }
        });
    }

    let ptt_hk = cfg.hotkeys.push_to_talk.trim().to_string();
    let ptt_mode = cfg.hotkeys.push_to_talk_mode.clone();
    if !ptt_hk.is_empty() {
        let _ = gs.on_shortcut(ptt_hk.as_str(), move |app, _shortcut, event| {
            let _ = ensure_overlay_window(app);
            let _ = ensure_bubble_window(app, false);
            if ptt_mode == "hold" {
                match event.state {
                    ShortcutState::Pressed => {
                        if let Some(state) = app.try_state::<AppState>() {
                            *state.ptt_active.lock().unwrap() = true;
                        }
                        let _ = app.emit("desktop:ptt-start", ());
                    }
                    ShortcutState::Released => {
                        if let Some(state) = app.try_state::<AppState>() {
                            *state.ptt_active.lock().unwrap() = false;
                        }
                        let _ = app.emit("desktop:ptt-stop", ());
                    }
                }
            } else if event.state == ShortcutState::Pressed {
                if let Some(state) = app.try_state::<AppState>() {
                    let mut active = state.ptt_active.lock().unwrap();
                    *active = !*active;
                    let is_on = *active;
                    drop(active);
                    if is_on {
                        let _ = app.emit("desktop:ptt-start", ());
                    } else {
                        let _ = app.emit("desktop:ptt-stop", ());
                    }
                }
            }
        });
    }
}

fn maybe_autostart_backend(cfg: &DesktopSettings, state: &AppState) {
    if !cfg.connection.auto_start_backend || !is_local_server_url(&cfg.connection.server_url) {
        return;
    }
    if let Ok(cwd) = std::env::current_dir() {
        if let Some(root) = find_backend_root(&cwd) {
            if let Err(err) = state.backend.lock().unwrap().start(&root) {
                tracing::warn!("Could not auto-start local Python backend: {err}");
            }
        }
    }
}

#[tauri::command]
fn settings_save(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: DesktopSettings,
) -> Result<DesktopSettings, String> {
    let saved = state.store.save(&settings).map_err(|e| e.to_string())?;
    let prev_proactive = state.settings.lock().unwrap().screen_read.proactive_comment;
    {
        let mut guard = state.settings.lock().unwrap();
        *guard = saved.clone();
    }
    if !prev_proactive && saved.screen_read.proactive_comment {
        // Reset timer cleanly when user toggles Proactive Speaking ON
        *state.last_screen_run.lock().unwrap() = Some(Local::now());
    }
    {
        let mut walker = state.walker.lock().unwrap();
        walker.walk_enabled = saved.companion.walk_enabled;
        walker.walk_speed = saved.companion.walk_speed;
        walker.pause_on_hover = saved.companion.pause_on_hover;
    }
    {
        let mut bubble = state.bubble.lock().unwrap();
        bubble.auto_dismiss_secs = saved.bubble.auto_dismiss_secs;
    }
    // Sync Stealth controller with saved toggle
    let stealth_status = {
        let mut stealth = state.stealth.lock().unwrap();
        if saved.stealth.enabled && !stealth.is_active() {
            stealth.arm(saved.stealth.duration_minutes);
        } else if !saved.stealth.enabled && stealth.is_active() {
            stealth.disarm();
        }
        stealth.status()
    };
    apply_content_protection_all(&app, stealth_status.active);
    sync_autostart_and_shortcuts(&app, &saved);
    maybe_autostart_backend(&saved, &state);
    let _ = app.emit("desktop:stealth-updated", &stealth_status);
    let _ = app.emit("desktop:settings-updated", &saved);
    Ok(saved)
}

#[tauri::command]
fn api_key_get(state: State<'_, AppState>) -> String {
    state.store.load_api_key()
}

#[tauri::command]
fn api_key_set(app: AppHandle, state: State<'_, AppState>, api_key: String) -> Result<(), String> {
    state.store.save_api_key(&api_key).map_err(|e| e.to_string())?;
    let settings = state.settings.lock().unwrap().clone();
    let ws_url = build_ws_url(&settings.connection.server_url, &api_key)
        .unwrap_or_else(|_| "ws://127.0.0.1:12393/client-ws".to_string());
    let _ = app.emit("desktop:ws-url-updated", ws_url);
    Ok(())
}

#[tauri::command]
async fn settings_test_connection(
    server_url: String,
    api_key: String,
    accept_self_signed_tls: bool,
) -> ConnectionTestResult {
    test_connection(&ClientConfig {
        server_url,
        api_key,
        accept_self_signed_tls,
    })
    .await
}

#[tauri::command]
async fn screen_capture_now(
    app: AppHandle,
    state: State<'_, AppState>,
    prompt: Option<String>,
) -> Result<ScreenCapturePayload, String> {
    let cfg = state.settings.lock().unwrap().screen_read.clone();
    let (win_info, frame) =
        perform_screen_capture(&app, cfg.max_resolution, cfg.window_title_only).await?;
    let running_apps = if cfg.include_running_apps {
        tokio::task::spawn_blocking(|| read_running_apps(12))
            .await
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let now_playing = if cfg.include_now_playing {
        tokio::task::spawn_blocking(read_now_playing)
            .await
            .ok()
            .flatten()
    } else {
        None
    };
    if let Some(ref f) = frame {
        *state.last_dhash.lock().unwrap() = Some(f.dhash);
    }
    push_ram_screen_cache(
        &state.screen_cache,
        CachedScreenEntry {
            captured_at: Local::now().format("%H:%M:%S").to_string(),
            window: win_info.clone(),
            running_apps: running_apps.clone(),
            image: frame.clone(),
        },
        cfg.cache_frames,
    );
    let default_prompt = if win_info.title.is_empty() {
        "Take a quick look at my current screen and let me know if I need anything.".to_string()
    } else {
        format!(
            "Here is my current screen (active window: {}). What do you see?",
            win_info.title
        )
    };
    Ok(ScreenCapturePayload {
        prompt: prompt.unwrap_or(default_prompt),
        window: win_info,
        running_apps,
        now_playing,
        image: frame,
        scheduled: false,
    })
}

#[tauri::command]
async fn os_now_playing() -> Option<NowPlayingInfo> {
    tokio::task::spawn_blocking(read_now_playing)
        .await
        .ok()
        .flatten()
}

#[tauri::command]
async fn screen_cache_get(state: State<'_, AppState>) -> Result<ScreenCacheSnapshot, String> {
    let (include_apps, include_media) = {
        let sr = &state.settings.lock().unwrap().screen_read;
        (sr.include_running_apps, sr.include_now_playing)
    };
    let active_window = tokio::task::spawn_blocking(read_active_window)
        .await
        .unwrap_or_default();
    let running_apps = if include_apps {
        tokio::task::spawn_blocking(|| read_running_apps(12))
            .await
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let now_playing = if include_media {
        tokio::task::spawn_blocking(read_now_playing)
            .await
            .ok()
            .flatten()
    } else {
        None
    };
    let frames: Vec<CachedScreenEntry> = state
        .screen_cache
        .lock()
        .unwrap()
        .iter()
        .cloned()
        .collect();
    let total_bytes = frames
        .iter()
        .filter_map(|e| e.image.as_ref().map(|i| i.byte_len))
        .sum();
    Ok(ScreenCacheSnapshot {
        frames,
        active_window,
        running_apps,
        now_playing,
        total_bytes,
    })
}

#[tauri::command]
fn screen_cache_clear(state: State<'_, AppState>) -> usize {
    let mut guard = state.screen_cache.lock().unwrap();
    let cleared = guard.len();
    guard.clear();
    *state.last_dhash.lock().unwrap() = None;
    cleared
}

#[tauri::command]
async fn proactive_trigger_now(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let sr = state.settings.lock().unwrap().screen_read.clone();
    let _ = ensure_bubble_window(&app, false);
    if sr.cron_enabled {
        let (win_info, frame) =
            perform_screen_capture(&app, sr.max_resolution, sr.window_title_only).await?;
        let running_apps = if sr.include_running_apps {
            tokio::task::spawn_blocking(|| read_running_apps(12))
                .await
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let now_playing = if sr.include_now_playing {
            tokio::task::spawn_blocking(read_now_playing)
                .await
                .ok()
                .flatten()
        } else {
            None
        };
        if let Some(ref f) = frame {
            *state.last_dhash.lock().unwrap() = Some(f.dhash);
        }
        push_ram_screen_cache(
            &state.screen_cache,
            CachedScreenEntry {
                captured_at: Local::now().format("%H:%M:%S").to_string(),
                window: win_info.clone(),
                running_apps: running_apps.clone(),
                image: frame.clone(),
            },
            sr.cache_frames,
        );
        let media_note = now_playing
            .as_ref()
            .map(|m| m.summary())
            .filter(|s| !s.is_empty())
            .map(|s| format!(" | now playing: {s}"))
            .unwrap_or_default();
        let payload = ScreenCapturePayload {
            prompt: format!(
                "[Proactive Screen Glance — active window: {}{}] React naturally in 1–2 short, casual sentences ONLY to what is visible on screen right now (or the song playing). Do not mention unrelated background apps, old coding projects, or call the user Hana.",
                if win_info.title.is_empty() { "Unknown" } else { &win_info.title },
                media_note
            ),
            window: win_info,
            running_apps,
            now_playing,
            image: frame,
            scheduled: true,
        };
        let _ = app.emit("desktop:screen-captured", &payload);
        Ok("Triggered proactive screen comment.".to_string())
    } else {
        let win_info = tokio::task::spawn_blocking(read_active_window)
            .await
            .unwrap_or_default();
        let now_playing = if sr.include_now_playing {
            tokio::task::spawn_blocking(read_now_playing)
                .await
                .ok()
                .flatten()
        } else {
            None
        };
        let _ = app.emit(
            "desktop:proactive-speak",
            serde_json::json!({
                "mode": "ai-speak-signal",
                "window": win_info,
                "nowPlaying": now_playing,
            }),
        );
        Ok("Triggered proactive speak signal.".to_string())
    }
}

#[tauri::command]
fn stealth_status(state: State<'_, AppState>) -> StealthStatus {
    state.stealth.lock().unwrap().status()
}

#[tauri::command]
fn stealth_arm(
    app: AppHandle,
    state: State<'_, AppState>,
    duration_minutes: u32,
) -> StealthStatus {
    let status = {
        let mut stealth = state.stealth.lock().unwrap();
        stealth.arm(duration_minutes);
        stealth.status()
    };
    apply_content_protection_all(&app, true);
    let _ = app.emit("desktop:stealth-updated", &status);
    status
}

#[tauri::command]
fn stealth_disarm(app: AppHandle, state: State<'_, AppState>) -> StealthStatus {
    let status = {
        let mut stealth = state.stealth.lock().unwrap();
        stealth.disarm();
        stealth.status()
    };
    apply_content_protection_all(&app, false);
    if !*state.boss_hidden.lock().unwrap() {
        if let Some(w) = app.get_webview_window("overlay") {
            let _ = w.show();
        }
    }
    let _ = app.emit("desktop:stealth-updated", &status);
    status
}

#[tauri::command]
fn stealth_boss_toggle(app: AppHandle, state: State<'_, AppState>) -> bool {
    let mut hidden = state.boss_hidden.lock().unwrap();
    *hidden = !*hidden;
    for label in ["overlay", "settings", "studio"] {
        if let Some(w) = app.get_webview_window(label) {
            if *hidden {
                let _ = w.hide();
            } else if label == "overlay" {
                let _ = w.show();
            }
        }
    }
    *hidden
}

#[tauri::command]
fn pet_set_hover(_app: AppHandle, _hovering: bool) {
    // Compact moving window is always interactive on the pet/bubble without blocking the desktop.
}

#[tauri::command]
fn pet_set_window_rect(app: AppHandle, x: i32, y: i32, width: u32, height: u32) {
    if let Some(win) = app.get_webview_window("overlay") {
        let target_w = width.max(100) as f64;
        let target_h = height.max(100) as f64;
        let cur_h = win
            .inner_size()
            .ok()
            .map(|s| s.height as f64 / win.scale_factor().unwrap_or(1.0).max(1.0))
            .unwrap_or(target_h);
        if target_h > cur_h {
            // Expanding upward: move up first, then resize so WM doesn't clamp & bounce.
            let _ = win.set_position(LogicalPosition::new(x as f64, y as f64));
            let _ = win.set_size(LogicalSize::new(target_w, target_h));
        } else {
            // Shrinking or walking: resize first, then position cleanly.
            let _ = win.set_size(LogicalSize::new(target_w, target_h));
            let _ = win.set_position(LogicalPosition::new(x as f64, y as f64));
        }
    }
}

#[tauri::command]
fn pet_toggle_walk(app: AppHandle, state: State<'_, AppState>) -> Result<bool, String> {
    let mut cfg = state.settings.lock().unwrap().clone();
    cfg.companion.walk_enabled = !cfg.companion.walk_enabled;
    let saved = settings_save(app, state, cfg)?;
    Ok(saved.companion.walk_enabled)
}

#[tauri::command]
fn studio_open(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    open_studio_window(&app, &state).map_err(|e| e.to_string())
}

#[tauri::command]
fn settings_open(app: AppHandle) -> Result<(), String> {
    open_settings_window(&app).map_err(|e| e.to_string())
}

#[tauri::command]
fn app_quit(app: AppHandle, state: State<'_, AppState>) {
    state.backend.lock().unwrap().stop();
    app.exit(0);
}

// ---------------------------------------------------------------------------
// Phase 2: Screen Region Translator (Snip Overlay -> RAM Crop -> Backend)
// ---------------------------------------------------------------------------
async fn trigger_region_translate_internal_with_mode(
    app: &AppHandle,
    mode: &str,
) -> Result<(), String> {
    let Some(state) = app.try_state::<AppState>() else {
        return Err("AppState unavailable".to_string());
    };
    let region = cursor_monitor_region(app);
    let captured = tokio::task::spawn_blocking(move || capture_screen(2560, region))
        .await
        .map_err(|e| format!("Capture task failed: {e}"))??;

    *state.frozen_snip.lock().unwrap() = Some(captured.data_url);
    *state.snip_mode.lock().unwrap() = mode.to_string();
    *state.snip_monitor_region.lock().unwrap() = region;

    // Close existing snip window if any
    if let Some(existing) = app.get_webview_window("snip") {
        let _ = existing.close();
    }

    let (x, y, w, h) = cursor_monitor_logical_rect(app);

    let win = WebviewWindowBuilder::new(app, "snip", WebviewUrl::App("snip/index.html".into()))
        .title("Screen Region Translator")
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .position(x, y)
        .inner_size(w, h)
        .build()
        .map_err(|e| format!("Failed to open snip overlay: {e}"))?;
    let app_for_cleanup = app.clone();
    win.on_window_event(move |event| {
        if matches!(event, tauri::WindowEvent::Destroyed) {
            if let Some(st) = app_for_cleanup.try_state::<AppState>() {
                *st.frozen_snip.lock().unwrap() = None;
            }
        }
    });
    let _ = win.set_focus();
    Ok(())
}

async fn trigger_region_translate_internal(app: &AppHandle) -> Result<(), String> {
    trigger_region_translate_internal_with_mode(app, "once").await
}

/// Return logical `(x, y, width, height)` for the monitor currently under the cursor (HiDPI-safe).
fn cursor_monitor_logical_rect(app: &AppHandle) -> (f64, f64, f64, f64) {
    let to_logical = |mon: &tauri::Monitor| -> (f64, f64, f64, f64) {
        let scale = mon.scale_factor().max(0.5);
        let pos = mon.position();
        let size = mon.size();
        (
            f64::from(pos.x) / scale,
            f64::from(pos.y) / scale,
            f64::from(size.width) / scale,
            f64::from(size.height) / scale,
        )
    };
    if let (Ok(cursor), Ok(mons)) = (app.cursor_position(), app.available_monitors()) {
        let cx = cursor.x.round() as i32;
        let cy = cursor.y.round() as i32;
        for mon in &mons {
            let pos = mon.position();
            let size = mon.size();
            if cx >= pos.x
                && cx < pos.x + size.width as i32
                && cy >= pos.y
                && cy < pos.y + size.height as i32
            {
                return to_logical(mon);
            }
        }
    }
    if let Ok(Some(mon)) = app.primary_monitor() {
        return to_logical(&mon);
    }
    let wa = current_work_area(app);
    (
        f64::from(wa.x),
        f64::from(wa.y),
        f64::from(wa.width),
        f64::from(wa.height),
    )
}

#[tauri::command]
fn ptt_reset(app: AppHandle, state: State<'_, AppState>) {
    *state.ptt_active.lock().unwrap() = false;
    let _ = app.emit("desktop:ptt-stop", ());
}

#[tauri::command]
async fn start_region_translate(app: AppHandle) -> Result<(), String> {
    trigger_region_translate_internal(&app).await
}

#[tauri::command]
fn snip_get_frozen_screenshot(state: State<'_, AppState>) -> String {
    state
        .frozen_snip
        .lock()
        .unwrap()
        .clone()
        .unwrap_or_default()
}

#[tauri::command]
fn snip_get_session(state: State<'_, AppState>) -> serde_json::Value {
    let data_url = state
        .frozen_snip
        .lock()
        .unwrap()
        .clone()
        .unwrap_or_default();
    let mode = state.snip_mode.lock().unwrap().clone();
    serde_json::json!({ "dataUrl": data_url, "mode": mode })
}

#[tauri::command]
async fn start_pin_watch_region(app: AppHandle) -> Result<(), String> {
    trigger_region_translate_internal_with_mode(&app, "watch").await
}

fn compute_physical_subregion(
    mon: Option<CaptureRegion>,
    nx: f64,
    ny: f64,
    nw: f64,
    nh: f64,
) -> Option<CaptureRegion> {
    let base = mon?;
    let rx = base.x + (nx.clamp(0.0, 1.0) * f64::from(base.width)).floor() as i32;
    let ry = base.y + (ny.clamp(0.0, 1.0) * f64::from(base.height)).floor() as i32;
    let rw = ((nw.clamp(0.0, 1.0) * f64::from(base.width)).round() as u32)
        .max(24)
        .min(base.width.saturating_sub((rx - base.x).max(0) as u32));
    let rh = ((nh.clamp(0.0, 1.0) * f64::from(base.height)).round() as u32)
        .max(24)
        .min(base.height.saturating_sub((ry - base.y).max(0) as u32));
    Some(CaptureRegion {
        x: rx,
        y: ry,
        width: rw,
        height: rh,
    })
}

fn ensure_subtitle_window(app: &AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("subtitle") {
        let _ = win.show();
        return Ok(());
    }
    let (mx, my, mw, mh) = cursor_monitor_logical_rect(app);
    let sub_w = 560.0_f64.min(mw - 40.0).max(320.0);
    let sub_h = 128.0_f64;
    let sx = mx + (mw - sub_w) * 0.5;
    let sy = my + mh - sub_h - 68.0;

    let win = WebviewWindowBuilder::new(
        app,
        "subtitle",
        WebviewUrl::App("subtitle/index.html".into()),
    )
    .title("Live Screen Subtitles")
    .decorations(false)
    .transparent(true)
    .always_on_top(true)
    .skip_taskbar(true)
    .resizable(true)
    .shadow(false)
    .position(sx, sy)
    .inner_size(sub_w, sub_h)
    .build()
    .map_err(|e| format!("Failed to open subtitle window: {e}"))?;

    let app_stop = app.clone();
    win.on_window_event(move |ev| {
        if matches!(ev, tauri::WindowEvent::Destroyed) {
            if let Some(st) = app_stop.try_state::<AppState>() {
                st.pin_watch_gen.fetch_add(1, Ordering::SeqCst);
                st.pin_watch_active.store(false, Ordering::SeqCst);
            }
        }
    });
    Ok(())
}

fn start_pin_watch_loop(app: AppHandle, region: CaptureRegion) -> Result<(), String> {
    let Some(state) = app.try_state::<AppState>() else {
        return Err("AppState unavailable".to_string());
    };
    let my_gen = state.pin_watch_gen.fetch_add(1, Ordering::SeqCst) + 1;
    state.pin_watch_active.store(true, Ordering::SeqCst);
    state.pin_watch_paused.store(false, Ordering::SeqCst);
    *state.last_snip_region.lock().unwrap() = Some(region);

    ensure_subtitle_window(&app)?;

    let gen_ref = Arc::clone(&state.pin_watch_gen);
    let active_ref = Arc::clone(&state.pin_watch_active);
    let paused_ref = Arc::clone(&state.pin_watch_paused);

    tauri::async_runtime::spawn(async move {
        let mut prev_hash: Option<u64> = None;
        let mut ticker = tokio::time::interval(Duration::from_millis(1800));
        loop {
            ticker.tick().await;
            if gen_ref.load(Ordering::SeqCst) != my_gen {
                break;
            }
            if paused_ref.load(Ordering::SeqCst) {
                continue;
            }
            let Some(st) = app.try_state::<AppState>() else {
                break;
            };
            if st.stealth.lock().unwrap().is_active() {
                continue;
            }
            let idle_s = tokio::task::spawn_blocking(os_idle_seconds)
                .await
                .unwrap_or(0);
            if idle_s > 180 {
                continue;
            }

            let cap = tokio::task::spawn_blocking(move || capture_screen(1024, Some(region)))
                .await
                .ok()
                .and_then(|r| r.ok());
            let Some(frame) = cap else {
                continue;
            };
            if !is_screen_changed(prev_hash, frame.dhash, 3) {
                continue;
            }
            prev_hash = Some(frame.dhash);

            let cfg = st.settings.lock().unwrap().clone();
            let api_key = st.store.load_api_key();
            let base = cfg.connection.server_url.trim().trim_end_matches('/').to_string();
            let target_lang = cfg.screen_read.translate_target_lang.clone();

            let _ = app.emit(
                "desktop:subtitle-updated",
                serde_json::json!({ "status": "translating", "targetLang": target_lang }),
            );

            let accept_invalid = cfg.connection.accept_self_signed_tls && is_local_server_url(&base);
            let Ok(client) = reqwest::Client::builder()
                .danger_accept_invalid_certs(accept_invalid)
                .timeout(Duration::from_secs(60))
                .build()
            else {
                continue;
            };

            let mut req = client
                .post(format!("{base}/api/translate/region"))
                .json(&serde_json::json!({
                    "image_data_url": frame.data_url,
                    "target_lang": target_lang,
                }));
            if !api_key.trim().is_empty() {
                req = req.header("Authorization", format!("Bearer {}", api_key.trim()));
            }

            match req.send().await {
                Ok(resp) if resp.status().is_success() => {
                    if let Ok(json) = resp.json::<serde_json::Value>().await {
                        if gen_ref.load(Ordering::SeqCst) != my_gen {
                            break;
                        }
                        let payload = serde_json::json!({
                            "status": "ok",
                            "originalText": json.get("original_text").and_then(|v| v.as_str()).unwrap_or(""),
                            "translatedText": json.get("translated_text").and_then(|v| v.as_str()).unwrap_or(""),
                            "targetLang": target_lang,
                        });
                        *st.pin_watch_last.lock().unwrap() = Some(payload.clone());
                        let _ = app.emit("desktop:subtitle-updated", &payload);
                    }
                }
                Ok(resp) => {
                    let _ = app.emit(
                        "desktop:subtitle-updated",
                        serde_json::json!({
                            "status": "error",
                            "error": format!("Backend HTTP {}", resp.status()),
                        }),
                    );
                }
                Err(e) => {
                    let _ = app.emit(
                        "desktop:subtitle-updated",
                        serde_json::json!({
                            "status": "error",
                            "error": format!("Translation request failed: {e}"),
                        }),
                    );
                }
            }
        }
        if gen_ref.load(Ordering::SeqCst) == my_gen {
            active_ref.store(false, Ordering::SeqCst);
        }
    });
    Ok(())
}

#[tauri::command]
fn submit_pin_watch_region(
    app: AppHandle,
    state: State<'_, AppState>,
    nx: f64,
    ny: f64,
    nw: f64,
    nh: f64,
) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("snip") {
        let _ = win.close();
    }
    *state.frozen_snip.lock().unwrap() = None;
    let mon = *state.snip_monitor_region.lock().unwrap();
    let sub = compute_physical_subregion(mon, nx, ny, nw, nh)
        .ok_or_else(|| "Could not determine monitor bounds for pinned watch region.".to_string())?;
    start_pin_watch_loop(app, sub)
}

#[tauri::command]
fn pin_last_region_watch(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let reg = (*state.last_snip_region.lock().unwrap())
        .ok_or_else(|| "No recent snipped region to pin.".to_string())?;
    start_pin_watch_loop(app, reg)
}

#[tauri::command]
fn set_pin_watch_paused(app: AppHandle, state: State<'_, AppState>, paused: bool) {
    state.pin_watch_paused.store(paused, Ordering::SeqCst);
    if paused {
        let _ = app.emit(
            "desktop:subtitle-updated",
            serde_json::json!({ "status": "paused" }),
        );
    }
}

#[tauri::command]
fn stop_pin_watch(app: AppHandle, state: State<'_, AppState>) {
    state.pin_watch_gen.fetch_add(1, Ordering::SeqCst);
    state.pin_watch_active.store(false, Ordering::SeqCst);
    state.pin_watch_paused.store(false, Ordering::SeqCst);
    if let Some(win) = app.get_webview_window("subtitle") {
        let _ = win.close();
    }
}

#[tauri::command]
fn pin_watch_status(state: State<'_, AppState>) -> serde_json::Value {
    serde_json::json!({
        "active": state.pin_watch_active.load(Ordering::SeqCst),
        "paused": state.pin_watch_paused.load(Ordering::SeqCst),
        "lastPayload": state.pin_watch_last.lock().unwrap().clone(),
    })
}

// ---------------------------------------------------------------------------
// Feature 3: Drag-and-Drop File Analysis onto Desktop Companion
// ---------------------------------------------------------------------------
async fn handle_dropped_file_path(
    app: &AppHandle,
    path: std::path::PathBuf,
) -> Result<(), String> {
    use base64::Engine as _;
    let Some(state) = app.try_state::<AppState>() else {
        return Err("AppState unavailable".to_string());
    };
    if !path.is_file() {
        return Err("Please drop a single file (folders are imported via Settings → Animations).".to_string());
    }
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("dropped_file")
        .to_string();
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let bytes = std::fs::read(&path).map_err(|e| format!("Could not read file: {e}"))?;
    if bytes.len() > 10 * 1024 * 1024 {
        return Err("Dropped file exceeds 10 MB limit.".to_string());
    }

    let _ = ensure_bubble_window(app, true);

    if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif") {
        let mime = match ext.as_str() {
            "png" => "image/png",
            "webp" => "image/webp",
            "gif" => "image/gif",
            _ => "image/jpeg",
        };
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        let data_url = format!("data:{mime};base64,{b64}");
        let _ = app.emit(
            "desktop:file-dropped",
            serde_json::json!({
                "ok": true,
                "kind": "image",
                "fileName": file_name,
                "dataUrl": data_url,
            }),
        );
        return Ok(());
    }

    if matches!(
        ext.as_str(),
        "txt" | "md" | "py" | "rs" | "js" | "ts" | "tsx" | "jsx" | "json" | "yaml" | "yml"
            | "toml" | "html" | "css" | "log" | "csv" | "sh" | "sql" | "xml"
    ) {
        let raw_text = String::from_utf8_lossy(&bytes);
        let clipped: String = raw_text.chars().take(12000).collect();
        let _ = app.emit(
            "desktop:file-dropped",
            serde_json::json!({
                "ok": true,
                "kind": "text",
                "fileName": file_name,
                "text": clipped,
            }),
        );
        return Ok(());
    }

    // Office / PDF documents -> backend POST /api/analyze/document
    let cfg = state.settings.lock().unwrap().clone();
    let api_key = state.store.load_api_key();
    let base = cfg.connection.server_url.trim().trim_end_matches('/').to_string();
    let accept_invalid = cfg.connection.accept_self_signed_tls && is_local_server_url(&base);
    let client = reqwest::Client::builder()
        .danger_accept_invalid_certs(accept_invalid)
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| e.to_string())?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    let mut req = client
        .post(format!("{base}/api/analyze/document"))
        .json(&serde_json::json!({
            "filename": file_name,
            "data_base64": b64,
        }));
    if !api_key.trim().is_empty() {
        req = req.header("Authorization", format!("Bearer {}", api_key.trim()));
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("Document upload failed: {e}"))?;
    if !resp.status().is_success() {
        let detail = resp.text().await.unwrap_or_default();
        return Err(format!("Could not extract document: {detail}"));
    }
    let parsed: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("Invalid document analysis response: {e}"))?;
    let extracted = parsed
        .get("text")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let _ = app.emit(
        "desktop:file-dropped",
        serde_json::json!({
            "ok": true,
            "kind": "document",
            "fileName": file_name,
            "text": extracted,
        }),
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// Feature 4: Glass Right-Click Quick Action Menu
// ---------------------------------------------------------------------------
#[tauri::command]
fn quickmenu_open(app: AppHandle) -> Result<(), String> {
    if let Some(existing) = app.get_webview_window("quickmenu") {
        let _ = existing.close();
    }
    let (mx, my, mw, mh) = cursor_monitor_logical_rect(&app);
    let menu_w = 228.0_f64;
    let menu_h = 370.0_f64;

    // Position near the cursor (converted to logical coords) clamped inside the monitor
    let (mut px, mut py) = (mx + mw - menu_w - 24.0, my + mh - menu_h - 80.0);
    if let (Ok(cursor), Ok(mons)) = (app.cursor_position(), app.available_monitors()) {
        let cx = cursor.x.round() as i32;
        let cy = cursor.y.round() as i32;
        let scale = mons
            .iter()
            .find(|m| {
                let p = m.position();
                let s = m.size();
                cx >= p.x && cx < p.x + s.width as i32 && cy >= p.y && cy < p.y + s.height as i32
            })
            .map(|m| m.scale_factor().max(0.5))
            .unwrap_or(1.0);
        px = (cursor.x / scale) - menu_w * 0.5;
        py = (cursor.y / scale) - menu_h - 10.0;
    }
    px = px.clamp(mx + 8.0, (mx + mw - menu_w - 8.0).max(mx + 8.0));
    py = py.clamp(my + 8.0, (my + mh - menu_h - 8.0).max(my + 8.0));

    let win = WebviewWindowBuilder::new(
        &app,
        "quickmenu",
        WebviewUrl::App("quickmenu/index.html".into()),
    )
    .title("Quick Actions")
    .decorations(false)
    .transparent(true)
    .always_on_top(true)
    .skip_taskbar(true)
    .resizable(false)
    .shadow(false)
    .position(px, py)
    .inner_size(menu_w, menu_h)
    .build()
    .map_err(|e| format!("Failed to open quick menu: {e}"))?;
    let _ = win.set_focus();
    Ok(())
}

#[tauri::command]
fn quickmenu_close(app: AppHandle) {
    if let Some(win) = app.get_webview_window("quickmenu") {
        let _ = win.close();
    }
}

#[tauri::command]
fn ptt_toggle_command(app: AppHandle, state: State<'_, AppState>) {
    let _ = ensure_overlay_window(&app);
    let _ = ensure_bubble_window(&app, false);
    let mut active = state.ptt_active.lock().unwrap();
    *active = !*active;
    let is_on = *active;
    drop(active);
    if is_on {
        let _ = app.emit("desktop:ptt-start", ());
    } else {
        let _ = app.emit("desktop:ptt-stop", ());
    }
}

#[tauri::command]
fn trigger_screen_ask_now(app: AppHandle) {
    let _ = ensure_overlay_window(&app);
    let _ = ensure_bubble_window(&app, true);
    let _ = app.emit("desktop:trigger-screen-capture", ());
}

// ---------------------------------------------------------------------------
// Focus Timer, Local Reminders & Wall-Clock Alarm Clock
// ---------------------------------------------------------------------------
fn alarm_matches_weekday(repeat: &str, wd: Weekday) -> bool {
    match repeat {
        "weekdays" => !matches!(wd, Weekday::Sat | Weekday::Sun),
        "weekends" => matches!(wd, Weekday::Sat | Weekday::Sun),
        _ => true,
    }
}

#[tauri::command]
fn timer_list(state: State<'_, AppState>) -> Vec<serde_json::Value> {
    let now_ts = Local::now().timestamp();
    state
        .active_timers
        .lock()
        .unwrap()
        .iter()
        .map(|t| {
            let rem = (t.ends_at_ts - now_ts).max(0);
            serde_json::json!({
                "id": t.id,
                "kind": t.kind,
                "label": t.label,
                "durationSecs": t.duration_secs,
                "remainingSecs": rem,
            })
        })
        .collect()
}

#[tauri::command]
fn timer_start(
    app: AppHandle,
    state: State<'_, AppState>,
    kind: String,
    label: String,
    duration_secs: u64,
) -> Result<serde_json::Value, String> {
    let secs = duration_secs.clamp(5, 24 * 3600);
    let clean_kind = match kind.as_str() {
        "focus" | "reminder" | "snooze" => kind,
        _ => "reminder".to_string(),
    };
    let clean_label = if label.trim().is_empty() {
        if clean_kind == "focus" {
            "Focus Session".to_string()
        } else {
            "Reminder".to_string()
        }
    } else {
        label.trim().chars().take(120).collect()
    };
    let now = Local::now();
    let id = format!("tmr_{}", now.timestamp_millis());
    let entry = ActiveTimer {
        id: id.clone(),
        kind: clean_kind.clone(),
        label: clean_label.clone(),
        duration_secs: secs,
        ends_at_ts: now.timestamp() + secs as i64,
    };
    {
        let mut timers = state.active_timers.lock().unwrap();
        // Replace existing focus timer if starting a new focus session
        if clean_kind == "focus" {
            timers.retain(|t| t.kind != "focus");
        }
        timers.push(entry);
    }
    let payload = serde_json::json!({
        "id": id,
        "kind": clean_kind,
        "label": clean_label,
        "durationSecs": secs,
        "remainingSecs": secs,
    });
    let _ = app.emit("desktop:timer-tick", &payload);
    Ok(payload)
}

#[tauri::command]
fn timer_cancel(app: AppHandle, state: State<'_, AppState>, id: Option<String>) {
    let mut timers = state.active_timers.lock().unwrap();
    if let Some(tid) = id.filter(|s| !s.is_empty()) {
        timers.retain(|t| t.id != tid);
    } else {
        timers.clear();
    }
    let remaining_empty = timers.is_empty();
    drop(timers);
    if remaining_empty {
        let _ = app.emit("desktop:timer-tick", serde_json::Value::Null);
    }
}

#[tauri::command]
fn alarm_list(state: State<'_, AppState>) -> Vec<AlarmEntry> {
    state.settings.lock().unwrap().alarms.clone()
}

#[tauri::command]
fn alarm_upsert(
    app: AppHandle,
    state: State<'_, AppState>,
    mut alarm: AlarmEntry,
) -> Result<Vec<AlarmEntry>, String> {
    if alarm.id.trim().is_empty() {
        alarm.id = format!("alm_{}", Local::now().timestamp_millis());
    }
    alarm.hour = alarm.hour.min(23);
    alarm.minute = alarm.minute.min(59);
    alarm.label = alarm.label.trim().chars().take(80).collect();
    if alarm.label.is_empty() {
        alarm.label = "Alarm".to_string();
    }
    if !matches!(
        alarm.repeat.as_str(),
        "once" | "daily" | "weekdays" | "weekends"
    ) {
        alarm.repeat = "daily".to_string();
    }
    let mut cfg = state.settings.lock().unwrap();
    if let Some(existing) = cfg.alarms.iter_mut().find(|a| a.id == alarm.id) {
        *existing = alarm;
    } else {
        cfg.alarms.push(alarm);
    }
    cfg.alarms.sort_by_key(|a| (a.hour, a.minute));
    let saved = state.store.save(&cfg).map_err(|e| e.to_string())?;
    *cfg = saved.clone();
    let list = cfg.alarms.clone();
    drop(cfg);
    let _ = app.emit("desktop:settings-updated", &saved);
    Ok(list)
}

#[tauri::command]
fn alarm_delete(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<Vec<AlarmEntry>, String> {
    let mut cfg = state.settings.lock().unwrap();
    cfg.alarms.retain(|a| a.id != id);
    let saved = state.store.save(&cfg).map_err(|e| e.to_string())?;
    *cfg = saved.clone();
    let list = cfg.alarms.clone();
    drop(cfg);
    let _ = app.emit("desktop:settings-updated", &saved);
    Ok(list)
}

#[tauri::command]
fn alarm_snooze(
    app: AppHandle,
    state: State<'_, AppState>,
    label: String,
    minutes: u64,
) -> Result<serde_json::Value, String> {
    let mins = minutes.clamp(1, 60);
    let clean = if label.trim().is_empty() {
        "Snoozed Alarm".to_string()
    } else {
        format!("{} (Snoozed)", label.trim())
    };
    timer_start(app, state, "snooze".to_string(), clean, mins * 60)
}

// ---------------------------------------------------------------------------
// Smart Clipboard Assistant (Alt+C)
// ---------------------------------------------------------------------------
async fn trigger_clipboard_ask_internal(app: &AppHandle) -> Result<(), String> {
    let Some(state) = app.try_state::<AppState>() else {
        return Err("AppState unavailable".to_string());
    };
    let text = tokio::task::spawn_blocking(|| read_clipboard_text(6000))
        .await
        .map_err(|e| format!("Clipboard task failed: {e}"))??;
    let kind = classify_clipboard_text(&text);
    let target_lang = state
        .settings
        .lock()
        .unwrap()
        .screen_read
        .translate_target_lang
        .clone();
    let _ = ensure_overlay_window(app);
    let _ = ensure_bubble_window(app, true);
    let _ = app.emit(
        "desktop:clipboard-ask",
        serde_json::json!({
            "text": text,
            "kind": kind,
            "targetLang": target_lang,
        }),
    );
    Ok(())
}

#[tauri::command]
async fn ask_clipboard_now(app: AppHandle) -> Result<(), String> {
    trigger_clipboard_ask_internal(&app).await
}

// ---------------------------------------------------------------------------
// Customizable Companion Mood & Daily Bond System + First-Run Setup Wizard
// ---------------------------------------------------------------------------
fn mood_state_path(store: &SettingsStore) -> std::path::PathBuf {
    store.settings_path().with_file_name("companion_mood.json")
}

fn load_mood_state(store: &SettingsStore) -> CompanionMoodState {
    let today = Local::now().format("%Y-%m-%d").to_string();
    let loaded: CompanionMoodState = std::fs::read_to_string(mood_state_path(store))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    if loaded.date != today {
        // Carry over gentle warm baseline mood into the new day
        CompanionMoodState {
            date: today,
            headpats_today: 0,
            focus_minutes_today: 0,
            chats_today: 0,
            mood_score: loaded.mood_score.clamp(65, 85),
            last_greeting_slot: String::new(),
        }
    } else {
        loaded
    }
}

fn save_mood_state(store: &SettingsStore, st: &CompanionMoodState) {
    let path = mood_state_path(store);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(st) {
        let _ = std::fs::write(path, json);
    }
}

fn resolve_mood_line(cfg: &MoodSettings, slot: &str, seed: usize) -> String {
    // 1. User custom override takes highest priority
    let custom = match slot {
        "morning" => cfg.custom_morning.trim(),
        "afternoon" => cfg.custom_afternoon.trim(),
        "evening" => cfg.custom_evening.trim(),
        "night" => cfg.custom_night.trim(),
        "focus_done" => cfg.custom_focus_done_line.trim(),
        "alarm" => cfg.custom_alarm_line.trim(),
        "headpat" => {
            let valid: Vec<&str> = cfg
                .custom_headpat_lines
                .iter()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect();
            if !valid.is_empty() {
                return valid[seed % valid.len()].to_string();
            }
            ""
        }
        _ => "",
    };
    if !custom.is_empty() {
        return custom.to_string();
    }

    // 2. Built-in mood preset packs
    let preset = cfg.preset.as_str();
    match (preset, slot) {
        ("calm", "morning") => "Good morning. Take your time easing into today — I'm right here with you.".to_string(),
        ("calm", "afternoon") => "Good afternoon. Let's keep a gentle, steady pace today.".to_string(),
        ("calm", "evening") => "Good evening. You've done well today — remember to unwind a little.".to_string(),
        ("calm", "night") => "It's getting late. Don't forget to rest your eyes when you're ready.".to_string(),
        ("calm", "focus_done") => "Your focus session is complete. Take a quiet breath and stretch.".to_string(),
        ("calm", "alarm") => "Gentle reminder — it's time for your alarm.".to_string(),
        ("calm", "headpat") => {
            let lines = ["Mm... thank you.", "That's really soothing.", "Hehe, so warm..."];
            lines[seed % lines.len()].to_string()
        }

        ("playful", "morning") => "Rise and shine! Don't tell me you almost overslept~".to_string(),
        ("playful", "afternoon") => "Afternoon already! Ready to cause a little productive chaos?".to_string(),
        ("playful", "evening") => "Evening! What are we gaming or coding tonight?".to_string(),
        ("playful", "night") => "Still awake at this hour? Okay night owl, I'll stay up with you!".to_string(),
        ("playful", "focus_done") => "Ding ding! Focus session crushed — go grab a treat!".to_string(),
        ("playful", "alarm") => "Hey hey! Alarm's ringing! No ignoring me!".to_string(),
        ("playful", "headpat") => {
            let lines = [
                "H-hey, you're messing up my hair... okay, maybe a little more.",
                "Ehehe, you really love petting me, huh?",
                "Kyaa, headpats accepted!",
            ];
            lines[seed % lines.len()].to_string()
        }

        ("focused", "morning") => "Good morning. Ready to knock out today's top priorities?".to_string(),
        ("focused", "afternoon") => "Afternoon check-in. Stay sharp — want to run a 25-minute focus sprint?".to_string(),
        ("focused", "evening") => "Good evening. Great work today — let's wrap up cleanly.".to_string(),
        ("focused", "night") => "Late-night session active. Pace yourself and hydrate.".to_string(),
        ("focused", "focus_done") => "Focus sprint complete! Great discipline — take a 5-minute break.".to_string(),
        ("focused", "alarm") => "Scheduled alarm triggered. Time to transition to your next task.".to_string(),
        ("focused", "headpat") => {
            let lines = ["Appreciate the morale boost!", "Thanks — back to crushing goals!", "Hehe, nice quick break."];
            lines[seed % lines.len()].to_string()
        }

        // Default: "cheerful" (and fallback for "custom" when a field is left blank)
        (_, "morning") => "Good morning! Hope you have a bright, awesome day today!".to_string(),
        (_, "afternoon") => "Good afternoon! How's your day going so far?".to_string(),
        (_, "evening") => "Good evening! Time to relax or finish up something fun?".to_string(),
        (_, "night") => "Late night vibes! Remember to take care of yourself and get some rest soon!".to_string(),
        (_, "focus_done") => "Yay, you finished your focus session! Time for a quick stretch!".to_string(),
        (_, "alarm") => "Wake up, wake up! Your alarm is going off!".to_string(),
        (_, "headpat") => {
            let lines = [
                "Hehe, that feels nice!",
                "Ehehe, headpats!",
                "Thank you, that makes me so happy!",
            ];
            lines[seed % lines.len()].to_string()
        }
        _ => "Hi there! I'm right here whenever you need me!".to_string(),
    }
}

fn current_day_slot(hour: u32) -> &'static str {
    match hour {
        5..=11 => "morning",
        12..=16 => "afternoon",
        17..=21 => "evening",
        _ => "night",
    }
}

#[tauri::command]
fn mood_get_state(state: State<'_, AppState>) -> serde_json::Value {
    let today = Local::now().format("%Y-%m-%d").to_string();
    let mut ms = state.mood_state.lock().unwrap();
    if ms.date != today {
        *ms = load_mood_state(&state.store);
    }
    let label = match ms.mood_score {
        85..=100 => "Radiant ✨",
        70..=84 => "Happy 😊",
        50..=69 => "Chill ☁️",
        _ => "Sleepy 🌙",
    };
    serde_json::json!({
        "date": ms.date,
        "headpatsToday": ms.headpats_today,
        "focusMinutesToday": ms.focus_minutes_today,
        "chatsToday": ms.chats_today,
        "moodScore": ms.mood_score,
        "moodLabel": label,
    })
}

#[tauri::command]
fn mood_record_event(state: State<'_, AppState>, kind: String) -> serde_json::Value {
    let today = Local::now().format("%Y-%m-%d").to_string();
    let mut ms = state.mood_state.lock().unwrap();
    if ms.date != today {
        *ms = load_mood_state(&state.store);
    }
    match kind.as_str() {
        "headpat" => {
            ms.headpats_today = ms.headpats_today.saturating_add(1);
            ms.mood_score = (ms.mood_score + 2).min(100);
        }
        "focus" => {
            ms.mood_score = (ms.mood_score + 5).min(100);
        }
        "chat" => {
            ms.chats_today = ms.chats_today.saturating_add(1);
            ms.mood_score = (ms.mood_score + 1).min(100);
        }
        _ => {}
    }
    save_mood_state(&state.store, &ms);
    let score = ms.mood_score;
    let pats = ms.headpats_today;
    drop(ms);
    serde_json::json!({ "ok": true, "moodScore": score, "headpatsToday": pats })
}

#[tauri::command]
fn mood_pick_line(state: State<'_, AppState>, slot: String) -> String {
    let cfg = state.settings.lock().unwrap().mood.clone();
    let seed = (Local::now().timestamp_millis().unsigned_abs() as usize) / 13;
    resolve_mood_line(&cfg, &slot, seed)
}

#[tauri::command]
fn wizard_complete(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let mut cfg = state.settings.lock().unwrap();
    cfg.first_run_completed = true;
    let saved = state.store.save(&cfg).map_err(|e| e.to_string())?;
    *cfg = saved.clone();
    drop(cfg);
    let _ = app.emit("desktop:settings-updated", &saved);
    Ok(())
}

#[tauri::command]
fn snip_cancel(app: AppHandle, state: State<'_, AppState>) {
    *state.frozen_snip.lock().unwrap() = None;
    if let Some(win) = app.get_webview_window("snip") {
        let _ = win.close();
    }
}

#[tauri::command]
async fn submit_region_translate(
    app: AppHandle,
    state: State<'_, AppState>,
    nx: f64,
    ny: f64,
    nw: f64,
    nh: f64,
) -> Result<serde_json::Value, String> {
    if let Some(win) = app.get_webview_window("snip") {
        let _ = win.close();
    }
    let full_url = state
        .frozen_snip
        .lock()
        .unwrap()
        .take()
        .ok_or_else(|| "No frozen screenshot available.".to_string())?;

    let mon = *state.snip_monitor_region.lock().unwrap();
    if let Some(sub) = compute_physical_subregion(mon, nx, ny, nw, nh) {
        *state.last_snip_region.lock().unwrap() = Some(sub);
    }

    let cropped = tokio::task::spawn_blocking(move || {
        crop_data_url_region(&full_url, nx, ny, nw, nh, 1280)
    })
    .await
    .map_err(|e| format!("Crop task failed: {e}"))??;

    let cfg = state.settings.lock().unwrap().clone();
    let api_key = state.store.load_api_key();
    let base = cfg.connection.server_url.trim().trim_end_matches('/').to_string();
    let target_lang = cfg.screen_read.translate_target_lang.clone();
    let read_aloud = cfg.screen_read.translate_read_aloud;

    let _ = ensure_bubble_window(&app, true);
    let _ = app.emit(
        "desktop:region-translating",
        serde_json::json!({ "targetLang": target_lang }),
    );

    let accept_invalid = cfg.connection.accept_self_signed_tls
        && is_local_server_url(&base);
    let client = reqwest::Client::builder()
        .danger_accept_invalid_certs(accept_invalid)
        .timeout(Duration::from_secs(90))
        .build()
        .map_err(|e| e.to_string())?;

    let mut req = client
        .post(format!("{base}/api/translate/region"))
        .json(&serde_json::json!({
            "image_data_url": cropped.data_url,
            "target_lang": target_lang,
        }));
    if !api_key.trim().is_empty() {
        req = req.header("Authorization", format!("Bearer {}", api_key.trim()));
    }

    let resp = req
        .send()
        .await
        .map_err(|e| format!("Translation request failed: {e}"))?;
    if !resp.status().is_success() {
        let code = resp.status();
        let detail = resp.text().await.unwrap_or_default();
        let err_msg = format!("Translation error ({code}): {detail}");
        let _ = app.emit(
            "desktop:region-translated",
            serde_json::json!({ "ok": false, "error": err_msg }),
        );
        return Err(err_msg);
    }

    let payload: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("Invalid translation response: {e}"))?;

    let _ = app.emit("desktop:region-translated", &payload);

    if read_aloud {
        if let Some(text) = payload.get("translated_text").and_then(|v| v.as_str()) {
            let short: String = text.chars().take(160).collect();
            if !short.trim().is_empty() {
                let _ = app.emit(
                    "desktop:speak-translation",
                    serde_json::json!({ "text": short }),
                );
            }
        }
    }

    Ok(payload)
}

// ---------------------------------------------------------------------------
// Phase 5: In-App Update Checker & External URL Opener
// ---------------------------------------------------------------------------
const GITHUB_RELEASES_API: &str =
    "https://api.github.com/repos/kiramayatu/Open-anime-assistant/releases";

fn parse_semver_tuple(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw
        .trim()
        .trim_start_matches("desktop-v")
        .trim_start_matches('v');
    let core = trimmed.split(['-', '+']).next().unwrap_or(trimmed);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

fn is_newer_semver(current: &str, candidate: &str) -> bool {
    match (parse_semver_tuple(current), parse_semver_tuple(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

#[tauri::command]
fn get_app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command]
async fn check_for_updates() -> Result<serde_json::Value, String> {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .user_agent(format!("open-anime-assistant-desktop/{current}"))
        .build()
        .map_err(|e| e.to_string())?;

    let resp = client
        .get(GITHUB_RELEASES_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("Could not reach GitHub: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("GitHub API returned HTTP {}", resp.status()));
    }

    let releases: Vec<serde_json::Value> = resp
        .json()
        .await
        .map_err(|e| format!("Invalid GitHub releases response: {e}"))?;

    // Prefer latest non-draft, non-prerelease `desktop-v*` tag; fallback to any non-draft release
    let chosen = releases
        .iter()
        .find(|r| {
            !r.get("draft").and_then(|v| v.as_bool()).unwrap_or(false)
                && !r.get("prerelease").and_then(|v| v.as_bool()).unwrap_or(false)
                && r.get("tag_name")
                    .and_then(|v| v.as_str())
                    .map(|t| t.starts_with("desktop-v"))
                    .unwrap_or(false)
        })
        .or_else(|| {
            releases.iter().find(|r| {
                !r.get("draft").and_then(|v| v.as_bool()).unwrap_or(false)
                    && !r.get("prerelease").and_then(|v| v.as_bool()).unwrap_or(false)
            })
        });

    let Some(rel) = chosen else {
        return Ok(serde_json::json!({
            "currentVersion": current,
            "latestVersion": current,
            "updateAvailable": false,
            "releaseName": "",
            "releaseUrl": "",
        }));
    };

    let tag = rel.get("tag_name").and_then(|v| v.as_str()).unwrap_or("");
    let latest_clean = tag
        .trim_start_matches("desktop-v")
        .trim_start_matches('v')
        .to_string();
    let release_name = rel
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or(tag)
        .to_string();
    let raw_url = rel
        .get("html_url")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let release_url = if raw_url.starts_with("https://github.com/kiramayatu/Open-anime-assistant/") {
        raw_url.to_string()
    } else {
        String::new()
    };
    let update_available = is_newer_semver(&current, tag);

    Ok(serde_json::json!({
        "currentVersion": current,
        "latestVersion": latest_clean,
        "updateAvailable": update_available,
        "releaseName": release_name,
        "releaseUrl": release_url,
    }))
}

#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    let parsed = url::Url::parse(url.trim())
        .map_err(|_| "Invalid URL".to_string())?;
    if parsed.scheme() != "https" {
        return Err("Only https URLs are allowed.".to_string());
    }
    let clean = parsed.to_string();
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("xdg-open").arg(&clean).spawn();
    }
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", &clean])
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(&clean).spawn();
    }
    Ok(())
}

fn spawn_background_scheduler(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        // Wait for hidden Bubble Chat WebSocket bridge to initialize before first scheduled tick
        tokio::time::sleep(Duration::from_secs(8)).await;

        // Time-aware daily launch greeting (if enabled and not greeted in this day slot yet)
        if let Some(state) = app.try_state::<AppState>() {
            let cfg_mood = state.settings.lock().unwrap().mood.clone();
            let stealth_on = state.stealth.lock().unwrap().is_active();
            if cfg_mood.enabled && cfg_mood.launch_greeting && !stealth_on {
                let now = Local::now();
                let slot = current_day_slot(now.hour());
                let today = now.format("%Y-%m-%d").to_string();
                let should_greet = {
                    let mut ms = state.mood_state.lock().unwrap();
                    if ms.date != today {
                        *ms = load_mood_state(&state.store);
                    }
                    if ms.last_greeting_slot != slot {
                        ms.last_greeting_slot = slot.to_string();
                        save_mood_state(&state.store, &ms);
                        true
                    } else {
                        false
                    }
                };
                if should_greet {
                    let text = resolve_mood_line(&cfg_mood, slot, now.minute() as usize);
                    let _ = app.emit(
                        "desktop:daily-greeting",
                        serde_json::json!({
                            "slot": slot,
                            "text": text,
                            "preset": cfg_mood.preset,
                        }),
                    );
                }
            }
        }

        let mut interval = tokio::time::interval(Duration::from_secs(5));
        loop {
            interval.tick().await;
            let Some(state) = app.try_state::<AppState>() else {
                continue;
            };

            // 1. Timed Stealth expiry + optional Linux Meeting Auto-Hide (ONLY when armed)
            let (stealth_active, meeting_watch) = {
                let cfg = state.settings.lock().unwrap().stealth.clone();
                let mut stealth = state.stealth.lock().unwrap();
                let expired = stealth.tick();
                if expired {
                    let st = stealth.status();
                    drop(stealth);
                    apply_content_protection_all(&app, false);
                    if !*state.boss_hidden.lock().unwrap() {
                        if let Some(w) = app.get_webview_window("overlay") {
                            let _ = w.show();
                        }
                    }
                    let _ = app.emit("desktop:stealth-updated", &st);
                    (false, false)
                } else {
                    (stealth.is_active(), cfg.meeting_auto_hide)
                }
            };

            if stealth_active && meeting_watch {
                let in_meeting = tokio::task::spawn_blocking(detect_active_meeting_or_screenshare)
                    .await
                    .unwrap_or(false);
                let mut stealth = state.stealth.lock().unwrap();
                if in_meeting != stealth.meeting_detected {
                    stealth.meeting_detected = in_meeting;
                    stealth.hidden_for_meeting = in_meeting;
                    let st = stealth.status();
                    drop(stealth);
                    if let Some(w) = app.get_webview_window("overlay") {
                        if in_meeting {
                            let _ = w.hide();
                        } else if !*state.boss_hidden.lock().unwrap() {
                            let _ = w.show();
                        }
                    }
                    let _ = app.emit("desktop:stealth-updated", &st);
                }
            }

            // 2. Unified Scheduled Screen Read + Proactive Speaking (respects AFK & Stealth)
            let (sr, afk_secs) = {
                let cfg = state.settings.lock().unwrap();
                (cfg.screen_read.clone(), cfg.companion.afk_sleep_secs)
            };
            if (sr.cron_enabled || sr.proactive_comment) && !stealth_active {
                let now = Local::now();
                let last_run = *state.last_screen_run.lock().unwrap();
                if is_screen_read_due(
                    true,
                    sr.interval_minutes,
                    &sr.cron_expression,
                    now,
                    last_run,
                ) {
                    // Skip while user is AFK / AFK sleep mode is active
                    let idle_secs = tokio::task::spawn_blocking(oa_os::idle::system_idle_seconds)
                        .await
                        .unwrap_or(0);
                    let afk_threshold = if afk_secs > 0 {
                        u64::from(afk_secs)
                    } else {
                        300
                    };
                    if idle_secs >= afk_threshold {
                        tracing::debug!(
                            "Skipping scheduled screen/proactive tick: user AFK ({idle_secs}s >= {afk_threshold}s)"
                        );
                        continue;
                    }

                    *state.last_screen_run.lock().unwrap() = Some(now);
                    tracing::info!(
                        "Scheduled tick due (cron_enabled={}, proactive_comment={})",
                        sr.cron_enabled,
                        sr.proactive_comment
                    );

                    if sr.cron_enabled {
                        match perform_screen_capture(&app, sr.max_resolution, sr.window_title_only)
                            .await
                        {
                            Ok((win_info, frame)) => {
                                let running_apps = if sr.include_running_apps {
                                    tokio::task::spawn_blocking(|| read_running_apps(12))
                                        .await
                                        .unwrap_or_default()
                                } else {
                                    Vec::new()
                                };
                                let now_playing = if sr.include_now_playing {
                                    tokio::task::spawn_blocking(read_now_playing)
                                        .await
                                        .ok()
                                        .flatten()
                                } else {
                                    None
                                };
                                let ctx_sig = format!(
                                    "{}|{}",
                                    win_info.title,
                                    now_playing
                                        .as_ref()
                                        .map(|m| m.title.as_str())
                                        .unwrap_or("")
                                );
                                let ctx_changed = {
                                    let mut prev_sig = state.last_context_sig.lock().unwrap();
                                    let diff = !ctx_sig.is_empty() && *prev_sig != ctx_sig;
                                    *prev_sig = ctx_sig;
                                    diff
                                };
                                let cache_empty = state.screen_cache.lock().unwrap().is_empty();
                                let pixel_changed = match (&frame, sr.skip_if_unchanged) {
                                    (Some(f), true) => {
                                        let mut prev = state.last_dhash.lock().unwrap();
                                        let diff = is_screen_changed(*prev, f.dhash, 2);
                                        *prev = Some(f.dhash);
                                        diff
                                    }
                                    (Some(f), false) => {
                                        *state.last_dhash.lock().unwrap() = Some(f.dhash);
                                        true
                                    }
                                    (None, _) => {
                                        !win_info.title.is_empty() || !running_apps.is_empty()
                                    }
                                };
                                let changed = !sr.skip_if_unchanged || pixel_changed || ctx_changed;

                                if changed || cache_empty {
                                    push_ram_screen_cache(
                                        &state.screen_cache,
                                        CachedScreenEntry {
                                            captured_at: now.format("%H:%M:%S").to_string(),
                                            window: win_info.clone(),
                                            running_apps: running_apps.clone(),
                                            image: frame.clone(),
                                        },
                                        sr.cache_frames,
                                    );
                                }

                                if sr.proactive_comment && changed {
                                    let _ = ensure_bubble_window(&app, false);
                                    let media_note = now_playing
                                        .as_ref()
                                        .map(|m| m.summary())
                                        .filter(|s| !s.is_empty())
                                        .map(|s| format!(" | now playing: {s}"))
                                        .unwrap_or_default();
                                    let payload = ScreenCapturePayload {
                                        prompt: format!(
                                            "[Proactive Screen Glance — active window: {}{}] React naturally in 1–2 short, casual sentences ONLY to what is visible on screen right now (or the song playing). Do not mention unrelated background apps, old coding projects, or call the user Hana.",
                                            if win_info.title.is_empty() { "Unknown" } else { &win_info.title },
                                            media_note
                                        ),
                                        window: win_info,
                                        running_apps,
                                        now_playing,
                                        image: frame,
                                        scheduled: true,
                                    };
                                    tracing::info!("Emitting proactive screen comment");
                                    let _ = app.emit("desktop:screen-captured", &payload);
                                } else if sr.proactive_comment {
                                    tracing::info!(
                                        "Skipped proactive screen comment: screen, window, and song unchanged"
                                    );
                                }
                            }
                            Err(err) => {
                                tracing::warn!("Scheduled screen capture failed: {err}");
                            }
                        }
                    } else if sr.proactive_comment && last_run.is_some() {
                        // Proactive speaking without screenshots: trigger ai-speak-signal (with optional Now Playing)
                        let _ = ensure_bubble_window(&app, false);
                        let win_info = tokio::task::spawn_blocking(read_active_window)
                            .await
                            .unwrap_or_default();
                        let now_playing = if sr.include_now_playing {
                            tokio::task::spawn_blocking(read_now_playing)
                                .await
                                .ok()
                                .flatten()
                        } else {
                            None
                        };
                        let _ = app.emit(
                            "desktop:proactive-speak",
                            serde_json::json!({
                                "mode": "ai-speak-signal",
                                "window": win_info,
                                "nowPlaying": now_playing,
                            }),
                        );
                    }
                }
            }
            // 4. Phase 4 Break / Stretch Buddy (tracks continuous non-AFK active time)
            {
                let cfg_break = state.settings.lock().unwrap().companion.break_reminder_minutes;
                let stealth_on = state.stealth.lock().unwrap().is_active();
                if cfg_break > 0 && !stealth_on {
                    let idle_s = tokio::task::spawn_blocking(os_idle_seconds)
                        .await
                        .unwrap_or(0);
                    let mut streak = state.active_streak_secs.lock().unwrap();
                    if idle_s >= 120 {
                        *streak = 0;
                    } else {
                        *streak = streak.saturating_add(5);
                        if *streak >= u64::from(cfg_break) * 60 {
                            *streak = 0;
                            drop(streak);
                            let _ = ensure_bubble_window(&app, true);
                            let _ = app.emit(
                                "desktop:break-reminder",
                                serde_json::json!({ "minutes": cfg_break }),
                            );
                        }
                    }
                } else {
                    *state.active_streak_secs.lock().unwrap() = 0;
                }
            }

            // 5. Active Focus Timers & Local Reminders
            {
                let now_ts = Local::now().timestamp();
                let mut due_timers = Vec::new();
                let top_active = {
                    let mut timers = state.active_timers.lock().unwrap();
                    let mut remaining = Vec::new();
                    for t in timers.drain(..) {
                        if now_ts >= t.ends_at_ts {
                            due_timers.push(t);
                        } else {
                            remaining.push(t);
                        }
                    }
                    *timers = remaining;
                    timers.first().cloned()
                };

                if let Some(t) = top_active {
                    let rem = (t.ends_at_ts - now_ts).max(0);
                    let _ = app.emit(
                        "desktop:timer-tick",
                        serde_json::json!({
                            "id": t.id,
                            "kind": t.kind,
                            "label": t.label,
                            "durationSecs": t.duration_secs,
                            "remainingSecs": rem,
                        }),
                    );
                }

                for done in due_timers {
                    let cfg_mood = state.settings.lock().unwrap().mood.clone();
                    if done.kind == "focus" {
                        let add_mins = ((done.duration_secs + 30) / 60).max(1) as u32;
                        let mut ms = state.mood_state.lock().unwrap();
                        ms.focus_minutes_today = ms.focus_minutes_today.saturating_add(add_mins);
                        ms.mood_score = (ms.mood_score + 5).min(100);
                        save_mood_state(&state.store, &ms);
                    }
                    let spoken = if done.kind == "focus" {
                        resolve_mood_line(&cfg_mood, "focus_done", now_ts as usize)
                    } else if done.kind == "snooze" {
                        resolve_mood_line(&cfg_mood, "alarm", now_ts as usize)
                    } else {
                        format!("Reminder: {}", done.label)
                    };
                    let _ = ensure_overlay_window(&app);
                    let _ = ensure_bubble_window(&app, true);
                    let _ = app.emit(
                        "desktop:timer-fired",
                        serde_json::json!({
                            "id": done.id,
                            "kind": done.kind,
                            "label": done.label,
                            "spokenText": spoken,
                        }),
                    );
                    if state.active_timers.lock().unwrap().is_empty() {
                        let _ = app.emit("desktop:timer-tick", serde_json::Value::Null);
                    }
                }
            }

            // 6. Wall-Clock Alarm Clock (checks HH:MM + repeat schedule once per day)
            {
                let now = Local::now();
                let cur_h = now.hour() as u8;
                let cur_m = now.minute() as u8;
                let today_str = now.format("%Y-%m-%d").to_string();
                let wd = now.weekday();

                let mut fired_alarms: Vec<AlarmEntry> = Vec::new();
                let mut mutated = false;
                let mut saved_snapshot = None;
                {
                    let mut cfg = state.settings.lock().unwrap();
                    for alm in &mut cfg.alarms {
                        if !alm.enabled {
                            continue;
                        }
                        if alm.hour == cur_h
                            && alm.minute == cur_m
                            && alarm_matches_weekday(&alm.repeat, wd)
                            && alm.last_fired_date.as_deref() != Some(today_str.as_str())
                        {
                            alm.last_fired_date = Some(today_str.clone());
                            if alm.repeat == "once" {
                                alm.enabled = false;
                            }
                            fired_alarms.push(alm.clone());
                            mutated = true;
                        }
                    }
                    if mutated {
                        if let Ok(saved) = state.store.save(&cfg) {
                            *cfg = saved.clone();
                            saved_snapshot = Some(saved);
                        }
                    }
                }
                if let Some(saved) = saved_snapshot {
                    let _ = app.emit("desktop:settings-updated", &saved);
                }
                for alm in fired_alarms {
                    let cfg_mood = state.settings.lock().unwrap().mood.clone();
                    let spoken = if alm.label != "Alarm" {
                        format!("{} — {}", resolve_mood_line(&cfg_mood, "alarm", cur_m as usize), alm.label)
                    } else {
                        resolve_mood_line(&cfg_mood, "alarm", cur_m as usize)
                    };
                    let _ = ensure_overlay_window(&app);
                    let _ = ensure_bubble_window(&app, true);
                    let _ = app.emit(
                        "desktop:alarm-fired",
                        serde_json::json!({
                            "id": alm.id,
                            "label": alm.label,
                            "timeStr": format!("{:02}:{:02}", alm.hour, alm.minute),
                            "playChime": alm.play_chime,
                            "speakWakeup": alm.speak_wakeup,
                            "spokenText": spoken,
                        }),
                    );
                }
            }
        }
    });
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let toggle_bubble = MenuItem::with_id(app, "toggle_bubble", "Toggle Bubble Chat", true, None::<&str>)?;
    let capture_screen = MenuItem::with_id(app, "capture_screen", "Capture Screen & Ask Hana", true, None::<&str>)?;
    let translate_region = MenuItem::with_id(app, "translate_region", "Snip & Translate Screen Region", true, None::<&str>)?;
    let pin_watch = MenuItem::with_id(app, "pin_watch", "Pin & Watch Live Subtitles", true, None::<&str>)?;
    let ask_clip = MenuItem::with_id(app, "ask_clipboard", "Ask / Translate Clipboard", true, None::<&str>)?;
    let open_studio = MenuItem::with_id(app, "open_studio", "Open Web App in Browser", true, None::<&str>)?;
    let toggle_walk = MenuItem::with_id(app, "toggle_walk", "Toggle Walk Mode", true, None::<&str>)?;
    let stealth_30 = MenuItem::with_id(app, "stealth_30", "Arm Stealth Mode (30 min)", true, None::<&str>)?;
    let stealth_off = MenuItem::with_id(app, "stealth_off", "Disarm Stealth Mode", true, None::<&str>)?;
    let boss_toggle = MenuItem::with_id(app, "boss_toggle", "Boss Key (Hide / Restore All)", true, None::<&str>)?;
    let open_settings = MenuItem::with_id(app, "open_settings", "Desktop Settings...", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &toggle_bubble,
            &capture_screen,
            &translate_region,
            &pin_watch,
            &ask_clip,
            &open_studio,
            &toggle_walk,
            &sep,
            &stealth_30,
            &stealth_off,
            &boss_toggle,
            &open_settings,
            &sep,
            &quit,
        ],
    )?;

    let mut tray_builder = TrayIconBuilder::with_id("oa-tray")
        .menu(&menu)
        .tooltip("Open Anime Assistant");
    if let Ok(icon) = tauri::image::Image::from_bytes(include_bytes!("../icons/32x32.png")) {
        tray_builder = tray_builder.icon(icon);
    }
    tray_builder
        .on_menu_event(|app, event| match event.id.as_ref() {
            "toggle_bubble" => {
                let _ = ensure_overlay_window(app);
                let _ = bubble_toggle(app.clone());
            }
            "capture_screen" => {
                let _ = ensure_overlay_window(app);
                let _ = app.emit("desktop:trigger-screen-capture", ());
            }
            "translate_region" => {
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = trigger_region_translate_internal(&handle).await;
                });
            }
            "pin_watch" => {
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = trigger_region_translate_internal_with_mode(&handle, "watch").await;
                });
            }
            "ask_clipboard" => {
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = trigger_clipboard_ask_internal(&handle).await;
                });
            }
            "open_studio" => {
                let state = app.state::<AppState>();
                let _ = open_studio_window(app, &state);
            }
            "toggle_walk" => {
                let _ = app.emit("desktop:toggle-walk", ());
            }
            "stealth_30" => {
                let state = app.state::<AppState>();
                let _ = stealth_arm(app.clone(), state, 30);
            }
            "stealth_off" => {
                let state = app.state::<AppState>();
                let _ = stealth_disarm(app.clone(), state);
            }
            "boss_toggle" => {
                let state = app.state::<AppState>();
                let _ = stealth_boss_toggle(app.clone(), state);
            }
            "open_settings" => {
                let _ = open_settings_window(app);
            }
            "quit" => {
                if let Some(state) = app.try_state::<AppState>() {
                    state.backend.lock().unwrap().stop();
                }
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                let _ = ensure_overlay_window(app);
                let _ = bubble_toggle(app.clone());
            }
        })
        .build(app)?;
    Ok(())
}

fn main() {
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
            std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
        }
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info".into()),
        )
        .init();

    let store = SettingsStore::default_store();
    let settings = store.load();
    let mut walker = WalkerState::new(WorkArea::default(), 112.0, 112.0);
    walker.walk_enabled = settings.companion.walk_enabled;
    walker.walk_speed = settings.companion.walk_speed;
    walker.pause_on_hover = settings.companion.pause_on_hover;

    let mut bubble = BubbleState::default();
    bubble.auto_dismiss_secs = settings.bubble.auto_dismiss_secs;

    let mut stealth = StealthController::new();
    if settings.stealth.enabled {
        stealth.arm(settings.stealth.duration_minutes);
    }

    let mood_state = load_mood_state(&store);

    tauri::Builder::default()
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(AppState {
            store,
            settings: Mutex::new(settings.clone()),
            walker: Mutex::new(walker),
            bubble: Mutex::new(bubble),
            stealth: Mutex::new(stealth),
            backend: Mutex::new(BackendProcess::new()),
            boss_hidden: Mutex::new(false),
            last_dhash: Mutex::new(None),
            last_context_sig: Mutex::new(String::new()),
            last_screen_run: Mutex::new(None),
            screen_cache: Mutex::new(VecDeque::new()),
            frozen_snip: Mutex::new(None),
            snip_mode: Mutex::new("once".to_string()),
            snip_monitor_region: Mutex::new(None),
            last_snip_region: Mutex::new(None),
            pin_watch_gen: Arc::new(AtomicU64::new(0)),
            pin_watch_active: Arc::new(AtomicBool::new(false)),
            pin_watch_paused: Arc::new(AtomicBool::new(false)),
            pin_watch_last: Mutex::new(None),
            ptt_active: Mutex::new(false),
            active_streak_secs: Mutex::new(0),
            active_timers: Mutex::new(Vec::new()),
            mood_state: Mutex::new(mood_state),
        })
        .invoke_handler(tauri::generate_handler![
            desktop_bootstrap,
            settings_get,
            settings_save,
            api_key_get,
            api_key_set,
            settings_test_connection,
            screen_capture_now,
            screen_cache_get,
            screen_cache_clear,
            proactive_trigger_now,
            start_region_translate,
            start_pin_watch_region,
            snip_get_frozen_screenshot,
            snip_get_session,
            snip_cancel,
            submit_region_translate,
            submit_pin_watch_region,
            pin_last_region_watch,
            set_pin_watch_paused,
            stop_pin_watch,
            pin_watch_status,
            quickmenu_open,
            quickmenu_close,
            ptt_toggle_command,
            trigger_screen_ask_now,
            timer_list,
            timer_start,
            timer_cancel,
            alarm_list,
            alarm_upsert,
            alarm_delete,
            alarm_snooze,
            ask_clipboard_now,
            mood_get_state,
            mood_record_event,
            mood_pick_line,
            wizard_complete,
            ptt_reset,
            get_app_version,
            check_for_updates,
            open_external_url,
            os_now_playing,
            stealth_status,
            stealth_arm,
            stealth_disarm,
            stealth_boss_toggle,
            pet_set_hover,
            pet_set_position,
            pet_set_window_rect,
            pet_toggle_walk,
            pet_save_custom_sprite,
            pet_load_custom_sprite,
            pet_sprite_inventory,
            pet_list_sprite_packs,
            pet_apply_sprite_pack,
            pet_import_sprite_pack,
            pet_set_sprite_pack_persona,
            backend_list_character_configs,
            os_idle_seconds,
            os_list_monitors,
            pet_set_speaking,
            pet_speak_reaction,
            bubble_toggle,
            bubble_open,
            bubble_close,
            studio_open,
            settings_open,
            app_quit,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            build_tray(&handle)?;
            sync_autostart_and_shortcuts(&handle, &settings);
            if let Some(state) = handle.try_state::<AppState>() {
                maybe_autostart_backend(&settings, &state);
            }
            spawn_background_scheduler(handle.clone());
            if settings.companion.start_visible {
                let _ = ensure_overlay_window(&handle);
            }
            // Start hidden Bubble Chat WebSocket bridge so proactive speaking & calendar reminders work immediately
            let _ = ensure_bubble_window(&handle, false);
            // Show First-Run Setup Wizard on initial install
            if !settings.first_run_completed {
                let _ = open_settings_window(&handle);
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running Open Anime Assistant desktop app");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_and_humanizes_sprite_pack_names() {
        assert_eq!(sanitize_pack_id("../Isekaijoucho Sunflower!"), "isekaijoucho_sunflower");
        assert_eq!(sanitize_pack_id("   "), "custom_pack");
        assert_eq!(humanize_pack_name("isekaijoucho_sunflower"), "Isekaijoucho Sunflower");
    }

    #[test]
    fn compares_desktop_release_semver_tags() {
        assert_eq!(parse_semver_tuple("desktop-v0.2.1"), Some((0, 2, 1)));
        assert_eq!(parse_semver_tuple("v1.0.0-beta.1"), Some((1, 0, 0)));
        assert!(is_newer_semver("0.1.0", "desktop-v0.2.0"));
        assert!(!is_newer_semver("0.2.0", "desktop-v0.2.0"));
        assert!(!is_newer_semver("0.2.1", "desktop-v0.2.0"));
    }

    #[test]
    fn resolves_custom_mood_overrides_before_presets() {
        let mut cfg = MoodSettings::default();
        cfg.preset = "playful".to_string();
        assert!(resolve_mood_line(&cfg, "morning", 0).contains("Rise and shine"));
        cfg.custom_morning = "Ohayo Kira!".to_string();
        assert_eq!(resolve_mood_line(&cfg, "morning", 0), "Ohayo Kira!");
        cfg.custom_headpat_lines = vec!["Custom pat A".to_string(), "Custom pat B".to_string()];
        assert_eq!(resolve_mood_line(&cfg, "headpat", 1), "Custom pat B");
    }

    #[test]
    fn alarm_repeat_schedule_matches_weekdays_and_weekends() {
        assert!(alarm_matches_weekday("daily", Weekday::Sat));
        assert!(alarm_matches_weekday("weekdays", Weekday::Mon));
        assert!(!alarm_matches_weekday("weekdays", Weekday::Sun));
        assert!(alarm_matches_weekday("weekends", Weekday::Sat));
        assert!(!alarm_matches_weekday("weekends", Weekday::Wed));
    }
}

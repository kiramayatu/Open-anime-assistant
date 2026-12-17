//! Screen Region Translator (`Alt+T`) & Pin-and-Watch Live Subtitle Strip.

use oa_os::backend::is_local_server_url;
use oa_os::screenshot::{capture_screen, crop_data_url_region, is_screen_changed, CaptureRegion};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};

use crate::{
    cursor_monitor_logical_rect, cursor_monitor_region, ensure_bubble_window, AppState,
};

pub(crate) async fn trigger_region_translate_internal_with_mode(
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

pub(crate) async fn trigger_region_translate_internal(app: &AppHandle) -> Result<(), String> {
    trigger_region_translate_internal_with_mode(app, "once").await
}

#[tauri::command]
pub(crate) async fn start_region_translate(app: AppHandle) -> Result<(), String> {
    trigger_region_translate_internal(&app).await
}

#[tauri::command]
pub(crate) fn snip_get_frozen_screenshot(state: State<'_, AppState>) -> String {
    state
        .frozen_snip
        .lock()
        .unwrap()
        .clone()
        .unwrap_or_default()
}

#[tauri::command]
pub(crate) fn snip_get_session(state: State<'_, AppState>) -> serde_json::Value {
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
pub(crate) async fn start_pin_watch_region(app: AppHandle) -> Result<(), String> {
    trigger_region_translate_internal_with_mode(&app, "watch").await
}

pub(crate) fn compute_physical_subregion(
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

pub(crate) fn ensure_subtitle_window(app: &AppHandle) -> Result<(), String> {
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
    .title("Hana Live Subtitles")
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
                st.audio_sub_gen.fetch_add(1, Ordering::SeqCst);
                st.audio_sub_active.store(false, Ordering::SeqCst);
            }
        }
    });
    Ok(())
}

pub(crate) fn start_pin_watch_loop(app: AppHandle, region: CaptureRegion) -> Result<(), String> {
    let Some(state) = app.try_state::<AppState>() else {
        return Err("AppState unavailable".to_string());
    };
    // Stop live audio subtitle loop if active so both share the strip cleanly
    state.audio_sub_gen.fetch_add(1, Ordering::SeqCst);
    state.audio_sub_active.store(false, Ordering::SeqCst);
    state.audio_sub_paused.store(false, Ordering::SeqCst);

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
            let idle_s = tokio::task::spawn_blocking(oa_os::idle::system_idle_seconds)
                .await
                .unwrap_or(0);
            if idle_s > 180 {
                continue;
            }

            let cap = tokio::task::spawn_blocking(move || capture_screen(1024, Some(region)))
                .await
                .ok()
                .and_then(|r| r.ok());
            let Some(mut frame) = cap else {
                continue;
            };
            if !is_screen_changed(prev_hash, frame.dhash, 3) {
                continue;
            }
            // Typewriter stability debounce: wait briefly so animated dialogue boxes finish drawing
            for _ in 0..2 {
                tokio::time::sleep(Duration::from_millis(280)).await;
                if gen_ref.load(Ordering::SeqCst) != my_gen {
                    break;
                }
                let next_cap =
                    tokio::task::spawn_blocking(move || capture_screen(1024, Some(region)))
                        .await
                        .ok()
                        .and_then(|r| r.ok());
                if let Some(next_frame) = next_cap {
                    let settled = is_frame_settled(frame.dhash, next_frame.dhash);
                    frame = next_frame;
                    if settled {
                        break;
                    }
                } else {
                    break;
                }
            }
            if gen_ref.load(Ordering::SeqCst) != my_gen {
                break;
            }
            prev_hash = Some(frame.dhash);

            let cfg = st.settings.lock().unwrap().clone();
            let series_id = st.pin_watch_series_id.lock().unwrap().clone();
            let include_romaji = st.pin_watch_romaji.load(Ordering::SeqCst);
            let api_key = st.store.load_api_key();
            let base = cfg
                .connection
                .server_url
                .trim()
                .trim_end_matches('/')
                .to_string();
            let target_lang = cfg.screen_read.translate_target_lang.clone();

            let _ = app.emit(
                "desktop:subtitle-updated",
                serde_json::json!({ "mode": "screen", "status": "translating", "targetLang": target_lang }),
            );

            let accept_invalid =
                cfg.connection.accept_self_signed_tls && is_local_server_url(&base);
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
                    "include_romaji": include_romaji,
                    "series_id": series_id,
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
                            "mode": "screen",
                            "status": "ok",
                            "originalText": json.get("original_text").and_then(|v| v.as_str()).unwrap_or(""),
                            "romanization": json.get("romanization").and_then(|v| v.as_str()).unwrap_or(""),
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
                            "mode": "screen",
                            "status": "error",
                            "error": format!("Backend HTTP {}", resp.status()),
                        }),
                    );
                }
                Err(e) => {
                    let _ = app.emit(
                        "desktop:subtitle-updated",
                        serde_json::json!({
                            "mode": "screen",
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
pub(crate) fn submit_pin_watch_region(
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
    let sub = compute_physical_subregion(mon, nx, ny, nw, nh).ok_or_else(|| {
        "Could not determine monitor bounds for pinned watch region.".to_string()
    })?;
    start_pin_watch_loop(app, sub)
}

#[tauri::command]
pub(crate) fn pin_last_region_watch(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let reg = (*state.last_snip_region.lock().unwrap())
        .ok_or_else(|| "No recent snipped region to pin.".to_string())?;
    start_pin_watch_loop(app, reg)
}

#[tauri::command]
pub(crate) fn set_pin_watch_paused(app: AppHandle, state: State<'_, AppState>, paused: bool) {
    state.pin_watch_paused.store(paused, Ordering::SeqCst);
    if paused {
        let _ = app.emit(
            "desktop:subtitle-updated",
            serde_json::json!({ "mode": "screen", "status": "paused" }),
        );
    }
}

#[tauri::command]
pub(crate) fn stop_pin_watch(app: AppHandle, state: State<'_, AppState>) {
    state.pin_watch_gen.fetch_add(1, Ordering::SeqCst);
    state.pin_watch_active.store(false, Ordering::SeqCst);
    state.pin_watch_paused.store(false, Ordering::SeqCst);
    if !state.audio_sub_active.load(Ordering::SeqCst) {
        if let Some(win) = app.get_webview_window("subtitle") {
            let _ = win.close();
        }
    }
}

#[tauri::command]
pub(crate) fn set_pin_watch_options(
    state: State<'_, AppState>,
    series_id: Option<String>,
    include_romaji: Option<bool>,
) {
    if let Some(sid) = series_id {
        let clean = sid.trim();
        if clean.is_empty()
            || (clean.len() <= 64
                && clean
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        {
            *state.pin_watch_series_id.lock().unwrap() = clean.to_string();
        }
    }
    if let Some(rom) = include_romaji {
        state.pin_watch_romaji.store(rom, Ordering::SeqCst);
    }
}

#[tauri::command]
pub(crate) async fn pin_watch_list_series(
    state: State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let cfg = state.settings.lock().unwrap().clone();
    let api_key = state.store.load_api_key();
    let base = cfg
        .connection
        .server_url
        .trim()
        .trim_end_matches('/')
        .to_string();
    let accept_invalid = cfg.connection.accept_self_signed_tls && is_local_server_url(&base);
    let client = reqwest::Client::builder()
        .danger_accept_invalid_certs(accept_invalid)
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    let mut req = client.get(format!("{base}/api/manga/series"));
    if !api_key.trim().is_empty() {
        req = req.header("Authorization", format!("Bearer {}", api_key.trim()));
    }
    let resp = req.send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Ok(serde_json::json!({ "series": [] }));
    }
    resp.json::<serde_json::Value>()
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) fn set_subtitle_click_through(app: AppHandle, enabled: bool) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("subtitle") {
        win.set_ignore_cursor_events(enabled)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub(crate) fn is_frame_settled(prev_hash: u64, next_hash: u64) -> bool {
    !is_screen_changed(Some(prev_hash), next_hash, 2)
}

#[tauri::command]
pub(crate) fn pin_watch_status(state: State<'_, AppState>) -> serde_json::Value {
    let audio_active = state.audio_sub_active.load(Ordering::SeqCst);
    let pin_active = state.pin_watch_active.load(Ordering::SeqCst);
    serde_json::json!({
        "mode": if audio_active { "audio" } else { "screen" },
        "active": pin_active || audio_active,
        "paused": if audio_active {
            state.audio_sub_paused.load(Ordering::SeqCst)
        } else {
            state.pin_watch_paused.load(Ordering::SeqCst)
        },
        "seriesId": state.pin_watch_series_id.lock().unwrap().clone(),
        "includeRomaji": state.pin_watch_romaji.load(Ordering::SeqCst),
        "lastPayload": state.pin_watch_last.lock().unwrap().clone(),
    })
}

#[tauri::command]
pub(crate) fn snip_cancel(app: AppHandle, state: State<'_, AppState>) {
    *state.frozen_snip.lock().unwrap() = None;
    if let Some(win) = app.get_webview_window("snip") {
        let _ = win.close();
    }
}

#[tauri::command]
pub(crate) async fn submit_region_translate(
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
    let base = cfg
        .connection
        .server_url
        .trim()
        .trim_end_matches('/')
        .to_string();
    let target_lang = cfg.screen_read.translate_target_lang.clone();
    let read_aloud = cfg.screen_read.translate_read_aloud;

    let _ = ensure_bubble_window(&app, true);
    let _ = app.emit(
        "desktop:region-translating",
        serde_json::json!({ "targetLang": target_lang }),
    );

    let accept_invalid = cfg.connection.accept_self_signed_tls && is_local_server_url(&base);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typewriter_stability_check_detects_settled_vs_animating_frames() {
        assert!(is_frame_settled(0xAAAA_BBBB_CCCC_DDDD, 0xAAAA_BBBB_CCCC_DDDD));
        assert!(is_frame_settled(0xAAAA_BBBB_CCCC_DDDD, 0xAAAA_BBBB_CCCC_DDDC));
        assert!(!is_frame_settled(0xAAAA_BBBB_CCCC_DDDD, 0xAAAA_BBBB_CCCC_0000));
    }
}


//! Live Desktop Audio Subtitles & Video Translator loop.
//!
//! Captures short opt-in system audio loopback chunks in RAM via `oa_os::audio_loopback`,
//! gates silence locally, and posts audible chunks to `POST /api/translate/audio` on the
//! Open Anime Assistant backend, emitting updates into the floating Subtitle Strip.

use oa_os::audio_loopback::capture_system_audio_chunk_wav_b64_cancellable;
use oa_os::backend::is_local_server_url;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::snip_watch::ensure_subtitle_window;
use crate::AppState;

pub(crate) fn start_live_audio_loop(app: AppHandle) -> Result<(), String> {
    let Some(state) = app.try_state::<AppState>() else {
        return Err("AppState unavailable".to_string());
    };

    // Stop any running screen pin-watch loop so both subtitle modes share the strip cleanly.
    state.pin_watch_gen.fetch_add(1, Ordering::SeqCst);
    state.pin_watch_active.store(false, Ordering::SeqCst);
    state.pin_watch_paused.store(false, Ordering::SeqCst);

    let my_gen = state.audio_sub_gen.fetch_add(1, Ordering::SeqCst) + 1;
    state.audio_sub_active.store(true, Ordering::SeqCst);
    state.audio_sub_paused.store(false, Ordering::SeqCst);

    ensure_subtitle_window(&app)?;

    let target_lang = state
        .settings
        .lock()
        .unwrap()
        .screen_read
        .translate_target_lang
        .clone();
    let initial = serde_json::json!({
        "mode": "audio",
        "status": "listening",
        "targetLang": target_lang,
        "originalText": "",
        "translatedText": "Listening to desktop audio…",
    });
    *state.pin_watch_last.lock().unwrap() = Some(initial.clone());
    let _ = app.emit("desktop:subtitle-updated", &initial);

    let gen_ref = Arc::clone(&state.audio_sub_gen);
    let active_ref = Arc::clone(&state.audio_sub_active);
    let paused_ref = Arc::clone(&state.audio_sub_paused);

    tauri::async_runtime::spawn(async move {
        loop {
            if gen_ref.load(Ordering::SeqCst) != my_gen {
                break;
            }
            if paused_ref.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(450)).await;
                continue;
            }
            let Some(st) = app.try_state::<AppState>() else {
                break;
            };
            if st.stealth.lock().unwrap().is_active() {
                tokio::time::sleep(Duration::from_millis(800)).await;
                continue;
            }

            let gen_for_cap = Arc::clone(&gen_ref);
            let captured = tokio::task::spawn_blocking(move || {
                capture_system_audio_chunk_wav_b64_cancellable(
                    3500,
                    0.008,
                    Some((gen_for_cap.as_ref(), my_gen)),
                )
            })
            .await;

            if gen_ref.load(Ordering::SeqCst) != my_gen {
                break;
            }

            let wav_b64 = match captured {
                Ok(Ok(Some(b64))) => b64,
                Ok(Ok(None)) => {
                    // Silence — skip backend call without spamming UI
                    continue;
                }
                Ok(Err(err)) => {
                    let payload = serde_json::json!({
                        "mode": "audio",
                        "status": "error",
                        "error": err,
                    });
                    *st.pin_watch_last.lock().unwrap() = Some(payload.clone());
                    let _ = app.emit("desktop:subtitle-updated", &payload);
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    continue;
                }
                Err(_) => {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                }
            };

            let cfg = st.settings.lock().unwrap().clone();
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
                serde_json::json!({
                    "mode": "audio",
                    "status": "translating",
                    "targetLang": target_lang,
                }),
            );

            let accept_invalid =
                cfg.connection.accept_self_signed_tls && is_local_server_url(&base);
            let Ok(client) = reqwest::Client::builder()
                .danger_accept_invalid_certs(accept_invalid)
                .timeout(Duration::from_secs(45))
                .build()
            else {
                continue;
            };

            let mut req = client
                .post(format!("{base}/api/translate/audio"))
                .json(&serde_json::json!({
                    "audio_base64": wav_b64,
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
                        if json.get("empty").and_then(|v| v.as_bool()).unwrap_or(false) {
                            let _ = app.emit(
                                "desktop:subtitle-updated",
                                serde_json::json!({
                                    "mode": "audio",
                                    "status": "listening",
                                    "targetLang": target_lang,
                                }),
                            );
                            continue;
                        }
                        let payload = serde_json::json!({
                            "mode": "audio",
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
                    let status = resp.status();
                    let detail = resp.text().await.unwrap_or_default();
                    let short: String = detail.chars().take(160).collect();
                    let _ = app.emit(
                        "desktop:subtitle-updated",
                        serde_json::json!({
                            "mode": "audio",
                            "status": "error",
                            "error": format!("Audio translate HTTP {status}: {short}"),
                        }),
                    );
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
                Err(e) => {
                    let _ = app.emit(
                        "desktop:subtitle-updated",
                        serde_json::json!({
                            "mode": "audio",
                            "status": "error",
                            "error": format!("Audio translate failed: {e}"),
                        }),
                    );
                    tokio::time::sleep(Duration::from_secs(2)).await;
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
pub(crate) fn start_live_audio_subtitles(app: AppHandle) -> Result<(), String> {
    start_live_audio_loop(app)
}

#[tauri::command]
pub(crate) fn toggle_live_audio_subtitles(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    if state.audio_sub_active.load(Ordering::SeqCst) {
        stop_live_audio_subtitles(app, state);
        Ok(false)
    } else {
        start_live_audio_loop(app)?;
        Ok(true)
    }
}

#[tauri::command]
pub(crate) fn set_live_audio_paused(app: AppHandle, state: State<'_, AppState>, paused: bool) {
    state.audio_sub_paused.store(paused, Ordering::SeqCst);
    let _ = app.emit(
        "desktop:subtitle-updated",
        serde_json::json!({
            "mode": "audio",
            "status": if paused { "paused" } else { "listening" },
        }),
    );
}

#[tauri::command]
pub(crate) fn stop_live_audio_subtitles(app: AppHandle, state: State<'_, AppState>) {
    state.audio_sub_gen.fetch_add(1, Ordering::SeqCst);
    state.audio_sub_active.store(false, Ordering::SeqCst);
    state.audio_sub_paused.store(false, Ordering::SeqCst);
    if !state.pin_watch_active.load(Ordering::SeqCst) {
        if let Some(win) = app.get_webview_window("subtitle") {
            let _ = win.close();
        }
    }
}

#[tauri::command]
pub(crate) fn live_audio_status(state: State<'_, AppState>) -> serde_json::Value {
    serde_json::json!({
        "active": state.audio_sub_active.load(Ordering::SeqCst),
        "paused": state.audio_sub_paused.load(Ordering::SeqCst),
        "lastPayload": state.pin_watch_last.lock().unwrap().clone(),
    })
}


//! Focus Timers, Wall-Clock Alarms, Local To-Do Checklist, Bubble Chat History & Settings Backup.

use chrono::Local;
use oa_settings::{AlarmEntry, DesktopSettings, SettingsStore};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, State};

use crate::mood_alarms::{
    custom_alarm_sound_path, load_todos, save_mood_state, save_todos, ActiveTimer, TodoItem,
};
use crate::{sync_autostart_and_shortcuts, validate_base64_data_url, AppState};

pub const MAX_CHAT_HISTORY_MESSAGES: usize = 80;
pub const MAX_CHAT_HISTORY_MSG_CHARS: usize = 2000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChatHistoryEntry {
    pub role: String,
    pub text: String,
    #[serde(default)]
    pub ts: String,
}

fn chat_history_path(store: &SettingsStore) -> PathBuf {
    store
        .settings_path()
        .with_file_name("companion_chat_history.json")
}

pub(crate) fn sanitize_chat_history(entries: Vec<ChatHistoryEntry>) -> Vec<ChatHistoryEntry> {
    let mut cleaned: Vec<ChatHistoryEntry> = entries
        .into_iter()
        .filter_map(|mut e| {
            let role = match e.role.as_str() {
                "user" | "assistant" | "system" => e.role,
                _ => return None,
            };
            let text: String = e.text.trim().chars().take(MAX_CHAT_HISTORY_MSG_CHARS).collect();
            if text.is_empty() {
                return None;
            }
            e.role = role;
            e.text = text;
            e.ts = e.ts.trim().chars().take(40).collect();
            Some(e)
        })
        .collect();
    if cleaned.len() > MAX_CHAT_HISTORY_MESSAGES {
        let drop_n = cleaned.len() - MAX_CHAT_HISTORY_MESSAGES;
        cleaned.drain(0..drop_n);
    }
    cleaned
}

fn load_chat_history_from_store(store: &SettingsStore) -> Vec<ChatHistoryEntry> {
    let path = chat_history_path(store);
    if let Ok(raw) = std::fs::read_to_string(path) {
        if let Ok(parsed) = serde_json::from_str::<Vec<ChatHistoryEntry>>(&raw) {
            return sanitize_chat_history(parsed);
        }
    }
    Vec::new()
}

fn save_chat_history_to_store(
    store: &SettingsStore,
    entries: Vec<ChatHistoryEntry>,
) -> Result<Vec<ChatHistoryEntry>, String> {
    let clean = sanitize_chat_history(entries);
    let path = chat_history_path(store);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(&clean).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(clean)
}

#[tauri::command]
pub(crate) fn chat_history_load(state: State<'_, AppState>) -> Vec<ChatHistoryEntry> {
    if !state.settings.lock().unwrap().bubble.persist_history {
        return Vec::new();
    }
    load_chat_history_from_store(&state.store)
}

#[tauri::command]
pub(crate) fn chat_history_save(
    state: State<'_, AppState>,
    entries: Vec<ChatHistoryEntry>,
) -> Result<usize, String> {
    if !state.settings.lock().unwrap().bubble.persist_history {
        return Ok(0);
    }
    let saved = save_chat_history_to_store(&state.store, entries)?;
    Ok(saved.len())
}

#[tauri::command]
pub(crate) fn chat_history_clear(state: State<'_, AppState>) -> Result<(), String> {
    let path = chat_history_path(&state.store);
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Focus Timer & Local Reminders
// ---------------------------------------------------------------------------
#[tauri::command]
pub(crate) fn timer_list(state: State<'_, AppState>) -> Vec<serde_json::Value> {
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
pub(crate) fn timer_start(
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
        if timers.len() >= 32 {
            return Err("Maximum of 32 concurrent active timers reached.".to_string());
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
pub(crate) fn timer_cancel(app: AppHandle, state: State<'_, AppState>, id: Option<String>) {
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

// ---------------------------------------------------------------------------
// Wall-Clock Alarm Clock & Custom Alarm Sound
// ---------------------------------------------------------------------------
#[tauri::command]
pub(crate) fn alarm_list(state: State<'_, AppState>) -> Vec<AlarmEntry> {
    state.settings.lock().unwrap().alarms.clone()
}

#[tauri::command]
pub(crate) fn alarm_upsert(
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
        if cfg.alarms.len() >= 64 {
            return Err("Maximum of 64 alarms reached.".to_string());
        }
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
pub(crate) fn alarm_delete(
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
pub(crate) fn alarm_snooze(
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

#[tauri::command]
pub(crate) fn alarm_save_custom_sound(
    state: State<'_, AppState>,
    data_url: String,
    file_name: Option<String>,
) -> Result<serde_json::Value, String> {
    let path = custom_alarm_sound_path(&state.store);
    let meta_path = path.with_file_name("custom_alarm_audio_name.txt");
    let trimmed = data_url.trim();
    if trimmed.is_empty() {
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&meta_path);
        return Ok(serde_json::json!({ "ok": true, "fileName": "" }));
    }
    if trimmed.len() > 11 * 1024 * 1024 {
        return Err("Custom alarm audio exceeds 8 MB limit.".to_string());
    }
    validate_base64_data_url(
        trimmed,
        &[
            "audio/mpeg",
            "audio/mp3",
            "audio/wav",
            "audio/x-wav",
            "audio/wave",
            "audio/ogg",
            "audio/flac",
            "audio/webm",
            "audio/aac",
            "audio/mp4",
        ],
    )?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, trimmed).map_err(|e| e.to_string())?;
    let name = file_name
        .unwrap_or_else(|| "custom_alarm".to_string())
        .trim()
        .chars()
        .take(100)
        .collect::<String>();
    let _ = std::fs::write(&meta_path, &name);
    Ok(serde_json::json!({ "ok": true, "fileName": name }))
}

#[tauri::command]
pub(crate) fn alarm_load_custom_sound(state: State<'_, AppState>) -> serde_json::Value {
    let path = custom_alarm_sound_path(&state.store);
    let meta_path = path.with_file_name("custom_alarm_audio_name.txt");
    let data_url = std::fs::read_to_string(&path).unwrap_or_default();
    let file_name = std::fs::read_to_string(&meta_path).unwrap_or_default();
    serde_json::json!({ "dataUrl": data_url, "fileName": file_name })
}

// ---------------------------------------------------------------------------
// Local To-Do Checklist & Settings Backup / Restore
// ---------------------------------------------------------------------------
#[tauri::command]
pub(crate) fn todo_list(state: State<'_, AppState>) -> Vec<TodoItem> {
    load_todos(&state.store)
}

#[tauri::command]
pub(crate) fn todo_add(state: State<'_, AppState>, text: String) -> Result<Vec<TodoItem>, String> {
    let clean: String = text.trim().chars().take(180).collect();
    if clean.is_empty() {
        return Err("Task text cannot be empty.".to_string());
    }
    let mut items = load_todos(&state.store);
    if items.len() >= 500 {
        return Err(
            "Maximum of 500 To-Do items reached (clear completed tasks first).".to_string(),
        );
    }
    items.push(TodoItem {
        id: format!("td_{}", Local::now().timestamp_millis()),
        text: clean,
        done: false,
        created_at: Local::now().format("%Y-%m-%d %H:%M").to_string(),
    });
    save_todos(&state.store, &items)?;
    Ok(items)
}

#[tauri::command]
pub(crate) fn todo_toggle(state: State<'_, AppState>, id: String) -> Result<Vec<TodoItem>, String> {
    let mut items = load_todos(&state.store);
    let mut newly_done = false;
    for item in &mut items {
        if item.id == id {
            item.done = !item.done;
            newly_done = item.done;
            break;
        }
    }
    save_todos(&state.store, &items)?;
    if newly_done {
        let mut ms = state.mood_state.lock().unwrap();
        ms.tasks_done_today = ms.tasks_done_today.saturating_add(1);
        ms.mood_score = (ms.mood_score + 3).min(100);
        save_mood_state(&state.store, &ms);
    }
    Ok(items)
}

#[tauri::command]
pub(crate) fn todo_delete(state: State<'_, AppState>, id: String) -> Result<Vec<TodoItem>, String> {
    let mut items = load_todos(&state.store);
    items.retain(|i| i.id != id);
    save_todos(&state.store, &items)?;
    Ok(items)
}

#[tauri::command]
pub(crate) fn todo_clear_done(state: State<'_, AppState>) -> Result<Vec<TodoItem>, String> {
    let mut items = load_todos(&state.store);
    items.retain(|i| !i.done);
    save_todos(&state.store, &items)?;
    Ok(items)
}

pub(crate) fn merge_imported_settings_preserving_connection(
    current: &DesktopSettings,
    mut imported: DesktopSettings,
) -> DesktopSettings {
    // Prevent imported backup files from hijacking serverUrl / TLS / autostart to exfiltrate .api_key
    imported.connection = current.connection.clone();
    imported.sanitize();
    imported
}

#[tauri::command]
pub(crate) fn settings_export_backup(state: State<'_, AppState>) -> Result<String, String> {
    let cfg = state.settings.lock().unwrap().clone();
    let todos = load_todos(&state.store);
    let mut settings_val = serde_json::to_value(&cfg).map_err(|e| e.to_string())?;
    if let Some(obj) = settings_val.as_object_mut() {
        obj.remove("connection");
    }
    let bundle = serde_json::json!({
        "format": "open-anime-assistant-desktop-backup",
        "version": 1,
        "exportedAt": Local::now().to_rfc3339(),
        "settings": settings_val,
        "todos": todos,
    });
    serde_json::to_string_pretty(&bundle).map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) fn settings_import_backup(
    app: AppHandle,
    state: State<'_, AppState>,
    json_str: String,
) -> Result<DesktopSettings, String> {
    if json_str.len() > 2 * 1024 * 1024 {
        return Err("Backup JSON exceeds 2 MB limit.".to_string());
    }
    let val: serde_json::Value =
        serde_json::from_str(&json_str).map_err(|e| format!("Invalid backup JSON: {e}"))?;
    let raw_settings = val.get("settings").cloned().unwrap_or(val.clone());
    let parsed: DesktopSettings = serde_json::from_value(raw_settings)
        .map_err(|e| format!("Invalid desktop settings structure: {e}"))?;
    let current = state.settings.lock().unwrap().clone();
    let merged = merge_imported_settings_preserving_connection(&current, parsed);
    let saved = state.store.save(&merged).map_err(|e| e.to_string())?;
    *state.settings.lock().unwrap() = saved.clone();
    if let Some(raw_todos) = val.get("todos") {
        if let Ok(mut todos) = serde_json::from_value::<Vec<TodoItem>>(raw_todos.clone()) {
            todos.truncate(500);
            for t in &mut todos {
                t.text = t.text.trim().chars().take(180).collect();
            }
            todos.retain(|t| !t.text.is_empty());
            let _ = save_todos(&state.store, &todos);
        }
    }
    sync_autostart_and_shortcuts(&app, &saved);
    let _ = app.emit("desktop:settings-updated", &saved);
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_history_sanitizer_caps_count_and_length() {
        let mut raw = Vec::new();
        for i in 0..120 {
            raw.push(ChatHistoryEntry {
                role: if i % 2 == 0 {
                    "user".to_string()
                } else {
                    "assistant".to_string()
                },
                text: format!("msg_{i}_") + &"a".repeat(2500),
                ts: "08:00".to_string(),
            });
        }
        raw.push(ChatHistoryEntry {
            role: "bogus".to_string(),
            text: "should be dropped".to_string(),
            ts: "".to_string(),
        });
        let clean = sanitize_chat_history(raw);
        assert_eq!(clean.len(), MAX_CHAT_HISTORY_MESSAGES);
        assert!(clean[0].text.starts_with("msg_40_"));
        assert_eq!(clean[0].text.chars().count(), MAX_CHAT_HISTORY_MSG_CHARS);
    }
}


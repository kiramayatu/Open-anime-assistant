//! Customizable companion mood, daily bond stats, alarm schedule helpers,
//! custom alarm sound storage, and local To-Do checklist persistence.

use chrono::{Local, Weekday};
use oa_settings::{MoodSettings, SettingsStore};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveTimer {
    pub id: String,
    pub kind: String, // "focus" | "reminder" | "snooze"
    pub label: String,
    pub duration_secs: u64,
    pub ends_at_ts: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionMoodState {
    pub date: String,
    pub headpats_today: u32,
    pub focus_minutes_today: u32,
    pub chats_today: u32,
    #[serde(default)]
    pub tasks_done_today: u32,
    pub mood_score: u32, // 0..100
    pub last_greeting_slot: String,
}

impl Default for CompanionMoodState {
    fn default() -> Self {
        Self {
            date: Local::now().format("%Y-%m-%d").to_string(),
            headpats_today: 0,
            focus_minutes_today: 0,
            chats_today: 0,
            tasks_done_today: 0,
            mood_score: 72,
            last_greeting_slot: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TodoItem {
    pub id: String,
    pub text: String,
    pub done: bool,
    pub created_at: String,
}

pub fn alarm_matches_weekday(repeat: &str, wd: Weekday) -> bool {
    match repeat {
        "weekdays" => !matches!(wd, Weekday::Sat | Weekday::Sun),
        "weekends" => matches!(wd, Weekday::Sat | Weekday::Sun),
        _ => true,
    }
}

pub fn mood_state_path(store: &SettingsStore) -> PathBuf {
    store.settings_path().with_file_name("companion_mood.json")
}

pub fn todos_path(store: &SettingsStore) -> PathBuf {
    store.settings_path().with_file_name("companion_todos.json")
}

pub fn custom_alarm_sound_path(store: &SettingsStore) -> PathBuf {
    store.settings_path().with_file_name("custom_alarm_audio.txt")
}

pub fn load_mood_state(store: &SettingsStore) -> CompanionMoodState {
    let today = Local::now().format("%Y-%m-%d").to_string();
    let loaded: CompanionMoodState = std::fs::read_to_string(mood_state_path(store))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    if loaded.date != today {
        CompanionMoodState {
            date: today,
            headpats_today: 0,
            focus_minutes_today: 0,
            chats_today: 0,
            tasks_done_today: 0,
            mood_score: loaded.mood_score.clamp(65, 85),
            last_greeting_slot: String::new(),
        }
    } else {
        loaded
    }
}

pub fn save_mood_state(store: &SettingsStore, st: &CompanionMoodState) {
    let path = mood_state_path(store);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(st) {
        let _ = std::fs::write(path, json);
    }
}

pub fn load_todos(store: &SettingsStore) -> Vec<TodoItem> {
    std::fs::read_to_string(todos_path(store))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_todos(store: &SettingsStore, items: &[TodoItem]) -> Result<(), String> {
    let path = todos_path(store);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(items).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| e.to_string())
}

pub fn current_day_slot(hour: u32) -> &'static str {
    match hour {
        5..=11 => "morning",
        12..=16 => "afternoon",
        17..=21 => "evening",
        _ => "night",
    }
}

pub fn resolve_mood_line(cfg: &MoodSettings, slot: &str, seed: usize) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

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


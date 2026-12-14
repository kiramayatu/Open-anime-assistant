//! Persistent desktop settings manager and restricted-permission API key store
//! for the Open Anime Assistant desktop companion.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DesktopSettings {
    #[serde(default)]
    pub connection: ConnectionSettings,
    #[serde(default)]
    pub companion: CompanionSettings,
    #[serde(default)]
    pub bubble: BubbleSettings,
    #[serde(default)]
    pub screen_read: ScreenReadSettings,
    #[serde(default)]
    pub stealth: StealthSettings,
    #[serde(default)]
    pub hotkeys: HotkeySettings,
    #[serde(default)]
    pub mood: MoodSettings,
    #[serde(default)]
    pub voice: VoiceSettings,
    #[serde(default)]
    pub alarms: Vec<AlarmEntry>,
    #[serde(default)]
    pub first_run_completed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionSettings {
    pub server_url: String,
    pub auto_start_backend: bool,
    pub accept_self_signed_tls: bool,
}

impl Default for ConnectionSettings {
    fn default() -> Self {
        Self {
            server_url: "http://127.0.0.1:12393".to_string(),
            auto_start_backend: false,
            accept_self_signed_tls: false,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum AvatarMode {
    #[default]
    ChibiSprite,
    CompactLive2d,
    FullLive2d,
}

fn default_afk_sleep_secs() -> u32 {
    60
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CompanionSettings {
    pub avatar_mode: AvatarMode,
    pub sprite_pack: String,
    pub scale: f32,
    pub opacity: f32,
    pub walk_enabled: bool,
    pub walk_speed: f32,
    pub pause_on_hover: bool,
    pub start_visible: bool,
    #[serde(default = "default_afk_sleep_secs")]
    pub afk_sleep_secs: u32,
    #[serde(default = "default_true")]
    pub voice_reactions: bool,
    #[serde(default)]
    pub monitor_index: Option<usize>,
    #[serde(default = "default_true")]
    pub headpat_enabled: bool,
    #[serde(default = "default_true")]
    pub music_notes_enabled: bool,
    #[serde(default)]
    pub break_reminder_minutes: u32,
    #[serde(default)]
    pub sprite_pack_personas: std::collections::HashMap<String, String>,
    #[serde(default = "default_true")]
    pub window_perch_enabled: bool,
}

impl Default for CompanionSettings {
    fn default() -> Self {
        Self {
            avatar_mode: AvatarMode::ChibiSprite,
            sprite_pack: "default-chibi".to_string(),
            scale: 1.0,
            opacity: 1.0,
            walk_enabled: true,
            walk_speed: 55.0,
            pause_on_hover: true,
            start_visible: true,
            afk_sleep_secs: default_afk_sleep_secs(),
            voice_reactions: true,
            monitor_index: None,
            headpat_enabled: true,
            music_notes_enabled: true,
            break_reminder_minutes: 0,
            sprite_pack_personas: std::collections::HashMap::new(),
            window_perch_enabled: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BubbleSettings {
    pub theme: String,
    pub font_size: u16,
    pub auto_open_on_reminder: bool,
    pub auto_dismiss_secs: u32,
    #[serde(default = "default_true")]
    pub persist_history: bool,
}

impl Default for BubbleSettings {
    fn default() -> Self {
        Self {
            theme: "glass".to_string(),
            font_size: 13,
            auto_open_on_reminder: true,
            auto_dismiss_secs: 0,
            persist_history: true,
        }
    }
}

fn default_cache_frames() -> u32 {
    3
}

fn default_translate_lang() -> String {
    "English".to_string()
}

fn default_translate_hotkey() -> String {
    "Alt+T".to_string()
}

fn default_clipboard_hotkey() -> String {
    "Alt+C".to_string()
}

fn default_ptt_mode() -> String {
    "toggle".to_string()
}

fn default_mood_preset() -> String {
    "cheerful".to_string()
}

fn default_alarm_repeat() -> String {
    "daily".to_string()
}

fn default_chime_style() -> String {
    "music_box".to_string()
}

fn default_vad_threshold() -> f32 {
    0.025
}

fn default_silence_ms() -> u32 {
    1200
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VoiceSettings {
    #[serde(default)]
    pub hands_free_enabled: bool,
    /// User-configurable wake words (e.g. `["hey hana", "joucho"]`). Empty = respond to all speech when hands-free is enabled.
    #[serde(default)]
    pub wake_words: Vec<String>,
    #[serde(default = "default_vad_threshold")]
    pub vad_threshold: f32,
    #[serde(default = "default_silence_ms")]
    pub silence_ms: u32,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            hands_free_enabled: false,
            wake_words: Vec::new(),
            vad_threshold: default_vad_threshold(),
            silence_ms: default_silence_ms(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AlarmEntry {
    pub id: String,
    pub label: String,
    pub hour: u8,
    pub minute: u8,
    #[serde(default = "default_alarm_repeat")]
    pub repeat: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub play_chime: bool,
    #[serde(default = "default_chime_style")]
    pub chime_style: String,
    #[serde(default = "default_true")]
    pub speak_wakeup: bool,
    #[serde(default)]
    pub last_fired_date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MoodSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_mood_preset")]
    pub preset: String,
    #[serde(default = "default_true")]
    pub launch_greeting: bool,
    #[serde(default)]
    pub custom_morning: String,
    #[serde(default)]
    pub custom_afternoon: String,
    #[serde(default)]
    pub custom_evening: String,
    #[serde(default)]
    pub custom_night: String,
    #[serde(default)]
    pub custom_headpat_lines: Vec<String>,
    #[serde(default)]
    pub custom_focus_done_line: String,
    #[serde(default)]
    pub custom_alarm_line: String,
}

impl Default for MoodSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            preset: default_mood_preset(),
            launch_greeting: true,
            custom_morning: String::new(),
            custom_afternoon: String::new(),
            custom_evening: String::new(),
            custom_night: String::new(),
            custom_headpat_lines: Vec::new(),
            custom_focus_done_line: String::new(),
            custom_alarm_line: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScreenReadSettings {
    pub cron_enabled: bool,
    pub interval_minutes: u32,
    pub cron_expression: String,
    pub skip_if_unchanged: bool,
    pub max_resolution: u32,
    pub window_title_only: bool,
    #[serde(default)]
    pub proactive_comment: bool,
    #[serde(default = "default_cache_frames")]
    pub cache_frames: u32,
    #[serde(default = "default_true")]
    pub include_running_apps: bool,
    #[serde(default = "default_true")]
    pub include_now_playing: bool,
    #[serde(default = "default_translate_lang")]
    pub translate_target_lang: String,
    #[serde(default)]
    pub translate_read_aloud: bool,
}

impl Default for ScreenReadSettings {
    fn default() -> Self {
        Self {
            cron_enabled: false,
            interval_minutes: 5,
            cron_expression: String::new(),
            skip_if_unchanged: true,
            max_resolution: 1280,
            window_title_only: false,
            proactive_comment: false,
            cache_frames: default_cache_frames(),
            include_running_apps: true,
            include_now_playing: true,
            translate_target_lang: default_translate_lang(),
            translate_read_aloud: false,
        }
    }
}

fn default_dnd_app_keywords() -> Vec<String> {
    vec![
        "zoom".to_string(),
        "teams".to_string(),
        "webex".to_string(),
        "obs".to_string(),
        "discord".to_string(),
        "meet.google.com".to_string(),
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StealthSettings {
    pub enabled: bool,
    pub duration_minutes: u32,
    pub meeting_auto_hide: bool,
    #[serde(default = "default_true")]
    pub fullscreen_auto_stealth: bool,
    #[serde(default)]
    pub auto_hide_overlay_on_dnd: bool,
    #[serde(default = "default_dnd_app_keywords")]
    pub dnd_app_keywords: Vec<String>,
}

impl Default for StealthSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            duration_minutes: 30,
            meeting_auto_hide: false,
            fullscreen_auto_stealth: true,
            auto_hide_overlay_on_dnd: false,
            dnd_app_keywords: default_dnd_app_keywords(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HotkeySettings {
    pub toggle_bubble: String,
    pub capture_screen: String,
    pub push_to_talk: String,
    pub boss_key: String,
    pub launch_at_login: bool,
    #[serde(default = "default_translate_hotkey")]
    pub translate_region: String,
    #[serde(default = "default_clipboard_hotkey")]
    pub ask_clipboard: String,
    #[serde(default = "default_ptt_mode")]
    pub push_to_talk_mode: String,
}

impl Default for HotkeySettings {
    fn default() -> Self {
        Self {
            toggle_bubble: "Ctrl+Shift+Space".to_string(),
            capture_screen: "Ctrl+Shift+A".to_string(),
            push_to_talk: "Ctrl+Shift+V".to_string(),
            boss_key: "Ctrl+Shift+H".to_string(),
            launch_at_login: false,
            translate_region: default_translate_hotkey(),
            ask_clipboard: default_clipboard_hotkey(),
            push_to_talk_mode: default_ptt_mode(),
        }
    }
}

impl DesktopSettings {
    /// Clamp numeric settings to safe ranges and normalize URLs.
    pub fn sanitize(&mut self) {
        self.connection.server_url = self
            .connection
            .server_url
            .trim()
            .trim_end_matches('/')
            .to_string();
        if self.connection.server_url.is_empty() {
            self.connection.server_url = ConnectionSettings::default().server_url;
        }
        self.companion.scale = self.companion.scale.clamp(0.5, 2.5);
        self.companion.opacity = self.companion.opacity.clamp(0.25, 1.0);
        self.companion.walk_speed = self.companion.walk_speed.clamp(10.0, 220.0);
        self.companion.break_reminder_minutes = self.companion.break_reminder_minutes.min(240);
        self.bubble.font_size = self.bubble.font_size.clamp(11, 22);
        if !matches!(self.bubble.theme.as_str(), "dark" | "light" | "glass") {
            self.bubble.theme = "glass".to_string();
        }
        self.screen_read.interval_minutes = self.screen_read.interval_minutes.clamp(1, 240);
        self.screen_read.max_resolution = self.screen_read.max_resolution.clamp(640, 2560);
        if self.screen_read.translate_target_lang.trim().is_empty() {
            self.screen_read.translate_target_lang = default_translate_lang();
        }
        if !matches!(self.hotkeys.push_to_talk_mode.as_str(), "hold" | "toggle") {
            self.hotkeys.push_to_talk_mode = default_ptt_mode();
        }
        if !matches!(
            self.mood.preset.as_str(),
            "cheerful" | "calm" | "playful" | "focused" | "custom"
        ) {
            self.mood.preset = default_mood_preset();
        }
        self.mood.custom_morning = truncate_chars(self.mood.custom_morning.trim(), 300);
        self.mood.custom_afternoon = truncate_chars(self.mood.custom_afternoon.trim(), 300);
        self.mood.custom_evening = truncate_chars(self.mood.custom_evening.trim(), 300);
        self.mood.custom_night = truncate_chars(self.mood.custom_night.trim(), 300);
        self.mood.custom_focus_done_line =
            truncate_chars(self.mood.custom_focus_done_line.trim(), 300);
        self.mood.custom_alarm_line = truncate_chars(self.mood.custom_alarm_line.trim(), 300);
        self.mood.custom_headpat_lines = self
            .mood
            .custom_headpat_lines
            .iter()
            .map(|l| truncate_chars(l.trim(), 300))
            .filter(|l| !l.is_empty())
            .take(32)
            .collect();

        if self.companion.sprite_pack_personas.len() > 64 {
            let mut entries: Vec<(String, String)> = self
                .companion
                .sprite_pack_personas
                .drain()
                .map(|(k, v)| (truncate_chars(k.trim(), 120), truncate_chars(v.trim(), 120)))
                .filter(|(k, v)| !k.is_empty() && !v.is_empty())
                .collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            entries.truncate(64);
            self.companion.sprite_pack_personas = entries.into_iter().collect();
        } else {
            self.companion.sprite_pack_personas = self
                .companion
                .sprite_pack_personas
                .drain()
                .map(|(k, v)| (truncate_chars(k.trim(), 120), truncate_chars(v.trim(), 120)))
                .filter(|(k, v)| !k.is_empty() && !v.is_empty())
                .collect();
        }

        self.alarms.truncate(64);
        for alarm in &mut self.alarms {
            alarm.id = truncate_chars(alarm.id.trim(), 64);
            alarm.hour = alarm.hour.min(23);
            alarm.minute = alarm.minute.min(59);
            if !matches!(
                alarm.repeat.as_str(),
                "once" | "daily" | "weekdays" | "weekends"
            ) {
                alarm.repeat = default_alarm_repeat();
            }
            if !matches!(
                alarm.chime_style.as_str(),
                "music_box" | "morning_bell" | "soft_chime" | "retro_8bit" | "custom"
            ) {
                alarm.chime_style = default_chime_style();
            }
            let trimmed_label = alarm.label.trim();
            if trimmed_label.is_empty() {
                alarm.label = "Alarm".to_string();
            } else {
                alarm.label = truncate_chars(trimmed_label, 80);
            }
        }
        self.voice.vad_threshold = self.voice.vad_threshold.clamp(0.005, 0.15);
        self.voice.silence_ms = self.voice.silence_ms.clamp(400, 4000);
        self.voice.wake_words = self
            .voice
            .wake_words
            .iter()
            .map(|w| truncate_chars(w.trim(), 64))
            .filter(|w| !w.is_empty())
            .take(12)
            .collect();
        self.stealth.duration_minutes = self.stealth.duration_minutes.min(480);
        self.stealth.dnd_app_keywords = self
            .stealth
            .dnd_app_keywords
            .iter()
            .map(|k| truncate_chars(k.trim(), 64))
            .filter(|k| !k.is_empty())
            .take(32)
            .collect();
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

/// Manages `desktop.json` and the restricted `.api_key` file inside a config directory.
#[derive(Debug, Clone)]
pub struct SettingsStore {
    config_dir: PathBuf,
}

impl SettingsStore {
    pub fn default_store() -> Self {
        let dir = directories::ProjectDirs::from("com", "open-anime-assistant", "desktop")
            .map(|p| p.config_dir().to_path_buf())
            .unwrap_or_else(|| PathBuf::from(".open-anime-assistant"));
        Self { config_dir: dir }
    }

    pub fn with_dir(config_dir: impl AsRef<Path>) -> Self {
        Self {
            config_dir: config_dir.as_ref().to_path_buf(),
        }
    }

    pub fn settings_path(&self) -> PathBuf {
        self.config_dir.join("desktop.json")
    }

    pub fn api_key_path(&self) -> PathBuf {
        self.config_dir.join(".api_key")
    }

    pub fn load(&self) -> DesktopSettings {
        let path = self.settings_path();
        match fs::read_to_string(&path) {
            Ok(raw) => {
                let mut parsed: DesktopSettings =
                    serde_json::from_str(&raw).unwrap_or_else(|_| DesktopSettings::default());
                parsed.sanitize();
                parsed
            }
            Err(_) => DesktopSettings::default(),
        }
    }

    pub fn save(&self, settings: &DesktopSettings) -> io::Result<DesktopSettings> {
        fs::create_dir_all(&self.config_dir)?;
        let mut clean = settings.clone();
        clean.sanitize();
        let json = serde_json::to_string_pretty(&clean)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let tmp = self.config_dir.join("desktop.json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(&tmp, self.settings_path())?;
        Ok(clean)
    }

    pub fn load_api_key(&self) -> String {
        fs::read_to_string(self.api_key_path())
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    }

    pub fn save_api_key(&self, api_key: &str) -> io::Result<()> {
        fs::create_dir_all(&self.config_dir)?;
        let path = self.api_key_path();
        let trimmed = api_key.trim();
        if trimmed.is_empty() {
            if path.exists() {
                fs::remove_file(&path)?;
            }
            return Ok(());
        }
        fs::write(&path, trimmed)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(name: &str) -> SettingsStore {
        let dir = std::env::temp_dir().join(format!(
            "oa_settings_test_{}_{}",
            name,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        SettingsStore::with_dir(dir)
    }

    #[test]
    fn defaults_have_cron_and_stealth_disabled() {
        let cfg = DesktopSettings::default();
        assert!(!cfg.screen_read.cron_enabled);
        assert!(!cfg.stealth.enabled);
        assert_eq!(cfg.stealth.duration_minutes, 30);
        assert_eq!(cfg.companion.avatar_mode, AvatarMode::ChibiSprite);
        assert_eq!(cfg.connection.server_url, "http://127.0.0.1:12393");
    }

    #[test]
    fn sanitize_and_roundtrip_save_load() {
        let store = temp_store("roundtrip");
        let mut cfg = DesktopSettings::default();
        cfg.connection.server_url = " https://192.168.0.10:12393/ ".to_string();
        cfg.companion.scale = 9.9;
        cfg.companion.opacity = 0.05;
        cfg.stealth.enabled = true;
        cfg.stealth.duration_minutes = 45;

        let saved = store.save(&cfg).expect("save settings");
        assert_eq!(saved.connection.server_url, "https://192.168.0.10:12393");
        assert_eq!(saved.companion.scale, 2.5);
        assert_eq!(saved.companion.opacity, 0.25);

        let loaded = store.load();
        assert_eq!(loaded, saved);

        store.save_api_key("olv_secret_key_123").expect("save key");
        assert_eq!(store.load_api_key(), "olv_secret_key_123");
        store.save_api_key("").expect("clear key");
        assert_eq!(store.load_api_key(), "");
    }

    #[test]
    fn sanitize_caps_alarms_and_mood_strings() {
        let mut cfg = DesktopSettings::default();
        for i in 0..100 {
            cfg.alarms.push(AlarmEntry {
                id: format!("alarm_{i}"),
                label: "x".repeat(200),
                hour: 25,
                minute: 75,
                repeat: "daily".to_string(),
                enabled: true,
                play_chime: true,
                chime_style: "music_box".to_string(),
                speak_wakeup: true,
                last_fired_date: None,
            });
        }
        cfg.mood.custom_morning = "m".repeat(500);
        cfg.mood.custom_headpat_lines = (0..50).map(|_| "h".repeat(400)).collect();
        for i in 0..80 {
            cfg.companion
                .sprite_pack_personas
                .insert(format!("pack_{i}"), "persona.yaml".to_string());
        }

        cfg.sanitize();

        assert_eq!(cfg.alarms.len(), 64);
        assert_eq!(cfg.alarms[0].label.chars().count(), 80);
        assert_eq!(cfg.alarms[0].hour, 23);
        assert_eq!(cfg.alarms[0].minute, 59);
        assert_eq!(cfg.mood.custom_morning.chars().count(), 300);
        assert_eq!(cfg.mood.custom_headpat_lines.len(), 32);
        assert_eq!(cfg.mood.custom_headpat_lines[0].chars().count(), 300);
        assert_eq!(cfg.companion.sprite_pack_personas.len(), 64);
    }
}


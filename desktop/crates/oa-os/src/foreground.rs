//! Lightweight active window title reader (Linux Mint X11, Hyprland Wayland, Windows).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ActiveWindowInfo {
    pub title: String,
    pub app_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DesktopWindowRect {
    pub id: String,
    pub title: String,
    pub app_name: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub is_fullscreen: bool,
}

fn is_self_companion_window(title: &str, app_name: &str) -> bool {
    let t = title.to_ascii_lowercase();
    let a = app_name.to_ascii_lowercase();
    t.contains("hana companion")
        || t.contains("hana bubble")
        || t.contains("hana quick menu")
        || t.contains("hana live subtitles")
        || t.contains("open anime assistant")
        || a.contains("open-anime-assistant")
}

/// Match active window title/app against user-configured Do-Not-Disturb keywords.
pub fn matches_dnd_keywords(title: &str, app_name: &str, keywords: &[String]) -> Option<String> {
    let t = title.to_ascii_lowercase();
    let a = app_name.to_ascii_lowercase();
    for kw in keywords {
        let needle = kw.trim().to_ascii_lowercase();
        if needle.len() < 2 {
            continue;
        }
        if t.contains(&needle) || a.contains(&needle) {
            return Some(kw.trim().to_string());
        }
    }
    None
}

/// Return true if the currently focused window is running in fullscreen mode.
#[cfg(target_os = "linux")]
pub fn is_active_window_fullscreen() -> bool {
    use std::process::Command;

    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        if let Ok(out) = Command::new("hyprctl").args(["activewindow", "-j"]).output() {
            if out.status.success() {
                if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
                    if let Some(fs) = val["fullscreen"].as_bool() {
                        return fs;
                    }
                    if let Some(fs_num) = val["fullscreen"].as_i64() {
                        return fs_num != 0;
                    }
                }
            }
        }
    }

    if let Ok(root) = Command::new("xprop")
        .args(["-root", "_NET_ACTIVE_WINDOW"])
        .output()
    {
        if root.status.success() {
            let line = String::from_utf8_lossy(&root.stdout);
            if let Some(wid) = line
                .split('#')
                .nth(1)
                .map(|s| s.trim().split(',').next().unwrap_or("").trim())
            {
                if !wid.is_empty() && wid != "0x0" {
                    if let Ok(prop) = Command::new("xprop")
                        .args(["-id", wid, "_NET_WM_STATE"])
                        .output()
                    {
                        if prop.status.success() {
                            let s = String::from_utf8_lossy(&prop.stdout);
                            if s.contains("_NET_WM_STATE_FULLSCREEN") {
                                return true;
                            }
                        }
                    }
                }
            }
        }
    }

    false
}

#[cfg(windows)]
pub fn is_active_window_fullscreen() -> bool {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowRect};

    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return false;
        }
        let mut wr = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetWindowRect(hwnd, &mut wr) == 0 {
            return false;
        }
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if mon.is_null() {
            return false;
        }
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            rcMonitor: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            rcWork: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            dwFlags: 0,
        };
        if GetMonitorInfoW(mon, &mut mi) == 0 {
            return false;
        }
        let mw = mi.rcMonitor.right - mi.rcMonitor.left;
        let mh = mi.rcMonitor.bottom - mi.rcMonitor.top;
        let ww = wr.right - wr.left;
        let wh = wr.bottom - wr.top;
        ww >= mw - 2 && wh >= mh - 2 && wr.left <= mi.rcMonitor.left + 2 && wr.top <= mi.rcMonitor.top + 2
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn is_active_window_fullscreen() -> bool {
    false
}

/// List visible desktop application window rectangles (excluding docks/desktop and this companion).
#[cfg(target_os = "linux")]
pub fn list_visible_window_rects() -> Vec<DesktopWindowRect> {
    use std::process::Command;

    // 1. Hyprland IPC
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        if let Ok(out) = Command::new("hyprctl").args(["clients", "-j"]).output() {
            if out.status.success() {
                if let Ok(arr) = serde_json::from_slice::<Vec<serde_json::Value>>(&out.stdout) {
                    let mut rects = Vec::new();
                    for item in arr {
                        if item["hidden"].as_bool().unwrap_or(false)
                            || !item["mapped"].as_bool().unwrap_or(true)
                        {
                            continue;
                        }
                        let title = item["title"].as_str().unwrap_or_default().to_string();
                        let app_name = item["class"].as_str().unwrap_or_default().to_string();
                        if is_self_companion_window(&title, &app_name) {
                            continue;
                        }
                        let at = item["at"].as_array();
                        let size = item["size"].as_array();
                        if let (Some(at), Some(size)) = (at, size) {
                            let x = at.first().and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                            let y = at.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                            let w = size.first().and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                            let h = size.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                            let fs = item["fullscreen"].as_bool().unwrap_or(false)
                                || item["fullscreen"].as_i64().unwrap_or(0) != 0;
                            if w >= 180.0 && h >= 100.0 && !fs {
                                rects.push(DesktopWindowRect {
                                    id: item["address"]
                                        .as_str()
                                        .unwrap_or("hypr")
                                        .to_string(),
                                    title,
                                    app_name,
                                    x,
                                    y,
                                    width: w,
                                    height: h,
                                    is_fullscreen: false,
                                });
                            }
                        }
                    }
                    return rects;
                }
            }
        }
    }

    // 2. X11 via `wmctrl -lGx` (only windows on the current active desktop)
    let active_desktop = Command::new("xprop")
        .args(["-root", "_NET_CURRENT_DESKTOP"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .split('=')
                .nth(1)
                .and_then(|s| s.trim().parse::<i32>().ok())
        });

    if let Ok(out) = Command::new("wmctrl").args(["-lGx"]).output() {
        if out.status.success() {
            let mut rects = Vec::new();
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let parts: Vec<&str> = line.split_whitespace().collect();
                // Format: WID DESK X Y W H WM_CLASS HOST TITLE...
                if parts.len() < 8 {
                    continue;
                }
                let desk: i32 = match parts[1].parse() {
                    Ok(d) => d,
                    Err(_) => continue,
                };
                // Skip sticky/desktop windows (-1) and windows on other workspaces
                if desk < 0 {
                    continue;
                }
                if let Some(cur) = active_desktop {
                    if desk != cur {
                        continue;
                    }
                }
                let Ok(x) = parts[2].parse::<f32>() else {
                    continue;
                };
                let Ok(y) = parts[3].parse::<f32>() else {
                    continue;
                };
                let Ok(w) = parts[4].parse::<f32>() else {
                    continue;
                };
                let Ok(h) = parts[5].parse::<f32>() else {
                    continue;
                };
                if w < 180.0 || h < 100.0 {
                    continue;
                }
                let wid = parts[0];
                // Skip minimized or fullscreen windows on X11 so pet never perches on invisible/fullscreen surfaces
                if let Ok(prop) = Command::new("xprop")
                    .args(["-id", wid, "_NET_WM_STATE"])
                    .output()
                {
                    if prop.status.success() {
                        let st = String::from_utf8_lossy(&prop.stdout);
                        if st.contains("_NET_WM_STATE_HIDDEN")
                            || st.contains("_NET_WM_STATE_FULLSCREEN")
                        {
                            continue;
                        }
                    }
                }
                let app_name = parts[6]
                    .split('.')
                    .next_back()
                    .unwrap_or(parts[6])
                    .trim()
                    .to_string();
                let title = parts[8..].join(" ");
                if is_self_companion_window(&title, &app_name) {
                    continue;
                }
                rects.push(DesktopWindowRect {
                    id: wid.to_string(),
                    title,
                    app_name,
                    x,
                    y,
                    width: w,
                    height: h,
                    is_fullscreen: false,
                });
            }
            return rects;
        }
    }

    Vec::new()
}

#[cfg(windows)]
pub fn list_visible_window_rects() -> Vec<DesktopWindowRect> {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowRect, GetWindowTextW, IsIconic, IsWindowVisible,
    };

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return 1;
        }
        let mut buf = [0u16; 256];
        let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if len <= 0 {
            return 1;
        }
        let title = String::from_utf16_lossy(&buf[..len as usize]);
        let app_name = title.split(" - ").last().unwrap_or("").to_string();
        if is_self_companion_window(&title, &app_name) {
            return 1;
        }
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetWindowRect(hwnd, &mut r) == 0 {
            return 1;
        }
        let w = (r.right - r.left) as f32;
        let h = (r.bottom - r.top) as f32;
        if w >= 180.0 && h >= 100.0 {
            let out = &mut *(lparam as *mut Vec<DesktopWindowRect>);
            out.push(DesktopWindowRect {
                id: format!("0x{:x}", hwnd as usize),
                title,
                app_name,
                x: r.left as f32,
                y: r.top as f32,
                width: w,
                height: h,
                is_fullscreen: false,
            });
        }
        1
    }

    let mut rects: Vec<DesktopWindowRect> = Vec::new();
    unsafe {
        let ptr = &mut rects as *mut Vec<DesktopWindowRect> as LPARAM;
        EnumWindows(Some(enum_proc), ptr);
    }
    rects
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn list_visible_window_rects() -> Vec<DesktopWindowRect> {
    Vec::new()
}

#[cfg(target_os = "linux")]
pub fn read_active_window() -> ActiveWindowInfo {
    use std::process::Command;

    // Hyprland IPC
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        if let Ok(out) = Command::new("hyprctl").args(["activewindow", "-j"]).output() {
            if out.status.success() {
                if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
                    return ActiveWindowInfo {
                        title: val["title"].as_str().unwrap_or_default().to_string(),
                        app_name: val["class"].as_str().unwrap_or_default().to_string(),
                    };
                }
            }
        }
    }

    // Linux X11 (Linux Mint / Cinnamon / XFCE / MATE) via xdotool
    if let Ok(out) = Command::new("xdotool")
        .args(["getactivewindow", "getwindowname"])
        .output()
    {
        if out.status.success() {
            let title = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !title.is_empty() {
                return ActiveWindowInfo {
                    app_name: title.split(" - ").last().unwrap_or("").to_string(),
                    title,
                };
            }
        }
    }

    // Fallback via xprop
    if let Ok(root) = Command::new("xprop")
        .args(["-root", "_NET_ACTIVE_WINDOW"])
        .output()
    {
        if root.status.success() {
            let line = String::from_utf8_lossy(&root.stdout);
            if let Some(wid) = line.split('#').nth(1).map(|s| s.trim().split(',').next().unwrap_or("").trim()) {
                if !wid.is_empty() && wid != "0x0" {
                    if let Ok(prop) = Command::new("xprop")
                        .args(["-id", wid, "WM_NAME"])
                        .output()
                    {
                        if prop.status.success() {
                            let s = String::from_utf8_lossy(&prop.stdout);
                            if let Some(quoted) = s.split('=').nth(1) {
                                let title = quoted.trim().trim_matches('"').to_string();
                                return ActiveWindowInfo {
                                    app_name: title.split(" - ").last().unwrap_or("").to_string(),
                                    title,
                                };
                            }
                        }
                    }
                }
            }
        }
    }

    ActiveWindowInfo::default()
}

#[cfg(windows)]
pub fn read_active_window() -> ActiveWindowInfo {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW};

    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return ActiveWindowInfo::default();
        }
        let mut buf = [0u16; 512];
        let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if len <= 0 {
            return ActiveWindowInfo::default();
        }
        let title = String::from_utf16_lossy(&buf[..len as usize]);
        ActiveWindowInfo {
            app_name: title.split(" - ").last().unwrap_or("").to_string(),
            title,
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn read_active_window() -> ActiveWindowInfo {
    ActiveWindowInfo::default()
}

/// Filter out low-level OS/shell daemons so the LLM sees meaningful user apps & services.
fn is_noise_process(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty() || lower.len() < 2 {
        return true;
    }
    const NOISE_EXACT: &[&str] = &[
        "systemd",
        "init",
        "bash",
        "sh",
        "zsh",
        "fish",
        "dash",
        "ps",
        "top",
        "grep",
        "awk",
        "sed",
        "xorg",
        "xwayland",
        "dbus-daemon",
        "dbus-broker",
        "pipewire",
        "pipewire-pulse",
        "wireplumber",
        "pulseaudio",
        "gnome-keyring-d",
        "ssh-agent",
        "gpg-agent",
        "dconf-service",
        "gvfsd",
        "at-spi-bus-laun",
        "at-spi2-registr",
        "xdg-desktop-por",
        "xdg-document-po",
        "xdg-permission-",
        "ibus-daemon",
        "fcitx",
        "fcitx5",
        "cinnamon-sessio",
        "csd-housekeepin",
        "csd-media-keys",
        "csd-power",
        "csd-xsettings",
        "polkit-gnome-au",
        "open-anime-assi",
        "open-anime-assistant-desktop",
        "explorer",
        "svchost",
        "dwm",
        "csrss",
        "wininit",
        "services",
        "lsass",
        "taskhostw",
        "sihost",
        "ctfmon",
        "conhost",
        "runtimebroker",
        "searchhost",
        "shellexperiencehost",
        "startmenuexperiencehost",
        "applicationframehost",
        "textinputhost",
        "system",
        "idle",
    ];
    if NOISE_EXACT.contains(&lower.as_str()) {
        return true;
    }
    const NOISE_PREFIXES: &[&str] = &[
        "kworker",
        "ksoftirqd",
        "kthreadd",
        "migration",
        "rcu_",
        "gvfs",
        "csd-",
        "gsd-",
        "xdg-",
        "at-spi",
        "ibus-",
        "evolution-",
        "tracker-",
        "webkit",
    ];
    NOISE_PREFIXES.iter().any(|p| lower.starts_with(p))
}

/// Return a deduplicated list of notable running user apps/services (capped at `limit`).
#[cfg(target_os = "linux")]
pub fn read_running_apps(limit: usize) -> Vec<String> {
    use std::collections::HashSet;
    use std::process::Command;

    if limit == 0 {
        return Vec::new();
    }

    let mut seen = HashSet::new();
    let mut apps = Vec::new();

    // 1. Prefer visible desktop windows via wmctrl -lx (if installed)
    if let Ok(out) = Command::new("wmctrl").args(["-lx"]).output() {
        if out.status.success() {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.len() >= 3 {
                    let wm_class = parts[2]
                        .split('.')
                        .next_back()
                        .unwrap_or(parts[2])
                        .trim();
                    let key = wm_class.to_ascii_lowercase();
                    if !is_noise_process(wm_class) && seen.insert(key) {
                        apps.push(wm_class.to_string());
                        if apps.len() >= limit {
                            return apps;
                        }
                    }
                }
            }
        }
    }

    // 2. Supplement with active user processes sorted by CPU usage via ps
    let user = std::env::var("USER").unwrap_or_default();
    let mut cmd = Command::new("ps");
    if !user.is_empty() {
        cmd.args(["-u", &user, "-o", "comm=", "--sort=-%cpu"]);
    } else {
        cmd.args(["-eo", "comm=", "--sort=-%cpu"]);
    }
    if let Ok(out) = cmd.output() {
        if out.status.success() {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let name = line.trim();
                let key = name.to_ascii_lowercase();
                if !is_noise_process(name) && seen.insert(key) {
                    apps.push(name.to_string());
                    if apps.len() >= limit {
                        break;
                    }
                }
            }
        }
    }

    apps
}

#[cfg(windows)]
pub fn read_running_apps(limit: usize) -> Vec<String> {
    use std::collections::HashSet;
    use std::process::Command;

    if limit == 0 {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    let ps = "Get-Process | Where-Object { $_.MainWindowTitle -ne '' } | Select-Object -ExpandProperty ProcessName -Unique";
    if let Ok(out) = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", ps])
        .output()
    {
        if out.status.success() {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let name = line.trim();
                let key = name.to_ascii_lowercase();
                if !is_noise_process(name) && seen.insert(key) {
                    apps.push(name.to_string());
                    if apps.len() >= limit {
                        break;
                    }
                }
            }
        }
    }
    apps
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn read_running_apps(_limit: usize) -> Vec<String> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_filter_rejects_system_daemons_and_keeps_user_apps() {
        assert!(is_noise_process("systemd"));
        assert!(is_noise_process("kworker/u16:2"));
        assert!(is_noise_process("open-anime-assistant-desktop"));
        assert!(!is_noise_process("firefox"));
        assert!(!is_noise_process("code"));
        assert!(!is_noise_process("ollama"));
    }

    #[test]
    fn read_running_apps_respects_limit() {
        assert!(read_running_apps(0).is_empty());
        let apps = read_running_apps(5);
        assert!(apps.len() <= 5);
    }

    #[test]
    fn dnd_keyword_matching_detects_meetings_and_ignores_unrelated_apps() {
        let kws = vec![
            "zoom".to_string(),
            "meet.google.com".to_string(),
            "obs".to_string(),
        ];
        assert_eq!(
            matches_dnd_keywords("Zoom Meeting - Weekly Sync", "zoom", &kws),
            Some("zoom".to_string())
        );
        assert_eq!(
            matches_dnd_keywords("meet.google.com/abc-def", "Brave", &kws),
            Some("meet.google.com".to_string())
        );
        assert_eq!(
            matches_dnd_keywords("Visual Studio Code - main.rs", "code", &kws),
            None
        );
    }
}


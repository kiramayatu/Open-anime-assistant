//! Cross-platform (Windows + Linux) installed-app detection and shell-free command execution.
//! Never invokes `sh -c` or `cmd /C`; spawns resolved executables directly via `Command::new`.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchTargetSpec {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub windows: String,
    #[serde(default)]
    pub linux: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default, alias = "media_action")]
    pub media_action: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInstallCheck {
    pub installed: bool,
    pub resolved_path: Option<String>,
    pub method: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalExecResult {
    pub ok: bool,
    pub installed: bool,
    pub resolved_path: Option<String>,
    pub message: String,
}

fn contains_control_chars(s: &str) -> bool {
    s.chars().any(|c| c == '\0' || c == '\r' || c == '\n')
}

const BLOCKED_LAUNCH_BINARIES: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "dash",
    "fish",
    "ksh",
    "csh",
    "tcsh",
    "cmd",
    "powershell",
    "pwsh",
    "wsl",
    "python",
    "python2",
    "python3",
    "py",
    "pyw",
    "pythonw",
    "node",
    "nodejs",
    "deno",
    "bun",
    "perl",
    "ruby",
    "php",
    "lua",
    "awk",
    "gawk",
    "sed",
    "env",
    "xargs",
    "sudo",
    "su",
    "pkexec",
    "doas",
    "nohup",
    "timeout",
    "mshta",
    "rundll32",
    "regsvr32",
    "wscript",
    "cscript",
    "reg",
    "certutil",
    "bitsadmin",
    "msiexec",
    "schtasks",
    "sc",
    "net",
    "netsh",
    "curl",
    "wget",
    "nc",
    "ncat",
    "netcat",
    "socat",
    "ssh",
    "scp",
    "sftp",
    "docker",
    "podman",
    "kubectl",
];

const BLOCKED_LAUNCH_EXTENSIONS: &[&str] = &[
    ".bat", ".cmd", ".ps1", ".vbs", ".vbe", ".js", ".jse", ".wsf", ".wsh", ".hta", ".msi",
    ".scr", ".pif", ".com", ".sh", ".bash", ".zsh", ".py", ".pyw", ".pl", ".rb", ".php", ".jar",
];

const BLOCKED_EXACT_ARGS: &[&str] = &[
    "-c",
    "/c",
    "/k",
    "-e",
    "--eval",
    "-command",
    "/command",
    "-encodedcommand",
    "-enc",
    "--inspect",
    "--inspect-brk",
];

const BLOCKED_ARG_PREFIXES: &[&str] = &[
    "--gpu-launcher",
    "--renderer-cmd-prefix",
    "--utility-cmd-prefix",
    "--ppapi-plugin-launcher",
    "--browser-subprocess-path",
    "--no-sandbox",
    "--load-extension",
    "--disable-web-security",
    "--remote-debugging-port",
    "--inspect=",
    "--inspect-brk=",
];

pub fn is_blocked_launch_binary(raw_spec: &str) -> bool {
    let trimmed = raw_spec.trim().trim_matches('"').trim_matches('\'');
    if trimmed.is_empty() {
        return false;
    }
    let norm = trimmed.replace('\\', "/");
    let base = norm.rsplit('/').next().unwrap_or("").trim().to_ascii_lowercase();
    if base.is_empty() {
        return true;
    }
    for ext in BLOCKED_LAUNCH_EXTENSIONS {
        if base.ends_with(ext) {
            return true;
        }
    }
    let stem = base.strip_suffix(".exe").unwrap_or(&base);
    if BLOCKED_LAUNCH_BINARIES.contains(&stem) {
        return true;
    }
    let versionless = stem.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '_' || c == '-');
    matches!(
        versionless,
        "python" | "bash" | "zsh" | "php" | "perl" | "ruby" | "lua" | "node"
    )
}

pub fn is_blocked_launch_arg(arg: &str) -> bool {
    let low = arg.trim().to_ascii_lowercase();
    if low.is_empty() {
        return false;
    }
    if BLOCKED_EXACT_ARGS.contains(&low.as_str()) {
        return true;
    }
    BLOCKED_ARG_PREFIXES.iter().any(|pref| {
        low == *pref
            || low.starts_with(&format!("{pref}="))
            || low.starts_with(&format!("{pref} "))
    })
}

pub fn is_safe_http_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || contains_control_chars(trimmed) {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();
    if !(low.starts_with("https://") || low.starts_with("http://")) {
        return false;
    }
    let after_scheme = trimmed.split_once("://").map(|(_, rest)| rest).unwrap_or("");
    let host = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    !host.is_empty() && !host.chars().any(char::is_whitespace)
}

fn is_executable_file(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(path) {
            return (meta.permissions().mode() & 0o111) != 0;
        }
        false
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn search_in_path(bin_name: &str) -> Option<PathBuf> {
    if bin_name.is_empty() || contains_control_chars(bin_name) {
        return None;
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(bin_name);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
        #[cfg(windows)]
        {
            if !bin_name.to_ascii_lowercase().ends_with(".exe") {
                let exe_cand = dir.join(format!("{bin_name}.exe"));
                if is_executable_file(&exe_cand) {
                    return Some(exe_cand);
                }
            }
        }
    }
    None
}

#[cfg(not(windows))]
fn linux_aliases(spec: &str) -> Vec<&str> {
    match spec.to_ascii_lowercase().as_str() {
        "google-chrome" | "chrome" => vec![
            "google-chrome",
            "google-chrome-stable",
            "chromium",
            "chromium-browser",
        ],
        "brave" | "brave-browser" => vec!["brave-browser", "brave", "com.brave.Browser"],
        "firefox" => vec!["firefox", "org.mozilla.firefox"],
        "code" | "vscode" => vec!["code", "codium", "com.visualstudio.code"],
        "steam" => vec!["steam", "com.valvesoftware.Steam"],
        "spotify" => vec!["spotify", "com.spotify.Client"],
        "discord" => vec!["discord", "com.discordapp.Discord"],
        "obs" => vec!["obs", "com.obsproject.Studio"],
        "vlc" => vec!["vlc", "org.videolan.VLC"],
        "terminal" => vec![
            "gnome-terminal",
            "konsole",
            "xfce4-terminal",
            "kitty",
            "alacritty",
            "x-terminal-emulator",
        ],
        _ => vec![spec],
    }
}

#[cfg(windows)]
fn windows_known_candidates(spec: &str) -> Vec<PathBuf> {
    let low = spec.to_ascii_lowercase();
    let key = if low.ends_with(".exe") {
        low
    } else {
        format!("{low}.exe")
    };
    let pf = std::env::var("ProgramFiles").unwrap_or_default();
    let pfx86 = std::env::var("ProgramFiles(x86)").unwrap_or_default();
    let local = std::env::var("LocalAppData").unwrap_or_default();
    let appdata = std::env::var("AppData").unwrap_or_default();

    let mut out = Vec::new();
    match key.as_str() {
        "chrome.exe" => {
            if !pf.is_empty() {
                out.push(PathBuf::from(&pf).join(r"Google\Chrome\Application\chrome.exe"));
            }
            if !pfx86.is_empty() {
                out.push(PathBuf::from(&pfx86).join(r"Google\Chrome\Application\chrome.exe"));
            }
            if !local.is_empty() {
                out.push(PathBuf::from(&local).join(r"Google\Chrome\Application\chrome.exe"));
            }
        }
        "brave.exe" => {
            if !pf.is_empty() {
                out.push(
                    PathBuf::from(&pf)
                        .join(r"BraveSoftware\Brave-Browser\Application\brave.exe"),
                );
            }
            if !local.is_empty() {
                out.push(
                    PathBuf::from(&local)
                        .join(r"BraveSoftware\Brave-Browser\Application\brave.exe"),
                );
            }
        }
        "msedge.exe" => {
            if !pfx86.is_empty() {
                out.push(PathBuf::from(&pfx86).join(r"Microsoft\Edge\Application\msedge.exe"));
            }
            if !pf.is_empty() {
                out.push(PathBuf::from(&pf).join(r"Microsoft\Edge\Application\msedge.exe"));
            }
        }
        "firefox.exe" => {
            if !pf.is_empty() {
                out.push(PathBuf::from(&pf).join(r"Mozilla Firefox\firefox.exe"));
            }
            if !pfx86.is_empty() {
                out.push(PathBuf::from(&pfx86).join(r"Mozilla Firefox\firefox.exe"));
            }
        }
        "code.exe" => {
            if !local.is_empty() {
                out.push(PathBuf::from(&local).join(r"Programs\Microsoft VS Code\Code.exe"));
            }
            if !pf.is_empty() {
                out.push(PathBuf::from(&pf).join(r"Microsoft VS Code\Code.exe"));
            }
        }
        "steam.exe" => {
            if !pfx86.is_empty() {
                out.push(PathBuf::from(&pfx86).join(r"Steam\steam.exe"));
            }
            if !pf.is_empty() {
                out.push(PathBuf::from(&pf).join(r"Steam\steam.exe"));
            }
        }
        "spotify.exe" => {
            if !appdata.is_empty() {
                out.push(PathBuf::from(&appdata).join(r"Spotify\Spotify.exe"));
            }
        }
        "discord.exe" => {
            if !local.is_empty() {
                out.push(PathBuf::from(&local).join(r"Discord\Update.exe"));
            }
        }
        "obs64.exe" => {
            if !pf.is_empty() {
                out.push(PathBuf::from(&pf).join(r"obs-studio\bin\64bit\obs64.exe"));
            }
        }
        "vlc.exe" => {
            if !pf.is_empty() {
                out.push(PathBuf::from(&pf).join(r"VideoLAN\VLC\vlc.exe"));
            }
        }
        _ => {}
    }
    out
}

pub fn check_app_installed(target: &LaunchTargetSpec) -> AppInstallCheck {
    #[cfg(windows)]
    let raw_spec = target.windows.trim();
    #[cfg(not(windows))]
    let raw_spec = target.linux.trim();

    if raw_spec.is_empty() || contains_control_chars(raw_spec) {
        return AppInstallCheck {
            installed: false,
            resolved_path: None,
            method: "unconfigured".to_string(),
        };
    }

    let direct_path = Path::new(raw_spec);
    if raw_spec.contains('/') || raw_spec.contains('\\') || direct_path.is_absolute() {
        if is_executable_file(direct_path) {
            return AppInstallCheck {
                installed: true,
                resolved_path: Some(direct_path.to_string_lossy().into_owned()),
                method: "path".to_string(),
            };
        }
        return AppInstallCheck {
            installed: false,
            resolved_path: None,
            method: "none".to_string(),
        };
    }

    #[cfg(windows)]
    {
        if let Some(hit) = search_in_path(raw_spec) {
            return AppInstallCheck {
                installed: true,
                resolved_path: Some(hit.to_string_lossy().into_owned()),
                method: "path_env".to_string(),
            };
        }
        for cand in windows_known_candidates(raw_spec) {
            if cand.is_file() {
                return AppInstallCheck {
                    installed: true,
                    resolved_path: Some(cand.to_string_lossy().into_owned()),
                    method: "win_known".to_string(),
                };
            }
        }
        AppInstallCheck {
            installed: false,
            resolved_path: None,
            method: "none".to_string(),
        }
    }

    #[cfg(not(windows))]
    {
        let home = std::env::var("HOME").unwrap_or_default();
        let mut flatpak_dirs = vec![PathBuf::from("/var/lib/flatpak/exports/bin")];
        if !home.is_empty() {
            flatpak_dirs.insert(
                0,
                PathBuf::from(home).join(".local/share/flatpak/exports/bin"),
            );
        }
        let snap_dir = Path::new("/snap/bin");

        for alias in linux_aliases(raw_spec) {
            if let Some(hit) = search_in_path(alias) {
                return AppInstallCheck {
                    installed: true,
                    resolved_path: Some(hit.to_string_lossy().into_owned()),
                    method: "path_env".to_string(),
                };
            }
            for fp in &flatpak_dirs {
                let cand = fp.join(alias);
                if is_executable_file(&cand) {
                    return AppInstallCheck {
                        installed: true,
                        resolved_path: Some(cand.to_string_lossy().into_owned()),
                        method: "flatpak".to_string(),
                    };
                }
            }
            let snap_cand = snap_dir.join(alias);
            if is_executable_file(&snap_cand) {
                return AppInstallCheck {
                    installed: true,
                    resolved_path: Some(snap_cand.to_string_lossy().into_owned()),
                    method: "snap".to_string(),
                };
            }
        }

        AppInstallCheck {
            installed: false,
            resolved_path: None,
            method: "none".to_string(),
        }
    }
}

fn open_url_os(url: &str) -> Result<(), String> {
    if !is_safe_http_url(url) {
        return Err("Refusing to open non-HTTP(S) URL.".to_string());
    }
    let clean = url.trim();
    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open")
            .arg(clean)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(windows)]
    {
        Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", clean])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(clean)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn trigger_media_control(action: &str) -> bool {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        extern "system" {
            fn keybd_event(b_vk: u8, b_scan: u8, dw_flags: u32, dw_extra_info: usize);
        }
        let vk: u8 = match action {
            "play_pause" => 0xB3,
            "next" => 0xB0,
            "previous" => 0xB1,
            "mute" => 0xAD,
            _ => return false,
        };
        unsafe {
            keybd_event(vk, 0, 0, 0);
            keybd_event(vk, 0, 0x0002, 0);
        }
        true
    }
    #[cfg(not(windows))]
    {
        if action == "mute" {
            if let Some(pactl) = search_in_path("pactl") {
                return Command::new(pactl)
                    .args(["set-sink-mute", "@DEFAULT_SINK@", "toggle"])
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
            }
            return false;
        }
        let pctl_arg = match action {
            "play_pause" => "play-pause",
            "next" => "next",
            "previous" => "previous",
            _ => return false,
        };
        if let Some(pctl) = search_in_path("playerctl") {
            return Command::new(pctl)
                .arg(pctl_arg)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
        }
        false
    }
}

pub fn execute_local_command(
    action_type: &str,
    target: &LaunchTargetSpec,
    display_name: &str,
) -> LocalExecResult {
    match action_type {
        "open_url" => match open_url_os(&target.url) {
            Ok(()) => LocalExecResult {
                ok: true,
                installed: true,
                resolved_path: None,
                message: format!("Opened {}", target.url.trim()),
            },
            Err(err) => LocalExecResult {
                ok: false,
                installed: true,
                resolved_path: None,
                message: err,
            },
        },
        "launch_app" => {
            if is_blocked_launch_binary(&target.windows) || is_blocked_launch_binary(&target.linux) {
                return LocalExecResult {
                    ok: false,
                    installed: false,
                    resolved_path: None,
                    message: format!("Blocked restricted interpreter binary for {display_name}."),
                };
            }
            if target.args.iter().any(|a| is_blocked_launch_arg(a)) {
                return LocalExecResult {
                    ok: false,
                    installed: false,
                    resolved_path: None,
                    message: format!("Blocked unsafe execution flag for {display_name}."),
                };
            }
            let check = check_app_installed(target);
            let Some(exe) = check.resolved_path.clone() else {
                return LocalExecResult {
                    ok: false,
                    installed: false,
                    resolved_path: None,
                    message: format!("{display_name} is not installed on this computer."),
                };
            };
            if is_blocked_launch_binary(&exe) {
                return LocalExecResult {
                    ok: false,
                    installed: false,
                    resolved_path: None,
                    message: format!("Blocked restricted target path for {display_name}."),
                };
            }
            if let Ok(canon) = std::fs::canonicalize(&exe) {
                if is_blocked_launch_binary(&canon.to_string_lossy()) {
                    return LocalExecResult {
                        ok: false,
                        installed: false,
                        resolved_path: None,
                        message: format!("Blocked symlink to restricted interpreter for {display_name}."),
                    };
                }
            }
            let safe_args: Vec<&str> = target
                .args
                .iter()
                .map(|s| s.trim())
                .filter(|s| {
                    !s.is_empty()
                        && !contains_control_chars(s)
                        && s.len() <= 256
                        && !is_blocked_launch_arg(s)
                })
                .take(12)
                .collect();

            let mut cmd = Command::new(&exe);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0000_0008 | 0x0000_0200);
                if exe.to_ascii_lowercase().ends_with(r"discord\update.exe")
                    && safe_args.is_empty()
                {
                    cmd.args(["--processStart", "Discord.exe"]);
                } else {
                    cmd.args(&safe_args);
                }
            }
            #[cfg(not(windows))]
            {
                cmd.args(&safe_args);
            }
            cmd.stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());

            match cmd.spawn() {
                Ok(_) => LocalExecResult {
                    ok: true,
                    installed: true,
                    resolved_path: Some(exe),
                    message: format!("Launched {display_name}"),
                },
                Err(err) => LocalExecResult {
                    ok: false,
                    installed: true,
                    resolved_path: Some(exe),
                    message: format!("Failed to launch {display_name}: {err}"),
                },
            }
        }
        "media_control" => {
            let ok = trigger_media_control(target.media_action.trim());
            LocalExecResult {
                ok,
                installed: true,
                resolved_path: None,
                message: if ok {
                    format!("Executed media action '{}'", target.media_action)
                } else {
                    "No active media player responded.".to_string()
                },
            }
        }
        _ => LocalExecResult {
            ok: false,
            installed: false,
            resolved_path: None,
            message: format!("Unsupported action type: {action_type}"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_validator_allows_http_https_and_blocks_unsafe_schemes() {
        assert!(is_safe_http_url("https://www.youtube.com/results?search_query=lofi+beats"));
        assert!(is_safe_http_url("http://127.0.0.1:12393"));
        assert!(!is_safe_http_url("javascript:alert(1)"));
        assert!(!is_safe_http_url("file:///etc/passwd"));
        assert!(!is_safe_http_url("ms-msdt:/id PCWDiagnostic"));
        assert!(!is_safe_http_url("https://evil.com\n--flag"));
    }

    #[test]
    fn reports_missing_binary_as_not_installed() {
        let spec = LaunchTargetSpec {
            windows: "nonexistent_oa_test_binary_9999.exe".to_string(),
            linux: "nonexistent_oa_test_binary_9999".to_string(),
            ..Default::default()
        };
        let check = check_app_installed(&spec);
        assert!(!check.installed);
        assert!(check.resolved_path.is_none());

        let exec = execute_local_command("launch_app", &spec, "Fake App");
        assert!(!exec.ok);
        assert!(!exec.installed);
    }

    #[test]
    fn blocks_interpreter_binaries_and_launcher_hijack_flags() {
        for bad_bin in [
            "bash",
            "/bin/sh",
            "python3.12",
            "powershell.exe",
            "C:\\Windows\\System32\\cmd.exe",
            "payload.bat",
            "script.ps1",
        ] {
            assert!(is_blocked_launch_binary(bad_bin), "expected {bad_bin} to be blocked");
        }
        assert!(!is_blocked_launch_binary("google-chrome"));
        assert!(!is_blocked_launch_binary("C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe"));

        for bad_arg in [
            "-c",
            "/C",
            "-EncodedCommand",
            "--gpu-launcher=/bin/sh",
            "--renderer-cmd-prefix=xterm",
            "--no-sandbox",
        ] {
            assert!(is_blocked_launch_arg(bad_arg), "expected {bad_arg} to be blocked");
        }
        assert!(!is_blocked_launch_arg("--incognito"));
    }
}


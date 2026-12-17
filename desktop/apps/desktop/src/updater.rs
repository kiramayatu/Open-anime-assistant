//! In-app GitHub Releases update checker, OS-matched installer selector,
//! SHA-256 verified downloader, and hardened HTTPS URL opener.

use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

const GITHUB_RELEASES_API: &str =
    "https://api.github.com/repos/kiramayatu/Open-anime-assistant/releases";
const ALLOWED_RELEASE_PREFIX: &str = "https://github.com/kiramayatu/Open-anime-assistant/";
const ALLOWED_DOWNLOAD_PREFIX: &str =
    "https://github.com/kiramayatu/Open-anime-assistant/releases/download/";
const MAX_CHECKSUMS_BYTES: usize = 1024 * 1024; // 1 MiB
const MAX_INSTALLER_BYTES: usize = 250 * 1024 * 1024; // 250 MiB

pub fn parse_semver_tuple(raw: &str) -> Option<(u64, u64, u64)> {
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

pub fn is_newer_semver(current: &str, candidate: &str) -> bool {
    match (parse_semver_tuple(current), parse_semver_tuple(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

pub fn is_allowed_download_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if !trimmed.starts_with(ALLOWED_DOWNLOAD_PREFIX) {
        return false;
    }
    match url::Url::parse(trimmed) {
        Ok(u) => u.scheme() == "https" && u.host_str() == Some("github.com"),
        Err(_) => false,
    }
}

pub fn sanitize_asset_filename(raw: &str) -> Option<String> {
    let leaf = raw.trim();
    if leaf.is_empty()
        || leaf.starts_with('.')
        || leaf.contains('/')
        || leaf.contains('\\')
        || leaf.contains("..")
        || leaf.len() > 140
    {
        return None;
    }
    if !leaf
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return None;
    }
    Some(leaf.to_string())
}

pub fn select_platform_asset(
    assets: &[serde_json::Value],
    target_os: &str,
    prefer_deb: bool,
) -> Option<(String, String)> {
    let mut candidates: Vec<(String, String)> = Vec::new();
    for a in assets {
        let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let dl = a
            .get("browser_download_url")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if !is_allowed_download_url(dl) {
            continue;
        }
        if let Some(safe) = sanitize_asset_filename(name) {
            candidates.push((safe, dl.to_string()));
        }
    }

    let find_matching = |pred: &dyn Fn(&str) -> bool| -> Option<(String, String)> {
        candidates
            .iter()
            .find(|(n, _)| pred(&n.to_ascii_lowercase()))
            .cloned()
    };

    match target_os {
        "windows" => find_matching(&|n| n.ends_with("-setup.exe"))
            .or_else(|| find_matching(&|n| n.ends_with(".msi")))
            .or_else(|| find_matching(&|n| n.ends_with(".exe"))),
        "linux" => {
            if prefer_deb {
                find_matching(&|n| n.ends_with(".deb"))
                    .or_else(|| find_matching(&|n| n.ends_with(".appimage")))
            } else {
                find_matching(&|n| n.ends_with(".appimage"))
                    .or_else(|| find_matching(&|n| n.ends_with(".deb")))
            }
        }
        _ => None,
    }
}

pub fn find_checksums_url(assets: &[serde_json::Value]) -> Option<String> {
    for a in assets {
        let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let dl = a
            .get("browser_download_url")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if name.eq_ignore_ascii_case("SHA256SUMS.txt") && is_allowed_download_url(dl) {
            return Some(dl.to_string());
        }
    }
    None
}

pub fn parse_sha256sums(text: &str, filename: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let hash = parts.next()?.trim().to_ascii_lowercase();
        let rest = parts.next()?.trim().trim_start_matches('*').trim();
        let leaf = rest.replace('\\', "/");
        let leaf = leaf.rsplit('/').next().unwrap_or("").trim();
        if hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()) && leaf == filename {
            return Some(hash);
        }
    }
    None
}

pub fn compute_sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn user_downloads_dir() -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        if let Ok(profile) = std::env::var("USERPROFILE") {
            let p = PathBuf::from(profile).join("Downloads");
            if p.is_dir() {
                return Ok(p);
            }
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let p = PathBuf::from(home).join("Downloads");
        if p.is_dir() {
            return Ok(p);
        }
        let _ = std::fs::create_dir_all(&p);
        if p.is_dir() {
            return Ok(p);
        }
    }
    Err("Could not locate your Downloads folder.".to_string())
}

#[tauri::command]
pub fn get_app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command]
pub async fn check_for_updates() -> Result<serde_json::Value, String> {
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
            "assetName": "",
            "assetUrl": "",
            "checksumsUrl": "",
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
    let release_url = if raw_url.starts_with(ALLOWED_RELEASE_PREFIX) {
        raw_url.to_string()
    } else {
        String::new()
    };
    let assets = rel
        .get("assets")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let prefer_deb = Path::new("/etc/debian_version").is_file();
    let (asset_name, asset_url) =
        select_platform_asset(&assets, std::env::consts::OS, prefer_deb).unwrap_or_default();
    let checksums_url = find_checksums_url(&assets).unwrap_or_default();
    let update_available = is_newer_semver(&current, tag);

    Ok(serde_json::json!({
        "currentVersion": current,
        "latestVersion": latest_clean,
        "updateAvailable": update_available,
        "releaseName": release_name,
        "releaseUrl": release_url,
        "assetName": asset_name,
        "assetUrl": asset_url,
        "checksumsUrl": checksums_url,
    }))
}

#[tauri::command]
pub async fn download_and_verify_update(
    asset_url: String,
    asset_name: String,
    checksums_url: String,
) -> Result<serde_json::Value, String> {
    if !is_allowed_download_url(&asset_url) || !is_allowed_download_url(&checksums_url) {
        return Err("Untrusted update download URL rejected.".to_string());
    }
    let safe_name = sanitize_asset_filename(&asset_name)
        .ok_or_else(|| "Invalid update filename.".to_string())?;
    let current = env!("CARGO_PKG_VERSION");
    let client = reqwest::Client::builder()
        .https_only(true)
        .timeout(Duration::from_secs(180))
        .user_agent(format!("open-anime-assistant-desktop/{current}"))
        .build()
        .map_err(|e| e.to_string())?;

    // 1. Fetch SHA256SUMS.txt first (fail-closed if missing or hash not listed)
    let cs_resp = client
        .get(&checksums_url)
        .send()
        .await
        .map_err(|e| format!("Failed to fetch SHA256SUMS.txt: {e}"))?;
    if !cs_resp.status().is_success() {
        return Err(format!("SHA256SUMS.txt returned HTTP {}", cs_resp.status()));
    }
    let cs_bytes = cs_resp
        .bytes()
        .await
        .map_err(|e| format!("Failed reading SHA256SUMS.txt: {e}"))?;
    if cs_bytes.len() > MAX_CHECKSUMS_BYTES {
        return Err("SHA256SUMS.txt exceeds size limit.".to_string());
    }
    let cs_text = String::from_utf8_lossy(&cs_bytes);
    let expected_hash = parse_sha256sums(&cs_text, &safe_name).ok_or_else(|| {
        format!("No SHA-256 entry found for {safe_name} in SHA256SUMS.txt; refusing unverified download.")
    })?;

    // 2. Download installer and verify SHA-256 before moving into Downloads
    let dl_resp = client
        .get(&asset_url)
        .send()
        .await
        .map_err(|e| format!("Installer download failed: {e}"))?;
    if !dl_resp.status().is_success() {
        return Err(format!("Installer download returned HTTP {}", dl_resp.status()));
    }
    if let Some(cl) = dl_resp.content_length() {
        if cl as usize > MAX_INSTALLER_BYTES {
            return Err("Installer exceeds maximum allowed size (250 MiB).".to_string());
        }
    }
    let bytes = dl_resp
        .bytes()
        .await
        .map_err(|e| format!("Failed reading installer bytes: {e}"))?;
    if bytes.is_empty() || bytes.len() > MAX_INSTALLER_BYTES {
        return Err("Installer size out of allowed bounds.".to_string());
    }

    let actual_hash = compute_sha256_hex(&bytes);
    if actual_hash != expected_hash {
        return Err(format!(
            "SHA-256 verification FAILED! Expected {expected_hash}, got {actual_hash}. Download discarded."
        ));
    }

    let dl_dir = user_downloads_dir()?;
    let tmp_path = dl_dir.join(format!(".{safe_name}.download.tmp"));
    let final_path = dl_dir.join(&safe_name);
    {
        let mut f = std::fs::File::create(&tmp_path)
            .map_err(|e| format!("Could not write to Downloads: {e}"))?;
        f.write_all(&bytes)
            .map_err(|e| format!("Could not write installer bytes: {e}"))?;
    }
    if let Err(err) = std::fs::rename(&tmp_path, &final_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("Could not finalize downloaded file: {err}"));
    }

    Ok(serde_json::json!({
        "ok": true,
        "verified": true,
        "assetName": safe_name,
        "sha256": actual_hash,
        "savedPath": final_path.to_string_lossy(),
        "folderPath": dl_dir.to_string_lossy(),
    }))
}

#[tauri::command]
pub fn open_downloads_folder() -> Result<(), String> {
    let dl_dir = user_downloads_dir()?;
    let target = dl_dir.to_string_lossy().to_string();
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("xdg-open").arg(&target).spawn();
    }
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer.exe").arg(&target).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(&target).spawn();
    }
    Ok(())
}

#[tauri::command]
pub fn open_external_url(url: String) -> Result<(), String> {
    let parsed = url::Url::parse(url.trim()).map_err(|_| "Invalid URL".to_string())?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_desktop_release_semver_tags() {
        assert_eq!(parse_semver_tuple("desktop-v0.3.0"), Some((0, 3, 0)));
        assert_eq!(parse_semver_tuple("v1.0.0-beta.1"), Some((1, 0, 0)));
        assert!(is_newer_semver("0.2.1", "desktop-v0.3.0"));
        assert!(!is_newer_semver("0.3.0", "desktop-v0.3.0"));
        assert!(!is_newer_semver("0.3.1", "desktop-v0.3.0"));
    }

    #[test]
    fn selects_os_matched_release_assets_and_blocks_untrusted_urls() {
        let base = "https://github.com/kiramayatu/Open-anime-assistant/releases/download/desktop-v0.5.0";
        let assets = vec![
            serde_json::json!({ "name": "evil-setup.exe", "browser_download_url": "https://evil.example/evil-setup.exe" }),
            serde_json::json!({ "name": "open-anime-assistant_0.5.0_x64-setup.exe", "browser_download_url": format!("{base}/open-anime-assistant_0.5.0_x64-setup.exe") }),
            serde_json::json!({ "name": "open-anime-assistant_0.5.0_amd64.deb", "browser_download_url": format!("{base}/open-anime-assistant_0.5.0_amd64.deb") }),
            serde_json::json!({ "name": "open-anime-assistant_0.5.0_amd64.AppImage", "browser_download_url": format!("{base}/open-anime-assistant_0.5.0_amd64.AppImage") }),
            serde_json::json!({ "name": "SHA256SUMS.txt", "browser_download_url": format!("{base}/SHA256SUMS.txt") }),
        ];

        let (win_name, win_url) = select_platform_asset(&assets, "windows", false).unwrap();
        assert_eq!(win_name, "open-anime-assistant_0.5.0_x64-setup.exe");
        assert!(win_url.starts_with(ALLOWED_DOWNLOAD_PREFIX));

        let (deb_name, _) = select_platform_asset(&assets, "linux", true).unwrap();
        assert_eq!(deb_name, "open-anime-assistant_0.5.0_amd64.deb");

        let (app_name, _) = select_platform_asset(&assets, "linux", false).unwrap();
        assert_eq!(app_name, "open-anime-assistant_0.5.0_amd64.AppImage");

        assert!(find_checksums_url(&assets).is_some());
        assert!(!is_allowed_download_url("https://evil.example/file.exe"));
        assert!(sanitize_asset_filename("../../etc/passwd").is_none());
    }

    #[test]
    fn parses_sha256sums_and_verifies_digest() {
        let payload = b"open-anime-assistant-test-payload";
        let digest = compute_sha256_hex(payload);
        let sums = format!("{digest}  open-anime-assistant_0.5.0_amd64.deb\n");
        let parsed = parse_sha256sums(&sums, "open-anime-assistant_0.5.0_amd64.deb");
        assert_eq!(parsed.as_deref(), Some(digest.as_str()));
        assert!(parse_sha256sums(&sums, "other.deb").is_none());
    }
}

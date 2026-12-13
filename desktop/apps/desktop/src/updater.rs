//! In-app GitHub Releases update checker and hardened HTTPS URL opener.

use std::time::Duration;

const GITHUB_RELEASES_API: &str =
    "https://api.github.com/repos/kiramayatu/Open-anime-assistant/releases";
const ALLOWED_RELEASE_PREFIX: &str = "https://github.com/kiramayatu/Open-anime-assistant/";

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
}


//! Sprite slot storage, sprite pack auto-discovery, folder import,
//! user pack deletion, and pure-Rust standard ZIP export (zero extra crates).

use oa_settings::SettingsStore;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub const SPRITE_SLOTS: [&str; 7] = ["idle", "walk", "sit", "talk", "sleep", "drag", "fall"];

pub fn custom_sprite_path(store: &SettingsStore, slot: Option<&str>) -> PathBuf {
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

pub fn custom_sprite_meta_path(store: &SettingsStore) -> PathBuf {
    store.settings_path().with_file_name("custom_sprite_meta.json")
}

pub fn read_sprite_meta(store: &SettingsStore) -> HashMap<String, String> {
    std::fs::read_to_string(custom_sprite_meta_path(store))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn write_sprite_meta(store: &SettingsStore, meta: &HashMap<String, String>) {
    let path = custom_sprite_meta_path(store);
    if let Ok(json) = serde_json::to_string_pretty(meta) {
        let _ = std::fs::write(path, json);
    }
}

pub fn user_sprite_packs_dir(store: &SettingsStore) -> PathBuf {
    store.settings_path().with_file_name("sprite_packs")
}

pub fn locate_builtin_sprites_dir() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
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

pub fn is_safe_regular_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|m| m.file_type().is_file() && !m.file_type().is_symlink())
        .unwrap_or(false)
}

pub fn is_safe_regular_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|m| m.file_type().is_dir() && !m.file_type().is_symlink())
        .unwrap_or(false)
}

pub fn find_pose_file_in_dir(dir: &Path, slot: &str) -> Option<PathBuf> {
    let patterns = [
        format!("{slot}_animated.webp"),
        format!("{slot}_animated.gif"),
        format!("{slot}.webp"),
        format!("{slot}.gif"),
        format!("{slot}.png"),
    ];
    for name in patterns {
        let candidate = dir.join(&name);
        if is_safe_regular_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

pub fn encode_sprite_data_url(path: &Path) -> Result<String, String> {
    use base64::Engine as _;
    if !is_safe_regular_file(path) {
        return Err("Refusing to read symlink or non-regular sprite file.".to_string());
    }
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

pub fn humanize_pack_name(raw: &str) -> String {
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

pub fn sanitize_pack_id(raw: &str) -> String {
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

pub struct DiscoveredSpritePack {
    pub id: String,
    pub display_name: String,
    pub source: &'static str,
    pub dir: PathBuf,
    pub poses: HashMap<String, PathBuf>,
}

pub fn discover_sprite_packs(store: &SettingsStore) -> Vec<DiscoveredSpritePack> {
    let mut packs = Vec::new();
    let mut seen_ids = HashSet::new();

    if let Some(root) = locate_builtin_sprites_dir() {
        let mut root_poses = HashMap::new();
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

        if let Ok(entries) = std::fs::read_dir(&root) {
            let mut subdirs: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| is_safe_regular_dir(p))
                .collect();
            subdirs.sort();
            for sub in subdirs {
                let Some(name) = sub.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                if name.eq_ignore_ascii_case("frames") || name.starts_with('.') {
                    continue;
                }
                let mut poses = HashMap::new();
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

    let user_dir = user_sprite_packs_dir(store);
    if let Ok(entries) = std::fs::read_dir(&user_dir) {
        let mut subdirs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        subdirs.sort();
        for sub in subdirs {
            let Some(name) = sub.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let mut poses = HashMap::new();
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

/// Delete a user-imported sprite pack (`user_*` only; refuses to delete built-in packs).
pub fn delete_user_sprite_pack(store: &SettingsStore, pack_id: &str) -> Result<(), String> {
    let Some(raw_name) = pack_id.strip_prefix("user_") else {
        return Err("Only user-imported sprite packs can be deleted.".to_string());
    };
    let clean = sanitize_pack_id(raw_name);
    let user_root = user_sprite_packs_dir(store);
    let target = user_root.join(&clean);
    if !target.is_dir() {
        return Err("Sprite pack folder not found.".to_string());
    }
    let canon_root = user_root.canonicalize().map_err(|e| e.to_string())?;
    let canon_target = target.canonicalize().map_err(|e| e.to_string())?;
    if !canon_target.starts_with(&canon_root) || canon_target == canon_root {
        return Err("Refusing to delete path outside user sprite_packs directory.".to_string());
    }
    std::fs::remove_dir_all(&canon_target).map_err(|e| e.to_string())
}

/// Standard IEEE 802.3 CRC-32 for building uncompressed (STORE) PKZIP archives.
fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Build a valid standard ZIP archive (method 0 = STORE, since WebP/PNG/GIF are already compressed).
pub fn build_stored_zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();

    for (name, data) in entries {
        let name_bytes = name.as_bytes();
        let crc = crc32_ieee(data);
        let size = data.len() as u32;
        let offset = out.len() as u32;

        // Local file header
        out.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // method = STORE
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        // Central directory header
        central.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central.extend_from_slice(&0u16.to_le_bytes()); // flags
        central.extend_from_slice(&0u16.to_le_bytes()); // method = STORE
        central.extend_from_slice(&0u16.to_le_bytes()); // mod time
        central.extend_from_slice(&0u16.to_le_bytes()); // mod date
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes()); // extra len
        central.extend_from_slice(&0u16.to_le_bytes()); // comment len
        central.extend_from_slice(&0u16.to_le_bytes()); // disk number
        central.extend_from_slice(&0u16.to_le_bytes()); // internal attr
        central.extend_from_slice(&0u32.to_le_bytes()); // external attr
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }

    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    let count = entries.len() as u16;
    out.extend_from_slice(&central);

    // End of central directory record
    out.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // disk number
    out.extend_from_slice(&0u16.to_le_bytes()); // cd start disk
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len

    out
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
    fn builds_valid_pkzip_archive_with_crc32() {
        assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);
        let zip = build_stored_zip(&[
            ("idle_animated.webp".to_string(), b"RIFFdemo".to_vec()),
            ("walk_animated.webp".to_string(), b"RIFFwalk".to_vec()),
        ]);
        assert!(zip.starts_with(b"PK\x03\x04"));
        assert!(zip.windows(4).any(|w| w == b"PK\x05\x06"));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_pose_files() {
        use std::os::unix::fs::symlink;
        let tmp = std::env::temp_dir().join(format!("oa_sym_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let target = tmp.join("secret.txt");
        std::fs::write(&target, b"secret").unwrap();
        let link = tmp.join("idle.png");
        symlink(&target, &link).unwrap();

        assert!(!is_safe_regular_file(&link));
        assert!(find_pose_file_in_dir(&tmp, "idle").is_none());
        assert!(encode_sprite_data_url(&link).is_err());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}


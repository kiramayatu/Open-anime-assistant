//! Cross-platform OS clipboard reader and lightweight content classifier
//! for the Smart Clipboard Assistant (`Alt+C`).

use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ClipboardKind {
    ForeignText,
    CodeOrError,
    General,
}

/// Classify clipboard text so the companion can choose the most helpful action
/// (translate foreign/CJK text, explain/debug code or stack traces, or summarize).
pub fn classify_clipboard_text(text: &str) -> ClipboardKind {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return ClipboardKind::General;
    }

    let mut total_non_ws = 0usize;
    let mut non_latin_letters = 0usize;
    for ch in trimmed.chars() {
        if ch.is_whitespace() {
            continue;
        }
        total_non_ws += 1;
        let cp = ch as u32;
        let is_cjk_or_kana_or_hangul_or_cyrillic = (0x3040..=0x30FF).contains(&cp) // Hiragana + Katakana
            || (0x4E00..=0x9FFF).contains(&cp) // CJK Unified Ideographs
            || (0xAC00..=0xD7AF).contains(&cp) // Hangul Syllables
            || (0x0400..=0x04FF).contains(&cp); // Cyrillic
        if is_cjk_or_kana_or_hangul_or_cyrillic {
            non_latin_letters += 1;
        }
    }

    if total_non_ws > 0 && (non_latin_letters * 100 / total_non_ws) >= 15 {
        return ClipboardKind::ForeignText;
    }

    let lower = trimmed.to_ascii_lowercase();
    let code_markers = [
        "traceback (most recent call last)",
        "error[e",
        "exception:",
        "syntaxerror",
        "typeerror",
        "nullpointerexception",
        "panicked at",
        "fn ",
        "def ",
        "function ",
        "const ",
        "import ",
        "class ",
        "SELECT ",
        "-> Result<",
    ];
    if code_markers
        .iter()
        .any(|m| trimmed.contains(m) || lower.contains(&m.to_ascii_lowercase()))
    {
        return ClipboardKind::CodeOrError;
    }

    ClipboardKind::General
}

/// Read plain text from the OS clipboard, truncated safely to `max_chars`.
pub fn read_clipboard_text(max_chars: usize) -> Result<String, String> {
    let raw = read_clipboard_raw()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Clipboard is empty (or contains no text).".to_string());
    }
    Ok(trimmed.chars().take(max_chars.max(64)).collect())
}

#[cfg(target_os = "linux")]
fn read_clipboard_raw() -> Result<String, String> {
    use std::process::Command;

    let attempts: &[(&str, &[&str])] = &[
        ("wl-paste", &["--no-newline"]),
        ("xclip", &["-o", "-selection", "clipboard"]),
        ("xsel", &["--clipboard", "--output"]),
    ];
    for (bin, args) in attempts {
        if let Ok(out) = Command::new(bin).args(*args).output() {
            if out.status.success() {
                return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
            }
        }
    }
    Err("Could not read Linux clipboard (install xclip, xsel, or wl-clipboard).".to_string())
}

#[cfg(windows)]
fn read_clipboard_raw() -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", "Get-Clipboard -Raw"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Failed to read Windows clipboard: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err("Windows clipboard read returned non-zero status.".to_string())
    }
}

#[cfg(target_os = "macos")]
fn read_clipboard_raw() -> Result<String, String> {
    use std::process::Command;

    let out = Command::new("pbpaste")
        .output()
        .map_err(|e| format!("Failed to run pbpaste: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err("macOS pbpaste failed.".to_string())
    }
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
fn read_clipboard_raw() -> Result<String, String> {
    Err("Clipboard reading is not implemented for this OS.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_foreign_code_and_general_clipboard_text() {
        assert_eq!(
            classify_clipboard_text("今日はいい天気ですね！一緒に勉強しましょう。"),
            ClipboardKind::ForeignText
        );
        assert_eq!(
            classify_clipboard_text("Traceback (most recent call last):\n  File \"app.py\", line 12\nTypeError: NoneType"),
            ClipboardKind::CodeOrError
        );
        assert_eq!(
            classify_clipboard_text("Meeting agenda: review Q4 roadmap and design updates."),
            ClipboardKind::General
        );
    }
}


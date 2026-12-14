//! On-demand system/desktop audio loopback capture in RAM (16 kHz mono PCM -> WAV).
//!
//! Strictly opt-in: only invoked while the user explicitly enables Live Audio Subtitles.
//! - Linux (PulseAudio / PipeWire-Pulse): captures short PCM slices from the default sink monitor
//!   via `parec` with non-blocking `libc::poll` timeout & instant generation cancellation so an
//!   idle/suspended monitor sink never deadlocks or leaks child processes.
//! - Windows: captures short loopback slices via `ffmpeg` if installed, or returns a clear
//!   setup message without pulling heavy native audio dependencies.

use base64::Engine;
use std::sync::atomic::{AtomicU64, Ordering};

pub const LOOPBACK_SAMPLE_RATE: u32 = 16_000;
pub const LOOPBACK_CHANNELS: u16 = 1;

/// Compute normalized RMS amplitude `[0.0, 1.0]` for little-endian signed 16-bit PCM bytes.
pub fn compute_pcm16_rms(pcm: &[u8]) -> f32 {
    let sample_count = pcm.len() / 2;
    if sample_count == 0 {
        return 0.0;
    }
    let mut sum_sq: f64 = 0.0;
    for chunk in pcm.chunks_exact(2) {
        let s = i16::from_le_bytes([chunk[0], chunk[1]]) as f64 / 32768.0;
        sum_sq += s * s;
    }
    (sum_sq / sample_count as f64).sqrt() as f32
}

/// Wrap raw little-endian signed 16-bit PCM bytes in a standard RIFF WAVE header.
pub fn encode_pcm16_to_wav(pcm: &[u8], sample_rate: u32, channels: u16) -> Vec<u8> {
    let data_len = (pcm.len() & !1) as u32;
    let byte_rate = sample_rate * u32::from(channels) * 2;
    let block_align = channels * 2;
    let riff_size = 36u32.saturating_add(data_len);

    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(&pcm[..data_len as usize]);
    out
}

/// Validate a PulseAudio/PipeWire sink name before passing it as a CLI argument.
pub fn is_safe_audio_source_name(name: &str) -> bool {
    let s = name.trim();
    !s.is_empty()
        && s.len() <= 200
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '@'))
}

#[cfg(target_os = "linux")]
fn resolve_default_monitor_source() -> String {
    use std::process::Command;

    if let Ok(out) = Command::new("pactl").args(["get-default-sink"]).output() {
        if out.status.success() {
            let sink = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if is_safe_audio_source_name(&sink) {
                return format!("{sink}.monitor");
            }
        }
    }
    "@DEFAULT_MONITOR@".to_string()
}

#[cfg(target_os = "linux")]
fn capture_pcm_chunk_linux(
    duration_ms: u32,
    gen_counter: Option<(&AtomicU64, u64)>,
) -> Result<Vec<u8>, String> {
    use std::io::Read;
    use std::os::fd::AsRawFd;
    use std::process::{Command, Stdio};

    let dur = duration_ms.clamp(1000, 8000);
    let target_bytes = (LOOPBACK_SAMPLE_RATE as usize) * 2 * (dur as usize) / 1000;
    let monitor = resolve_default_monitor_source();

    let is_cancelled = || -> bool {
        gen_counter.is_some_and(|(atom, expected)| atom.load(Ordering::SeqCst) != expected)
    };

    // 1. Prefer `parec` (PulseAudio / PipeWire-Pulse) with `libc::poll` timeout so an
    //    idle/suspended monitor sink never blocks `read()` forever or leaks child processes.
    if let Ok(mut child) = Command::new("parec")
        .args([
            "-d",
            &monitor,
            "--rate=16000",
            "--channels=1",
            "--format=s16le",
            "--latency-msec=120",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        let mut buf = Vec::with_capacity(target_bytes);
        if let Some(mut stdout) = child.stdout.take() {
            let fd = stdout.as_raw_fd();
            let mut tmp = [0u8; 4096];
            let deadline = std::time::Instant::now()
                + std::time::Duration::from_millis(u64::from(dur) + 1200);
            while buf.len() < target_bytes && std::time::Instant::now() < deadline && !is_cancelled()
            {
                let mut pfd = libc::pollfd {
                    fd,
                    events: libc::POLLIN,
                    revents: 0,
                };
                let ready = unsafe { libc::poll(&mut pfd, 1, 200) };
                if ready < 0 {
                    break;
                }
                if ready == 0 {
                    // No audio data yet (sink silent/suspended) — keep polling until deadline or cancel
                    continue;
                }
                if (pfd.revents & (libc::POLLERR | libc::POLLNVAL)) != 0 {
                    break;
                }
                let want = (target_bytes - buf.len()).min(tmp.len());
                match stdout.read(&mut tmp[..want]) {
                    Ok(0) => break,
                    Ok(n) => buf.extend_from_slice(&tmp[..n]),
                    Err(_) => break,
                }
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        if is_cancelled() {
            return Ok(Vec::new());
        }
        // Returning empty/short buffer cleanly treats suspended/silent monitor as silence
        return Ok(buf);
    }

    if is_cancelled() {
        return Ok(Vec::new());
    }

    // 2. Fallback: `ffmpeg -f pulse` (only when `parec` is unavailable)
    let dur_secs = format!("{:.2}", dur as f32 / 1000.0);
    if let Ok(out) = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-loglevel",
            "error",
            "-f",
            "pulse",
            "-i",
            &monitor,
            "-t",
            &dur_secs,
            "-ac",
            "1",
            "-ar",
            "16000",
            "-f",
            "s16le",
            "pipe:1",
        ])
        .output()
    {
        if out.status.success() {
            return Ok(out.stdout);
        }
    }

    Err(
        "Could not capture Linux desktop audio (tried parec and ffmpeg pulse monitor). Ensure PulseAudio/PipeWire is running."
            .to_string(),
    )
}

#[cfg(windows)]
fn capture_pcm_chunk_windows(duration_ms: u32) -> Result<Vec<u8>, String> {
    use std::process::Command;

    let dur = duration_ms.clamp(1000, 8000);
    let dur_secs = format!("{:.2}", dur as f32 / 1000.0);

    for device in ["audio=virtual-audio-capturer", "audio=Stereo Mix"] {
        if let Ok(out) = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-loglevel",
                "error",
                "-f",
                "dshow",
                "-i",
                device,
                "-t",
                &dur_secs,
                "-ac",
                "1",
                "-ar",
                "16000",
                "-f",
                "s16le",
                "pipe:1",
            ])
            .output()
        {
            if out.status.success() && out.stdout.len() >= 3200 {
                return Ok(out.stdout);
            }
        }
    }

    Err(
        "Windows system audio loopback requires `ffmpeg` with Stereo Mix or virtual-audio-capturer enabled."
            .to_string(),
    )
}

/// Capture a short desktop audio loopback chunk in RAM with optional cancellation counter.
/// Returns `Ok(None)` if cancelled or silent (RMS below `rms_threshold`).
/// Returns `Ok(Some(wav_base64))` when audible speech/sound is present.
pub fn capture_system_audio_chunk_wav_b64_cancellable(
    duration_ms: u32,
    rms_threshold: f32,
    gen_counter: Option<(&AtomicU64, u64)>,
) -> Result<Option<String>, String> {
    #[cfg(target_os = "linux")]
    let pcm = capture_pcm_chunk_linux(duration_ms, gen_counter)?;

    #[cfg(windows)]
    let pcm = {
        let _ = gen_counter;
        capture_pcm_chunk_windows(duration_ms)?
    };

    #[cfg(not(any(target_os = "linux", windows)))]
    let pcm: Vec<u8> = {
        let _ = (duration_ms, gen_counter);
        return Err("Desktop audio loopback is not supported on this OS.".to_string());
    };

    if pcm.len() < 3200 {
        return Ok(None);
    }

    let rms = compute_pcm16_rms(&pcm);
    if rms < rms_threshold.max(0.0005) {
        return Ok(None);
    }

    let wav = encode_pcm16_to_wav(&pcm, LOOPBACK_SAMPLE_RATE, LOOPBACK_CHANNELS);
    Ok(Some(base64::engine::general_purpose::STANDARD.encode(wav)))
}

/// Capture a short desktop audio loopback chunk in RAM.
pub fn capture_system_audio_chunk_wav_b64(
    duration_ms: u32,
    rms_threshold: f32,
) -> Result<Option<String>, String> {
    capture_system_audio_chunk_wav_b64_cancellable(duration_ms, rms_threshold, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rms_gates_silence_and_detects_signal() {
        let silence = vec![0u8; 3200];
        assert_eq!(compute_pcm16_rms(&silence), 0.0);

        let mut tone = Vec::with_capacity(3200);
        for _ in 0..1600 {
            tone.extend_from_slice(&8192i16.to_le_bytes());
        }
        let rms = compute_pcm16_rms(&tone);
        assert!(rms > 0.24 && rms < 0.26, "unexpected rms: {rms}");
    }

    #[test]
    fn wav_encoder_builds_valid_16khz_mono_header() {
        let pcm = vec![1u8, 2u8, 3u8, 4u8, 5u8]; // odd length -> trimmed to 4 bytes
        let wav = encode_pcm16_to_wav(&pcm, LOOPBACK_SAMPLE_RATE, LOOPBACK_CHANNELS);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]), 4);
        assert_eq!(wav.len(), 48);
    }

    #[test]
    fn audio_source_name_validator_blocks_flags_and_injection() {
        assert!(is_safe_audio_source_name("alsa_output.pci-0000_00_1f.3.analog-stereo"));
        assert!(is_safe_audio_source_name("@DEFAULT_MONITOR@"));
        assert!(!is_safe_audio_source_name("--evil-flag"));
        assert!(!is_safe_audio_source_name("sink; rm -rf /"));
        assert!(!is_safe_audio_source_name(""));
    }
}

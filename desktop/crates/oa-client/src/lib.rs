//! HTTP & WebSocket protocol helpers connecting the Rust desktop companion
//! to the Open Anime Assistant Python server (`run_server.py`).

use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use url::Url;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientConfig {
    pub server_url: String,
    pub api_key: String,
    pub accept_self_signed_tls: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionTestResult {
    pub ok: bool,
    pub status: u16,
    pub message: String,
    pub latency_ms: u128,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ImageAttachment {
    pub source: String,
    pub data: String,
    pub mime_type: String,
}

/// Only permit self-signed TLS certificates when explicitly enabled AND targeting localhost or private LAN.
fn allow_invalid_certs_for(server_url: &str, accept_self_signed_tls: bool) -> bool {
    if !accept_self_signed_tls {
        return false;
    }
    let Ok(parsed) = Url::parse(server_url.trim()) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let h = host.to_ascii_lowercase();
    if h == "localhost" || h == "127.0.0.1" || h == "::1" || h == "[::1]" {
        return true;
    }
    if let Ok(ip) = h.parse::<std::net::Ipv4Addr>() {
        let [a, b, _, _] = ip.octets();
        return a == 10
            || (a == 192 && b == 168)
            || (a == 172 && (16..=31).contains(&b))
            || (a == 100 && (64..=127).contains(&b));
    }
    false
}

/// Convert `http(s)://host:port` into `ws(s)://host:port/client-ws`.
/// Authentication is sent via the first JSON frame (`{"type":"auth","api_key":...}`)
/// so secrets are never leaked in URLs or server access logs.
pub fn build_ws_url(server_url: &str, _api_key: &str) -> Result<String, String> {
    let trimmed = server_url.trim().trim_end_matches('/');
    let mut parsed = Url::parse(trimmed).map_err(|e| format!("Invalid server URL: {e}"))?;
    let ws_scheme = match parsed.scheme() {
        "http" | "ws" => "ws",
        "https" | "wss" => "wss",
        other => return Err(format!("Unsupported URL scheme: {other}")),
    };
    parsed
        .set_scheme(ws_scheme)
        .map_err(|_| "Failed to switch URL scheme to ws/wss".to_string())?;
    parsed.set_path("/client-ws");
    parsed.set_query(None);
    Ok(parsed.to_string())
}

/// Build the `text-input` WebSocket payload accepted by `websocket_handler.py`.
pub fn build_text_input_payload(text: &str, images: &[ImageAttachment]) -> serde_json::Value {
    if images.is_empty() {
        serde_json::json!({
            "type": "text-input",
            "text": text,
        })
    } else {
        serde_json::json!({
            "type": "text-input",
            "text": text,
            "images": images,
        })
    }
}

/// Verify connectivity and Bearer auth against the Open Anime Assistant backend.
pub async fn test_connection(config: &ClientConfig) -> ConnectionTestResult {
    let base = config.server_url.trim().trim_end_matches('/');
    let url = format!("{base}/api/models");
    let start = Instant::now();

    let client = match reqwest::Client::builder()
        .danger_accept_invalid_certs(allow_invalid_certs_for(
            &config.server_url,
            config.accept_self_signed_tls,
        ))
        .timeout(Duration::from_secs(6))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            return ConnectionTestResult {
                ok: false,
                status: 0,
                message: format!("HTTP client error: {e}"),
                latency_ms: start.elapsed().as_millis(),
            };
        }
    };

    let mut req = client.get(&url);
    let key = config.api_key.trim();
    if !key.is_empty() {
        req = req.header("Authorization", format!("Bearer {key}"));
    }

    match req.send().await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let latency_ms = start.elapsed().as_millis();
            if resp.status().is_success() {
                ConnectionTestResult {
                    ok: true,
                    status,
                    message: format!("Connected ({latency_ms} ms)"),
                    latency_ms,
                }
            } else if status == 401 || status == 403 {
                ConnectionTestResult {
                    ok: false,
                    status,
                    message: "Authentication failed (401/403) — check your API key.".to_string(),
                    latency_ms,
                }
            } else {
                ConnectionTestResult {
                    ok: false,
                    status,
                    message: format!("Server returned HTTP {status}"),
                    latency_ms,
                }
            }
        }
        Err(e) => ConnectionTestResult {
            ok: false,
            status: 0,
            message: format!("Could not reach server: {e}"),
            latency_ms: start.elapsed().as_millis(),
        },
    }
}

/// Request a short cached TTS reaction audio clip from `POST /api/tts/reaction`
/// and return it as a `data:<mime>;base64,...` URL playable directly in WebView.
pub async fn synthesize_reaction_audio(
    config: &ClientConfig,
    text: &str,
) -> Result<String, String> {
    use base64::Engine as _;

    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("Empty reaction text".to_string());
    }
    let base = config.server_url.trim().trim_end_matches('/');
    let url = format!("{base}/api/tts/reaction");

    let client = reqwest::Client::builder()
        .danger_accept_invalid_certs(allow_invalid_certs_for(
            &config.server_url,
            config.accept_self_signed_tls,
        ))
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;

    let mut req = client.post(&url).json(&serde_json::json!({ "text": trimmed }));
    let key = config.api_key.trim();
    if !key.is_empty() {
        req = req.header("Authorization", format!("Bearer {key}"));
    }

    let resp = req
        .send()
        .await
        .map_err(|e| format!("TTS reaction request failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("TTS reaction HTTP {}", resp.status().as_u16()));
    }
    let mime = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("audio/wav")
        .split(';')
        .next()
        .unwrap_or("audio/wav")
        .trim()
        .to_string();
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("Failed reading TTS audio bytes: {e}"))?;
    if bytes.is_empty() {
        return Err("Empty audio response".to_string());
    }
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(format!("data:{mime};base64,{b64}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_ws_and_wss_urls_without_secret_query_param() {
        assert_eq!(
            build_ws_url("http://127.0.0.1:12393/", "").unwrap(),
            "ws://127.0.0.1:12393/client-ws"
        );
        assert_eq!(
            build_ws_url("https://192.168.0.10:12393", "olv_abc").unwrap(),
            "wss://192.168.0.10:12393/client-ws"
        );
        assert!(allow_invalid_certs_for("https://127.0.0.1:12393", true));
        assert!(allow_invalid_certs_for("https://192.168.1.5:12393", true));
        assert!(!allow_invalid_certs_for("https://example.com", true));
        assert!(!allow_invalid_certs_for("https://127.0.0.1:12393", false));
    }

    #[test]
    fn builds_text_input_with_and_without_images() {
        let plain = build_text_input_payload("hello", &[]);
        assert_eq!(plain["type"], "text-input");
        assert_eq!(plain["text"], "hello");
        assert!(plain.get("images").is_none());

        let img = ImageAttachment {
            source: "screen".to_string(),
            data: "data:image/webp;base64,AAA".to_string(),
            mime_type: "image/webp".to_string(),
        };
        let with_img = build_text_input_payload("what's on my screen?", &[img]);
        assert_eq!(with_img["images"][0]["source"], "screen");
    }
}


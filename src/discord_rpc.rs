//! Pure-Rust Windows Named Pipe Discord Rich Presence (IPC) client.
//!
//! Displays a Spotify-style "Listening to YouTube Music" presence (`type = 2`)
//! strictly while audio is actively playing, and clears the presence
//! immediately whenever playback is paused, stopped, or the app exits.

use std::io::{Read, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

pub const DISCORD_APP_ID: &str = "1078744614086905907";

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
const OP_PING: u32 = 3;
const OP_PONG: u32 = 4;

const RECONNECT_INTERVAL: Duration = Duration::from_secs(8);
const MAX_TEXT_CHARS: usize = 128;
const MAX_BUTTON_LABEL_CHARS: usize = 32;
const MAX_URL_BYTES: usize = 256;

/// Snapshot of the currently playing track reported by the YouTube Music page.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackPresence {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub artwork_url: Option<String>,
    pub track_url: Option<String>,
    pub position_secs: f64,
    pub duration_secs: f64,
}

#[derive(Debug)]
enum RpcCommand {
    Update(Option<TrackPresence>),
    SetEnabled(bool),
    Shutdown,
}

/// Non-blocking handle to the background Discord RPC worker thread.
pub struct DiscordRpcHandle {
    tx: Sender<RpcCommand>,
    worker: Option<JoinHandle<()>>,
}

impl DiscordRpcHandle {
    pub fn start(enabled: bool, listen_button_label: &'static str) -> Self {
        let (tx, rx) = mpsc::channel::<RpcCommand>();
        let worker = thread::Builder::new()
            .name("ytm-discord-rpc".to_string())
            .spawn(move || run_worker(rx, enabled, listen_button_label))
            .ok();
        Self { tx, worker }
    }

    /// Updates Discord Rich Presence. Pass `Some(track)` while actively playing
    /// or `None` when paused/stopped to clear presence immediately.
    pub fn update(&self, presence: Option<TrackPresence>) {
        let _ = self.tx.send(RpcCommand::Update(presence));
    }

    pub fn set_enabled(&self, enabled: bool) {
        let _ = self.tx.send(RpcCommand::SetEnabled(enabled));
    }

    pub fn shutdown(&mut self) {
        let _ = self.tx.send(RpcCommand::Shutdown);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for DiscordRpcHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_worker(rx: Receiver<RpcCommand>, mut enabled: bool, listen_button_label: &'static str) {
    let mut client: Option<DiscordIpcClient> = None;
    let mut active_track: Option<(TrackPresence, Instant)> = None;
    let mut dirty = false;
    let mut nonce_counter: u64 = 1;

    loop {
        let wait_timeout = if enabled && active_track.is_some() && client.is_none() {
            RECONNECT_INTERVAL
        } else {
            Duration::from_secs(60)
        };

        match rx.recv_timeout(wait_timeout) {
            Ok(RpcCommand::Update(next)) => {
                active_track = next.map(|track| (track, Instant::now()));
                dirty = true;
            }
            Ok(RpcCommand::SetEnabled(next_enabled)) => {
                if enabled != next_enabled {
                    enabled = next_enabled;
                    if !enabled {
                        if let Some(c) = client.as_mut() {
                            let _ = c.clear_activity(&mut nonce_counter);
                        }
                        client = None;
                        dirty = false;
                    } else if active_track.is_some() {
                        dirty = true;
                    }
                }
            }
            Ok(RpcCommand::Shutdown) | Err(RecvTimeoutError::Disconnected) => {
                if let Some(mut c) = client.take() {
                    let _ = c.clear_activity(&mut nonce_counter);
                    c.close();
                }
                break;
            }
            Err(RecvTimeoutError::Timeout) => {
                if enabled && active_track.is_some() && client.is_none() {
                    dirty = true;
                }
            }
        }

        if !dirty {
            continue;
        }
        dirty = false;

        if !enabled {
            continue;
        }

        match &active_track {
            Some((track, recorded_at)) => {
                if client.is_none() {
                    client = DiscordIpcClient::connect(DISCORD_APP_ID).ok();
                }
                if let Some(c) = client.as_mut() {
                    let elapsed = recorded_at.elapsed().as_secs_f64();
                    let adjusted = TrackPresence {
                        position_secs: (track.position_secs + elapsed)
                            .clamp(0.0, track.duration_secs.max(0.0)),
                        ..track.clone()
                    };
                    if c.set_listening_activity(&adjusted, listen_button_label, &mut nonce_counter)
                        .is_err()
                    {
                        client = None;
                    }
                }
            }
            None => {
                if let Some(c) = client.as_mut()
                    && c.clear_activity(&mut nonce_counter).is_err()
                {
                    client = None;
                }
            }
        }
    }
}

#[derive(Debug, Serialize)]
struct ActivityPayload {
    #[serde(rename = "type")]
    activity_type: u8,
    details: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    timestamps: Option<ActivityTimestamps>,
    #[serde(skip_serializing_if = "Option::is_none")]
    assets: Option<ActivityAssets>,
    #[serde(skip_serializing_if = "Option::is_none")]
    buttons: Option<Vec<ActivityButton>>,
}

#[derive(Debug, Serialize)]
struct ActivityTimestamps {
    start: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    end: Option<u64>,
}

#[derive(Debug, Serialize)]
struct ActivityAssets {
    #[serde(skip_serializing_if = "Option::is_none")]
    large_image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    large_text: Option<String>,
}

#[derive(Debug, Serialize)]
struct ActivityButton {
    label: String,
    url: String,
}

fn build_set_activity_json(
    pid: u32,
    track: Option<&TrackPresence>,
    listen_button_label: &str,
    now_epoch_secs: u64,
    nonce: &str,
) -> String {
    let activity =
        track.and_then(|t| build_activity_payload(t, listen_button_label, now_epoch_secs));
    serde_json::json!({
        "cmd": "SET_ACTIVITY",
        "args": {
            "pid": pid,
            "activity": activity,
        },
        "nonce": nonce,
    })
    .to_string()
}

fn build_activity_payload(
    track: &TrackPresence,
    listen_button_label: &str,
    now_epoch_secs: u64,
) -> Option<ActivityPayload> {
    let details = sanitize_rpc_text(&track.title, MAX_TEXT_CHARS)?;
    let state = sanitize_rpc_text(&track.artist, MAX_TEXT_CHARS);

    let timestamps = compute_timestamps(now_epoch_secs, track.position_secs, track.duration_secs);

    let large_image = track.artwork_url.as_deref().and_then(sanitize_https_url);
    let large_text = track
        .album
        .as_deref()
        .and_then(|a| sanitize_rpc_text(a, MAX_TEXT_CHARS))
        .or_else(|| Some("YouTube Music".to_string()));

    let assets = if large_image.is_some() || large_text.is_some() {
        Some(ActivityAssets {
            large_image,
            large_text,
        })
    } else {
        None
    };

    let buttons = track
        .track_url
        .as_deref()
        .and_then(sanitize_https_url)
        .map(|url| {
            vec![ActivityButton {
                label: truncate_chars(listen_button_label, MAX_BUTTON_LABEL_CHARS),
                url,
            }]
        });

    // Activity type 2 = Listening ("Listening to YouTube Music" + live progress bar).
    Some(ActivityPayload {
        activity_type: 2,
        details,
        state,
        timestamps,
        assets,
        buttons,
    })
}

fn compute_timestamps(
    now_epoch_secs: u64,
    position_secs: f64,
    duration_secs: f64,
) -> Option<ActivityTimestamps> {
    if !position_secs.is_finite() || position_secs < 0.0 {
        return None;
    }
    let pos = position_secs.floor() as u64;
    let start = now_epoch_secs.saturating_sub(pos);

    let end = if duration_secs.is_finite() && duration_secs > 1.0 {
        let dur = duration_secs.ceil() as u64;
        Some(start.saturating_add(dur))
    } else {
        None
    };

    Some(ActivityTimestamps { start, end })
}

/// Discord Rich Presence rejects strings shorter than 2 chars or longer than 128 chars.
fn sanitize_rpc_text(raw: &str, max_chars: usize) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let truncated = truncate_chars(trimmed, max_chars);
    if truncated.chars().count() < 2 {
        Some(format!("{truncated} "))
    } else {
        Some(truncated)
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = s.chars().take(keep).collect();
    out.push('…');
    out
}

fn sanitize_https_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if !trimmed.starts_with("https://") || trimmed.len() > MAX_URL_BYTES {
        return None;
    }
    Some(trimmed.to_string())
}

fn encode_frame(opcode: u32, payload: &str) -> Vec<u8> {
    let bytes = payload.as_bytes();
    let mut buf = Vec::with_capacity(8 + bytes.len());
    buf.extend_from_slice(&opcode.to_le_bytes());
    buf.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    buf.extend_from_slice(bytes);
    buf
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(windows)]
struct DiscordIpcClient {
    pipe: std::fs::File,
}

#[cfg(windows)]
impl DiscordIpcClient {
    fn connect(client_id: &str) -> std::io::Result<Self> {
        let mut last_err = std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "no discord-ipc pipe available",
        );

        for idx in 0..10 {
            let path = format!(r"\\.\pipe\discord-ipc-{idx}");
            match std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&path)
            {
                Ok(pipe) => {
                    let mut client = Self { pipe };
                    let handshake = serde_json::json!({
                        "v": 1,
                        "client_id": client_id,
                    })
                    .to_string();
                    if client.send_frame(OP_HANDSHAKE, &handshake).is_ok()
                        && client.read_frame().is_ok()
                    {
                        return Ok(client);
                    }
                }
                Err(err) => {
                    last_err = err;
                }
            }
        }

        Err(last_err)
    }

    fn set_listening_activity(
        &mut self,
        track: &TrackPresence,
        listen_button_label: &str,
        nonce_counter: &mut u64,
    ) -> std::io::Result<()> {
        let nonce = format!("ytm-{}", *nonce_counter);
        *nonce_counter = nonce_counter.wrapping_add(1);
        let payload = build_set_activity_json(
            std::process::id(),
            Some(track),
            listen_button_label,
            now_unix_secs(),
            &nonce,
        );
        self.send_frame(OP_FRAME, &payload)?;
        let _ = self.read_frame()?;
        Ok(())
    }

    fn clear_activity(&mut self, nonce_counter: &mut u64) -> std::io::Result<()> {
        let nonce = format!("ytm-clear-{}", *nonce_counter);
        *nonce_counter = nonce_counter.wrapping_add(1);
        let payload =
            build_set_activity_json(std::process::id(), None, "", now_unix_secs(), &nonce);
        self.send_frame(OP_FRAME, &payload)?;
        let _ = self.read_frame()?;
        Ok(())
    }

    fn close(mut self) {
        let _ = self.send_frame(OP_CLOSE, "{}");
    }

    fn send_frame(&mut self, opcode: u32, payload: &str) -> std::io::Result<()> {
        let frame = encode_frame(opcode, payload);
        self.pipe.write_all(&frame)?;
        self.pipe.flush()
    }

    fn read_frame(&mut self) -> std::io::Result<(u32, String)> {
        let mut header = [0u8; 8];
        self.pipe.read_exact(&mut header)?;
        let opcode = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        if len > 1024 * 1024 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "discord ipc frame exceeds 1 MiB",
            ));
        }
        let mut body = vec![0u8; len];
        self.pipe.read_exact(&mut body)?;
        let text = String::from_utf8_lossy(&body).into_owned();

        if opcode == OP_PING {
            let _ = self.send_frame(OP_PONG, &text);
        }
        Ok((opcode, text))
    }
}

#[cfg(not(windows))]
struct DiscordIpcClient;

#[cfg(not(windows))]
impl DiscordIpcClient {
    fn connect(_client_id: &str) -> std::io::Result<Self> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "Discord Named Pipe IPC is Windows-only",
        ))
    }

    fn set_listening_activity(
        &mut self,
        _track: &TrackPresence,
        _listen_button_label: &str,
        _nonce_counter: &mut u64,
    ) -> std::io::Result<()> {
        Ok(())
    }

    fn clear_activity(&mut self, _nonce_counter: &mut u64) -> std::io::Result<()> {
        Ok(())
    }

    fn close(self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_ipc_frame_with_little_endian_header() {
        let frame = encode_frame(OP_HANDSHAKE, r#"{"v":1}"#);
        assert_eq!(&frame[0..4], &0u32.to_le_bytes());
        assert_eq!(&frame[4..8], &7u32.to_le_bytes());
        assert_eq!(&frame[8..], br#"{"v":1}"#);
    }

    #[test]
    fn builds_listening_activity_payload_with_timestamps_and_button() {
        let track = TrackPresence {
            title: "Bohemian Rhapsody".to_string(),
            artist: "Queen".to_string(),
            album: Some("A Night at the Opera".to_string()),
            artwork_url: Some("https://lh3.googleusercontent.com/art=w544-h544".to_string()),
            track_url: Some("https://music.youtube.com/watch?v=fJ9rUzIMcZQ".to_string()),
            position_secs: 45.4,
            duration_secs: 355.0,
        };

        let raw = build_set_activity_json(
            4242,
            Some(&track),
            "YouTube Music'te Dinle",
            1_700_000_100,
            "n1",
        );
        let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();

        assert_eq!(parsed["cmd"], "SET_ACTIVITY");
        assert_eq!(parsed["args"]["pid"], 4242);
        assert_eq!(parsed["args"]["activity"]["type"], 2);
        assert_eq!(parsed["args"]["activity"]["details"], "Bohemian Rhapsody");
        assert_eq!(parsed["args"]["activity"]["state"], "Queen");
        assert_eq!(
            parsed["args"]["activity"]["timestamps"]["start"],
            1_700_000_055
        );
        assert_eq!(
            parsed["args"]["activity"]["timestamps"]["end"],
            1_700_000_410
        );
        assert_eq!(
            parsed["args"]["activity"]["assets"]["large_image"],
            "https://lh3.googleusercontent.com/art=w544-h544"
        );
        assert_eq!(
            parsed["args"]["activity"]["assets"]["large_text"],
            "A Night at the Opera"
        );
        assert_eq!(
            parsed["args"]["activity"]["buttons"][0]["url"],
            "https://music.youtube.com/watch?v=fJ9rUzIMcZQ"
        );
    }

    #[test]
    fn builds_null_activity_payload_when_paused_or_stopped() {
        let raw = build_set_activity_json(99, None, "", 1_700_000_000, "n-clear");
        let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();

        assert_eq!(parsed["cmd"], "SET_ACTIVITY");
        assert!(parsed["args"]["activity"].is_null());
    }

    #[test]
    fn sanitizes_short_and_long_rpc_strings() {
        assert_eq!(sanitize_rpc_text("X", 128).as_deref(), Some("X "));
        assert_eq!(sanitize_rpc_text("   ", 128), None);

        let long = "a".repeat(200);
        let sanitized = sanitize_rpc_text(&long, 128).unwrap();
        assert_eq!(sanitized.chars().count(), 128);
        assert!(sanitized.ends_with('…'));
    }

    #[test]
    fn rejects_non_https_urls_for_assets_and_buttons() {
        assert!(sanitize_https_url("http://example.com/a.jpg").is_none());
        assert!(sanitize_https_url("javascript:alert(1)").is_none());
        assert!(sanitize_https_url("https://lh3.googleusercontent.com/img").is_some());
    }
}

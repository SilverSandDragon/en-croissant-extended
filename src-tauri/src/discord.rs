use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::{
    extract::State as AxumState,
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, options, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::Emitter;

/// High-resolution official En Croissant 512x512 logo hosted on GitHub (proxied automatically by Discord).
pub const EN_CROISSANT_LOGO_URL: &str =
    "https://raw.githubusercontent.com/SilverSandDragon/en-croissant-extended/master/src-tauri/icons/icon.png";

pub const EN_CROISSANT_REPO_URL: &str =
    "https://github.com/SilverSandDragon/en-croissant-extended";

/// Built-in zero-config Discord Application ID so Rich Presence works immediately out of the box.
pub const DEFAULT_DISCORD_CLIENT_ID: &str = "1547222429691019314";

/// Preferred loopback ports for the browser extension -> desktop app bridge.
pub const LIVE_BRIDGE_PORTS: [u16; 4] = [42539, 42540, 42541, 42542];

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
const OP_PING: u32 = 3;
const OP_PONG: u32 = 4;
const MAX_FRAME_BYTES: usize = 1024 * 1024;
const LIVE_MATCH_TTL: Duration = Duration::from_secs(18);
const MIN_LIVE_IPC_INTERVAL: Duration = Duration::from_millis(4500);

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LiveMatchSummary {
    pub site: String,
    pub details: String,
    pub state_text: String,
    pub watch_url: Option<String>,
    pub is_game_over: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DiscordConnectionStatus {
    pub enabled: bool,
    pub live_match_enabled: bool,
    pub connected: bool,
    pub using_custom_client_id: bool,
    pub bridge_port: u16,
    pub logo_url: String,
    pub active_live_match: Option<LiveMatchSummary>,
    pub last_error: Option<String>,
}

impl Default for DiscordConnectionStatus {
    fn default() -> Self {
        Self {
            enabled: true,
            live_match_enabled: true,
            connected: false,
            using_custom_client_id: false,
            bridge_port: 0,
            logo_url: EN_CROISSANT_LOGO_URL.to_string(),
            active_live_match: None,
            last_error: None,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserLiveMatchPayload {
    pub active: bool,
    #[serde(default)]
    pub match_key: Option<String>,
    #[serde(default)]
    pub site: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub opponent: Option<String>,
    #[serde(default)]
    pub my_time: Option<String>,
    #[serde(default)]
    pub is_my_turn: Option<bool>,
    #[serde(default)]
    pub is_bot: Option<bool>,
    #[serde(default)]
    pub is_game_over: Option<bool>,
    #[serde(default)]
    pub game_result: Option<String>,
    #[serde(default)]
    pub watch_url: Option<String>,
    #[serde(default)]
    pub just_finished: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ActivityButton {
    label: String,
    url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ActivityRequest {
    client_id: String,
    using_custom_client_id: bool,
    details: String,
    state_text: Option<String>,
    start_timestamp_secs: u64,
    extra_button: Option<ActivityButton>,
}

#[derive(Debug, Clone)]
struct DesktopPresenceState {
    details: String,
    state_text: Option<String>,
    start_timestamp_secs: u64,
}

#[derive(Debug, Clone)]
struct LiveBrowserState {
    match_key: String,
    summary: LiveMatchSummary,
    start_timestamp_secs: u64,
    expires_at: Instant,
}

enum WorkerCommand {
    UpdateDesktop {
        enabled: bool,
        live_match_enabled: bool,
        client_id: Option<String>,
        details: String,
        state_text: Option<String>,
        reset_timer: bool,
    },
    UpdateLiveBrowser(BrowserLiveMatchPayload),
    SetBridgePort(u16),
    Shutdown,
}

#[derive(Clone)]
pub struct DiscordManager {
    tx: mpsc::Sender<WorkerCommand>,
    status: Arc<Mutex<DiscordConnectionStatus>>,
}

impl Default for DiscordManager {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel::<WorkerCommand>();
        let status = Arc::new(Mutex::new(DiscordConnectionStatus::default()));
        let status_clone = Arc::clone(&status);

        let _ = std::thread::Builder::new()
            .name("discord-rpc".into())
            .spawn(move || run_worker(rx, status_clone));

        Self { tx, status }
    }
}

impl DiscordManager {
    pub fn update_desktop(
        &self,
        enabled: bool,
        live_match_enabled: bool,
        client_id: Option<String>,
        details: String,
        state_text: Option<String>,
        reset_timer: bool,
    ) -> DiscordConnectionStatus {
        let _ = self.tx.send(WorkerCommand::UpdateDesktop {
            enabled,
            live_match_enabled,
            client_id,
            details,
            state_text,
            reset_timer,
        });
        self.current_status()
    }

    pub fn update_live_browser(&self, payload: BrowserLiveMatchPayload) {
        let _ = self.tx.send(WorkerCommand::UpdateLiveBrowser(payload));
    }

    pub fn set_bridge_port(&self, port: u16) {
        if let Ok(mut guard) = self.status.lock() {
            guard.bridge_port = port;
        }
        let _ = self.tx.send(WorkerCommand::SetBridgePort(port));
    }

    pub fn current_status(&self) -> DiscordConnectionStatus {
        self.status.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn shutdown(&self) {
        let _ = self.tx.send(WorkerCommand::Shutdown);
    }
}

trait IpcStream: Read + Write + Send {}
impl<T: Read + Write + Send> IpcStream for T {}

struct ActiveIpcConnection {
    client_id: String,
    stream: Box<dyn IpcStream>,
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn encode_ipc_frame(opcode: u32, payload: &Value) -> Result<Vec<u8>, String> {
    let body = serde_json::to_vec(payload).map_err(|e| e.to_string())?;
    let len = u32::try_from(body.len()).map_err(|_| "Discord IPC frame too large".to_string())?;
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(&opcode.to_le_bytes());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

pub fn decode_ipc_frame<R: Read>(reader: &mut R) -> Result<(u32, Value), String> {
    let mut header = [0u8; 8];
    reader
        .read_exact(&mut header)
        .map_err(|e| format!("Failed reading Discord IPC header: {e}"))?;
    let opcode = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    let length = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    if length > MAX_FRAME_BYTES {
        return Err(format!("Discord IPC frame exceeded limit ({length} bytes)"));
    }
    let mut buf = vec![0u8; length];
    reader
        .read_exact(&mut buf)
        .map_err(|e| format!("Failed reading Discord IPC body: {e}"))?;
    let value: Value = serde_json::from_slice(&buf).unwrap_or(Value::Null);
    Ok((opcode, value))
}

fn sanitize_discord_field(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut chars: Vec<char> = trimmed.chars().collect();
    if chars.len() == 1 {
        chars.push(' ');
    }
    if chars.len() > 128 {
        chars.truncate(127);
        chars.push('…');
    }
    Some(chars.into_iter().collect())
}

fn sanitize_watch_url(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.len() > 500 {
        return None;
    }
    let allowed = trimmed.starts_with("https://www.chess.com/game/")
        || trimmed.starts_with("https://chess.com/game/")
        || trimmed.starts_with("https://lichess.org/");
    if !allowed {
        return None;
    }
    Some(trimmed.to_string())
}

fn normalize_client_id(custom: Option<&str>) -> (String, bool) {
    if let Some(raw) = custom {
        let trimmed = raw.trim();
        if trimmed.len() >= 15
            && trimmed.len() <= 22
            && trimmed.chars().all(|c| c.is_ascii_digit())
        {
            return (trimmed.to_string(), true);
        }
    }
    (DEFAULT_DISCORD_CLIENT_ID.to_string(), false)
}

pub(crate) fn format_live_match_summary(payload: &BrowserLiveMatchPayload) -> LiveMatchSummary {
    let site_label = match payload.site.as_deref().unwrap_or("chess.com") {
        s if s.eq_ignore_ascii_case("lichess") || s.eq_ignore_ascii_case("lichess.org") => "Lichess",
        _ => "Chess.com",
    };
    let mode = payload
        .mode
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Live Match");
    let color = payload
        .color
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let opponent = payload
        .opponent
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Opponent");
    let my_time = payload
        .my_time
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let is_game_over = payload.is_game_over.unwrap_or(false);
    let is_bot = payload.is_bot.unwrap_or(false);

    let details = if is_game_over {
        format!("{site_label} {mode} · Game Over")
    } else if is_bot {
        match color {
            Some(c) => format!("Playing {site_label} Bot as {c}"),
            None => format!("Playing {site_label} vs Bot"),
        }
    } else {
        match color {
            Some(c) => format!("Playing {site_label} {mode} as {c}"),
            None => format!("Playing {site_label} {mode}"),
        }
    };

    let state_text = if is_game_over {
        let res = payload
            .game_result
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Match Finished");
        format!("{res} · vs {opponent}")
    } else {
        let turn_str = match payload.is_my_turn {
            Some(true) => Some("Your turn"),
            Some(false) => Some("Opponent's turn"),
            None => None,
        };
        match (my_time, turn_str) {
            (Some(clock), Some(turn)) => format!("vs {opponent} · [{clock}] {turn}"),
            (Some(clock), None) => format!("vs {opponent} · [{clock}]"),
            (None, Some(turn)) => format!("vs {opponent} · {turn}"),
            (None, None) => format!("vs {opponent}"),
        }
    };

    LiveMatchSummary {
        site: site_label.to_string(),
        details,
        state_text,
        watch_url: sanitize_watch_url(payload.watch_url.as_deref()),
        is_game_over,
    }
}

fn build_set_activity_payload(req: &ActivityRequest, include_extended_fields: bool) -> Value {
    let details = sanitize_discord_field(&req.details).unwrap_or_else(|| "Analyzing Chess".into());
    let state_clean = req.state_text.as_deref().and_then(sanitize_discord_field);

    let mut activity = serde_json::Map::new();
    activity.insert("details".into(), Value::String(details));
    if let Some(st) = state_clean {
        activity.insert("state".into(), Value::String(st));
    }
    activity.insert(
        "timestamps".into(),
        json!({
            "start": req.start_timestamp_secs,
        }),
    );
    activity.insert(
        "assets".into(),
        if include_extended_fields {
            json!({
                "large_image": EN_CROISSANT_LOGO_URL,
                "large_text": "En Croissant Extended",
                "large_url": EN_CROISSANT_REPO_URL,
            })
        } else {
            json!({
                "large_image": EN_CROISSANT_LOGO_URL,
                "large_text": "En Croissant Extended",
            })
        },
    );

    let mut buttons = Vec::new();
    if let Some(extra) = &req.extra_button {
        buttons.push(json!({
            "label": extra.label,
            "url": extra.url,
        }));
    }
    buttons.push(json!({
        "label": "Get En Croissant Extended",
        "url": EN_CROISSANT_REPO_URL,
    }));
    activity.insert("buttons".into(), Value::Array(buttons));

    if include_extended_fields {
        activity.insert("name".into(), Value::String("En Croissant Extended".into()));
        activity.insert("type".into(), json!(0));
        activity.insert("status_display_type".into(), json!(0));
    }

    let nonce = format!("ec-{}-{}", unix_now_secs(), rand::random::<u32>());
    json!({
        "cmd": "SET_ACTIVITY",
        "args": {
            "pid": std::process::id(),
            "activity": Value::Object(activity),
        },
        "nonce": nonce,
    })
}

fn build_clear_activity_payload() -> Value {
    let nonce = format!("ec-clear-{}", rand::random::<u32>());
    json!({
        "cmd": "SET_ACTIVITY",
        "args": {
            "pid": std::process::id(),
            "activity": Value::Null,
        },
        "nonce": nonce,
    })
}

fn open_discord_ipc_stream() -> Result<Box<dyn IpcStream>, String> {
    #[cfg(windows)]
    {
        for i in 0..10 {
            let pipe_path = format!(r"\\.\pipe\discord-ipc-{i}");
            if let Ok(file) = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&pipe_path)
            {
                return Ok(Box::new(file));
            }
        }
        Err("Discord desktop client pipe not found".into())
    }

    #[cfg(unix)]
    {
        use std::os::unix::net::UnixStream;
        let mut dirs = Vec::new();
        for key in ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"] {
            if let Ok(val) = std::env::var(key) {
                if !val.is_empty() {
                    dirs.push(val);
                }
            }
        }
        dirs.push("/tmp".to_string());

        for dir in dirs {
            for prefix in [
                String::new(),
                "app/com.discordapp.Discord/".to_string(),
                "snap.discord/".to_string(),
            ] {
                for i in 0..10 {
                    let candidate = format!("{dir}/{prefix}discord-ipc-{i}");
                    if let Ok(stream) = UnixStream::connect(&candidate) {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(4)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(4)));
                        return Ok(Box::new(stream));
                    }
                }
            }
        }
        Err("Discord desktop client socket not found".into())
    }
}

fn connect_and_handshake(client_id: &str) -> Result<ActiveIpcConnection, String> {
    let mut stream = open_discord_ipc_stream()?;
    let handshake = json!({
        "v": 1,
        "client_id": client_id,
    });
    let bytes = encode_ipc_frame(OP_HANDSHAKE, &handshake)?;
    stream
        .write_all(&bytes)
        .and_then(|_| stream.flush())
        .map_err(|e| format!("Failed writing Discord handshake: {e}"))?;

    let (opcode, resp) = decode_ipc_frame(&mut stream)?;
    if opcode == OP_CLOSE {
        let msg = resp
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("Discord rejected Client ID");
        return Err(msg.to_string());
    }
    if resp.get("evt").and_then(|v| v.as_str()) == Some("ERROR") {
        let msg = resp
            .pointer("/data/message")
            .and_then(|v| v.as_str())
            .unwrap_or("Discord handshake error");
        return Err(msg.to_string());
    }

    Ok(ActiveIpcConnection {
        client_id: client_id.to_string(),
        stream,
    })
}

fn send_frame_and_read_ack(conn: &mut ActiveIpcConnection, payload: &Value) -> Result<Value, String> {
    let frame = encode_ipc_frame(OP_FRAME, payload)?;
    conn.stream
        .write_all(&frame)
        .and_then(|_| conn.stream.flush())
        .map_err(|e| format!("Discord IPC write failed: {e}"))?;

    loop {
        let (opcode, resp) = decode_ipc_frame(&mut conn.stream)?;
        match opcode {
            OP_PING => {
                if let Ok(pong) = encode_ipc_frame(OP_PONG, &resp) {
                    let _ = conn.stream.write_all(&pong);
                    let _ = conn.stream.flush();
                }
            }
            OP_CLOSE => {
                let msg = resp
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Discord closed IPC connection");
                return Err(msg.to_string());
            }
            _ => return Ok(resp),
        }
    }
}

fn send_activity(conn: &mut ActiveIpcConnection, req: &ActivityRequest) -> Result<(), String> {
    let primary = build_set_activity_payload(req, true);
    let resp = send_frame_and_read_ack(conn, &primary)?;
    if resp.get("evt").and_then(|v| v.as_str()) == Some("ERROR") {
        let fallback = build_set_activity_payload(req, false);
        let retry = send_frame_and_read_ack(conn, &fallback)?;
        if retry.get("evt").and_then(|v| v.as_str()) == Some("ERROR") {
            let msg = retry
                .pointer("/data/message")
                .and_then(|v| v.as_str())
                .unwrap_or("Discord rejected activity update");
            return Err(msg.to_string());
        }
    }
    Ok(())
}

fn close_connection(conn: &mut Option<ActiveIpcConnection>) {
    if let Some(mut active) = conn.take() {
        let clear = build_clear_activity_payload();
        if let Ok(frame) = encode_ipc_frame(OP_FRAME, &clear) {
            let _ = active.stream.write_all(&frame);
            let _ = active.stream.flush();
        }
        if let Ok(close_frame) = encode_ipc_frame(OP_CLOSE, &json!({})) {
            let _ = active.stream.write_all(&close_frame);
            let _ = active.stream.flush();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn update_shared_status(
    shared: &Arc<Mutex<DiscordConnectionStatus>>,
    enabled: bool,
    live_match_enabled: bool,
    connected: bool,
    using_custom_client_id: bool,
    bridge_port: u16,
    active_live_match: Option<LiveMatchSummary>,
    last_error: Option<String>,
) {
    if let Ok(mut guard) = shared.lock() {
        guard.enabled = enabled;
        guard.live_match_enabled = live_match_enabled;
        guard.connected = connected;
        guard.using_custom_client_id = using_custom_client_id;
        if bridge_port != 0 {
            guard.bridge_port = bridge_port;
        }
        guard.active_live_match = active_live_match;
        guard.last_error = last_error;
    }
}

fn compose_desired_request(
    resolved_id: &str,
    using_custom: bool,
    live_match_enabled: bool,
    live_state: Option<&LiveBrowserState>,
    desktop_state: Option<&DesktopPresenceState>,
) -> Option<ActivityRequest> {
    if live_match_enabled {
        if let Some(live) = live_state {
            let extra_button = live.summary.watch_url.as_ref().map(|url| ActivityButton {
                label: "Watch Live Game".to_string(),
                url: url.clone(),
            });
            return Some(ActivityRequest {
                client_id: resolved_id.to_string(),
                using_custom_client_id: using_custom,
                details: live.summary.details.clone(),
                state_text: Some(live.summary.state_text.clone()),
                start_timestamp_secs: live.start_timestamp_secs,
                extra_button,
            });
        }
    }

    desktop_state.map(|desk| ActivityRequest {
        client_id: resolved_id.to_string(),
        using_custom_client_id: using_custom,
        details: desk.details.clone(),
        state_text: desk.state_text.clone(),
        start_timestamp_secs: desk.start_timestamp_secs,
        extra_button: None,
    })
}

fn run_worker(rx: mpsc::Receiver<WorkerCommand>, shared_status: Arc<Mutex<DiscordConnectionStatus>>) {
    let mut active_conn: Option<ActiveIpcConnection> = None;
    let mut enabled_state = true;
    let mut live_match_enabled_state = true;
    let mut resolved_id = DEFAULT_DISCORD_CLIENT_ID.to_string();
    let mut using_custom = false;
    let mut bridge_port: u16 = 0;

    let mut desktop_state: Option<DesktopPresenceState> = None;
    let mut live_state: Option<LiveBrowserState> = None;
    let mut last_sent_request: Option<ActivityRequest> = None;
    let mut last_live_ipc_instant: Option<Instant> = None;

    loop {
        let mut force_flush = false;
        match rx.recv_timeout(Duration::from_secs(4)) {
            Ok(WorkerCommand::SetBridgePort(port)) => {
                bridge_port = port;
                if let Ok(mut guard) = shared_status.lock() {
                    guard.bridge_port = port;
                }
                continue;
            }
            Ok(WorkerCommand::UpdateDesktop {
                enabled,
                live_match_enabled,
                client_id,
                details,
                state_text,
                reset_timer,
            }) => {
                enabled_state = enabled;
                live_match_enabled_state = live_match_enabled;
                let (next_id, next_custom) = normalize_client_id(client_id.as_deref());
                resolved_id = next_id;
                using_custom = next_custom;

                let start_secs = match (&desktop_state, reset_timer) {
                    (Some(existing), false) => existing.start_timestamp_secs,
                    _ => unix_now_secs(),
                };
                desktop_state = Some(DesktopPresenceState {
                    details,
                    state_text,
                    start_timestamp_secs: start_secs,
                });
                force_flush = true;
            }
            Ok(WorkerCommand::UpdateLiveBrowser(payload)) => {
                if !payload.active {
                    if live_state.is_some() {
                        live_state = None;
                        force_flush = true;
                    }
                } else {
                    let key = payload
                        .match_key
                        .clone()
                        .or_else(|| payload.watch_url.clone())
                        .unwrap_or_else(|| "live-match".to_string());
                    let summary = format_live_match_summary(&payload);
                    let is_new_or_major = match &live_state {
                        None => true,
                        Some(prev) => {
                            prev.match_key != key
                                || prev.summary.is_game_over != summary.is_game_over
                                || prev.summary.details != summary.details
                        }
                    };
                    let start_secs = match &live_state {
                        Some(prev) if prev.match_key == key => prev.start_timestamp_secs,
                        _ => unix_now_secs(),
                    };
                    live_state = Some(LiveBrowserState {
                        match_key: key,
                        summary,
                        start_timestamp_secs: start_secs,
                        expires_at: Instant::now() + LIVE_MATCH_TTL,
                    });

                    // Respect Discord's 5-per-20s IPC rate limit for rapid 1s clock ticks while flushing immediately on new match / game-over.
                    let enough_time_elapsed = last_live_ipc_instant
                        .map(|t| t.elapsed() >= MIN_LIVE_IPC_INTERVAL)
                        .unwrap_or(true);
                    if is_new_or_major || enough_time_elapsed {
                        force_flush = true;
                    }
                }
            }
            Ok(WorkerCommand::Shutdown) => {
                close_connection(&mut active_conn);
                break;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // Expire stale browser matches automatically when tab is closed or match ended >18s ago.
                if let Some(live) = &live_state {
                    if Instant::now() >= live.expires_at {
                        live_state = None;
                        force_flush = true;
                    } else if last_live_ipc_instant
                        .map(|t| t.elapsed() >= MIN_LIVE_IPC_INTERVAL)
                        .unwrap_or(true)
                    {
                        force_flush = true;
                    }
                } else if enabled_state && active_conn.is_none() && desktop_state.is_some() {
                    force_flush = true;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                close_connection(&mut active_conn);
                break;
            }
        }

        // Expire live match before composing if needed
        if let Some(live) = &live_state {
            if Instant::now() >= live.expires_at {
                live_state = None;
                force_flush = true;
            }
        }

        let live_summary = if live_match_enabled_state {
            live_state.as_ref().map(|l| l.summary.clone())
        } else {
            None
        };

        if !enabled_state {
            close_connection(&mut active_conn);
            last_sent_request = None;
            update_shared_status(
                &shared_status,
                false,
                live_match_enabled_state,
                false,
                using_custom,
                bridge_port,
                live_summary,
                None,
            );
            continue;
        }

        if !force_flush {
            update_shared_status(
                &shared_status,
                true,
                live_match_enabled_state,
                active_conn.is_some(),
                using_custom,
                bridge_port,
                live_summary,
                None,
            );
            continue;
        }

        let Some(desired) = compose_desired_request(
            &resolved_id,
            using_custom,
            live_match_enabled_state,
            live_state.as_ref(),
            desktop_state.as_ref(),
        ) else {
            continue;
        };

        if active_conn
            .as_ref()
            .map(|c| c.client_id != resolved_id)
            .unwrap_or(false)
        {
            close_connection(&mut active_conn);
            last_sent_request = None;
        }

        if last_sent_request.as_ref() == Some(&desired) && active_conn.is_some() {
            update_shared_status(
                &shared_status,
                true,
                live_match_enabled_state,
                true,
                using_custom,
                bridge_port,
                live_summary,
                None,
            );
            continue;
        }

        if active_conn.is_none() {
            match connect_and_handshake(&resolved_id) {
                Ok(conn) => {
                    active_conn = Some(conn);
                }
                Err(err) => {
                    update_shared_status(
                        &shared_status,
                        true,
                        live_match_enabled_state,
                        false,
                        using_custom,
                        bridge_port,
                        live_summary,
                        Some(err),
                    );
                    continue;
                }
            }
        }

        if let Some(conn) = active_conn.as_mut() {
            match send_activity(conn, &desired) {
                Ok(()) => {
                    if live_summary.is_some() {
                        last_live_ipc_instant = Some(Instant::now());
                    }
                    last_sent_request = Some(desired);
                    update_shared_status(
                        &shared_status,
                        true,
                        live_match_enabled_state,
                        true,
                        using_custom,
                        bridge_port,
                        live_summary,
                        None,
                    );
                }
                Err(err) => {
                    log::debug!("Discord RPC activity send failed, reconnecting next tick: {err}");
                    active_conn = None;
                    last_sent_request = None;
                    update_shared_status(
                        &shared_status,
                        true,
                        live_match_enabled_state,
                        false,
                        using_custom,
                        bridge_port,
                        live_summary,
                        Some(err),
                    );
                }
            }
        }
    }
}

#[derive(Clone)]
struct BridgeServerState {
    discord: DiscordManager,
    app_handle: tauri::AppHandle,
}

fn with_bridge_cors(mut resp: Response) -> Response {
    let headers = resp.headers_mut();
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Content-Type"),
    );
    headers.insert(
        "Access-Control-Allow-Private-Network",
        HeaderValue::from_static("true"),
    );
    resp
}

async fn bridge_options_handler() -> Response {
    with_bridge_cors(StatusCode::NO_CONTENT.into_response())
}

async fn bridge_health_handler(AxumState(st): AxumState<BridgeServerState>) -> Response {
    let status = st.discord.current_status();
    with_bridge_cors(
        Json(json!({
            "ok": true,
            "app": "en-croissant-extended",
            "discordConnected": status.connected,
            "liveMatchEnabled": status.live_match_enabled,
        }))
        .into_response(),
    )
}

async fn bridge_live_match_handler(
    AxumState(st): AxumState<BridgeServerState>,
    Json(payload): Json<BrowserLiveMatchPayload>,
) -> Response {
    let just_finished = payload.just_finished.unwrap_or(false);
    let site = payload
        .site
        .clone()
        .unwrap_or_else(|| "chess.com".to_string());
    st.discord.update_live_browser(payload);
    if just_finished {
        let _ = st.app_handle.emit("browser-game-finished", site);
    }
    with_bridge_cors(Json(json!({ "ok": true })).into_response())
}

pub fn start_live_match_bridge(app_handle: tauri::AppHandle, discord: DiscordManager) {
    let mut bound: Option<(TcpListener, u16)> = None;
    for port in LIVE_BRIDGE_PORTS {
        if let Ok(listener) = TcpListener::bind(("127.0.0.1", port)) {
            bound = Some((listener, port));
            break;
        }
    }
    let Some((listener, port)) = bound else {
        log::warn!("Could not bind local live-match Discord bridge on 127.0.0.1:42539-42542");
        return;
    };

    discord.set_bridge_port(port);
    let shared = BridgeServerState {
        discord,
        app_handle,
    };

    let router = Router::new()
        .route("/health", get(bridge_health_handler))
        .route("/health", options(bridge_options_handler))
        .route("/live-match", post(bridge_live_match_handler))
        .route("/live-match", options(bridge_options_handler))
        .with_state(shared);

    tauri::async_runtime::spawn(async move {
        if let Ok(server) = axum::Server::from_tcp(listener) {
            log::info!("Started local live-match Discord bridge on http://127.0.0.1:{port}");
            if let Err(err) = server.serve(router.into_make_service()).await {
                log::warn!("Live-match Discord bridge stopped: {err}");
            }
        }
    });
}

#[tauri::command]
#[specta::specta]
pub fn update_discord_presence(
    enabled: bool,
    live_match_enabled: bool,
    client_id: Option<String>,
    details: String,
    state_text: Option<String>,
    reset_timer: bool,
    state: tauri::State<'_, crate::AppState>,
) -> Result<DiscordConnectionStatus, String> {
    Ok(state.discord.update_desktop(
        enabled,
        live_match_enabled,
        client_id,
        details,
        state_text,
        reset_timer,
    ))
}

#[tauri::command]
#[specta::specta]
pub fn get_discord_status(
    state: tauri::State<'_, crate::AppState>,
) -> Result<DiscordConnectionStatus, String> {
    Ok(state.discord.current_status())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn ipc_frame_roundtrip_and_logo_payload() {
        let req = ActivityRequest {
            client_id: DEFAULT_DISCORD_CLIENT_ID.to_string(),
            using_custom_client_id: false,
            details: "Analyzing Game".to_string(),
            state_text: Some("SilverMaxime - Hikaru".to_string()),
            start_timestamp_secs: 1_798_700_000,
            extra_button: Some(ActivityButton {
                label: "Watch Live Game".to_string(),
                url: "https://www.chess.com/game/live/123456".to_string(),
            }),
        };
        let payload = build_set_activity_payload(&req, true);
        assert_eq!(
            payload
                .pointer("/args/activity/assets/large_image")
                .and_then(|v| v.as_str()),
            Some(EN_CROISSANT_LOGO_URL)
        );
        assert_eq!(
            payload.pointer("/args/activity/name").and_then(|v| v.as_str()),
            Some("En Croissant Extended")
        );
        assert_eq!(
            payload
                .pointer("/args/activity/buttons/0/label")
                .and_then(|v| v.as_str()),
            Some("Watch Live Game")
        );
        assert_eq!(
            payload
                .pointer("/args/activity/buttons/1/label")
                .and_then(|v| v.as_str()),
            Some("Get En Croissant Extended")
        );

        let encoded = encode_ipc_frame(OP_FRAME, &payload).expect("encode frame");
        let mut cursor = Cursor::new(encoded);
        let (op, decoded) = decode_ipc_frame(&mut cursor).expect("decode frame");
        assert_eq!(op, OP_FRAME);
        assert_eq!(decoded, payload);
    }

    #[test]
    fn formats_chesscom_live_match_and_validates_watch_url() {
        let summary = format_live_match_summary(&BrowserLiveMatchPayload {
            active: true,
            match_key: Some("123".into()),
            site: Some("chess.com".into()),
            mode: Some("Rapid".into()),
            color: Some("White".into()),
            opponent: Some("Hikaru (2850)".into()),
            my_time: Some("08:42".into()),
            is_my_turn: Some(true),
            is_bot: Some(false),
            is_game_over: Some(false),
            game_result: None,
            watch_url: Some("https://www.chess.com/game/live/999888".into()),
            just_finished: Some(false),
        });
        assert_eq!(summary.details, "Playing Chess.com Rapid as White");
        assert_eq!(summary.state_text, "vs Hikaru (2850) · [08:42] Your turn");
        assert_eq!(
            summary.watch_url.as_deref(),
            Some("https://www.chess.com/game/live/999888")
        );

        // Rejects arbitrary external URLs from watch button
        let unsafe_url = format_live_match_summary(&BrowserLiveMatchPayload {
            active: true,
            match_key: None,
            site: Some("chess.com".into()),
            mode: Some("Blitz".into()),
            color: None,
            opponent: Some("Bot".into()),
            my_time: None,
            is_my_turn: None,
            is_bot: Some(true),
            is_game_over: Some(false),
            game_result: None,
            watch_url: Some("https://evil.example.com/phish".into()),
            just_finished: None,
        });
        assert_eq!(unsafe_url.watch_url, None);
    }
}

use std::io::{Read, Write};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// High-resolution official En Croissant 512x512 logo hosted on GitHub (proxied automatically by Discord).
pub const EN_CROISSANT_LOGO_URL: &str =
    "https://raw.githubusercontent.com/SilverSandDragon/en-croissant-extended/master/src-tauri/icons/icon.png";

/// Built-in zero-config Discord Application ID so Rich Presence works immediately out of the box.
/// Users can also supply their own "En Croissant" Discord Application ID in Settings.
pub const DEFAULT_DISCORD_CLIENT_ID: &str = "1547222429691019314";

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
const OP_PING: u32 = 3;
const OP_PONG: u32 = 4;
const MAX_FRAME_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DiscordConnectionStatus {
    pub enabled: bool,
    pub connected: bool,
    pub using_custom_client_id: bool,
    pub logo_url: String,
    pub last_error: Option<String>,
}

impl Default for DiscordConnectionStatus {
    fn default() -> Self {
        Self {
            enabled: true,
            connected: false,
            using_custom_client_id: false,
            logo_url: EN_CROISSANT_LOGO_URL.to_string(),
            last_error: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ActivityRequest {
    client_id: String,
    using_custom_client_id: bool,
    details: String,
    state_text: Option<String>,
    start_timestamp_secs: u64,
}

enum WorkerCommand {
    Update {
        enabled: bool,
        client_id: Option<String>,
        details: String,
        state_text: Option<String>,
        reset_timer: bool,
    },
    Shutdown,
}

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
    pub fn update(
        &self,
        enabled: bool,
        client_id: Option<String>,
        details: String,
        state_text: Option<String>,
        reset_timer: bool,
    ) -> DiscordConnectionStatus {
        let _ = self.tx.send(WorkerCommand::Update {
            enabled,
            client_id,
            details,
            state_text,
            reset_timer,
        });
        self.current_status()
    }

    pub fn current_status(&self) -> DiscordConnectionStatus {
        self.status
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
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
        // Discord requires Rich Presence strings to be at least 2 characters when present.
        chars.push(' ');
    }
    if chars.len() > 128 {
        chars.truncate(127);
        chars.push('…');
    }
    Some(chars.into_iter().collect())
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

pub const EN_CROISSANT_REPO_URL: &str =
    "https://github.com/SilverSandDragon/en-croissant-extended";

fn build_set_activity_payload(req: &ActivityRequest, include_extended_fields: bool) -> Value {
    let details = sanitize_discord_field(&req.details)
        .unwrap_or_else(|| "Analyzing Chess".to_string());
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
    activity.insert(
        "buttons".into(),
        json!([
            {
                "label": "Get En Croissant Extended",
                "url": EN_CROISSANT_REPO_URL
            }
        ]),
    );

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
        // Fallback to classic schema in case an older Discord client rejects extended fields.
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

fn update_shared_status(
    shared: &Arc<Mutex<DiscordConnectionStatus>>,
    enabled: bool,
    connected: bool,
    using_custom_client_id: bool,
    last_error: Option<String>,
) {
    if let Ok(mut guard) = shared.lock() {
        guard.enabled = enabled;
        guard.connected = connected;
        guard.using_custom_client_id = using_custom_client_id;
        guard.last_error = last_error;
    }
}

fn run_worker(rx: mpsc::Receiver<WorkerCommand>, shared_status: Arc<Mutex<DiscordConnectionStatus>>) {
    let mut active_conn: Option<ActiveIpcConnection> = None;
    let mut enabled_state = true;
    let mut current_start_secs = unix_now_secs();
    let mut last_request: Option<ActivityRequest> = None;

    loop {
        match rx.recv_timeout(Duration::from_secs(12)) {
            Ok(WorkerCommand::Update {
                enabled,
                client_id,
                details,
                state_text,
                reset_timer,
            }) => {
                enabled_state = enabled;
                let (resolved_id, using_custom) = normalize_client_id(client_id.as_deref());

                if !enabled_state {
                    close_connection(&mut active_conn);
                    last_request = None;
                    update_shared_status(&shared_status, false, false, using_custom, None);
                    continue;
                }

                if reset_timer || last_request.is_none() {
                    current_start_secs = unix_now_secs();
                }

                let req = ActivityRequest {
                    client_id: resolved_id.clone(),
                    using_custom_client_id: using_custom,
                    details,
                    state_text,
                    start_timestamp_secs: current_start_secs,
                };

                // Reconnect if client_id changed or not connected yet.
                if active_conn
                    .as_ref()
                    .map(|c| c.client_id != resolved_id)
                    .unwrap_or(false)
                {
                    close_connection(&mut active_conn);
                }

                if last_request.as_ref() == Some(&req) && active_conn.is_some() {
                    continue;
                }
                last_request = Some(req.clone());

                if active_conn.is_none() {
                    match connect_and_handshake(&resolved_id) {
                        Ok(conn) => {
                            active_conn = Some(conn);
                        }
                        Err(err) => {
                            update_shared_status(
                                &shared_status,
                                true,
                                false,
                                using_custom,
                                Some(err),
                            );
                            continue;
                        }
                    }
                }

                if let Some(conn) = active_conn.as_mut() {
                    match send_activity(conn, &req) {
                        Ok(()) => {
                            update_shared_status(&shared_status, true, true, using_custom, None);
                        }
                        Err(err) => {
                            log::debug!("Discord RPC activity send failed, reconnecting next tick: {err}");
                            active_conn = None;
                            update_shared_status(
                                &shared_status,
                                true,
                                false,
                                using_custom,
                                Some(err),
                            );
                        }
                    }
                }
            }
            Ok(WorkerCommand::Shutdown) => {
                close_connection(&mut active_conn);
                break;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // If enabled and we have a desired activity but Discord wasn't running earlier, retry automatically.
                if enabled_state && active_conn.is_none() {
                    if let Some(req) = last_request.clone() {
                        if let Ok(mut conn) = connect_and_handshake(&req.client_id) {
                            if send_activity(&mut conn, &req).is_ok() {
                                active_conn = Some(conn);
                                update_shared_status(
                                    &shared_status,
                                    true,
                                    true,
                                    req.using_custom_client_id,
                                    None,
                                );
                            }
                        }
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                close_connection(&mut active_conn);
                break;
            }
        }
    }
}

#[tauri::command]
#[specta::specta]
pub fn update_discord_presence(
    enabled: bool,
    client_id: Option<String>,
    details: String,
    state_text: Option<String>,
    reset_timer: bool,
    state: tauri::State<'_, crate::AppState>,
) -> Result<DiscordConnectionStatus, String> {
    Ok(state
        .discord
        .update(enabled, client_id, details, state_text, reset_timer))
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
        };
        let payload = build_set_activity_payload(&req, true);
        assert_eq!(
            payload.pointer("/args/activity/assets/large_image").and_then(|v| v.as_str()),
            Some(EN_CROISSANT_LOGO_URL)
        );
        assert_eq!(
            payload.pointer("/args/activity/name").and_then(|v| v.as_str()),
            Some("En Croissant Extended")
        );
        assert_eq!(
            payload.pointer("/args/activity/details").and_then(|v| v.as_str()),
            Some("Analyzing Game")
        );
        assert_eq!(
            payload.pointer("/args/activity/buttons/0/label").and_then(|v| v.as_str()),
            Some("Get En Croissant Extended")
        );
        assert_eq!(
            payload.pointer("/args/activity/buttons/0/url").and_then(|v| v.as_str()),
            Some(EN_CROISSANT_REPO_URL)
        );
        assert_eq!(
            payload.pointer("/args/activity/status_display_type").and_then(|v| v.as_i64()),
            Some(0)
        );

        let encoded = encode_ipc_frame(OP_FRAME, &payload).expect("encode frame");
        let mut cursor = Cursor::new(encoded);
        let (op, decoded) = decode_ipc_frame(&mut cursor).expect("decode frame");
        assert_eq!(op, OP_FRAME);
        assert_eq!(decoded, payload);
    }

    #[test]
    fn custom_client_id_uses_native_app_name_header() {
        let (id, is_custom) = normalize_client_id(Some("123456789012345678"));
        assert!(is_custom);
        assert_eq!(id, "123456789012345678");

        let req = ActivityRequest {
            client_id: id,
            using_custom_client_id: is_custom,
            details: "Analyzing Game".to_string(),
            state_text: Some("Sicilian Defense".to_string()),
            start_timestamp_secs: 1_798_700_000,
        };
        let payload = build_set_activity_payload(&req, true);
        assert_eq!(
            payload.pointer("/args/activity/details").and_then(|v| v.as_str()),
            Some("Analyzing Game")
        );
        assert_eq!(
            payload.pointer("/args/activity/status_display_type").and_then(|v| v.as_i64()),
            Some(0)
        );
    }
}

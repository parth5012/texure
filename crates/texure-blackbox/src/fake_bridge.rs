use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use texure_contract::error::{BridgeError, BridgeErrorEnvelope, ErrorCode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast;
use tokio_tungstenite::tungstenite::Message;

pub struct FakeBridgeConfig {
    pub scenario_name: String,
    pub root_dir: String,
    pub port: u16,
    pub token: String,
}

impl Default for FakeBridgeConfig {
    fn default() -> Self {
        Self {
            scenario_name: "static_screen".to_string(),
            root_dir: ".".to_string(),
            port: 0,
            token: "test-token".to_string(),
        }
    }
}

pub struct FakeBridgeState {
    pub rev: AtomicU64,
    pub has_mutated_stale: AtomicBool,
    pub device_locked: AtomicBool,
    pub active_owner: tokio::sync::Mutex<Option<String>>,
    pub ws_sender: broadcast::Sender<String>,
    pub scenario_name: String,
    pub root_dir: String,
    pub expected_token: String,
    pub recording: tokio::sync::Mutex<RecordingState>,
    pub tags: tokio::sync::Mutex<std::collections::HashMap<String, u64>>,
    pub network: tokio::sync::Mutex<FakeNetworkState>,
    pub app_state: tokio::sync::Mutex<FakeAppState>,
    pub logs: tokio::sync::Mutex<Vec<FakeLogEntry>>,
    pub simulated_notifications: tokio::sync::Mutex<std::collections::HashSet<u64>>,
    pub next_notification_id: AtomicU64,
    pub config_stress: tokio::sync::Mutex<FakeConfigStressState>,
    pub ui_tree_calls: AtomicU64,
    pub fail_deadline_check: AtomicBool,
    pub deadline_wait_started_at: tokio::sync::Mutex<Option<std::time::Instant>>,
}

#[derive(Clone, Debug, Default)]
pub struct FakeConfigStressState {
    pub font_scale: Option<f32>,
    pub dark_mode: Option<bool>,
    pub locale: Option<String>,
    pub orientation: Option<String>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct FakeLogEntry {
    pub timestamp: u64,
    pub pid: u32,
    pub tid: u32,
    pub level: String,
    pub tag: String,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct FakeAppState {
    pub prefs: std::collections::HashMap<String, std::collections::HashMap<String, Value>>,
    pub tables: std::collections::HashMap<String, Vec<Value>>,
    pub query_rows: std::collections::HashMap<String, Vec<Value>>,
    pub snapshots: std::collections::HashMap<String, FakeSnapshotArchive>,
}

#[derive(Clone, Debug)]
pub struct FakeSnapshotArchive {
    pub prefs: std::collections::HashMap<String, std::collections::HashMap<String, Value>>,
    pub tables: std::collections::HashMap<String, Vec<Value>>,
    pub query_rows: std::collections::HashMap<String, Vec<Value>>,
}

impl Default for FakeAppState {
    fn default() -> Self {
        let mut prefs = std::collections::HashMap::new();
        let mut default_entries = std::collections::HashMap::new();
        default_entries.insert("user_id".to_string(), json!("u123"));
        default_entries.insert("is_logged_in".to_string(), json!(true));
        default_entries.insert("login_count".to_string(), json!(5));
        prefs.insert("default".to_string(), default_entries);

        let mut tables = std::collections::HashMap::new();
        tables.insert(
            "app_db".to_string(),
            vec![json!({
                "name": "users",
                "columns": [
                    { "name": "id", "type": "INTEGER" },
                    { "name": "email", "type": "TEXT" }
                ]
            })],
        );

        let mut query_rows = std::collections::HashMap::new();
        query_rows.insert(
            "app_db".to_string(),
            vec![json!({ "id": 1, "email": "test@example.com" })],
        );

        Self {
            prefs,
            tables,
            query_rows,
            snapshots: std::collections::HashMap::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct FakeNetworkState {
    pub enabled: bool,
    pub mocks: Vec<FakeMockRule>,
    pub history: Vec<FakeCapturedRequest>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct FakeMockRule {
    pub id: String,
    pub method: String,
    pub url_pattern: String,
    pub status: u16,
    pub headers: std::collections::HashMap<String, String>,
    pub body: String,
    pub delay_ms: u64,
    pub times: Option<u32>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct FakeCapturedRequest {
    pub url: String,
    pub method: String,
    pub status: u16,
    pub request_body: Option<String>,
    pub latency_ms: u64,
    pub timestamp: u64,
}

/// In-memory workflow-recording session (ticket #24 L2 mock).
///
/// Mirrors the bridge contract: while `active`, mutating requests
/// (`/tap`, `/type`, `/keypress`, `/back`) append one synthetic action each
/// with a node reference and timestamp offset. The real bridge excludes
/// agent-injected events instead (human-only trace); this mock records
/// agent traffic so L2 can verify export/replay deterministically.
pub struct RecordingState {
    pub active: bool,
    pub started_at: Option<std::time::Instant>,
    pub next_seq: u64,
    pub actions: Vec<Value>,
}

pub struct FakeBridgeServer {
    pub addr: SocketAddr,
    _state: Arc<FakeBridgeState>,
    shutdown_tx: Option<tokio::sync::oneshot::Sender<()>>,
}

impl FakeBridgeServer {
    pub async fn start(
        config: FakeBridgeConfig,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        Self::start_with_bind(config, std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)).await
    }

    pub async fn start_with_bind(
        config: FakeBridgeConfig,
        bind_ip: std::net::IpAddr,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let listener = TcpListener::bind(SocketAddr::new(bind_ip, config.port)).await?;
        let addr = listener.local_addr()?;
        let (ws_sender, _) = broadcast::channel(32);

        let initial_rev = if config.scenario_name == "token_budget" {
            100
        } else {
            42
        };

        let state = Arc::new(FakeBridgeState {
            rev: AtomicU64::new(initial_rev),
            has_mutated_stale: AtomicBool::new(false),
            device_locked: AtomicBool::new(false),
            active_owner: tokio::sync::Mutex::new(None),
            ws_sender,
            scenario_name: config.scenario_name,
            root_dir: config.root_dir,
            expected_token: config.token,
            recording: tokio::sync::Mutex::new(RecordingState {
                active: false,
                started_at: None,
                next_seq: 0,
                actions: Vec::new(),
            }),
            tags: tokio::sync::Mutex::new(std::collections::HashMap::new()),
            network: tokio::sync::Mutex::new(FakeNetworkState {
                enabled: true,
                mocks: Vec::new(),
                history: Vec::new(),
            }),
            app_state: tokio::sync::Mutex::new(FakeAppState::default()),
            logs: tokio::sync::Mutex::new(vec![
                FakeLogEntry {
                    timestamp: 1000,
                    pid: 100,
                    tid: 101,
                    level: "INFO".to_string(),
                    tag: "AppInit".to_string(),
                    message: "Application launched".to_string(),
                },
                FakeLogEntry {
                    timestamp: 2000,
                    pid: 100,
                    tid: 101,
                    level: "WARN".to_string(),
                    tag: "Network".to_string(),
                    message: "High latency detected".to_string(),
                },
                FakeLogEntry {
                    timestamp: 3000,
                    pid: 100,
                    tid: 101,
                    level: "ERROR".to_string(),
                    tag: "CrashReporter".to_string(),
                    message: "NullPointerException in user profile".to_string(),
                },
            ]),
            simulated_notifications: tokio::sync::Mutex::new(std::collections::HashSet::new()),
            next_notification_id: AtomicU64::new(1),
            config_stress: tokio::sync::Mutex::new(FakeConfigStressState::default()),
            ui_tree_calls: AtomicU64::new(0),
            fail_deadline_check: AtomicBool::new(false),
            deadline_wait_started_at: tokio::sync::Mutex::new(None),
        });

        let (shutdown_tx, mut shutdown_rx) = tokio::sync::oneshot::channel::<()>();

        let state_clone = Arc::clone(&state);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    accept_res = listener.accept() => {
                        match accept_res {
                            Ok((stream, client_addr)) => {
                                let st = Arc::clone(&state_clone);
                                tokio::spawn(async move {
                                    handle_connection(stream, client_addr, st).await;
                                });
                            }
                            Err(_) => break,
                        }
                    }
                    _ = &mut shutdown_rx => {
                        break;
                    }
                }
            }
        });

        Ok(Self {
            addr,
            _state: state,
            shutdown_tx: Some(shutdown_tx),
        })
    }

    pub fn stop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

impl Drop for FakeBridgeServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Drain the peeked WS upgrade request (plus any trailing buffered bytes up to
/// 64 KiB), write a JSON HTTP error response, and gracefully shut down the TCP
/// write half so Windows clients read EOF instead of RST.
async fn write_ws_upgrade_error(
    stream: &mut TcpStream,
    peeked_len: usize,
    status: &str,
    err: &Value,
) {
    let mut drain = vec![0u8; peeked_len];
    let _ = tokio::time::timeout(
        std::time::Duration::from_millis(200),
        stream.read_exact(&mut drain),
    )
    .await;

    let mut extra = [0u8; 4096];
    let mut extra_drained = 0usize;
    while extra_drained < 64 * 1024 {
        match tokio::time::timeout(
            std::time::Duration::from_millis(10),
            stream.read(&mut extra),
        )
        .await
        {
            Ok(Ok(0)) | Err(_) => break,
            Ok(Ok(n)) => extra_drained += n,
            Ok(Err(_)) => break,
        }
    }

    let body = serde_json::to_vec(err).expect("serialize WS error response");
    let resp = format!(
        "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
        body.len(),
        String::from_utf8_lossy(&body)
    );
    let _ = stream.write_all(resp.as_bytes()).await;
    let _ = stream.flush().await;
    let _ = stream.shutdown().await;
}

async fn handle_connection(
    mut stream: TcpStream,
    client_addr: SocketAddr,
    state: Arc<FakeBridgeState>,
) {
    let mut buf = vec![0u8; 8192];
    let n = match stream.peek(&mut buf).await {
        Ok(n) if n > 0 => n,
        _ => return,
    };

    let req_str = String::from_utf8_lossy(&buf[..n]);

    // Check if this is a WebSocket upgrade request
    if req_str.contains("Upgrade: websocket") || req_str.contains("upgrade: websocket") {
        let expected_auth = format!("Bearer {}", state.expected_token);
        let has_valid_auth = req_str.lines().any(|l| {
            let l_trimmed = l.trim();
            if l_trimmed.to_lowercase().starts_with("authorization:") {
                let val = l_trimmed["authorization:".len()..].trim();
                val == expected_auth
            } else {
                false
            }
        });

        if matches!(
            state.scenario_name.as_str(),
            "wait_for_timeout_clamp" | "wait_for_transient_retry" | "wait_for_ws_fallback_tree"
        ) {
            let err = json!({
                "error": {
                    "code": "BRIDGE_STOPPED",
                    "message": "WebSocket intentionally unavailable for HTTP polling fallback test"
                }
            });
            write_ws_upgrade_error(&mut stream, n, "503 Service Unavailable", &err).await;
            return;
        }

        if !has_valid_auth || state.scenario_name == "auth_reject" {
            let err = json!({
                "error": {
                    "code": "AUTH_FAILED",
                    "message": "Authorization header missing or invalid on WebSocket upgrade",
                    "hint": "re-paste fresh token from overlay"
                }
            });
            write_ws_upgrade_error(&mut stream, n, "401 Unauthorized", &err).await;
            return;
        }

        let first_line = req_str.lines().next().unwrap_or("");
        let mut req_parts = first_line.split_whitespace();
        let req_method = req_parts.next().unwrap_or("");
        let req_path = req_parts
            .next()
            .unwrap_or("")
            .split('?')
            .next()
            .unwrap_or("");
        match (req_method, req_path) {
            ("GET", "/ws") => {}
            _ => {
                let err = json!({
                    "error": {
                        "code": "NOT_FOUND",
                        "message": format!("Route not found: {req_method} {req_path}")
                    }
                });
                write_ws_upgrade_error(&mut stream, n, "404 Not Found", &err).await;
                return;
            }
        }

        if let Ok(mut ws_stream) = tokio_tungstenite::accept_async(stream).await {
            let mut ws_rx = state.ws_sender.subscribe();
            loop {
                tokio::select! {
                    msg_res = ws_rx.recv() => {
                        match msg_res {
                            Ok(msg) => {
                                if ws_stream.send(Message::Text(msg)).await.is_err() {
                                    break;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    client_msg = ws_stream.next() => {
                        match client_msg {
                            Some(Ok(Message::Close(_))) | None => break,
                            _ => {}
                        }
                    }
                }
            }
        }
        return;
    }

    // Standard HTTP request handling
    let mut read_buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut header_end = None;

    while header_end.is_none() {
        if read_buf.len() > 64 * 1024 {
            // Header too large
            return;
        }
        match stream.read(&mut chunk).await {
            Ok(0) => break,
            Ok(bytes_read) => {
                read_buf.extend_from_slice(&chunk[..bytes_read]);
                if let Some(pos) = find_header_end(&read_buf) {
                    header_end = Some(pos);
                }
            }
            Err(_) => return,
        }
    }

    let header_pos = match header_end {
        Some(p) => p,
        None => return,
    };

    let header_str = String::from_utf8_lossy(&read_buf[..header_pos]);
    let body_bytes = read_buf[header_pos..].to_vec();

    let mut lines = header_str.lines();
    let request_line = match lines.next() {
        Some(l) => l,
        None => return,
    };

    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return;
    }
    let method = parts[0];
    let full_path = parts[1];

    let mut headers = std::collections::HashMap::new();
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_lowercase(), v.trim().to_string());
        }
    }

    let mut content_length = 0;
    if let Some(cl) = headers.get("content-length") {
        content_length = cl.parse::<usize>().unwrap_or(0);
    }
    // Cap content length to 16MB to avoid unbounded allocation
    if content_length > 16 * 1024 * 1024 {
        return;
    }

    let mut final_body = body_bytes;
    while final_body.len() < content_length {
        let mut extra = vec![0u8; content_length - final_body.len()];
        match stream.read(&mut extra).await {
            Ok(0) => break,
            Ok(r) => final_body.extend_from_slice(&extra[..r]),
            Err(_) => break,
        }
    }

    let (path, query_str) = match full_path.split_once('?') {
        Some((p, q)) => (p, q),
        None => (full_path, ""),
    };

    let auth_header = headers.get("authorization").cloned().unwrap_or_default();
    // Map 43 parity with BridgeServer: headerless clients are identified per
    // connection (address + source port), never as one shared 127.0.0.1 owner.
    let client_ip = headers
        .get("x-texure-client-id")
        .filter(|id| !id.trim().is_empty())
        .or_else(|| headers.get("remote-addr"))
        .cloned()
        .unwrap_or_else(|| client_addr.to_string());

    // Map 43 parity: passive inspector observation is lock-free (never
    // acquires, never 409) exactly like BridgeServer.isInspectorObserverRead:
    // GET /ui-tree or GET /screenshot with X-Texure-Observer: inspect only.
    let is_observer = method == "GET"
        && (path == "/ui-tree" || path == "/screenshot")
        && headers
            .get("x-texure-observer")
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("inspect"));
    let identity = RequestIdentity {
        auth_header: &auth_header,
        client_ip: &client_ip,
        is_observer,
    };
    let (status, resp_headers, resp_body) =
        route_request(method, path, query_str, identity, &final_body, &state).await;

    // Map 43 parity with BridgeServer: a headerless owner is released when
    // its request ends (identified clients keep the session lock).
    let identified = headers
        .get("x-texure-client-id")
        .is_some_and(|v| !v.trim().is_empty());
    let is_health_req = method == "GET" && path == "/health";
    if !identified && !is_observer && !is_health_req {
        let mut owner = state.active_owner.lock().await;
        if owner.as_deref() == Some(client_ip.as_str()) {
            *owner = None;
        }
    }

    let mut response = format!(
        "HTTP/1.1 {}\r\nConnection: close\r\nContent-Length: {}\r\n",
        status,
        resp_body.len()
    );
    for (k, v) in resp_headers {
        response.push_str(&format!("{k}: {v}\r\n"));
    }
    response.push_str("\r\n");

    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.write_all(&resp_body).await;
    let _ = stream.flush().await;
}

fn find_header_end(data: &[u8]) -> Option<usize> {
    for i in 0..data.len().saturating_sub(3) {
        if &data[i..i + 4] == b"\r\n\r\n" {
            return Some(i + 4);
        }
    }
    None
}

async fn capture_recording_action(
    state: &Arc<FakeBridgeState>,
    action: &str,
    node_index: Option<u64>,
    text: Option<&str>,
    key: Option<&str>,
    synthetic: bool,
) {
    if synthetic
        && matches!(
            state.scenario_name.as_str(),
            "recording_race" | "recording_synthetic_key"
        )
    {
        return;
    }
    let mut rec = state.recording.lock().await;
    if !rec.active {
        return;
    }
    let t = rec
        .started_at
        .map(|s| s.elapsed().as_millis() as u64)
        .unwrap_or(0);
    let rev = state.rev.load(Ordering::SeqCst);
    let node = node_index.map(|idx| {
        json!({
            "index": idx,
            "id": null,
            "text": null,
            "cd": null,
            "cls": "synthetic",
            "rev": rev
        })
    });

    let mut entry = json!({
        "seq": rec.next_seq,
        "t": t,
        "action": action,
        "node": node,
    });
    rec.next_seq += 1;
    if let Some(e) = entry.as_object_mut() {
        if let Some(v) = text {
            e.insert("value".to_string(), json!(v));
        }
        if let Some(k) = key {
            e.insert("key".to_string(), json!(k));
        }
    }
    rec.actions.push(entry);
}

/// Inject deterministic semantic hashes into FakeBridge `/ui-tree` nodes
/// (map #36, #29). FNV-1a 64 over ancestor path/id/text/cls (hex, 16 chars).
fn inject_hashes(nodes: &mut Value, ancestor: &[String]) {
    if let Some(arr) = nodes.as_array_mut() {
        for node in arr.iter_mut() {
            if let Some(obj) = node.as_object_mut() {
                let id = obj
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let text = obj
                    .get("text")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let cls = obj
                    .get("cls")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let path = ancestor.to_vec();
                // children: path includes this node's segment
                let seg = if id.is_empty() {
                    cls.clone()
                } else {
                    id.clone()
                };
                let hash = fnv1a_64_hex(&path, &id, &text, &cls);
                obj.insert("hash".to_string(), json!(hash));
                if let Some(children) = obj.get_mut("children") {
                    let mut child_path = path.clone();
                    child_path.push(seg);
                    inject_hashes(children, &child_path);
                }
            }
        }
    }
}

fn inject_clipped(value: &mut Value, clipped: bool) {
    match value {
        Value::Array(arr) => {
            for item in arr {
                inject_clipped(item, clipped);
            }
        }
        Value::Object(map) => {
            let is_edit_text = map
                .get("cls")
                .and_then(|c| c.as_str())
                .is_some_and(|c| c.contains("EditText"));
            if !is_edit_text {
                if let Some(text) = map.get("text").and_then(|t| t.as_str()) {
                    if !text.is_empty() {
                        map.insert("clipped".to_string(), json!(clipped));
                    }
                }
            }
            if let Some(children) = map.get_mut("children") {
                inject_clipped(children, clipped);
            }
        }
        _ => {}
    }
}

fn tree_fixture_file(scenario_name: &str) -> &'static str {
    match scenario_name {
        "token_budget" => "contract/fixtures/deep_gauntlet_tree.json",
        "node_checks" => "contract/fixtures/node_checks_tree.json",
        _ => "contract/fixtures/ui_tree.json",
    }
}

fn contract_error_response(
    http_status: &'static str,
    code: ErrorCode,
    custom_msg: Option<&str>,
) -> (&'static str, Vec<(&'static str, String)>, Vec<u8>) {
    let msg = custom_msg.unwrap_or_else(|| code.default_message());
    let envelope = BridgeErrorEnvelope::from_error(BridgeError::new(code, msg));
    (
        http_status,
        vec![("Content-Type", "application/json".to_string())],
        serde_json::to_vec(&envelope).unwrap(),
    )
}

fn find_node_by_id<'a>(nodes: &'a [Value], target_id: &str) -> Option<&'a Value> {
    for node in nodes {
        if node.get("id").and_then(|v| v.as_str()) == Some(target_id) {
            return Some(node);
        }
        if let Some(children) = node.get("children").and_then(|c| c.as_array()) {
            if let Some(found) = find_node_by_id(children, target_id) {
                return Some(found);
            }
        }
    }
    None
}

fn is_invalid_sql(sql: &str, scenario_name: &str) -> bool {
    let trimmed = sql.trim();
    if trimmed.is_empty() {
        return true;
    }
    let upper = trimmed.to_ascii_uppercase();
    upper == "CREATE INVALID"
        || (scenario_name == "state_errors"
            && (upper.contains("INVALID SYNTAX") || upper.starts_with("INVALID ")))
}

fn load_fixture_nodes(path: &Path) -> Vec<Value> {
    if path.exists() {
        if let Ok(content) = fs::read_to_string(path) {
            if let Ok(v) = serde_json::from_str::<Value>(&content) {
                if let Some(nodes) = v.get("nodes").and_then(|n| n.as_array()) {
                    return nodes.clone();
                }
            }
        }
    }
    vec![]
}

fn node_hash(node: &Value) -> String {
    let id = node.get("id").and_then(|v| v.as_str()).unwrap_or("");
    let text = node.get("text").and_then(|v| v.as_str()).unwrap_or("");
    let cls = node.get("cls").and_then(|v| v.as_str()).unwrap_or("");
    // ancestor path empty at root for FakeBridge
    fnv1a_64_hex(&[], id, text, cls)
}

fn fnv1a_64_hex(ancestor: &[String], id: &str, text: &str, cls: &str) -> String {
    let mut input = String::new();
    input.push_str(&ancestor.join("/"));
    input.push('\n');
    input.push_str(id);
    input.push('\n');
    input.push_str(text.trim().chars().take(1024).collect::<String>().as_str());
    input.push('\n');
    input.push_str(cls);
    let mut h: u64 = 0xcbf29ce484222325;
    let prime: u64 = 0x100000001b3;
    for b in input.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(prime);
    }
    format!("{:016x}", h)
}

struct RequestIdentity<'a> {
    auth_header: &'a str,
    client_ip: &'a str,
    is_observer: bool,
}

async fn route_request(
    method: &str,
    path: &str,
    query_str: &str,
    identity: RequestIdentity<'_>,
    body: &[u8],
    state: &Arc<FakeBridgeState>,
) -> (&'static str, Vec<(&'static str, String)>, Vec<u8>) {
    let RequestIdentity {
        auth_header,
        client_ip,
        is_observer,
    } = identity;
    // 0. Device offline check
    if state.scenario_name == "device_offline" {
        return contract_error_response("503 Service Unavailable", ErrorCode::Offline, None);
    }

    // 1. Auth check
    let expected_auth = format!("Bearer {}", state.expected_token);
    let is_auth_reject = state.scenario_name == "auth_reject"
        || auth_header.is_empty()
        || auth_header != expected_auth;

    if is_auth_reject && state.scenario_name == "auth_reject" {
        return contract_error_response(
            "401 Unauthorized",
            ErrorCode::AuthFailed,
            Some("token mismatch (stale token after rotation)"),
        );
    }

    if auth_header != expected_auth && state.scenario_name != "auth_reject" {
        return contract_error_response(
            "401 Unauthorized",
            ErrorCode::AuthFailed,
            Some("Authorization header missing or invalid"),
        );
    }

    // LAN-permission refusal precedes single-flight ownership (mirroring
    // BridgeServer.kt): an authenticated client gets LAN_PERMISSION_DENIED
    // even when another client currently owns the lock.
    if state.scenario_name == "lan_permission_denied" {
        return contract_error_response("403 Forbidden", ErrorCode::LanPermissionDenied, None);
    }

    // 2. Single-flight lock check (GET /health is control-plane and exempt)
    let is_health = method == "GET" && path == "/health";
    if state.scenario_name == "busy_second_client" && !is_health {
        let err = json!({
            "error": {
                "code": "BUSY",
                "message": "second client during single-flight",
                "hint": "wait for owner release / ask owner",
                "owner": "client-1"
            }
        });
        return (
            "409 Conflict",
            vec![("Content-Type", "application/json".to_string())],
            serde_json::to_vec(&err).unwrap(),
        );
    }

    if !is_observer && !is_health {
        let mut owner_guard = state.active_owner.lock().await;
        if let Some(ref owner) = *owner_guard {
            if owner != client_ip && state.scenario_name != "lock_release" {
                let err = json!({
                    "error": {
                        "code": "BUSY",
                        "message": "second client during single-flight",
                        "hint": "wait for owner release / ask owner",
                        "owner": owner.clone()
                    }
                });
                return (
                    "409 Conflict",
                    vec![("Content-Type", "application/json".to_string())],
                    serde_json::to_vec(&err).unwrap(),
                );
            }
        } else {
            *owner_guard = Some(client_ip.to_string());
        }
    }

    match (method, path) {
        ("GET", "/health") => {
            let body = json!({
                "ok": true,
                "rev": state.rev.load(Ordering::SeqCst),
            });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&body).unwrap(),
            )
        }
        ("GET", "/ui-tree") => {
            if state.device_locked.load(Ordering::SeqCst) {
                return contract_error_response("400 Bad Request", ErrorCode::DeviceLocked, None);
            }
            let call_n = state.ui_tree_calls.fetch_add(1, Ordering::SeqCst) + 1;
            if state.scenario_name == "wait_for_transient_retry" {
                if call_n == 2 {
                    return contract_error_response("409 Conflict", ErrorCode::Busy, None);
                }
                let (rev, nodes) = if call_n == 1 {
                    (
                        42,
                        json!([{
                            "id": "spinner",
                            "text": "Loading...",
                            "cls": "android.widget.ProgressBar",
                            "bounds": [0, 0, 100, 40],
                            "clickable": false,
                            "editable": false
                        }]),
                    )
                } else {
                    (
                        43,
                        json!([{
                            "id": "txt_ready",
                            "text": "ReadyNow",
                            "cls": "android.widget.TextView",
                            "bounds": [0, 0, 100, 40],
                            "clickable": false,
                            "editable": false
                        }]),
                    )
                };
                state.rev.store(rev, Ordering::SeqCst);
                let body = json!({
                    "rev": rev,
                    "window": "com.velavoice/.MainActivity",
                    "nodes": nodes
                });
                return (
                    "200 OK",
                    vec![("Content-Type", "application/json".to_string())],
                    serde_json::to_vec(&body).unwrap(),
                );
            }
            if state.scenario_name == "wait_for_timeout_clamp" {
                let rev = if call_n >= 3 { 43 } else { 42 };
                state.rev.store(rev, Ordering::SeqCst);
            }
            if state.scenario_name == "wait_for_ws_fallback_tree" {
                if state.fail_deadline_check.load(Ordering::SeqCst) {
                    let mut started = state.deadline_wait_started_at.lock().await;
                    let start = *started.get_or_insert_with(std::time::Instant::now);
                    if start.elapsed() >= std::time::Duration::from_millis(1000) {
                        return contract_error_response(
                            "401 Unauthorized",
                            ErrorCode::AuthFailed,
                            None,
                        );
                    }
                } else {
                    let rev = if call_n >= 3 { 45 } else { 42 };
                    state.rev.store(rev, Ordering::SeqCst);
                }
            }
            let subtree_id = query_str
                .split('&')
                .find_map(|p| p.strip_prefix("subtree="))
                .filter(|s| !s.is_empty())
                .map(decode_query_value);

            let fixture_file = tree_fixture_file(&state.scenario_name);

            let fixture_path = Path::new(&state.root_dir).join(fixture_file);
            let mut tree_json: Value = if fixture_path.exists() {
                serde_json::from_str(&fs::read_to_string(&fixture_path).unwrap_or_default())
                    .unwrap_or_else(|_| json!({"rev": 42, "window": "com.velavoice/.MainActivity", "nodes": []}))
            } else {
                json!({
                    "rev": 42,
                    "window": "com.velavoice/.MainActivity",
                    "nodes": [
                        {
                            "id": "btn_send",
                            "text": "Send",
                            "cls": "android.widget.Button",
                            "bounds": [12, 340, 108, 56],
                            "clickable": true,
                            "editable": false
                        }
                    ]
                })
            };

            let current_rev = state.rev.load(Ordering::SeqCst);
            if let Some(obj) = tree_json.as_object_mut() {
                obj.insert("rev".to_string(), json!(current_rev));
                // Apply runtime tags (map #36, #31): tagged nodes surface the tag as id.
                let tags: std::collections::HashMap<String, u64> = state.tags.lock().await.clone();
                if let Some(nodes) = obj.get_mut("nodes").and_then(|n| n.as_array_mut()) {
                    for (tag, idx) in &tags {
                        if let Some(node) = nodes.get_mut(*idx as usize) {
                            if let Some(o) = node.as_object_mut() {
                                o.insert("id".to_string(), json!(tag));
                            }
                        }
                    }
                }
                // Inject semantic hashes after tagging so tagged nodes' hashes rotate.
                if let Some(nodes) = obj.get_mut("nodes") {
                    inject_hashes(nodes, &[]);
                }
                let config_stress = state.config_stress.lock().await;
                let is_clipped = config_stress.font_scale.map(|s| s > 1.2).unwrap_or(false);
                if let Some(nodes) = obj.get_mut("nodes") {
                    inject_clipped(nodes, is_clipped);
                }

                if let Some(ref sub_id) = subtree_id {
                    let matched = obj
                        .get("nodes")
                        .and_then(|n| n.as_array())
                        .and_then(|nodes| find_node_by_id(nodes, sub_id))
                        .cloned();
                    match matched {
                        Some(node) => {
                            obj.insert("nodes".to_string(), json!([node]));
                        }
                        None => {
                            return contract_error_response(
                                "400 Bad Request",
                                ErrorCode::NodeNotFound,
                                None,
                            );
                        }
                    }
                }
            }

            // In stale_screen scenario, after returning the tree once, simulate a background mutation
            if state.scenario_name == "stale_screen"
                && !state.has_mutated_stale.swap(true, Ordering::SeqCst)
            {
                state.rev.fetch_add(1, Ordering::SeqCst);
            }

            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&tree_json).unwrap(),
            )
        }
        ("POST", "/tap") => {
            if state.scenario_name == "capture_failed" {
                return contract_error_response(
                    "400 Bad Request",
                    ErrorCode::AppNotForeground,
                    None,
                );
            }

            if state.scenario_name == "wait_for_ws_fallback_tree" {
                state.fail_deadline_check.store(true, Ordering::SeqCst);
                *state.deadline_wait_started_at.lock().await = None;
            }

            let body_json: Value = serde_json::from_slice(body).unwrap_or(json!({}));
            let req_node = body_json.get("node").and_then(|v| v.as_u64()).unwrap_or(0);
            let req_hash = body_json
                .get("hash")
                .and_then(|v| v.as_str())
                .map(String::from);

            let fixture_file = tree_fixture_file(&state.scenario_name);
            let fixture_path = Path::new(&state.root_dir).join(fixture_file);
            let nodes = load_fixture_nodes(&fixture_path);

            // Hash targeting (map #36, #29): validate/resolve by hash when present.
            let mut target_idx = req_node as usize;
            if let Some(hash) = &req_hash {
                let mut resolved: Option<usize> = None;
                if (req_node as usize) < nodes.len()
                    && node_hash(&nodes[req_node as usize]) == *hash
                {
                    resolved = Some(req_node as usize);
                } else {
                    for (i, n) in nodes.iter().enumerate() {
                        if node_hash(n) == *hash {
                            resolved = Some(i);
                            break;
                        }
                    }
                }
                match resolved {
                    Some(idx) => target_idx = idx,
                    None => {
                        let err = json!({
                            "error": {
                                "code": "NODE_OUTDATED",
                                "message": "tree refreshed since reference; re-run /ui-tree",
                                "hint": "re-run device_tree, re-target"
                            }
                        });
                        return (
                            "400 Bad Request",
                            vec![("Content-Type", "application/json".to_string())],
                            serde_json::to_vec(&err).unwrap(),
                        );
                    }
                }
            } else if req_node == 99999 || state.scenario_name == "stale_screen" {
                let err = json!({
                    "error": {
                        "code": "NODE_OUTDATED",
                        "message": "tree refreshed since reference; re-run /ui-tree",
                        "hint": "re-run device_tree, re-target"
                    }
                });
                return (
                    "400 Bad Request",
                    vec![("Content-Type", "application/json".to_string())],
                    serde_json::to_vec(&err).unwrap(),
                );
            }

            if state.scenario_name == "node_checks"
                && nodes
                    .get(target_idx)
                    .and_then(|n| n.get("clickable"))
                    .and_then(|v| v.as_bool())
                    == Some(false)
            {
                return contract_error_response(
                    "400 Bad Request",
                    ErrorCode::NodeNotClickable,
                    None,
                );
            }

            let new_rev = state.rev.fetch_add(1, Ordering::SeqCst) + 1;
            let event = json!({
                "type": "tree_changed",
                "rev": new_rev
            });
            let _ = state.ws_sender.send(event.to_string());

            capture_recording_action(state, "tap", Some(req_node), None, None, true).await;

            let resp = json!({ "ok": true });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("POST", "/type") => {
            if state.scenario_name == "capture_failed" {
                return contract_error_response("400 Bad Request", ErrorCode::ScreenOff, None);
            }

            let body_json: Value = serde_json::from_slice(body).unwrap_or(json!({}));
            let req_node = body_json.get("node").and_then(|v| v.as_u64()).unwrap_or(0);
            let req_text = body_json
                .get("text")
                .and_then(|v| v.as_str())
                .map(String::from);
            let req_hash = body_json
                .get("hash")
                .and_then(|v| v.as_str())
                .map(String::from);

            let fixture_file = tree_fixture_file(&state.scenario_name);
            let fixture_path = Path::new(&state.root_dir).join(fixture_file);
            let nodes = load_fixture_nodes(&fixture_path);

            let mut target_idx = req_node as usize;
            if let Some(hash) = &req_hash {
                let mut resolved: Option<usize> = None;
                if (req_node as usize) < nodes.len()
                    && node_hash(&nodes[req_node as usize]) == *hash
                {
                    resolved = Some(req_node as usize);
                } else {
                    for (i, n) in nodes.iter().enumerate() {
                        if node_hash(n) == *hash {
                            resolved = Some(i);
                            break;
                        }
                    }
                }
                match resolved {
                    Some(idx) => target_idx = idx,
                    None => {
                        let err = json!({
                            "error": {
                                "code": "NODE_OUTDATED",
                                "message": "tree refreshed since reference; re-run /ui-tree",
                                "hint": "re-run device_tree, re-target"
                            }
                        });
                        return (
                            "400 Bad Request",
                            vec![("Content-Type", "application/json".to_string())],
                            serde_json::to_vec(&err).unwrap(),
                        );
                    }
                }
            } else if state.scenario_name == "stale_screen" {
                let err = json!({
                    "error": {
                        "code": "NODE_OUTDATED",
                        "message": "tree refreshed since reference; re-run /ui-tree",
                        "hint": "re-run device_tree, re-target"
                    }
                });
                return (
                    "400 Bad Request",
                    vec![("Content-Type", "application/json".to_string())],
                    serde_json::to_vec(&err).unwrap(),
                );
            }

            if state.scenario_name == "node_checks"
                && nodes
                    .get(target_idx)
                    .and_then(|n| n.get("editable"))
                    .and_then(|v| v.as_bool())
                    == Some(false)
            {
                return contract_error_response(
                    "400 Bad Request",
                    ErrorCode::NodeNotEditable,
                    None,
                );
            }

            let new_rev = state.rev.fetch_add(1, Ordering::SeqCst) + 1;
            let event = json!({
                "type": "tree_changed",
                "rev": new_rev
            });
            let _ = state.ws_sender.send(event.to_string());

            capture_recording_action(
                state,
                "type",
                Some(req_node),
                req_text.as_deref(),
                None,
                true,
            )
            .await;

            let resp = json!({ "ok": true });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("POST", "/keypress") => {
            if state.scenario_name == "capture_failed" {
                state.device_locked.store(true, Ordering::SeqCst);
                return contract_error_response("400 Bad Request", ErrorCode::DeviceLocked, None);
            }

            let body_json: Value = serde_json::from_slice(body).unwrap_or(json!({}));
            let key = body_json
                .get("key")
                .and_then(|v| v.as_str())
                .unwrap_or("ENTER");

            if matches!(
                state.scenario_name.as_str(),
                "slow_main_back" | "node_checks"
            ) && key == "BACK"
            {
                return contract_error_response(
                    "400 Bad Request",
                    ErrorCode::InjectFailed,
                    Some("both injection methods failed"),
                );
            }

            capture_recording_action(
                state,
                "keypress",
                body_json.get("node").and_then(|v| v.as_u64()),
                None,
                Some(key),
                true,
            )
            .await;
            let resp = json!({ "ok": true });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("POST", "/back") => {
            if state.scenario_name == "slow_main_back" {
                return contract_error_response(
                    "400 Bad Request",
                    ErrorCode::InjectFailed,
                    Some("both injection methods failed"),
                );
            }

            capture_recording_action(state, "keypress", None, None, Some("BACK"), true).await;
            let resp = json!({ "ok": true });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("POST", "/recording/start") => {
            let mut rec = state.recording.lock().await;
            if !rec.active {
                rec.active = true;
                rec.started_at = Some(std::time::Instant::now());
                rec.actions.clear();
                rec.next_seq = 0;
            }
            let resp = json!({ "ok": true, "recording": true });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("POST", "/recording/stop") => {
            let mut rec = state.recording.lock().await;
            if !rec.active {
                return contract_error_response(
                    "400 Bad Request",
                    ErrorCode::RecordingIdle,
                    Some("no active recording session"),
                );
            }
            rec.active = false;
            let count = rec.actions.len();
            let resp = json!({ "ok": true, "recording": false, "count": count });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("GET", "/recording/export") => {
            let rec = state.recording.lock().await;
            let resp = json!({
                "recording": rec.active,
                "count": rec.actions.len(),
                "actions": rec.actions.clone(),
            });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("DELETE", "/recording") => {
            let mut rec = state.recording.lock().await;
            rec.actions.clear();
            rec.next_seq = 0;
            let resp = json!({ "ok": true, "count": 0 });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("POST", "/tag") => {
            let body_json: Value = serde_json::from_slice(body).unwrap_or(json!({}));
            let target = body_json.get("target").cloned().unwrap_or(json!({}));
            let target_index = target.get("index").and_then(|v| v.as_u64()).unwrap_or(0);
            let target_rev = target.get("rev").and_then(|v| v.as_u64()).unwrap_or(0);
            let tag = body_json
                .get("tag")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();

            if tag.trim().is_empty() || tag.len() > 256 {
                let err = json!({
                    "error": {
                        "code": "BAD_REQUEST",
                        "message": "Invalid tag: must not be blank or exceed 256 characters",
                        "hint": "provide a non-blank tag of at most 256 characters"
                    }
                });
                return (
                    "400 Bad Request",
                    vec![("Content-Type", "application/json".to_string())],
                    serde_json::to_vec(&err).unwrap(),
                );
            }

            let current_rev = state.rev.load(Ordering::SeqCst);
            if target_rev != current_rev {
                let err = json!({
                    "error": {
                        "code": "NODE_OUTDATED",
                        "message": "tree refreshed since reference; re-run /ui-tree",
                        "hint": "re-run device_tree, re-target"
                    }
                });
                return (
                    "400 Bad Request",
                    vec![("Content-Type", "application/json".to_string())],
                    serde_json::to_vec(&err).unwrap(),
                );
            }

            // Validate index bounds against fixture
            let fixture_file = tree_fixture_file(&state.scenario_name);
            let fixture_path = Path::new(&state.root_dir).join(fixture_file);
            let nodes = load_fixture_nodes(&fixture_path);
            if target_index as usize >= nodes.len() {
                let err = json!({
                    "error": {
                        "code": "NODE_OUTDATED",
                        "message": "tree refreshed since reference; re-run /ui-tree",
                        "hint": "re-run device_tree, re-target"
                    }
                });
                return (
                    "400 Bad Request",
                    vec![("Content-Type", "application/json".to_string())],
                    serde_json::to_vec(&err).unwrap(),
                );
            }

            // Mutate in-memory tag registry (survives refreshes) by storing on state.
            // Tag the node: store mapping tag -> index in a registry; the /ui-tree
            // response will reflect the tag as the node's id on next fetch.
            {
                let mut tags = state.tags.lock().await;
                tags.insert(tag.clone(), target_index);
            }

            let new_rev = state.rev.fetch_add(1, Ordering::SeqCst) + 1;
            let event = json!({
                "type": "tree_changed",
                "rev": new_rev
            });
            let _ = state.ws_sender.send(event.to_string());

            // Update the cached fixture? We can't easily mutate fixture file.
            // Instead, /ui-tree handler applies tags from state.tags to nodes.
            let resp = json!({ "ok": true });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("GET", "/screenshot") => {
            if state.scenario_name == "capture_failed" {
                return contract_error_response(
                    "400 Bad Request",
                    ErrorCode::CaptureFailed,
                    Some("/screenshot capture failed"),
                );
            }

            // PNG magic bytes + valid minimal PNG chunks
            let scale = if query_str.contains("scale=1.0") {
                1.0
            } else if query_str.contains("scale=0.25") {
                0.25
            } else {
                0.5
            };

            // Region crop (map #36, #30): region=x,y,w,h → crop dimensions.
            let (rw, rh) = parse_region(query_str).unwrap_or((0, 0));
            // Vary byte size based on scale (and region if present) to satisfy BB-A4
            let png_bytes = if rw > 0 && rh > 0 {
                make_png_bytes_region(scale, rw, rh)
            } else {
                make_png_bytes(scale)
            };
            (
                "200 OK",
                vec![("Content-Type", "image/png".to_string())],
                png_bytes,
            )
        }
        ("GET", "/last-crash") => {
            let err = json!({
                "error": {
                    "code": "NOT_FOUND",
                    "message": "no crash bundle available"
                }
            });
            (
                "404 Not Found",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&err).unwrap(),
            )
        }
        ("POST", "/network/mocks") => {
            let req_json: Value = match serde_json::from_slice(body) {
                Ok(v) => v,
                Err(e) => {
                    let err = json!({
                        "error": {
                            "code": "BAD_REQUEST",
                            "message": format!("Invalid JSON: {e}")
                        }
                    });
                    return (
                        "400 Bad Request",
                        vec![("Content-Type", "application/json".to_string())],
                        serde_json::to_vec(&err).unwrap(),
                    );
                }
            };
            let url_pattern = match req_json.get("url_pattern").and_then(|v| v.as_str()) {
                Some(p) => p.to_string(),
                None => {
                    let err = json!({
                        "error": {
                            "code": "BAD_REQUEST",
                            "message": "'url_pattern' is required"
                        }
                    });
                    return (
                        "400 Bad Request",
                        vec![("Content-Type", "application/json".to_string())],
                        serde_json::to_vec(&err).unwrap(),
                    );
                }
            };
            if let Err(e) = regex::Regex::new(&url_pattern) {
                let err = json!({
                    "error": {
                        "code": "BAD_REQUEST",
                        "message": format!("Invalid regex pattern: {e}")
                    }
                });
                return (
                    "400 Bad Request",
                    vec![("Content-Type", "application/json".to_string())],
                    serde_json::to_vec(&err).unwrap(),
                );
            }
            let method = req_json
                .get("method")
                .and_then(|v| v.as_str())
                .unwrap_or("*")
                .to_uppercase();
            let resp_obj = req_json.get("response");
            let raw_status = resp_obj
                .and_then(|r| r.get("status"))
                .or_else(|| req_json.get("status"));
            let status = match raw_status {
                Some(s) if s.is_i64() || s.is_u64() => {
                    let val = s.as_u64().unwrap_or(0) as u16;
                    if !(200..=599).contains(&val) {
                        let err = json!({
                            "error": {
                                "code": "BAD_REQUEST",
                                "message": format!("Invalid HTTP status code '{val}' (must be between 200 and 599)")
                            }
                        });
                        return (
                            "400 Bad Request",
                            vec![("Content-Type", "application/json".to_string())],
                            serde_json::to_vec(&err).unwrap(),
                        );
                    }
                    val
                }
                Some(_) => {
                    let err = json!({
                        "error": {
                            "code": "BAD_REQUEST",
                            "message": "Parameter 'status' must be an integer"
                        }
                    });
                    return (
                        "400 Bad Request",
                        vec![("Content-Type", "application/json".to_string())],
                        serde_json::to_vec(&err).unwrap(),
                    );
                }
                None => 200,
            };

            let mut headers_map = std::collections::HashMap::new();
            if let Some(h) = resp_obj
                .and_then(|r| r.get("headers"))
                .or_else(|| req_json.get("headers"))
                .and_then(|h| h.as_object())
            {
                for (k, v) in h {
                    if let Some(vs) = v.as_str() {
                        headers_map.insert(k.clone(), vs.to_string());
                    }
                }
            }
            let body_str = resp_obj
                .and_then(|r| r.get("body"))
                .or_else(|| req_json.get("body"))
                .and_then(|b| {
                    if b.is_string() {
                        b.as_str().map(|s| s.to_string())
                    } else {
                        Some(b.to_string())
                    }
                })
                .unwrap_or_default();
            let delay_ms = match req_json.get("delay_ms") {
                Some(d) if !d.is_null() => {
                    if !d.is_i64() && !d.is_u64() {
                        let err = json!({
                            "error": {
                                "code": "BAD_REQUEST",
                                "message": "Parameter 'delay_ms' must be an integer number of milliseconds"
                            }
                        });
                        return (
                            "400 Bad Request",
                            vec![("Content-Type", "application/json".to_string())],
                            serde_json::to_vec(&err).unwrap(),
                        );
                    }
                    let val = d.as_i64().unwrap_or(-1);
                    if val < 0 {
                        let err = json!({
                            "error": {
                                "code": "BAD_REQUEST",
                                "message": "Parameter 'delay_ms' cannot be negative"
                            }
                        });
                        return (
                            "400 Bad Request",
                            vec![("Content-Type", "application/json".to_string())],
                            serde_json::to_vec(&err).unwrap(),
                        );
                    }
                    if val > 30_000 {
                        let err = json!({
                            "error": {
                                "code": "BAD_REQUEST",
                                "message": "Parameter 'delay_ms' cannot exceed 30000ms (30s)"
                            }
                        });
                        return (
                            "400 Bad Request",
                            vec![("Content-Type", "application/json".to_string())],
                            serde_json::to_vec(&err).unwrap(),
                        );
                    }
                    val as u64
                }
                _ => 0,
            };
            let times = if let Some(t_val) = req_json.get("times") {
                if !t_val.is_null() {
                    if !t_val.is_i64() && !t_val.is_u64() {
                        let err = json!({
                            "error": {
                                "code": "BAD_REQUEST",
                                "message": "Parameter 'times' must be an integer"
                            }
                        });
                        return (
                            "400 Bad Request",
                            vec![("Content-Type", "application/json".to_string())],
                            serde_json::to_vec(&err).unwrap(),
                        );
                    }
                    let t = t_val.as_i64().unwrap_or(0);
                    if t <= 0 {
                        let err = json!({
                            "error": {
                                "code": "BAD_REQUEST",
                                "message": "Parameter 'times' must be greater than 0"
                            }
                        });
                        return (
                            "400 Bad Request",
                            vec![("Content-Type", "application/json".to_string())],
                            serde_json::to_vec(&err).unwrap(),
                        );
                    }
                    Some(t as u32)
                } else {
                    None
                }
            } else {
                None
            };

            let mut net = state.network.lock().await;
            let id = req_json
                .get("id")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("mock_{}", net.mocks.len() + 1));
            if net.mocks.len() >= 200 && !net.mocks.iter().any(|r| r.id == id) {
                let err = json!({
                    "error": {
                        "code": "BAD_REQUEST",
                        "message": "Maximum mock rule capacity (200) reached"
                    }
                });
                return (
                    "400 Bad Request",
                    vec![("Content-Type", "application/json".to_string())],
                    serde_json::to_vec(&err).unwrap(),
                );
            }
            net.mocks.retain(|r| r.id != id);
            let rule = FakeMockRule {
                id: id.clone(),
                method: method.clone(),
                url_pattern: url_pattern.clone(),
                status,
                headers: headers_map,
                body: body_str,
                delay_ms,
                times,
            };
            net.mocks.push(rule.clone());
            let resp = json!({
                "ok": true,
                "id": id,
                "rule": rule
            });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("DELETE", "/network/mocks") => {
            let mut net = state.network.lock().await;
            net.mocks.clear();
            let resp = json!({
                "ok": true,
                "cleared": true
            });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("DELETE", "/network/history") => {
            let mut net = state.network.lock().await;
            net.history.clear();
            let resp = json!({
                "ok": true,
                "cleared": true
            });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("GET", "/network/history") => {
            let mut url_contains: Option<String> = None;
            for part in query_str.split('&') {
                if let Some(val) = part.strip_prefix("url_contains=") {
                    url_contains = Some(decode_query_value(val));
                }
            }
            let net = state.network.lock().await;
            let filtered: Vec<&FakeCapturedRequest> = match url_contains {
                Some(ref sub) => net.history.iter().filter(|r| r.url.contains(sub)).collect(),
                None => net.history.iter().collect(),
            };
            let resp = json!({
                "history": filtered,
                "count": filtered.len()
            });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("DELETE", "/logs") => {
            let mut logs = state.logs.lock().await;
            logs.clear();
            let resp = json!({
                "ok": true,
                "cleared": true,
                "count": 0
            });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("GET", "/logs") => {
            let mut level_filter: Option<String> = None;
            let mut tag_filter: Option<String> = None;
            let mut since_filter: Option<u64> = None;
            let mut limit_filter: Option<usize> = None;

            for part in query_str.split('&') {
                if let Some(val) = part.strip_prefix("level=") {
                    level_filter = Some(decode_query_value(val));
                } else if let Some(val) = part.strip_prefix("tag=") {
                    tag_filter = Some(decode_query_value(val));
                } else if let Some(val) = part.strip_prefix("since=") {
                    since_filter = val.parse::<u64>().ok();
                } else if let Some(val) = part.strip_prefix("limit=") {
                    limit_filter = val.parse::<usize>().ok();
                }
            }

            fn level_priority(lvl: &str) -> u8 {
                match lvl.trim().to_uppercase().as_str() {
                    "V" | "VERBOSE" => 2,
                    "D" | "DEBUG" => 3,
                    "I" | "INFO" => 4,
                    "W" | "WARN" | "WARNING" => 5,
                    "E" | "ERROR" | "F" | "FATAL" => 6,
                    _ => 0,
                }
            }

            if let Some(ref lvl) = level_filter {
                if level_priority(lvl) == 0 {
                    let err = json!({
                        "error": {
                            "code": "BAD_REQUEST",
                            "message": format!("Invalid level parameter: {lvl}")
                        }
                    });
                    return (
                        "400 Bad Request",
                        vec![("Content-Type", "application/json".to_string())],
                        serde_json::to_vec(&err).unwrap(),
                    );
                }
            }

            let logs = state.logs.lock().await;
            let min_priority = level_filter.as_deref().map(level_priority).unwrap_or(0);
            let limit = limit_filter.unwrap_or(100).clamp(1, 1000);

            let mut filtered: Vec<&FakeLogEntry> = logs
                .iter()
                .filter(|entry| {
                    (level_priority(&entry.level) >= min_priority)
                        && tag_filter
                            .as_ref()
                            .map(|sub| entry.tag.to_lowercase().contains(&sub.to_lowercase()))
                            .unwrap_or(true)
                        && since_filter.map(|s| entry.timestamp > s).unwrap_or(true)
                })
                .collect();

            if filtered.len() > limit {
                filtered = if since_filter.is_some() {
                    filtered.into_iter().take(limit).collect()
                } else {
                    let len = filtered.len();
                    filtered.into_iter().skip(len - limit).collect()
                };
            }

            let resp = json!({
                "logs": filtered,
                "count": filtered.len()
            });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("POST", "/network/mode") => {
            let req_json: Value = match serde_json::from_slice(body) {
                Ok(v) => v,
                Err(e) => {
                    let err = json!({
                        "error": {
                            "code": "BAD_REQUEST",
                            "message": format!("Invalid JSON: {e}")
                        }
                    });
                    return (
                        "400 Bad Request",
                        vec![("Content-Type", "application/json".to_string())],
                        serde_json::to_vec(&err).unwrap(),
                    );
                }
            };
            let enabled = match req_json.get("enabled").and_then(|v| v.as_bool()) {
                Some(b) => b,
                None => {
                    let err = json!({
                        "error": {
                            "code": "BAD_REQUEST",
                            "message": "'enabled' (boolean) is required"
                        }
                    });
                    return (
                        "400 Bad Request",
                        vec![("Content-Type", "application/json".to_string())],
                        serde_json::to_vec(&err).unwrap(),
                    );
                }
            };
            let mut net = state.network.lock().await;
            net.enabled = enabled;
            let resp = json!({
                "ok": true,
                "enabled": enabled
            });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("POST", "/network/execute") => {
            let req_json: Value = match serde_json::from_slice(body) {
                Ok(v) => v,
                Err(e) => {
                    let err = json!({
                        "error": {
                            "code": "BAD_REQUEST",
                            "message": format!("Invalid JSON: {e}")
                        }
                    });
                    return (
                        "400 Bad Request",
                        vec![("Content-Type", "application/json".to_string())],
                        serde_json::to_vec(&err).unwrap(),
                    );
                }
            };
            let url = req_json
                .get("url")
                .and_then(|u| u.as_str())
                .unwrap_or("")
                .to_string();
            let req_method = req_json
                .get("method")
                .and_then(|m| m.as_str())
                .unwrap_or("GET")
                .to_uppercase();
            let req_body = req_json
                .get("body")
                .and_then(|b| b.as_str())
                .map(|s| s.to_string());

            let mut net = state.network.lock().await;
            let is_enabled = net.enabled;

            let mut matched_rule: Option<(usize, FakeMockRule)> = None;
            if is_enabled {
                for (i, rule) in net.mocks.iter().enumerate() {
                    let method_match =
                        rule.method == "*" || rule.method.eq_ignore_ascii_case(&req_method);
                    let url_match = regex::Regex::new(&rule.url_pattern)
                        .map(|re| re.is_match(&url))
                        .unwrap_or(false);
                    if method_match && url_match {
                        matched_rule = Some((i, rule.clone()));
                        break;
                    }
                }
            }

            let (status, resp_headers, resp_body, passthrough, delay_ms) =
                if let Some((idx, rule)) = matched_rule {
                    if let Some(t) = rule.times {
                        if t <= 1 {
                            net.mocks.remove(idx);
                        } else {
                            net.mocks[idx].times = Some(t - 1);
                        }
                    }
                    (rule.status, rule.headers, rule.body, false, rule.delay_ms)
                } else {
                    (
                        200,
                        std::collections::HashMap::new(),
                        "{\"passthrough\": true}".to_string(),
                        true,
                        0,
                    )
                };

            let captured = FakeCapturedRequest {
                url: url.clone(),
                method: req_method,
                status,
                request_body: req_body,
                latency_ms: delay_ms,
                timestamp: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64,
            };
            net.history.push(captured);
            if net.history.len() > 100 {
                net.history.remove(0);
            }

            let resp = json!({
                "status": status,
                "headers": resp_headers,
                "body": resp_body,
                "passthrough": passthrough
            });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("GET", "/state/prefs") => {
            let file_name = query_str
                .split('&')
                .find_map(|p| p.strip_prefix("name="))
                .filter(|s| !s.is_empty())
                .unwrap_or("default");

            let app_st = state.app_state.lock().await;
            let entries = app_st.prefs.get(file_name).cloned().unwrap_or_default();
            let resp = json!({
                "file": file_name,
                "entries": entries
            });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("POST", "/state/prefs") => {
            let req_json: Value = serde_json::from_slice(body).unwrap_or_default();
            let file_name = req_json
                .get("file")
                .and_then(|v| v.as_str())
                .unwrap_or("default")
                .to_string();

            if file_name == "unwritable_prefs" {
                return contract_error_response(
                    "500 Internal Server Error",
                    ErrorCode::CommitFailed,
                    None,
                );
            }

            let mut app_st = state.app_state.lock().await;
            let file_entries = app_st
                .prefs
                .entry(file_name)
                .or_insert_with(std::collections::HashMap::new);

            if let Some(set_obj) = req_json.get("set").and_then(|v| v.as_object()) {
                for (k, v) in set_obj {
                    file_entries.insert(k.clone(), v.clone());
                }
            }
            if let Some(remove_arr) = req_json.get("remove").and_then(|v| v.as_array()) {
                for k in remove_arr {
                    if let Some(s) = k.as_str() {
                        file_entries.remove(s);
                    }
                }
            }

            let new_rev = state.rev.fetch_add(1, Ordering::SeqCst) + 1;
            let _ = state
                .ws_sender
                .send(json!({ "type": "tree_changed", "rev": new_rev }).to_string());

            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&json!({ "ok": true })).unwrap(),
            )
        }
        ("GET", "/state/db/tables") => {
            let db_name = query_str
                .split('&')
                .find_map(|p| p.strip_prefix("db="))
                .filter(|s| !s.is_empty())
                .unwrap_or("app_db");

            let app_st = state.app_state.lock().await;
            let tables = app_st.tables.get(db_name).cloned().unwrap_or_default();
            let resp = json!({
                "db": db_name,
                "tables": tables
            });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("POST", "/state/db/query") => {
            let req_json: Value = serde_json::from_slice(body).unwrap_or_default();
            let db_name = req_json
                .get("db")
                .and_then(|v| v.as_str())
                .unwrap_or("app_db");
            let sql = req_json.get("sql").and_then(|v| v.as_str()).unwrap_or("");
            if sql.is_empty() {
                return (
                    "400 Bad Request",
                    vec![("Content-Type", "application/json".to_string())],
                    serde_json::to_vec(&json!({
                        "error": {
                            "code": "BAD_REQUEST",
                            "message": "Missing 'sql' parameter in query payload"
                        }
                    }))
                    .unwrap(),
                );
            }

            let app_st = state.app_state.lock().await;
            if !app_st.tables.contains_key(db_name) {
                return contract_error_response(
                    "404 Not Found",
                    ErrorCode::DbNotFound,
                    Some(&format!("Database '{db_name}' not found")),
                );
            }
            if is_invalid_sql(sql, &state.scenario_name) {
                return contract_error_response("400 Bad Request", ErrorCode::SqlError, None);
            }
            let rows = app_st.query_rows.get(db_name).cloned().unwrap_or_default();
            let resp = json!({
                "rows": rows,
                "count": rows.len()
            });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("POST", "/state/db/exec") => {
            let req_json: Value = serde_json::from_slice(body).unwrap_or_default();
            let db_name = req_json
                .get("db")
                .and_then(|v| v.as_str())
                .unwrap_or("app_db");
            let sql = req_json.get("sql").and_then(|v| v.as_str()).unwrap_or("");
            let params = req_json.get("params").and_then(|v| v.as_array());

            if is_invalid_sql(sql, &state.scenario_name) {
                return contract_error_response("400 Bad Request", ErrorCode::SqlError, None);
            }
            let mut app_st = state.app_state.lock().await;
            app_st.tables.entry(db_name.to_string()).or_default();
            if let Some(params) = params {
                let mut map = serde_json::Map::new();
                let col_names = if sql.contains("username") && sql.contains("role") {
                    vec!["username".to_string(), "role".to_string()]
                } else {
                    (0..params.len()).map(|i| format!("col_{i}")).collect()
                };
                for (i, p) in params.iter().enumerate() {
                    let col = col_names
                        .get(i)
                        .cloned()
                        .unwrap_or_else(|| format!("col_{i}"));
                    map.insert(col, p.clone());
                }
                app_st
                    .query_rows
                    .entry(db_name.to_string())
                    .or_default()
                    .push(Value::Object(map));
            }
            let new_rev = state.rev.fetch_add(1, Ordering::SeqCst) + 1;
            let _ = state
                .ws_sender
                .send(json!({ "type": "tree_changed", "rev": new_rev }).to_string());
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&json!({ "ok": true, "affected_rows": 1 })).unwrap(),
            )
        }
        ("POST", "/state/reset") => {
            let req_json: Value = serde_json::from_slice(body).unwrap_or_default();
            let scope = req_json
                .get("scope")
                .and_then(|v| v.as_str())
                .unwrap_or("all");

            let mut app_st = state.app_state.lock().await;
            if scope == "all" || scope == "prefs" {
                app_st.prefs.clear();
            }
            if scope == "all" || scope == "db" {
                app_st.tables.clear();
                app_st.query_rows.clear();
            }

            let new_rev = state.rev.fetch_add(1, Ordering::SeqCst) + 1;
            let _ = state
                .ws_sender
                .send(json!({ "type": "tree_changed", "rev": new_rev }).to_string());

            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&json!({ "ok": true, "reset": scope })).unwrap(),
            )
        }
        ("POST", "/state/snapshots/save") => {
            let req_json: Value = match serde_json::from_slice(body) {
                Ok(v) => v,
                Err(_) => {
                    return (
                        "400 Bad Request",
                        vec![("Content-Type", "application/json".to_string())],
                        serde_json::to_vec(&json!({
                            "error": { "code": "BAD_REQUEST", "message": "Invalid JSON" }
                        }))
                        .unwrap(),
                    );
                }
            };
            let name = match req_json.get("name").and_then(|v| v.as_str()) {
                Some(n) if !n.is_empty() => n,
                _ => {
                    return (
                        "400 Bad Request",
                        vec![("Content-Type", "application/json".to_string())],
                        serde_json::to_vec(&json!({
                            "error": { "code": "BAD_REQUEST", "message": "Missing snapshot name" }
                        }))
                        .unwrap(),
                    );
                }
            };

            if name.contains("..") || name.contains('/') {
                return (
                    "400 Bad Request",
                    vec![("Content-Type", "application/json".to_string())],
                    serde_json::to_vec(&json!({
                        "error": {
                            "code": "BAD_REQUEST",
                            "message": "Invalid snapshot name: path traversal not allowed"
                        }
                    }))
                    .unwrap(),
                );
            }

            if state.scenario_name == "state_errors" && name == "error_snapshot" {
                return contract_error_response("400 Bad Request", ErrorCode::SnapshotError, None);
            }

            let mut app_st = state.app_state.lock().await;
            let snap = FakeSnapshotArchive {
                prefs: app_st.prefs.clone(),
                tables: app_st.tables.clone(),
                query_rows: app_st.query_rows.clone(),
            };
            app_st.snapshots.insert(name.to_string(), snap);

            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&json!({ "ok": true, "name": name })).unwrap(),
            )
        }
        ("POST", "/state/snapshots/restore") => {
            let req_json: Value = serde_json::from_slice(body).unwrap_or_default();
            let name = req_json.get("name").and_then(|v| v.as_str()).unwrap_or("");

            if state.scenario_name == "state_errors" && name == "corrupt_snapshot" {
                return contract_error_response("400 Bad Request", ErrorCode::RestoreError, None);
            }

            let mut app_st = state.app_state.lock().await;
            if let Some(snap) = app_st.snapshots.get(name).cloned() {
                app_st.prefs = snap.prefs;
                app_st.tables = snap.tables;
                app_st.query_rows = snap.query_rows;

                let new_rev = state.rev.fetch_add(1, Ordering::SeqCst) + 1;
                let _ = state
                    .ws_sender
                    .send(json!({ "type": "tree_changed", "rev": new_rev }).to_string());

                (
                    "200 OK",
                    vec![("Content-Type", "application/json".to_string())],
                    serde_json::to_vec(&json!({ "ok": true, "name": name })).unwrap(),
                )
            } else {
                contract_error_response(
                    "404 Not Found",
                    ErrorCode::SnapshotNotFound,
                    Some(&format!("Snapshot '{name}' not found")),
                )
            }
        }
        ("GET", "/state/snapshots") => {
            let app_st = state.app_state.lock().await;
            let mut names: Vec<String> = app_st.snapshots.keys().cloned().collect();
            names.sort();
            let resp = json!({
                "snapshots": names
            });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("POST", "/intent") => {
            let req_json: Value = match serde_json::from_slice(body) {
                Ok(v) => v,
                Err(e) => {
                    let err = json!({
                        "error": {
                            "code": "BAD_REQUEST",
                            "message": format!("Invalid JSON: {e}")
                        }
                    });
                    return (
                        "400 Bad Request",
                        vec![("Content-Type", "application/json".to_string())],
                        serde_json::to_vec(&err).unwrap(),
                    );
                }
            };

            // Guardrail G6: Package scoping enforcement
            let own_pkg = "com.texure.sample";
            if let Some(target_pkg) = req_json.get("package").and_then(|p| p.as_str()) {
                if !target_pkg.is_empty() && target_pkg != own_pkg {
                    return contract_error_response(
                        "400 Bad Request",
                        ErrorCode::CrossPackageForbidden,
                        Some(&format!(
                            "Cross-package intents forbidden by Guardrail G6. Target package '{target_pkg}' != '{own_pkg}'"
                        )),
                    );
                }
            }

            let action = req_json
                .get("action")
                .and_then(|a| a.as_str())
                .unwrap_or_else(|| {
                    if req_json.get("uri").is_some() {
                        "android.intent.action.VIEW"
                    } else {
                        "android.intent.action.MAIN"
                    }
                });
            let uri = req_json.get("uri").and_then(|u| u.as_str());

            if let Some(u) = uri {
                let is_registered = if let Ok(parsed) = reqwest::Url::parse(u) {
                    let s = parsed.scheme();
                    let h = parsed.host_str().unwrap_or("");
                    (s == "texure" && h == "sample") || (s == "app" && h == "example")
                } else {
                    false
                };
                if !is_registered {
                    return contract_error_response(
                        "400 Bad Request",
                        ErrorCode::ActivityNotFound,
                        Some(&format!(
                            "No activity found to handle intent in package '{own_pkg}'"
                        )),
                    );
                }
            }

            // Transition: Bump revision
            let new_rev = state.rev.fetch_add(1, Ordering::SeqCst) + 1;
            let _ = state.ws_sender.send(
                json!({
                    "type": "tree_changed",
                    "rev": new_rev
                })
                .to_string(),
            );

            let resp = json!({
                "ok": true,
                "action": action,
                "uri": uri,
                "package": own_pkg,
                "rev": new_rev
            });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("POST", "/notification/simulate") => {
            let req_json: Value = match serde_json::from_slice(body) {
                Ok(v) => v,
                Err(e) => {
                    let err = json!({
                        "error": {
                            "code": "BAD_REQUEST",
                            "message": format!("Invalid JSON: {e}")
                        }
                    });
                    return (
                        "400 Bad Request",
                        vec![("Content-Type", "application/json".to_string())],
                        serde_json::to_vec(&err).unwrap(),
                    );
                }
            };

            let title = req_json
                .get("title")
                .and_then(|t| t.as_str())
                .unwrap_or("")
                .trim();
            let body_text = req_json
                .get("body")
                .and_then(|b| b.as_str())
                .unwrap_or("")
                .trim();

            if title.is_empty() || body_text.is_empty() {
                let err = json!({
                    "error": {
                        "code": "BAD_REQUEST",
                        "message": "Missing or empty required parameters: 'title' and 'body' are required"
                    }
                });
                return (
                    "400 Bad Request",
                    vec![("Content-Type", "application/json".to_string())],
                    serde_json::to_vec(&err).unwrap(),
                );
            }

            if state.scenario_name == "notification_permissions" {
                return contract_error_response(
                    "403 Forbidden",
                    ErrorCode::NotificationsDisabled,
                    None,
                );
            }

            let channel_id_raw = req_json
                .get("channel_id")
                .and_then(|c| c.as_str())
                .unwrap_or("")
                .trim();
            let channel_id =
                if channel_id_raw.is_empty() || channel_id_raw != "texure_debug_channel" {
                    "texure_debug_channel"
                } else {
                    channel_id_raw
                };

            let id = if req_json.get("id").is_some() {
                let raw_val = req_json.get("id").unwrap();
                let is_strict_int = raw_val.is_i64() || raw_val.is_u64();
                match raw_val.as_i64() {
                    Some(custom_id)
                        if is_strict_int && custom_id > 0 && custom_id <= i32::MAX as i64 =>
                    {
                        custom_id as u64
                    }
                    _ => {
                        let err = json!({
                            "error": {
                                "code": "BAD_REQUEST",
                                "message": "Invalid 'id' parameter: must be a positive integer"
                            }
                        });
                        return (
                            "400 Bad Request",
                            vec![("Content-Type", "application/json".to_string())],
                            serde_json::to_vec(&err).unwrap(),
                        );
                    }
                }
            } else {
                state.next_notification_id.fetch_add(1, Ordering::SeqCst)
            };
            state.simulated_notifications.lock().await.insert(id);

            let resp = json!({
                "ok": true,
                "id": id,
                "channel_id": channel_id
            });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("DELETE", "/notification") => {
            let mut notif_id: Option<u64> = None;
            for part in query_str.split('&') {
                if let Some(val) = part.strip_prefix("id=") {
                    notif_id = val.parse::<u64>().ok();
                }
            }

            if notif_id.is_none() {
                let err = json!({
                    "error": {
                        "code": "BAD_REQUEST",
                        "message": "Missing or invalid 'id' parameter"
                    }
                });
                return (
                    "400 Bad Request",
                    vec![("Content-Type", "application/json".to_string())],
                    serde_json::to_vec(&err).unwrap(),
                );
            }

            let target_id = notif_id.unwrap();
            let mut active = state.simulated_notifications.lock().await;
            let was_cancelled = active.remove(&target_id);

            let resp = json!({
                "ok": true,
                "id": target_id,
                "cancelled": was_cancelled
            });
            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("POST", "/config/stress") => {
            let body_json: Value = serde_json::from_slice(body).unwrap_or(json!({}));
            let mut config_stress = state.config_stress.lock().await;

            let has_font_scale =
                body_json.get("font_scale").is_some() && !body_json["font_scale"].is_null();
            let has_dark_mode =
                body_json.get("dark_mode").is_some() && !body_json["dark_mode"].is_null();
            let has_locale = body_json.get("locale").is_some() && !body_json["locale"].is_null();
            let has_orientation =
                body_json.get("orientation").is_some() && !body_json["orientation"].is_null();

            if !has_font_scale && !has_dark_mode && !has_locale && !has_orientation {
                let err = json!({
                    "error": {
                        "code": "BAD_REQUEST",
                        "message": "At least one stress parameter must be provided (font_scale, dark_mode, locale, orientation)",
                        "hint": "provide font_scale, dark_mode, locale, or orientation"
                    }
                });
                return (
                    "400 Bad Request",
                    vec![("Content-Type", "application/json".to_string())],
                    serde_json::to_vec(&err).unwrap(),
                );
            }

            let mut parsed_font_scale = None;
            let mut parsed_dark_mode = None;
            let mut parsed_locale = None;
            let mut parsed_orientation = None;

            if let Some(font_val) = body_json.get("font_scale") {
                if !font_val.is_null() {
                    let Some(font_scale) = font_val.as_f64() else {
                        let err = json!({
                            "error": {
                                "code": "BAD_REQUEST",
                                "message": "font_scale must be a number between 0.5 and 3.0",
                                "hint": "provide font_scale in 0.5..=3.0"
                            }
                        });
                        return (
                            "400 Bad Request",
                            vec![("Content-Type", "application/json".to_string())],
                            serde_json::to_vec(&err).unwrap(),
                        );
                    };
                    if !(0.5..=3.0).contains(&font_scale) {
                        let err = json!({
                            "error": {
                                "code": "BAD_REQUEST",
                                "message": "font_scale must be between 0.5 and 3.0",
                                "hint": "provide font_scale in 0.5..=3.0"
                            }
                        });
                        return (
                            "400 Bad Request",
                            vec![("Content-Type", "application/json".to_string())],
                            serde_json::to_vec(&err).unwrap(),
                        );
                    }
                    parsed_font_scale = Some(font_scale as f32);
                }
            }

            if let Some(dark_val) = body_json.get("dark_mode") {
                if !dark_val.is_null() {
                    let Some(dark_mode) = dark_val.as_bool() else {
                        let err = json!({
                            "error": {
                                "code": "BAD_REQUEST",
                                "message": "dark_mode must be a boolean",
                                "hint": "provide dark_mode as true or false"
                            }
                        });
                        return (
                            "400 Bad Request",
                            vec![("Content-Type", "application/json".to_string())],
                            serde_json::to_vec(&err).unwrap(),
                        );
                    };
                    parsed_dark_mode = Some(dark_mode);
                }
            }

            if let Some(loc_val) = body_json.get("locale") {
                if !loc_val.is_null() {
                    let Some(locale) = loc_val.as_str() else {
                        let err = json!({
                            "error": {
                                "code": "BAD_REQUEST",
                                "message": "locale must be a string BCP-47 tag",
                                "hint": "provide a valid BCP-47 tag such as en-US, ar-EG"
                            }
                        });
                        return (
                            "400 Bad Request",
                            vec![("Content-Type", "application/json".to_string())],
                            serde_json::to_vec(&err).unwrap(),
                        );
                    };
                    let is_bcp47 = regex::Regex::new(r"^[a-zA-Z]{2,3}(-[a-zA-Z0-9]+)*$")
                        .unwrap()
                        .is_match(locale);
                    if !is_bcp47 {
                        let err = json!({
                            "error": {
                                "code": "BAD_REQUEST",
                                "message": format!("Invalid BCP-47 locale tag: {}", locale),
                                "hint": "provide a valid BCP-47 tag such as en-US, ar-EG"
                            }
                        });
                        return (
                            "400 Bad Request",
                            vec![("Content-Type", "application/json".to_string())],
                            serde_json::to_vec(&err).unwrap(),
                        );
                    }
                    parsed_locale = Some(locale.to_string());
                }
            }

            if let Some(orient_val) = body_json.get("orientation") {
                if !orient_val.is_null() {
                    let Some(orientation) = orient_val.as_str() else {
                        let err = json!({
                            "error": {
                                "code": "BAD_REQUEST",
                                "message": "orientation must be PORTRAIT or LANDSCAPE",
                                "hint": "provide orientation PORTRAIT or LANDSCAPE"
                            }
                        });
                        return (
                            "400 Bad Request",
                            vec![("Content-Type", "application/json".to_string())],
                            serde_json::to_vec(&err).unwrap(),
                        );
                    };
                    let orient_upper = orientation.trim().to_uppercase();
                    if orient_upper != "PORTRAIT" && orient_upper != "LANDSCAPE" {
                        let err = json!({
                            "error": {
                                "code": "BAD_REQUEST",
                                "message": "orientation must be PORTRAIT or LANDSCAPE",
                                "hint": "provide orientation PORTRAIT or LANDSCAPE"
                            }
                        });
                        return (
                            "400 Bad Request",
                            vec![("Content-Type", "application/json".to_string())],
                            serde_json::to_vec(&err).unwrap(),
                        );
                    }
                    parsed_orientation = Some(orient_upper);
                }
            }

            // Only apply mutations once ALL fields have passed validation
            if let Some(fs) = parsed_font_scale {
                config_stress.font_scale = Some(fs);
            }
            if let Some(dm) = parsed_dark_mode {
                config_stress.dark_mode = Some(dm);
            }
            if let Some(loc) = parsed_locale {
                config_stress.locale = Some(loc);
            }
            if let Some(ori) = parsed_orientation {
                config_stress.orientation = Some(ori);
            }

            let new_rev = state.rev.fetch_add(1, Ordering::SeqCst) + 1;
            let _ = state
                .ws_sender
                .send(json!({ "type": "tree_changed", "rev": new_rev }).to_string());

            let mut resp = json!({
                "ok": true,
                "rev": new_rev
            });
            if has_font_scale {
                if let Some(font_scale) = config_stress.font_scale {
                    resp["font_scale"] = json!(font_scale);
                }
            }
            if has_dark_mode {
                if let Some(dark_mode) = config_stress.dark_mode {
                    resp["dark_mode"] = json!(dark_mode);
                }
            }
            if has_locale {
                if let Some(ref locale) = config_stress.locale {
                    resp["locale"] = json!(locale);
                }
            }
            if has_orientation {
                if let Some(ref orientation) = config_stress.orientation {
                    resp["orientation"] = json!(orientation);
                }
            }

            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        ("DELETE", "/config/stress") => {
            let mut config_stress = state.config_stress.lock().await;
            *config_stress = FakeConfigStressState::default();

            let new_rev = state.rev.fetch_add(1, Ordering::SeqCst) + 1;
            let _ = state
                .ws_sender
                .send(json!({ "type": "tree_changed", "rev": new_rev }).to_string());

            let resp = json!({
                "ok": true,
                "reset": true,
                "rev": new_rev
            });

            (
                "200 OK",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&resp).unwrap(),
            )
        }
        _ => {
            let err = json!({
                "error": {
                    "code": "NOT_FOUND",
                    "message": format!("Route not found: {method} {path}")
                }
            });
            (
                "404 Not Found",
                vec![("Content-Type", "application/json".to_string())],
                serde_json::to_vec(&err).unwrap(),
            )
        }
    }
}

fn parse_region(q: &str) -> Option<(u32, u32)> {
    for part in q.split('&') {
        if let Some(val) = part.strip_prefix("region=") {
            let nums: Vec<&str> = val.split(',').collect();
            if nums.len() == 4 {
                if let (Ok(_x), Ok(_y), Ok(w), Ok(h)) = (
                    nums[0].parse::<i32>(),
                    nums[1].parse::<i32>(),
                    nums[2].parse::<u32>(),
                    nums[3].parse::<u32>(),
                ) {
                    if w > 0 && h > 0 {
                        return Some((w, h));
                    }
                }
            }
        }
    }
    None
}

fn decode_query_value(input: &str) -> String {
    let mut bytes = Vec::new();
    let mut chars = input.bytes();
    while let Some(b) = chars.next() {
        if b == b'%' {
            let h1 = chars.next();
            let h2 = chars.next();
            if let (Some(c1), Some(c2)) = (h1, h2) {
                let hex_str = [c1, c2];
                if let Ok(s) = std::str::from_utf8(&hex_str) {
                    if let Ok(val) = u8::from_str_radix(s, 16) {
                        bytes.push(val);
                        continue;
                    }
                }
            }
        } else if b == b'+' {
            bytes.push(b' ');
            continue;
        }
        bytes.push(b);
    }
    String::from_utf8(bytes).unwrap_or_else(|_| input.to_string())
}

fn make_png_bytes_region(scale: f64, rw: u32, rh: u32) -> Vec<u8> {
    let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let width: u32 = ((rw as f64) * scale) as u32;
    let height: u32 = ((rh as f64) * scale) as u32;
    let width = width.max(1);
    let height = height.max(1);

    let mut ihdr_data = Vec::new();
    ihdr_data.extend_from_slice(&width.to_be_bytes());
    ihdr_data.extend_from_slice(&height.to_be_bytes());
    ihdr_data.push(8);
    ihdr_data.push(6);
    ihdr_data.push(0);
    ihdr_data.push(0);
    ihdr_data.push(0);

    write_png_chunk(&mut bytes, b"IHDR", &ihdr_data);

    let tag = format!("region={}x{} scale={}", rw, rh, scale);
    write_png_chunk(&mut bytes, b"tEXt", tag.as_bytes());

    let idat_data = [0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01];
    write_png_chunk(&mut bytes, b"IDAT", &idat_data);

    write_png_chunk(&mut bytes, b"IEND", &[]);
    bytes
}

fn make_png_bytes(scale: f64) -> Vec<u8> {
    // 8-byte PNG signature
    let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

    // IHDR chunk (13 bytes)
    let width: u32 = (1080.0 * scale) as u32;
    let height: u32 = (2400.0 * scale) as u32;

    let mut ihdr_data = Vec::new();
    ihdr_data.extend_from_slice(&width.to_be_bytes());
    ihdr_data.extend_from_slice(&height.to_be_bytes());
    ihdr_data.push(8); // bit depth
    ihdr_data.push(6); // RGBA
    ihdr_data.push(0); // compression
    ihdr_data.push(0); // filter
    ihdr_data.push(0); // interlace

    write_png_chunk(&mut bytes, b"IHDR", &ihdr_data);

    // Add extra comment bytes based on scale so byte sizes strictly differ across scales
    let tag = format!("scale={scale}");
    write_png_chunk(&mut bytes, b"tEXt", tag.as_bytes());

    // Minimal valid IDAT chunk (zlib header + empty deflated block)
    let idat_data = [0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01];
    write_png_chunk(&mut bytes, b"IDAT", &idat_data);

    // IEND chunk
    write_png_chunk(&mut bytes, b"IEND", &[]);

    bytes
}

fn write_png_chunk(dst: &mut Vec<u8>, chunk_type: &[u8; 4], data: &[u8]) {
    let len = data.len() as u32;
    dst.extend_from_slice(&len.to_be_bytes());
    dst.extend_from_slice(chunk_type);
    dst.extend_from_slice(data);

    // Compute CRC32 over chunk_type + data
    let mut crc = 0xffffffffu32;
    for &b in chunk_type.iter().chain(data.iter()) {
        crc ^= b as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xedb88320;
            } else {
                crc >>= 1;
            }
        }
    }
    crc ^= 0xffffffff;
    dst.extend_from_slice(&crc.to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_fake_bridge_ui_tree_and_tap() {
        let mut server = FakeBridgeServer::start(FakeBridgeConfig {
            scenario_name: "static_screen".to_string(),
            root_dir: ".".to_string(),
            port: 0,
            token: "test-token".to_string(),
        })
        .await
        .expect("server start");

        // One stable owner: headerless clients are per-connection owners (Map 43),
        // and the fake closes every response, so simulate one MCP client here.
        let client = reqwest::Client::builder()
            .default_headers({
                let mut h = reqwest::header::HeaderMap::new();
                h.insert("x-texure-client-id", "fake-test-client".parse().unwrap());
                h
            })
            .build()
            .unwrap();
        let url = format!("http://127.0.0.1:{}", server.addr.port());

        // Test GET /ui-tree
        let resp = client
            .get(format!("{url}/ui-tree"))
            .header("Authorization", "Bearer test-token")
            .send()
            .await
            .expect("get ui-tree");
        assert_eq!(resp.status(), 200);
        let tree: Value = resp.json().await.expect("json");
        assert!(tree.get("rev").unwrap().as_u64().unwrap() > 0);

        // Test POST /tap
        let tap_resp = client
            .post(format!("{url}/tap"))
            .header("Authorization", "Bearer test-token")
            .json(&json!({"node": 1, "rev": 42}))
            .send()
            .await
            .expect("tap");
        assert_eq!(tap_resp.status(), 200);

        // Test GET /screenshot
        let ss_resp = client
            .get(format!("{url}/screenshot"))
            .header("Authorization", "Bearer test-token")
            .send()
            .await
            .expect("screenshot");
        assert_eq!(ss_resp.status(), 200);
        let bytes = ss_resp.bytes().await.expect("bytes");
        assert_eq!(
            &bytes[..8],
            &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
        );

        // Test auth failure
        let auth_fail = client
            .get(format!("{url}/ui-tree"))
            .header("Authorization", "Bearer wrong-token")
            .send()
            .await
            .expect("auth fail");
        assert_eq!(auth_fail.status(), 401);

        server.stop();
    }

    #[tokio::test]
    async fn test_fake_bridge_recording_lifecycle() {
        let mut server = FakeBridgeServer::start(FakeBridgeConfig {
            scenario_name: "static_screen".to_string(),
            root_dir: ".".to_string(),
            port: 0,
            token: "test-token".to_string(),
        })
        .await
        .expect("server start");

        // One stable owner: headerless clients are per-connection owners (Map 43),
        // and the fake closes every response, so simulate one MCP client here.
        let client = reqwest::Client::builder()
            .default_headers({
                let mut h = reqwest::header::HeaderMap::new();
                h.insert("x-texure-client-id", "fake-test-client".parse().unwrap());
                h
            })
            .build()
            .unwrap();
        let url = format!("http://127.0.0.1:{}", server.addr.port());

        // Fresh server: export shape (BB-B15) + stop while idle (BB-B12)
        let export = client
            .get(format!("{url}/recording/export"))
            .header("Authorization", "Bearer test-token")
            .send()
            .await
            .expect("export");
        assert_eq!(export.status(), 200);
        let export_json: Value = export.json().await.expect("json");
        assert_eq!(export_json["recording"], false);
        assert_eq!(export_json["count"], 0);
        assert!(export_json["actions"].is_array());

        let idle_stop = client
            .post(format!("{url}/recording/stop"))
            .header("Authorization", "Bearer test-token")
            .json(&json!({}))
            .send()
            .await
            .expect("stop while idle");
        assert_eq!(idle_stop.status(), 400);
        let idle_json: Value = idle_stop.json().await.expect("json");
        assert_eq!(idle_json["error"]["code"], "RECORDING_IDLE");

        // Start is idempotent; stop reports count (BB-B12)
        let start = client
            .post(format!("{url}/recording/start"))
            .header("Authorization", "Bearer test-token")
            .json(&json!({}))
            .send()
            .await
            .expect("start");
        assert_eq!(start.status(), 200);
        let start_json: Value = start.json().await.expect("json");
        assert_eq!(start_json["ok"], true);
        assert_eq!(start_json["recording"], true);

        let start_again = client
            .post(format!("{url}/recording/start"))
            .header("Authorization", "Bearer test-token")
            .json(&json!({}))
            .send()
            .await
            .expect("start again");
        assert_eq!(start_again.status(), 200);

        // Actions while recording are captured in order (BB-B14)
        for (path, body) in [
            ("/tap", json!({"node": 1, "rev": 42})),
            ("/type", json!({"node": 2, "text": "hi", "rev": 42})),
            ("/keypress", json!({"key": "ENTER"})),
            ("/back", json!({})),
        ] {
            let resp = client
                .post(format!("{url}{path}"))
                .header("Authorization", "Bearer test-token")
                .json(&body)
                .send()
                .await
                .expect("mutation while recording");
            assert_eq!(resp.status(), 200, "{path}");
        }

        let export = client
            .get(format!("{url}/recording/export"))
            .header("Authorization", "Bearer test-token")
            .send()
            .await
            .expect("export after mutations");
        assert_eq!(export.status(), 200);
        let export_json: Value = export.json().await.expect("json");
        assert_eq!(export_json["recording"], true);
        assert_eq!(export_json["count"], 4);
        let actions = export_json["actions"].as_array().expect("actions");
        let kinds: Vec<&str> = actions
            .iter()
            .map(|a| a["action"].as_str().unwrap())
            .collect();
        assert_eq!(kinds, ["tap", "type", "keypress", "keypress"]);
        assert_eq!(actions[1]["value"], "hi");

        let stop = client
            .post(format!("{url}/recording/stop"))
            .header("Authorization", "Bearer test-token")
            .json(&json!({}))
            .send()
            .await
            .expect("stop");
        assert_eq!(stop.status(), 200);
        let stop_json: Value = stop.json().await.expect("json");
        assert_eq!(stop_json["ok"], true);
        assert_eq!(stop_json["recording"], false);
        assert_eq!(stop_json["count"], 4);

        // DELETE clears the buffer (BB-B15)
        let clear = client
            .delete(format!("{url}/recording"))
            .header("Authorization", "Bearer test-token")
            .send()
            .await
            .expect("delete recording");
        assert_eq!(clear.status(), 200);

        let export = client
            .get(format!("{url}/recording/export"))
            .header("Authorization", "Bearer test-token")
            .send()
            .await
            .expect("export after delete");
        assert_eq!(export.status(), 200);
        let export_json: Value = export.json().await.expect("json");
        assert_eq!(export_json["count"], 0);
        assert_eq!(export_json["actions"].as_array().expect("actions").len(), 0);

        server.stop();
    }

    #[tokio::test]
    async fn test_fake_bridge_state_endpoints() {
        let mut server = FakeBridgeServer::start(FakeBridgeConfig {
            scenario_name: "test_state".to_string(),
            root_dir: ".".to_string(),
            port: 0,
            token: "test-token".to_string(),
        })
        .await
        .expect("start fake bridge");

        let url = format!("http://127.0.0.1:{}", server.addr.port());
        // One stable owner: headerless clients are per-connection owners (Map 43),
        // and the fake closes every response, so simulate one MCP client here.
        let client = reqwest::Client::builder()
            .default_headers({
                let mut h = reqwest::header::HeaderMap::new();
                h.insert("x-texure-client-id", "fake-test-client".parse().unwrap());
                h
            })
            .build()
            .unwrap();

        // 1. GET /state/prefs default
        let get_prefs = client
            .get(format!("{url}/state/prefs"))
            .header("Authorization", "Bearer test-token")
            .send()
            .await
            .expect("get prefs");
        assert_eq!(get_prefs.status(), 200);
        let prefs_json: Value = get_prefs.json().await.expect("json");
        assert_eq!(prefs_json["file"], "default");
        assert_eq!(prefs_json["entries"]["user_id"], "u123");

        // 2. POST /state/prefs mutate
        let mutate = client
            .post(format!("{url}/state/prefs"))
            .header("Authorization", "Bearer test-token")
            .json(&json!({
                "file": "test_prefs",
                "set": { "token": "abc", "count": 42 },
                "remove": []
            }))
            .send()
            .await
            .expect("mutate prefs");
        assert_eq!(mutate.status(), 200);

        let get_test_prefs = client
            .get(format!("{url}/state/prefs?name=test_prefs"))
            .header("Authorization", "Bearer test-token")
            .send()
            .await
            .expect("get test prefs");
        assert_eq!(get_test_prefs.status(), 200);
        let test_prefs_json: Value = get_test_prefs.json().await.expect("json");
        assert_eq!(test_prefs_json["entries"]["token"], "abc");
        assert_eq!(test_prefs_json["entries"]["count"], 42);

        // 3. GET /state/db/tables
        let tables = client
            .get(format!("{url}/state/db/tables?db=app_db"))
            .header("Authorization", "Bearer test-token")
            .send()
            .await
            .expect("get tables");
        assert_eq!(tables.status(), 200);
        let tables_json: Value = tables.json().await.expect("json");
        assert_eq!(tables_json["db"], "app_db");
        assert_eq!(tables_json["tables"][0]["name"], "users");

        // 4. POST /state/db/query
        let query = client
            .post(format!("{url}/state/db/query"))
            .header("Authorization", "Bearer test-token")
            .json(&json!({ "db": "app_db", "sql": "SELECT * FROM users" }))
            .send()
            .await
            .expect("query");
        assert_eq!(query.status(), 200);
        let query_json: Value = query.json().await.expect("json");
        assert_eq!(query_json["count"], 1);

        // 5. POST /state/db/exec
        let exec = client
            .post(format!("{url}/state/db/exec"))
            .header("Authorization", "Bearer test-token")
            .json(&json!({ "db": "app_db", "sql": "UPDATE users SET email = ?", "params": ["x"] }))
            .send()
            .await
            .expect("exec");
        assert_eq!(exec.status(), 200);

        // 6. Snapshot save
        let save = client
            .post(format!("{url}/state/snapshots/save"))
            .header("Authorization", "Bearer test-token")
            .json(&json!({ "name": "snap1" }))
            .send()
            .await
            .expect("save snapshot");
        assert_eq!(save.status(), 200);

        // 7. Snapshots list
        let list = client
            .get(format!("{url}/state/snapshots"))
            .header("Authorization", "Bearer test-token")
            .send()
            .await
            .expect("list snapshots");
        assert_eq!(list.status(), 200);
        let list_json: Value = list.json().await.expect("json");
        assert_eq!(list_json["snapshots"][0], "snap1");

        // 8. State reset
        let reset = client
            .post(format!("{url}/state/reset"))
            .header("Authorization", "Bearer test-token")
            .json(&json!({ "scope": "all" }))
            .send()
            .await
            .expect("reset");
        assert_eq!(reset.status(), 200);

        let get_after_reset = client
            .get(format!("{url}/state/prefs?name=test_prefs"))
            .header("Authorization", "Bearer test-token")
            .send()
            .await
            .expect("get after reset");
        assert_eq!(get_after_reset.status(), 200);
        let after_reset_json: Value = get_after_reset.json().await.expect("json");
        assert_eq!(after_reset_json["entries"], json!({}));

        // 9. Snapshot restore
        let restore = client
            .post(format!("{url}/state/snapshots/restore"))
            .header("Authorization", "Bearer test-token")
            .json(&json!({ "name": "snap1" }))
            .send()
            .await
            .expect("restore");
        assert_eq!(restore.status(), 200);

        let get_after_restore = client
            .get(format!("{url}/state/prefs?name=test_prefs"))
            .header("Authorization", "Bearer test-token")
            .send()
            .await
            .expect("get after restore");
        assert_eq!(get_after_restore.status(), 200);
        let after_restore_json: Value = get_after_restore.json().await.expect("json");
        assert_eq!(after_restore_json["entries"]["token"], "abc");

        // 10. Snapshot restore not found
        let restore_missing = client
            .post(format!("{url}/state/snapshots/restore"))
            .header("Authorization", "Bearer test-token")
            .json(&json!({ "name": "non_existent" }))
            .send()
            .await
            .expect("restore missing");
        assert_eq!(restore_missing.status(), 404);

        server.stop();
    }

    #[tokio::test]
    async fn test_fake_bridge_error_taxonomy_parity() {
        // 1. Non-state_errors scenario: valid SQL with `invalid` identifier succeeds,
        //    `CREATE INVALID` fails with 400 SQL_ERROR without registering `scratch_db`,
        //    path traversal returns 400 BAD_REQUEST, `corrupt_snapshot` saves & restores
        //    normally, and `unwritable_prefs` returns 500 COMMIT_FAILED.
        let mut server = FakeBridgeServer::start(FakeBridgeConfig {
            scenario_name: "test_state".to_string(),
            root_dir: ".".to_string(),
            port: 0,
            token: "test-token".to_string(),
        })
        .await
        .expect("start fake bridge");
        let url = format!("http://127.0.0.1:{}", server.addr.port());
        // One stable owner: headerless clients are per-connection owners (Map 43),
        // and the fake closes every response, so simulate one MCP client here.
        let client = reqwest::Client::builder()
            .default_headers({
                let mut h = reqwest::header::HeaderMap::new();
                h.insert("x-texure-client-id", "fake-test-client".parse().unwrap());
                h
            })
            .build()
            .unwrap();

        let alias_invalid = client
            .post(format!("{url}/state/db/query"))
            .header("Authorization", "Bearer test-token")
            .json(&json!({ "db": "app_db", "sql": "SELECT 1 AS invalid" }))
            .send()
            .await
            .expect("SELECT 1 AS invalid");
        assert_eq!(alias_invalid.status(), 200);

        let create_invalid = client
            .post(format!("{url}/state/db/exec"))
            .header("Authorization", "Bearer test-token")
            .json(&json!({ "db": "scratch_db", "sql": "CREATE INVALID" }))
            .send()
            .await
            .expect("CREATE INVALID");
        assert_eq!(create_invalid.status(), 400);
        let create_invalid_json: Value = create_invalid.json().await.expect("json");
        assert_eq!(create_invalid_json["error"]["code"], "SQL_ERROR");

        let query_scratch = client
            .post(format!("{url}/state/db/query"))
            .header("Authorization", "Bearer test-token")
            .json(&json!({ "db": "scratch_db", "sql": "SELECT 1" }))
            .send()
            .await
            .expect("query scratch_db");
        assert_eq!(query_scratch.status(), 404);
        let query_scratch_json: Value = query_scratch.json().await.expect("json");
        assert_eq!(query_scratch_json["error"]["code"], "DB_NOT_FOUND");

        let traversal = client
            .post(format!("{url}/state/snapshots/save"))
            .header("Authorization", "Bearer test-token")
            .json(&json!({ "name": "../bad" }))
            .send()
            .await
            .expect("path traversal");
        assert_eq!(traversal.status(), 400);
        let traversal_json: Value = traversal.json().await.expect("json");
        assert_eq!(traversal_json["error"]["code"], "BAD_REQUEST");

        let save_corrupt = client
            .post(format!("{url}/state/snapshots/save"))
            .header("Authorization", "Bearer test-token")
            .json(&json!({ "name": "corrupt_snapshot" }))
            .send()
            .await
            .expect("save corrupt_snapshot outside state_errors");
        assert_eq!(save_corrupt.status(), 200);

        let restore_corrupt = client
            .post(format!("{url}/state/snapshots/restore"))
            .header("Authorization", "Bearer test-token")
            .json(&json!({ "name": "corrupt_snapshot" }))
            .send()
            .await
            .expect("restore corrupt_snapshot outside state_errors");
        assert_eq!(restore_corrupt.status(), 200);

        let commit_fail = client
            .post(format!("{url}/state/prefs"))
            .header("Authorization", "Bearer test-token")
            .json(&json!({ "file": "unwritable_prefs", "set": { "k": "v" } }))
            .send()
            .await
            .expect("commit failed");
        assert_eq!(commit_fail.status(), 500);
        let commit_fail_json: Value = commit_fail.json().await.expect("json");
        assert_eq!(commit_fail_json["error"]["code"], "COMMIT_FAILED");

        server.stop();

        // 2. state_errors scenario: SNAPSHOT_ERROR -> 400, RESTORE_ERROR -> 400.
        let mut err_server = FakeBridgeServer::start(FakeBridgeConfig {
            scenario_name: "state_errors".to_string(),
            root_dir: ".".to_string(),
            port: 0,
            token: "test-token".to_string(),
        })
        .await
        .expect("start state_errors bridge");
        let err_url = format!("http://127.0.0.1:{}", err_server.addr.port());

        let snap_err = client
            .post(format!("{err_url}/state/snapshots/save"))
            .header("Authorization", "Bearer test-token")
            .json(&json!({ "name": "error_snapshot" }))
            .send()
            .await
            .expect("snapshot error");
        assert_eq!(snap_err.status(), 400);
        let snap_err_json: Value = snap_err.json().await.expect("json");
        assert_eq!(snap_err_json["error"]["code"], "SNAPSHOT_ERROR");

        let restore_err = client
            .post(format!("{err_url}/state/snapshots/restore"))
            .header("Authorization", "Bearer test-token")
            .json(&json!({ "name": "corrupt_snapshot" }))
            .send()
            .await
            .expect("restore error");
        assert_eq!(restore_err.status(), 400);
        let restore_err_json: Value = restore_err.json().await.expect("json");
        assert_eq!(restore_err_json["error"]["code"], "RESTORE_ERROR");

        err_server.stop();

        // 3. notification_permissions scenario: NOTIFICATIONS_DISABLED -> 403.
        let mut notif_server = FakeBridgeServer::start(FakeBridgeConfig {
            scenario_name: "notification_permissions".to_string(),
            root_dir: ".".to_string(),
            port: 0,
            token: "test-token".to_string(),
        })
        .await
        .expect("start notification_permissions bridge");
        let notif_url = format!("http://127.0.0.1:{}", notif_server.addr.port());

        let notif_err = client
            .post(format!("{notif_url}/notification/simulate"))
            .header("Authorization", "Bearer test-token")
            .json(&json!({ "title": "Blocked", "body": "Notifications disabled" }))
            .send()
            .await
            .expect("notifications disabled");
        assert_eq!(notif_err.status(), 403);
        let notif_err_json: Value = notif_err.json().await.expect("json");
        assert_eq!(notif_err_json["error"]["code"], "NOTIFICATIONS_DISABLED");

        notif_server.stop();

        // 4. lan_permission_denied scenario: LAN_PERMISSION_DENIED -> 403.
        let mut lnp_server = FakeBridgeServer::start(FakeBridgeConfig {
            scenario_name: "lan_permission_denied".to_string(),
            root_dir: ".".to_string(),
            port: 0,
            token: "test-token".to_string(),
        })
        .await
        .expect("start lan_permission_denied bridge");
        let lnp_url = format!("http://127.0.0.1:{}", lnp_server.addr.port());

        let lnp_err = client
            .get(format!("{lnp_url}/ui-tree"))
            .header("Authorization", "Bearer test-token")
            .send()
            .await
            .expect("lan permission denied");
        assert_eq!(lnp_err.status(), 403);
        let lnp_err_json: Value = lnp_err.json().await.expect("json");
        assert_eq!(lnp_err_json["error"]["code"], "LAN_PERMISSION_DENIED");
        assert!(lnp_err_json["error"]["hint"]
            .as_str()
            .unwrap()
            .contains("ACCESS_LOCAL_NETWORK"));

        lnp_server.stop();
    }

    #[tokio::test]
    async fn test_fake_bridge_ws_upgrade_rejects_non_ws_path() {
        let mut server = FakeBridgeServer::start(FakeBridgeConfig {
            scenario_name: "static_screen".to_string(),
            root_dir: ".".to_string(),
            port: 0,
            token: "test-token".to_string(),
        })
        .await
        .expect("start fake bridge");

        let mut stream = TcpStream::connect(server.addr).await.expect("connect");
        let req = concat!(
            "GET /not-ws HTTP/1.1\r\n",
            "Host: 127.0.0.1\r\n",
            "Connection: Upgrade\r\n",
            "Upgrade: websocket\r\n",
            "Sec-WebSocket-Version: 13\r\n",
            "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n",
            "Authorization: Bearer test-token\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).await.expect("write");
        stream.flush().await.expect("flush");
        let mut buf = Vec::new();
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            stream.read_to_end(&mut buf),
        )
        .await
        .expect("timed out reading 404 response")
        .expect("read 404 response");
        let resp = String::from_utf8_lossy(&buf);
        assert!(resp.starts_with("HTTP/1.1 404 Not Found"), "resp: {resp}");
        assert!(resp.contains("NOT_FOUND"), "resp: {resp}");

        // Unauthenticated WS upgrade on non-/ws path returns 401 AUTH_FAILED before 404.
        let mut unauth_stream = TcpStream::connect(server.addr).await.expect("connect");
        let unauth_req = concat!(
            "GET /not-ws HTTP/1.1\r\n",
            "Host: 127.0.0.1\r\n",
            "Connection: Upgrade\r\n",
            "Upgrade: websocket\r\n",
            "Sec-WebSocket-Version: 13\r\n",
            "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        );
        unauth_stream
            .write_all(unauth_req.as_bytes())
            .await
            .expect("write unauth");
        unauth_stream.flush().await.expect("flush unauth");
        let mut unauth_buf = Vec::new();
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            unauth_stream.read_to_end(&mut unauth_buf),
        )
        .await
        .expect("timed out reading 401 response")
        .expect("read 401 response");
        let unauth_resp = String::from_utf8_lossy(&unauth_buf);
        assert!(
            unauth_resp.starts_with("HTTP/1.1 401 Unauthorized"),
            "resp: {unauth_resp}"
        );
        assert!(unauth_resp.contains("AUTH_FAILED"), "resp: {unauth_resp}");

        server.stop();
    }

    #[tokio::test]
    async fn test_fake_bridge_health_bypasses_busy_and_lock_release() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
        let mut busy = FakeBridgeServer::start(FakeBridgeConfig {
            scenario_name: "busy_second_client".to_string(),
            root_dir: root.to_string(),
            port: 0,
            token: "test-token".to_string(),
        })
        .await
        .expect("start busy fake bridge");
        let http = reqwest::Client::new();
        let resp = http
            .get(format!("http://127.0.0.1:{}/health", busy.addr.port()))
            .header("Authorization", "Bearer test-token")
            .send()
            .await
            .expect("GET /health on busy scenario");
        assert_eq!(resp.status().as_u16(), 200);
        let body: Value = resp.json().await.expect("health json");
        assert_eq!(body["ok"], true);
        assert_eq!(body["rev"], 42);
        busy.stop();

        let mut locked = FakeBridgeServer::start(FakeBridgeConfig {
            scenario_name: "static_screen".to_string(),
            root_dir: root.to_string(),
            port: 0,
            token: "test-token".to_string(),
        })
        .await
        .expect("start static fake bridge");
        let base = format!("http://127.0.0.1:{}", locked.addr.port());
        let lock_resp = http
            .get(format!("{base}/ui-tree"))
            .header("Authorization", "Bearer test-token")
            .header("X-Texure-Client-Id", "owner-a")
            .send()
            .await
            .expect("owner-a acquire lock");
        assert_eq!(lock_resp.status().as_u16(), 200);

        let health_resp = http
            .get(format!("{base}/health"))
            .header("Authorization", "Bearer test-token")
            .header("X-Texure-Client-Id", "health-b")
            .send()
            .await
            .expect("health-b probe while locked");
        assert_eq!(health_resp.status().as_u16(), 200);

        // Headerless GET /health with matching Remote-Addr must not release owner-a's lock.
        let headerless_health = http
            .get(format!("{base}/health"))
            .header("Authorization", "Bearer test-token")
            .header("Remote-Addr", "owner-a")
            .send()
            .await
            .expect("headerless health");
        assert_eq!(headerless_health.status().as_u16(), 200);

        let contender = http
            .get(format!("{base}/ui-tree"))
            .header("Authorization", "Bearer test-token")
            .header("X-Texure-Client-Id", "contender-c")
            .send()
            .await
            .expect("contender should still see 409");
        assert_eq!(contender.status().as_u16(), 409);
        locked.stop();
    }
}

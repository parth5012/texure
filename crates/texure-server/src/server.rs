use crate::bridge_client::{BridgeCallError, BridgeClient};
use crate::router::{RouteError, TunnelRouter};
use crate::transport::{
    resolve_transport_excluding_any_with_kind, resolve_transport_with_kind, SelectedTransport,
    Transport,
};
use crate::tunnel_server::TunnelHandle;
use crate::wait_for::execute_wait_for;
use crate::ws_supervisor::WsSupervisor;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use texure_contract::bridge::{KeyPressRequest, TapRequest, TypeRequest};
use texure_contract::error::ErrorCode;
use texure_contract::rpc::{JsonRpcError, JsonRpcRequest, JsonRpcResponse};
use texure_contract::tools::{
    tool_annotations, tool_output_schema, CallToolResult, DeviceTreeParams, KeyPressParams,
    ScreenshotParams, TapParams, TypeParams, WaitForParams, FROZEN_TOOL_NAMES,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use tracing::{debug, info};

/// A cached direct bridge plus the reconnect task that must be cancelled when
/// the resolved target changes.
type CachedBridge = (BridgeClient, WsSupervisor, JoinHandle<()>);

static NEXT_CLIENT_ID: AtomicU64 = AtomicU64::new(1);

/// Collision-resistant per-instance client identity: pid+seq alone collide
/// across hosts/PID namespaces (two independent MCP servers would share
/// bridge single-flight ownership instead of BUSY). A 128-bit CSPRNG suffix
/// keeps instances distinct while the ID stays stable for the instance's
/// lifetime, so direct<->tunnel failover preserves ownership. If the OS
/// CSPRNG is unavailable there is no safe fallback identity, so this fails
/// fast instead of minting a guessable/colliding ID.
fn new_client_id(seq: u64) -> String {
    let mut entropy = [0u8; 16];
    let result = getrandom::fill(&mut entropy).ok().map(|()| entropy);
    client_id_from_entropy(seq, result)
}

fn client_id_from_entropy(seq: u64, entropy: Option<[u8; 16]>) -> String {
    let entropy = entropy
        .expect("OS CSPRNG unavailable: cannot mint a collision-resistant MCP client identity");
    let pid = std::process::id();
    let mut suffix = String::with_capacity(32);
    for b in entropy {
        suffix.push_str(&format!("{b:02x}"));
    }
    format!("texure-mcp-{pid}-{seq}-{suffix}")
}

/// Stdio MCP server state.
pub struct McpServer {
    pub custom_config_path: Option<PathBuf>,
    pub profile_override: Option<String>,
    /// Stable client identity shared across direct HTTP and Companion tunnel
    /// requests so transport failover preserves bridge single-flight ownership.
    client_id: String,
    /// Cached direct bridge, keyed by resolved config. The client itself is
    /// built by the resolver (so config errors fall over to the next
    /// transport); the cache keeps one WS supervisor task alive per target and
    /// aborts the previous task when the target changes.
    bridge: Arc<Mutex<Option<CachedBridge>>>,
    /// Connected reverse-tunnel companion, when `--enable-tunnel` is used.
    /// `None` keeps the plain stdio / direct-LAN behavior unchanged.
    tunnel: Option<TunnelHandle>,
    /// Whether to probe for STOPPED state and trigger shizuku_start_app before calls.
    lifecycle_probe: bool,
    /// A call or live socket dropped: check `GET /last-crash` on the next
    /// call before executing it (map #223, #231).
    pending_crash_check: Arc<AtomicBool>,
    /// Highest crash-bundle timestamp already surfaced, so one bundle
    /// becomes one `APP_CRASHED` result and is never repeated.
    last_crash_seen: Arc<AtomicU64>,
}

impl McpServer {
    pub fn new(custom_config_path: Option<PathBuf>, profile_override: Option<String>) -> Self {
        let seq = NEXT_CLIENT_ID.fetch_add(1, Ordering::Relaxed);
        Self {
            custom_config_path,
            profile_override,
            client_id: new_client_id(seq),
            bridge: Arc::new(Mutex::new(None)),
            tunnel: None,
            lifecycle_probe: false,
            pending_crash_check: Arc::new(AtomicBool::new(false)),
            last_crash_seen: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Attach the reverse tunnel handle. Tool calls route through the
    /// companion whenever it is connected; the fallback target is chosen by
    /// `[network].transport_order` (default LAN direct, then Tailscale) per
    /// behavior-spec BB-R12.
    pub fn with_tunnel(mut self, handle: TunnelHandle) -> Self {
        self.tunnel = Some(handle);
        self
    }

    /// Opt in to the best-effort STOPPED-state probe + `shizuku_start_app`
    /// trigger before tunneled tool calls. Off by default: the companion must
    /// publish a `device_state` RPC (tracked in DECISIONS.md).
    pub fn with_lifecycle_probe(mut self) -> Self {
        self.lifecycle_probe = true;
        self
    }

    /// Run the main stdin / stdout JSON-RPC 2.0 loop.
    pub async fn run_stdio(&self) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let stdin = tokio::io::stdin();
        let mut stdout = tokio::io::stdout();
        let mut reader = BufReader::new(stdin).lines();

        debug!("McpServer listening on standard I/O...");

        while let Some(line) = reader.next_line().await? {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }

            // Unparseable JSON is -32700; valid JSON that fails to form a
            // 2.0 request is -32600 (JsonRpcError::invalid_request()).
            let parsed: Value = match serde_json::from_str(trimmed) {
                Ok(v) => v,
                Err(_) => {
                    let err_resp = JsonRpcResponse::error(None, JsonRpcError::parse_error());
                    let mut out = serde_json::to_string(&err_resp)?;
                    out.push('\n');
                    stdout.write_all(out.as_bytes()).await?;
                    stdout.flush().await?;
                    continue;
                }
            };

            let request: JsonRpcRequest = match serde_json::from_value::<JsonRpcRequest>(parsed) {
                Ok(req) if req.jsonrpc == "2.0" => req,
                Ok(_) | Err(_) => {
                    let err_resp = JsonRpcResponse::error(None, JsonRpcError::invalid_request());
                    let mut out = serde_json::to_string(&err_resp)?;
                    out.push('\n');
                    stdout.write_all(out.as_bytes()).await?;
                    stdout.flush().await?;
                    continue;
                }
            };

            // Notifications have no id member and must not receive a response per JSON-RPC 2.0
            let req_id = match request.id {
                Some(ref id) => id.clone(),
                None => {
                    debug!("Notification received: {}", request.method);
                    continue;
                }
            };

            let response = self
                .handle_request(Some(req_id.clone()), &request.method, request.params)
                .await;

            if let Some(resp) = response {
                let mut out = serde_json::to_string(&resp)?;
                out.push('\n');
                stdout.write_all(out.as_bytes()).await?;
                stdout.flush().await?;
            }
        }

        info!("Stdin closed; McpServer shutting down cleanly.");
        Ok(())
    }

    async fn handle_request(
        &self,
        id: Option<Value>,
        method: &str,
        params: Option<Value>,
    ) -> Option<JsonRpcResponse> {
        let params_val = params.unwrap_or(Value::Null);

        match method {
            "initialize" => {
                let protocol_version = match params_val.get("protocolVersion") {
                    Some(Value::String(s)) => match s.as_str() {
                        "2024-11-05" => "2024-11-05",
                        "2025-06-18" => "2025-06-18",
                        unsupported => {
                            return Some(JsonRpcResponse::error(
                                id,
                                JsonRpcError::invalid_params(&format!(
                                    "Unsupported protocol version: {unsupported}. Supported: 2024-11-05, 2025-06-18"
                                )),
                            ));
                        }
                    },
                    Some(non_str) => {
                        return Some(JsonRpcResponse::error(
                            id,
                            JsonRpcError::invalid_params(&format!(
                                "Unsupported protocol version: {non_str}. Supported: 2024-11-05, 2025-06-18"
                            )),
                        ));
                    }
                    None => "2024-11-05",
                };
                let result = serde_json::json!({
                    "protocolVersion": protocol_version,
                    "capabilities": {
                        "tools": {}
                    },
                    "serverInfo": {
                        "name": "texure-server",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                });
                Some(JsonRpcResponse::success(id, result))
            }
            "ping" => Some(JsonRpcResponse::success(id, serde_json::json!({}))),
            "tools/list" => {
                let tools = self.list_tools();
                let result = serde_json::json!({ "tools": tools });
                Some(JsonRpcResponse::success(id, result))
            }
            "tools/call" => match self.call_tool(params_val).await {
                Ok(tool_result) => {
                    let val = serde_json::to_value(&tool_result).unwrap_or(Value::Null);
                    Some(JsonRpcResponse::success(id, val))
                }
                Err(rpc_err) => Some(JsonRpcResponse::error(id, rpc_err)),
            },
            _ => Some(JsonRpcResponse::error(
                id,
                JsonRpcError::method_not_found(method),
            )),
        }
    }

    fn list_tools(&self) -> Vec<Value> {
        vec![
            serde_json::json!({
                "name": "device_tree",
                "description": "Fetches accessibility/view hierarchy tree of the active Android window",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "max_depth": { "type": "integer", "description": "Maximum tree traversal depth" },
                        "subtree": { "type": "string", "description": "Optional subtree node id" },
                        "verbose": { "type": "boolean", "description": "Return full error payload on error" }
                    }
                },
                "outputSchema": tool_output_schema("device_tree"),
                "annotations": tool_annotations("device_tree")
            }),
            serde_json::json!({
                "name": "tap",
                "description": "Tap an Android UI node by id with rev check",
                "inputSchema": {
                    "type": "object",
                    "required": ["rev"],
                    "properties": {
                        "node": { "type": "integer" },
                        "index": { "type": "integer" },
                        "hash": { "type": "string", "description": "Optional semantic node hash from device_tree" },
                        "rev": { "type": "integer" },
                        "verbose": { "type": "boolean" }
                    }
                },
                "outputSchema": tool_output_schema("tap"),
                "annotations": tool_annotations("tap")
            }),
            serde_json::json!({
                "name": "type",
                "description": "Type text into an editable Android node",
                "inputSchema": {
                    "type": "object",
                    "required": ["text", "rev"],
                    "properties": {
                        "node": { "type": "integer" },
                        "index": { "type": "integer" },
                        "hash": { "type": "string", "description": "Optional semantic node hash from device_tree" },
                        "text": { "type": "string" },
                        "rev": { "type": "integer" },
                        "verbose": { "type": "boolean" }
                    }
                },
                "outputSchema": tool_output_schema("type"),
                "annotations": tool_annotations("type")
            }),
            serde_json::json!({
                "name": "keypress",
                "description": "Send a key event (ENTER, BACK, DEL, TAB)",
                "inputSchema": {
                    "type": "object",
                    "required": ["key"],
                    "properties": {
                        "key": { "type": "string", "enum": ["ENTER", "BACK", "DEL", "TAB"] },
                        "verbose": { "type": "boolean" }
                    }
                },
                "outputSchema": tool_output_schema("keypress"),
                "annotations": tool_annotations("keypress")
            }),
            serde_json::json!({
                "name": "screenshot",
                "description": "Capture screenshot of the active window",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "scale": { "type": "number", "enum": [0.25, 0.5, 1.0] },
                        "verbose": { "type": "boolean" }
                    }
                },
                "outputSchema": tool_output_schema("screenshot"),
                "annotations": tool_annotations("screenshot")
            }),
            serde_json::json!({
                "name": "wait_for",
                "description": "Wait for a UI condition to be satisfied",
                "inputSchema": {
                    "type": "object",
                    "required": ["where", "value"],
                    "properties": {
                        "where": { "type": "string", "enum": ["text", "tag", "visible", "hidden"] },
                        "value": { "type": "string" },
                        "timeout": { "type": "integer", "maximum": 30 },
                        "verbose": { "type": "boolean" }
                    }
                },
                "outputSchema": tool_output_schema("wait_for"),
                "annotations": tool_annotations("wait_for")
            }),
        ]
    }

    /// Execute a `tools/call`. Protocol-level problems (unknown tool, malformed
    /// arguments) are `Err` and surface as JSON-RPC -32602; tool outcomes —
    /// including bridge failures — are `Ok(CallToolResult)`.
    pub(crate) async fn call_tool(&self, params: Value) -> Result<CallToolResult, JsonRpcError> {
        let name = params
            .get("name")
            .and_then(|n| n.as_str())
            .ok_or_else(|| JsonRpcError::invalid_params("missing tool name"))?;
        let args = params
            .get("arguments")
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or(serde_json::json!({}));
        let verbose = args
            .get("verbose")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        if !FROZEN_TOOL_NAMES.contains(&name) {
            return Err(JsonRpcError::invalid_params(&format!(
                "Unknown tool: {name}"
            )));
        }

        // Parse arguments BEFORE initializing the bridge: a malformed call
        // must yield -32602 even when no device is configured.
        let parsed = parse_tool_args(name, args)?;

        // Resolve transports in declared priority order (default:
        // reverse_ws -> lan_direct -> tailscale). A connected companion still
        // wins by default; config can reorder or skip candidates (BB-R12).
        let (selected, selected_kind) = match resolve_transport_with_kind(
            self.tunnel.as_ref(),
            self.custom_config_path.as_deref(),
            self.profile_override.as_deref(),
            Some(&self.client_id),
        )
        .await
        {
            Ok(selected) => selected,
            Err(failure) => {
                return Ok(CallToolResult::error(
                    failure.code,
                    Some(&failure.message),
                    verbose,
                    None,
                ));
            }
        };

        let mut excluded: Vec<Transport> = Vec::new();
        let ((bridge, ws), direct_kind) = match selected {
            SelectedTransport::ReverseWs(handle) => {
                let mut router = TunnelRouter::new(handle).with_client_id(&self.client_id);
                if self.lifecycle_probe {
                    router = router.with_lifecycle_probe();
                }
                match router.route_transport(name, &parsed, verbose).await {
                    Ok(result) => return Ok(result),
                    Err(RouteError::Tool(result)) => return Ok(result),
                    Err(RouteError::Transport(error)) => {
                        // The app may have crashed behind the tunnel: the
                        // direct /last-crash route is checked on the next
                        // direct call (the companion has no crash RPC yet).
                        if matches!(error.code(), ErrorCode::Offline | ErrorCode::BridgeStopped) {
                            self.pending_crash_check.store(true, Ordering::SeqCst);
                        }
                        // A timeout means the companion may have executed the
                        // call before its reply was lost. Only retry on a
                        // target with a revision guard (tap/type) or a
                        // side-effect-free read; `keypress` has no rev, so a
                        // retry could double-fire. Return OFFLINE for it.
                        if name == "keypress" {
                            return Ok(CallToolResult::error(
                                error.code(),
                                Some(&error.to_string()),
                                verbose,
                                None,
                            ));
                        }
                        // The tunnel is connected but unusable (timeout, drop,
                        // heartbeat lapse). transport_order.json declares
                        // fallback_on these failures, so re-resolve without the
                        // dead tunnel instead of returning OFFLINE prematurely.
                        excluded.push(Transport::ReverseWs);
                        let fallback = resolve_transport_excluding_any_with_kind(
                            self.tunnel.as_ref(),
                            self.custom_config_path.as_deref(),
                            self.profile_override.as_deref(),
                            &excluded,
                            Some(&self.client_id),
                        )
                        .await;
                        match fallback {
                            Ok((SelectedTransport::Direct(client), fb_kind)) => {
                                (self.get_or_init_bridge(client).await, fb_kind)
                            }
                            _ => {
                                return Ok(CallToolResult::error(
                                    error.code(),
                                    Some(&error.to_string()),
                                    verbose,
                                    None,
                                ));
                            }
                        }
                    }
                }
            }
            SelectedTransport::Direct(client) => {
                (self.get_or_init_bridge(client).await, selected_kind)
            }
        };

        // After a dropped call or live socket, check whether the app left a
        // crash/ANR bundle before executing anything new (no side effects).
        let pending_crash = self.pending_crash_check.swap(false, Ordering::SeqCst);
        let socket_dropped = ws.take_disconnected();
        if pending_crash || socket_dropped {
            if let Some(result) = self.check_crash(&bridge, verbose).await {
                return Ok(result);
            }
        }

        match execute_direct_call(&parsed, &bridge, &ws, verbose).await {
            Ok(res) => Ok(res),
            Err(err) => {
                if matches!(err.code, ErrorCode::Offline | ErrorCode::BridgeStopped) {
                    // The app may have crashed: check on the next call, after
                    // it reconnects (a dead process cannot answer now).
                    self.pending_crash_check.store(true, Ordering::SeqCst);
                }
                // Symmetric Direct -> next configured transport failover on
                // OFFLINE or LAN_PERMISSION_DENIED for reads / rev-guarded calls.
                // Never retry `keypress` (no rev guard).
                if name != "keypress"
                    && matches!(
                        err.code,
                        ErrorCode::Offline | ErrorCode::LanPermissionDenied
                    )
                {
                    tracing::warn!(
                        tool = name,
                        code = %err.code,
                        transport = ?direct_kind,
                        "Direct transport call failed; attempting failover to remaining configured transports"
                    );
                    excluded.push(direct_kind);
                    while let Ok((fallback, fb_kind)) = resolve_transport_excluding_any_with_kind(
                        self.tunnel.as_ref(),
                        self.custom_config_path.as_deref(),
                        self.profile_override.as_deref(),
                        &excluded,
                        Some(&self.client_id),
                    )
                    .await
                    {
                        excluded.push(fb_kind);
                        match fallback {
                            SelectedTransport::ReverseWs(handle) => {
                                let mut router =
                                    TunnelRouter::new(handle).with_client_id(&self.client_id);
                                if self.lifecycle_probe {
                                    router = router.with_lifecycle_probe();
                                }
                                match router.route_transport(name, &parsed, verbose).await {
                                    Ok(result) | Err(RouteError::Tool(result)) => {
                                        return Ok(result);
                                    }
                                    Err(RouteError::Transport(error)) => {
                                        if matches!(
                                            error.code(),
                                            ErrorCode::Offline | ErrorCode::BridgeStopped
                                        ) {
                                            self.pending_crash_check.store(true, Ordering::SeqCst);
                                        }
                                        continue;
                                    }
                                }
                            }
                            SelectedTransport::Direct(fb_client) => {
                                let (fb_bridge, fb_ws) = self.get_or_init_bridge(fb_client).await;
                                match execute_direct_call(&parsed, &fb_bridge, &fb_ws, verbose)
                                    .await
                                {
                                    Ok(res) => return Ok(res),
                                    Err(fb_err)
                                        if matches!(
                                            fb_err.code,
                                            ErrorCode::Offline | ErrorCode::LanPermissionDenied
                                        ) =>
                                    {
                                        if fb_err.code == ErrorCode::Offline {
                                            self.pending_crash_check.store(true, Ordering::SeqCst);
                                        }
                                        continue;
                                    }
                                    Err(fb_err) => {
                                        if matches!(
                                            fb_err.code,
                                            ErrorCode::Offline | ErrorCode::BridgeStopped
                                        ) {
                                            self.pending_crash_check.store(true, Ordering::SeqCst);
                                        }
                                        return Ok(fb_err.to_mcp_result(
                                            verbose,
                                            &fb_bridge.config.url,
                                            fb_ws.is_connected(),
                                        ));
                                    }
                                }
                            }
                        }
                    }
                }
                Ok(err.to_mcp_result(verbose, &bridge.config.url, ws.is_connected()))
            }
        }
    }

    /// Fetch a crash bundle if it is newer than the last surfaced one and
    /// turn it into an `APP_CRASHED` tool result. Failures are logged at debug
    /// level and keep the pending flag set, so the check retries once the
    /// bridge is reachable again; the original tool call still proceeds.
    async fn check_crash(&self, bridge: &BridgeClient, verbose: bool) -> Option<CallToolResult> {
        let bundle = match bridge.get_last_crash().await {
            Ok(Some(bundle)) => bundle,
            Ok(None) => return None,
            Err(error) => {
                tracing::debug!(error = ?error, "crash check failed; will retry on a later call");
                self.pending_crash_check.store(true, Ordering::SeqCst);
                return None;
            }
        };
        let timestamp = bundle.get("timestamp").and_then(Value::as_u64).unwrap_or(0);
        if timestamp == 0 || timestamp <= self.last_crash_seen.load(Ordering::SeqCst) {
            return None;
        }
        self.last_crash_seen.store(timestamp, Ordering::SeqCst);
        Some(crash_tool_result(&bundle, verbose))
    }

    /// Reuse the cached WS supervisor when the resolved target is unchanged;
    /// otherwise spawn one for the new target (LAN or Tailscale).
    async fn get_or_init_bridge(&self, client: BridgeClient) -> (BridgeClient, WsSupervisor) {
        let mut guard = self.bridge.lock().await;
        if let Some((ref cached_client, ref cached_ws, _)) = *guard {
            if cached_client.config == client.config {
                return (client, cached_ws.clone());
            }
        }

        let ws = WsSupervisor::new(client.config.clone());
        let task = ws.spawn();
        // Config is re-read per call, so a target change must not leave the
        // old supervisor's infinite reconnect loop dialing the stale URL.
        if let Some((_, old_ws, old_task)) = guard.replace((client.clone(), ws.clone(), task)) {
            // A drop on the old target must not be lost when the supervisor
            // is replaced: carry it into the pending crash check.
            if old_ws.take_disconnected() {
                self.pending_crash_check.store(true, Ordering::SeqCst);
            }
            old_task.abort();
        }
        (client, ws)
    }
}

async fn execute_direct_call(
    parsed: &ToolArgs,
    bridge: &BridgeClient,
    ws: &WsSupervisor,
    verbose: bool,
) -> Result<CallToolResult, BridgeCallError> {
    match parsed {
        ToolArgs::DeviceTree(dt_params) => {
            let tree = bridge
                .get_ui_tree(dt_params.max_depth, dt_params.subtree.as_deref())
                .await?;
            let text = serde_json::to_string(&tree).unwrap_or_default();
            Ok(CallToolResult::success_text(text))
        }
        ToolArgs::Tap(tap_params) => {
            let mut req = TapRequest::new(tap_params.rev);
            if let Some(n) = tap_params.node {
                req = req.with_node(n);
            }
            if let Some(i) = tap_params.index {
                req = req.with_index(i);
            }
            if let Some(ref h) = tap_params.hash {
                req = req.with_hash(h.clone());
            }
            let resp = bridge.tap(&req).await?;
            let text = serde_json::to_string(&resp).unwrap_or_default();
            Ok(CallToolResult::success_text(text))
        }
        ToolArgs::TypeText(type_params) => {
            let mut req = TypeRequest::new(type_params.text.clone(), type_params.rev);
            if let Some(n) = type_params.node {
                req = req.with_node(n);
            }
            if let Some(i) = type_params.index {
                req = req.with_index(i);
            }
            if let Some(ref h) = type_params.hash {
                req = req.with_hash(h.clone());
            }
            let resp = bridge.type_text(&req).await?;
            let text = serde_json::to_string(&resp).unwrap_or_default();
            Ok(CallToolResult::success_text(text))
        }
        ToolArgs::KeyPress(key_params) => {
            let req = KeyPressRequest::new(key_params.key);
            let resp = bridge.keypress(&req).await?;
            let text = serde_json::to_string(&resp).unwrap_or_default();
            Ok(CallToolResult::success_text(text))
        }
        ToolArgs::Screenshot(ss_params) => {
            let bytes = bridge.screenshot(ss_params.scale).await?;
            let base64_png = BASE64.encode(&bytes);
            let scale = ss_params.scale.unwrap_or(0.5);
            let mut res = CallToolResult::success_image_with_meta(
                base64_png,
                "image/png",
                bytes.len(),
                scale,
            );
            if verbose {
                let meta = serde_json::json!({
                    "bytes_length": bytes.len(),
                    "scale": scale,
                });
                res.content.push(texure_contract::tools::McpContent::text(
                    serde_json::to_string(&meta).unwrap_or_default(),
                ));
            }
            Ok(res)
        }
        ToolArgs::WaitFor(wf_params) => execute_wait_for(wf_params, bridge, ws).await,
    }
}

/// Render a crash bundle as the agent-facing `APP_CRASHED` tool error. The
/// one-liner names the bundle kind, the last tree and the top stack line; the
/// verbose form embeds the full bundle for self-diagnosis.
fn crash_tool_result(bundle: &Value, verbose: bool) -> CallToolResult {
    let kind = bundle
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("crash");
    let stack = bundle
        .get("stack_trace")
        .and_then(Value::as_str)
        .unwrap_or("");
    let first_line = stack
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("no stack trace");
    let tree_desc = bundle
        .get("last_tree")
        .filter(|tree| !tree.is_null())
        .map(|tree| {
            let window = tree
                .get("window")
                .and_then(Value::as_str)
                .unwrap_or("unknown window");
            let rev = tree.get("rev").and_then(Value::as_u64).unwrap_or(0);
            format!("{window} rev {rev}")
        })
        .unwrap_or_else(|| "no tree".to_string());
    let message = format!("{kind} during last action ({tree_desc}): {first_line}");

    let code = ErrorCode::AppCrashed;
    if !verbose {
        return CallToolResult::error(code, Some(&message), false, None);
    }
    let full = serde_json::json!({
        "error": {
            "code": code.as_str(),
            "message": message,
            "hint": code.agent_hint(),
        },
        "crash_bundle": bundle,
    });
    CallToolResult::error(code, Some(&message), true, Some(&full))
}

/// Parsed, validated arguments for one of the 6 frozen tools.
pub(crate) enum ToolArgs {
    DeviceTree(DeviceTreeParams),
    Tap(TapParams),
    TypeText(TypeParams),
    KeyPress(KeyPressParams),
    Screenshot(ScreenshotParams),
    WaitFor(WaitForParams),
}

pub(crate) fn parse_tool_args(name: &str, args: Value) -> Result<ToolArgs, JsonRpcError> {
    let invalid = |e: serde_json::Error| {
        JsonRpcError::invalid_params(&format!("Invalid {name} arguments: {e}"))
    };
    match name {
        "device_tree" => Ok(ToolArgs::DeviceTree(
            serde_json::from_value(args).map_err(invalid)?,
        )),
        "tap" => Ok(ToolArgs::Tap(
            serde_json::from_value(args).map_err(invalid)?,
        )),
        "type" => Ok(ToolArgs::TypeText(
            serde_json::from_value(args).map_err(invalid)?,
        )),
        "keypress" => Ok(ToolArgs::KeyPress(
            serde_json::from_value(args).map_err(invalid)?,
        )),
        "screenshot" => {
            let p: ScreenshotParams = serde_json::from_value(args).map_err(invalid)?;
            if let Some(s) = p.scale {
                let known =
                    (s - 0.25).abs() < 0.01 || (s - 0.5).abs() < 0.01 || (s - 1.0).abs() < 0.01;
                if !known {
                    return Err(JsonRpcError::invalid_params(
                        "screenshot scale must be one of 0.25, 0.5, 1.0",
                    ));
                }
            }
            Ok(ToolArgs::Screenshot(p))
        }
        "wait_for" => {
            let p: WaitForParams = serde_json::from_value(args).map_err(invalid)?;
            p.validate().map_err(JsonRpcError::invalid_params)?;
            Ok(ToolArgs::WaitFor(p))
        }
        _ => Err(JsonRpcError::invalid_params(&format!(
            "Unknown tool: {name}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_client_ids_are_unique_per_instance_and_collision_resistant() {
        // Independent instances must not share bridge single-flight ownership
        // (pid+seq alone collide across hosts/PID namespaces); each instance
        // keeps one stable ID for its lifetime (failover continuity).
        let a = McpServer::new(None, None);
        let b = McpServer::new(None, None);
        assert_ne!(a.client_id, b.client_id);
        for id in [&a.client_id, &b.client_id] {
            assert!(id.starts_with("texure-mcp-"), "id was: {id}");
            // 128-bit random suffix: last segment is 32 lowercase hex chars.
            let suffix = id.rsplit('-').next().expect("suffix");
            assert_eq!(suffix.len(), 32, "id was: {id}");
            assert!(
                suffix
                    .chars()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
                "id was: {id}"
            );
        }
        assert_eq!(a.client_id, a.client_id.clone());
    }

    #[test]
    fn test_client_id_from_entropy_distinguishes_entropy_and_panics_without_it() {
        // Same pid+seq, different entropy -> different identities (the
        // cross-host/PID-namespace collision case).
        let a = client_id_from_entropy(7, Some([0u8; 16]));
        let b = client_id_from_entropy(7, Some([1u8; 16]));
        assert_ne!(a, b);
        assert_eq!(a, client_id_from_entropy(7, Some([0u8; 16])));
    }

    #[test]
    #[should_panic(expected = "OS CSPRNG unavailable")]
    fn test_client_id_from_entropy_panics_when_csprng_unavailable() {
        let _ = client_id_from_entropy(7, None);
    }

    #[tokio::test]
    async fn test_server_initialize_and_tools_list() {
        let server = McpServer::new(None, None);

        let init_resp = server
            .handle_request(Some(Value::from(1)), "initialize", None)
            .await
            .expect("init response");

        assert_eq!(init_resp.id, Some(Value::from(1)));
        let result = init_resp.result.expect("result");
        assert_eq!(result["protocolVersion"], "2024-11-05");
        assert_eq!(result["serverInfo"]["name"], "texure-server");

        let tools_resp = server
            .handle_request(Some(Value::from(2)), "tools/list", None)
            .await
            .expect("tools list response");
        let tools = tools_resp.result.expect("tools result")["tools"]
            .as_array()
            .cloned()
            .expect("tools array");
        assert_eq!(tools.len(), 6);

        let tool_names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
        assert_eq!(
            tool_names,
            vec![
                "device_tree",
                "tap",
                "type",
                "keypress",
                "screenshot",
                "wait_for"
            ]
        );
    }

    #[test]
    fn test_server_no_config_error_response() {
        // Clear any env vars that might resolve (serialized with other
        // env-mutating tests in this binary). Sync test + block_on so the
        // env lock is never held across an await (clippy await_holding_lock).
        let _env = crate::test_env_lock::lock();
        std::env::remove_var("TEXURE_URL");
        std::env::remove_var("TEXURE_TOKEN");

        let server = McpServer::new(Some(PathBuf::from("/nonexistent/texure_config.toml")), None);
        let call_params = serde_json::json!({
            "name": "device_tree",
            "arguments": {}
        });

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let resp = rt
            .block_on(async {
                server
                    .handle_request(Some(Value::from(3)), "tools/call", Some(call_params))
                    .await
            })
            .expect("tool call response");

        let result = resp.result.expect("tool call result");
        assert_eq!(result["isError"], true);
        let text = result["content"][0]["text"].as_str().expect("error text");
        assert!(text.contains("NO_CONFIG: no config file or env vars"));
    }

    #[tokio::test]
    async fn test_server_initialize_negotiation() {
        let server = McpServer::new(None, None);

        // Explicit 2025-06-18
        let init_params = serde_json::json!({ "protocolVersion": "2025-06-18" });
        let resp = server
            .handle_request(Some(Value::from(1)), "initialize", Some(init_params))
            .await
            .expect("init response");
        let result = resp.result.expect("result");
        assert_eq!(result["protocolVersion"], "2025-06-18");
        assert_eq!(result["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));

        // Unsupported version returns -32602
        let bad_params = serde_json::json!({ "protocolVersion": "2099-01-01" });
        let bad_resp = server
            .handle_request(Some(Value::from(2)), "initialize", Some(bad_params))
            .await
            .expect("error response");
        assert!(bad_resp.error.is_some());
        assert_eq!(bad_resp.error.unwrap().code, -32602);

        // tools/call with explicit "arguments": null is treated like arguments: {}
        let null_args_params = serde_json::json!({
            "name": "device_tree",
            "arguments": serde_json::Value::Null
        });
        let call_res = server
            .handle_request(Some(Value::from(3)), "tools/call", Some(null_args_params))
            .await
            .expect("response");
        assert!(call_res.result.is_some());
    }

    #[test]
    fn test_server_verbose_vs_one_line_error_and_stays_alive() {
        let _env = crate::test_env_lock::lock();
        std::env::remove_var("TEXURE_URL");
        std::env::remove_var("TEXURE_TOKEN");

        let server = McpServer::new(Some(PathBuf::from("/nonexistent/texure_config.toml")), None);
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");

        rt.block_on(async {
            // 1. verbose: false -> one-line CODE: message; hint
            let one_line_resp = server
                .handle_request(
                    Some(Value::from(1)),
                    "tools/call",
                    Some(serde_json::json!({
                        "name": "device_tree",
                        "arguments": { "verbose": false }
                    })),
                )
                .await
                .expect("one-line response");
            let one_line_res = one_line_resp.result.expect("result");
            assert_eq!(one_line_res["isError"], true);
            let text = one_line_res["content"][0]["text"].as_str().unwrap();
            assert!(!text.contains('\n'));
            assert!(text.starts_with("NO_CONFIG: "));
            assert!(text.contains(texure_contract::error::ErrorCode::NoConfig.agent_hint()));

            // 2. verbose: true -> full JSON
            let verbose_resp = server
                .handle_request(
                    Some(Value::from(2)),
                    "tools/call",
                    Some(serde_json::json!({
                        "name": "screenshot",
                        "arguments": { "verbose": true }
                    })),
                )
                .await
                .expect("verbose response");
            let verbose_res = verbose_resp.result.expect("result");
            assert_eq!(verbose_res["isError"], true);
            let vtext = verbose_res["content"][0]["text"].as_str().unwrap();
            let parsed: Value = serde_json::from_str(vtext).expect("valid JSON in verbose mode");
            assert_eq!(parsed["error"]["code"], "NO_CONFIG");
            assert_eq!(
                parsed["error"]["hint"],
                texure_contract::error::ErrorCode::NoConfig.agent_hint()
            );

            // 3. Server remains alive and serves subsequent requests
            let ping_resp = server
                .handle_request(Some(Value::from(3)), "ping", None)
                .await
                .expect("ping after errors");
            assert!(ping_resp.error.is_none());
            assert_eq!(ping_resp.result, Some(serde_json::json!({})));
        });
    }

    #[test]
    fn test_direct_failover_routes_reads_but_never_retries_keypress() {
        use futures_util::{SinkExt, StreamExt};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;
        use tokio_tungstenite::tungstenite::Message;

        let _env = crate::test_env_lock::lock();
        std::env::remove_var("TEXURE_URL");
        std::env::remove_var("TEXURE_TOKEN");

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");

        rt.block_on(async {
            let denied_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let denied_port = denied_listener.local_addr().expect("addr").port();
            let denied_task = tokio::spawn(async move {
                while let Ok((mut stream, _)) = denied_listener.accept().await {
                    let mut buf = [0u8; 1024];
                    let _ = stream.read(&mut buf).await;
                    let body = r#"{"error":{"code":"LAN_PERMISSION_DENIED","message":"local network permission denied","hint":"grant ACCESS_LOCAL_NETWORK"}}"#;
                    let resp = format!(
                        "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            });

            let tunnel = crate::tunnel_server::TunnelServer::bind(0, "tok")
                .await
                .expect("bind tunnel");
            let tunnel_addr = tunnel.connect_addr();
            let tunnel_handle = tunnel.handle();
            let tunnel_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let tunnel_calls_srv = std::sync::Arc::clone(&tunnel_calls);

            let ws_url = format!("ws://{tunnel_addr}/tunnel");
            let (mut ws, _) = tokio_tungstenite::connect_async(&ws_url)
                .await
                .expect("connect tunnel ws");
            ws.send(Message::Text(
                r#"{"action":"register","token":"tok","client":"test-companion"}"#.to_string(),
            ))
            .await
            .expect("send register");
            let _ = ws.next().await;

            let companion_task = tokio::spawn(async move {
                while let Some(Ok(Message::Text(txt))) = ws.next().await {
                    if let Ok(req) = serde_json::from_str::<Value>(&txt) {
                        if req.get("payload").is_some() {
                            tunnel_calls_srv.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                            let seq = req.get("seq").and_then(|s| s.as_u64()).unwrap_or(0);
                            let reply = serde_json::json!({
                                "v": 1,
                                "seq": seq,
                                "payload": {
                                    "rev": 9,
                                    "window": "com.texure.sample/.MainActivity",
                                    "nodes": []
                                }
                            });
                            let _ = ws.send(Message::Text(reply.to_string())).await;
                        }
                    }
                }
            });

            let cfg_path = std::env::temp_dir().join(format!(
                "texure-server-failover-{}.toml",
                std::process::id()
            ));
            let cfg_body = format!(
                "url = \"http://127.0.0.1:{denied_port}\"\ntoken = \"tok\"\ntimeout_secs = 2\n\n[network]\ntransport_order = [\"lan_direct\", \"reverse_ws\"]\n"
            );
            std::fs::write(&cfg_path, cfg_body).expect("write cfg");

            let server = McpServer::new(Some(cfg_path.clone()), None).with_tunnel(tunnel_handle);

            // 1. keypress must NOT retry over reverse_ws (no rev guard).
            let kp_resp = server
                .handle_request(
                    Some(Value::from(1)),
                    "tools/call",
                    Some(serde_json::json!({
                        "name": "keypress",
                        "arguments": { "key": "ENTER", "verbose": true }
                    })),
                )
                .await
                .expect("keypress resp");
            let kp_result = kp_resp.result.expect("keypress result");
            assert_eq!(kp_result["isError"], true);
            assert_eq!(
                kp_result["structuredContent"]["error"]["code"],
                "LAN_PERMISSION_DENIED"
            );
            assert_eq!(tunnel_calls.load(std::sync::atomic::Ordering::SeqCst), 0);

            // 2. device_tree fails over cleanly from lan_direct -> reverse_ws.
            let dt_resp = server
                .handle_request(
                    Some(Value::from(2)),
                    "tools/call",
                    Some(serde_json::json!({
                        "name": "device_tree",
                        "arguments": {}
                    })),
                )
                .await
                .expect("device_tree resp");
            let dt_result = dt_resp.result.expect("device_tree result");
            assert_ne!(dt_result["isError"], true);
            assert_eq!(dt_result["structuredContent"]["rev"], 9);
            assert_eq!(tunnel_calls.load(std::sync::atomic::Ordering::SeqCst), 1);

            companion_task.abort();
            denied_task.abort();
            let _ = std::fs::remove_file(cfg_path);
        });
    }

    #[test]
    fn test_multi_hop_direct_failover_preserves_original_error_and_client_id() {
        use futures_util::{SinkExt, StreamExt};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;
        use tokio_tungstenite::tungstenite::Message;

        let _env = crate::test_env_lock::lock();
        std::env::remove_var("TEXURE_URL");
        std::env::remove_var("TEXURE_TOKEN");

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");

        rt.block_on(async {
            // 1. Direct LAN endpoint returns 403 LAN_PERMISSION_DENIED and records client_id.
            let lan_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind lan");
            let lan_port = lan_listener.local_addr().expect("addr").port();
            let seen_lan_cid = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
            let seen_lan_cid_srv = std::sync::Arc::clone(&seen_lan_cid);
            let lan_task = tokio::spawn(async move {
                while let Ok((mut stream, _)) = lan_listener.accept().await {
                    let mut buf = [0u8; 2048];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req_txt = String::from_utf8_lossy(&buf[..n]);
                    for line in req_txt.lines() {
                        if let Some((k, v)) = line.split_once(':') {
                            if k.eq_ignore_ascii_case("x-texure-client-id") {
                                *seen_lan_cid_srv.lock().unwrap() = v.trim().to_string();
                            }
                        }
                    }
                    let body = r#"{"error":{"code":"LAN_PERMISSION_DENIED","message":"local network permission denied","hint":"grant ACCESS_LOCAL_NETWORK"}}"#;
                    let resp = format!(
                        "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            });

            // 2. When all fallbacks fail (no tunnel, unreachable link-local Tailscale IP), original LAN_PERMISSION_DENIED is preserved.
            let cfg_path_fail = std::env::temp_dir().join(format!(
                "texure-server-multihop-fail-{}.toml",
                std::process::id()
            ));
            let cfg_fail = format!(
                "url = \"http://127.0.0.1:{lan_port}\"\ntoken = \"tok\"\ntimeout_secs = 1\n\n[network]\ntransport_order = [\"lan_direct\", \"tailscale\", \"reverse_ws\"]\ntailscale_ip = \"169.254.254.254\"\n"
            );
            std::fs::write(&cfg_path_fail, cfg_fail).expect("write fail cfg");

            let server_no_tunnel = McpServer::new(Some(cfg_path_fail.clone()), None);
            let fail_resp = server_no_tunnel
                .handle_request(
                    Some(Value::from(1)),
                    "tools/call",
                    Some(serde_json::json!({
                        "name": "device_tree",
                        "arguments": { "verbose": true }
                    })),
                )
                .await
                .expect("fail resp");
            let fail_result = fail_resp.result.expect("fail result");
            assert_eq!(fail_result["isError"], true);
            assert_eq!(
                fail_result["structuredContent"]["error"]["code"],
                "LAN_PERMISSION_DENIED"
            );

            // 4. With connected tunnel, lan_direct -> tailscale (fails) -> reverse_ws succeeds with matching client_id!
            let tunnel = crate::tunnel_server::TunnelServer::bind(0, "tok")
                .await
                .expect("bind tunnel");
            let tunnel_addr = tunnel.connect_addr();
            let tunnel_handle = tunnel.handle();
            let ws_url = format!("ws://{tunnel_addr}/tunnel");
            let (mut ws, _) = tokio_tungstenite::connect_async(&ws_url)
                .await
                .expect("connect tunnel ws");
            ws.send(Message::Text(
                r#"{"action":"register","token":"tok","client":"test-companion"}"#.to_string(),
            ))
            .await
            .expect("send register");
            let _ = ws.next().await;

            let seen_tunnel_cid = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
            let seen_tunnel_cid_srv = std::sync::Arc::clone(&seen_tunnel_cid);
            // Simulate the bridge single-flight lock: the direct LAN attempt
            // owns the lock under its X-Texure-Client-Id, so a tunnel retry
            // presenting any other owner identity gets 409 BUSY (as
            // BridgeServer.checkSingleFlightLock does) instead of succeeding.
            let seen_lan_cid_comp = std::sync::Arc::clone(&seen_lan_cid);
            let companion_task = tokio::spawn(async move {
                while let Some(Ok(Message::Text(txt))) = ws.next().await {
                    if let Ok(req) = serde_json::from_str::<Value>(&txt) {
                        if req.get("payload").is_some() {
                            let req_cid = req
                                .get("client_id")
                                .and_then(|c| c.as_str())
                                .unwrap_or("")
                                .to_string();
                            *seen_tunnel_cid_srv.lock().unwrap() = req_cid.clone();
                            let owner = seen_lan_cid_comp.lock().unwrap().clone();
                            let seq = req.get("seq").and_then(|s| s.as_u64()).unwrap_or(0);
                            let payload = if req_cid != owner {
                                serde_json::json!({
                                    "error": {
                                        "code": "BUSY",
                                        "message": format!("Single-flight lock held by {owner}"),
                                        "hint": "another client owns the bridge single-flight lock"
                                    }
                                })
                            } else {
                                serde_json::json!({
                                    "rev": 15,
                                    "window": "com.texure.sample/.MainActivity",
                                    "nodes": []
                                })
                            };
                            let reply = serde_json::json!({
                                "v": 1,
                                "seq": seq,
                                "payload": payload
                            });
                            let _ = ws.send(Message::Text(reply.to_string())).await;
                        }
                    }
                }
            });

            let server_with_tunnel =
                McpServer::new(Some(cfg_path_fail.clone()), None).with_tunnel(tunnel_handle);
            let ok_resp = server_with_tunnel
                .handle_request(
                    Some(Value::from(2)),
                    "tools/call",
                    Some(serde_json::json!({
                        "name": "device_tree",
                        "arguments": {}
                    })),
                )
                .await
                .expect("ok resp");
            let ok_result = ok_resp.result.expect("ok result");
            assert_ne!(ok_result["isError"], true);
            assert_eq!(ok_result["structuredContent"]["rev"], 15);
            let cid_lan = seen_lan_cid.lock().unwrap().clone();
            let cid_tun = seen_tunnel_cid.lock().unwrap().clone();
            assert!(!cid_lan.is_empty());
            assert_eq!(cid_lan, cid_tun);

            companion_task.abort();
            lan_task.abort();
            let _ = std::fs::remove_file(cfg_path_fail);
        });
    }

    #[test]
    fn test_check_crash_surfaces_once_per_bundle_and_verbose_carries_bundle() {
        use texure_contract::config::ResolvedDeviceConfig;
        use texure_contract::tools::McpContent;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        rt.block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let port = listener.local_addr().expect("addr").port();
            let body = include_str!("../../../contract/fixtures/crash_bundle.json").to_string();
            let task = tokio::spawn(async move {
                while let Ok((mut stream, _)) = listener.accept().await {
                    let mut buf = [0u8; 2048];
                    let _ = stream.read(&mut buf).await;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            });

            let cfg = ResolvedDeviceConfig {
                url: format!("http://127.0.0.1:{port}"),
                token: "tok".to_string(),
                timeout_secs: 2,
            };
            let client = BridgeClient::new(cfg).expect("client");

            let server = McpServer::new(None, None);
            let first = server
                .check_crash(&client, false)
                .await
                .expect("first crash surfaced");
            assert_eq!(first.is_error, Some(true));
            let text = match &first.content[0] {
                McpContent::Text { text } => text.clone(),
                _ => panic!("expected text"),
            };
            assert!(text.starts_with("APP_CRASHED: "), "text was: {text}");
            assert!(text.contains("anr during last action"));
            assert!(text.contains("rev 42"));
            assert!(!text.contains('\n'), "one-line error expected: {text}");
            assert!(
                server.check_crash(&client, false).await.is_none(),
                "the same bundle must surface exactly once"
            );

            let verbose_server = McpServer::new(None, None);
            let verbose = verbose_server
                .check_crash(&client, true)
                .await
                .expect("verbose crash surfaced");
            let vtext = match &verbose.content[0] {
                McpContent::Text { text } => text.clone(),
                _ => panic!("expected text"),
            };
            let parsed: Value = serde_json::from_str(&vtext).expect("verbose json");
            assert_eq!(parsed["error"]["code"], "APP_CRASHED");
            assert_eq!(parsed["crash_bundle"]["kind"], "anr");
            assert_eq!(parsed["crash_bundle"]["blocked_ms"], 4120);

            task.abort();
        });
    }

    #[test]
    fn test_call_tool_surfaces_app_crashed_after_socket_drop() {
        use std::sync::atomic::AtomicUsize;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let _env = crate::test_env_lock::lock();
        std::env::remove_var("TEXURE_URL");
        std::env::remove_var("TEXURE_TOKEN");

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        rt.block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let port = listener.local_addr().expect("addr").port();
            let tree_calls = std::sync::Arc::new(AtomicUsize::new(0));
            let tree_calls_srv = std::sync::Arc::clone(&tree_calls);
            let bundle = include_str!("../../../contract/fixtures/crash_bundle.json").to_string();
            let tree_body = include_str!("../../../contract/fixtures/ui_tree.json").to_string();
            let task = tokio::spawn(async move {
                while let Ok((mut stream, _)) = listener.accept().await {
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let request = String::from_utf8_lossy(&buf[..n]);
                    let path = request
                        .lines()
                        .next()
                        .and_then(|line| line.split_whitespace().nth(1))
                        .unwrap_or("")
                        .to_string();
                    let (status, body, drop_connection) = if path.starts_with("/ui-tree") {
                        if tree_calls_srv.fetch_add(1, Ordering::SeqCst) == 0 {
                            // First call: the app "crashes" mid-action.
                            ("", String::new(), true)
                        } else {
                            ("200 OK", tree_body.clone(), false)
                        }
                    } else if path.starts_with("/last-crash") {
                        ("200 OK", bundle.clone(), false)
                    } else {
                        ("404 Not Found", "{}".to_string(), false)
                    };
                    if drop_connection {
                        continue;
                    }
                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            });

            std::env::set_var("TEXURE_URL", format!("http://127.0.0.1:{port}"));
            std::env::set_var("TEXURE_TOKEN", "council-token");

            let server = McpServer::new(None, None);
            let call = || serde_json::json!({"name": "device_tree", "arguments": {}});

            // 1. The bridge drops the socket.
            let first = server.call_tool(call()).await.expect("tool result");
            assert_eq!(first.is_error, Some(true));
            let first_text = match &first.content[0] {
                texure_contract::tools::McpContent::Text { text } => text.clone(),
                _ => panic!("expected text"),
            };
            assert!(
                first_text.starts_with("BRIDGE_STOPPED: ") || first_text.starts_with("OFFLINE: "),
                "first call was: {first_text}"
            );

            // 2. The next call surfaces the bundle instead of executing.
            let second = server.call_tool(call()).await.expect("tool result");
            assert_eq!(second.is_error, Some(true));
            let second_text = match &second.content[0] {
                texure_contract::tools::McpContent::Text { text } => text.clone(),
                _ => panic!("expected text"),
            };
            assert!(
                second_text.starts_with("APP_CRASHED: "),
                "second call was: {second_text}"
            );
            assert_eq!(
                tree_calls.load(Ordering::SeqCst),
                1,
                "the crash check must run before the tool"
            );

            // 3. The bundle is surfaced once: the next call executes.
            let third = server.call_tool(call()).await.expect("tool result");
            assert_ne!(third.is_error, Some(true));
            assert_eq!(tree_calls.load(Ordering::SeqCst), 2);

            std::env::remove_var("TEXURE_URL");
            std::env::remove_var("TEXURE_TOKEN");
            // The cached WS supervisor would keep redialing after the test.
            if let Some((_, _, ws_task)) = server.bridge.lock().await.take() {
                ws_task.abort();
            }
            task.abort();
        });
    }

    #[test]
    fn test_parse_tool_args_wait_for_empty_value_returns_exact_invalid_params() {
        for where_ in ["text", "tag", "visible", "hidden"] {
            for bad in ["", "   ", "\t\n"] {
                let err = match parse_tool_args(
                    "wait_for",
                    serde_json::json!({"where": where_, "value": bad, "timeout": 1}),
                ) {
                    Ok(_) => panic!("expected invalid_params for {where_}={bad:?}"),
                    Err(e) => e,
                };
                assert_eq!(err.code, -32602);
                assert_eq!(
                    err.message,
                    format!(
                        "Invalid params: {}",
                        texure_contract::tools::WAIT_FOR_EMPTY_VALUE_ERROR
                    )
                );
            }
        }
    }
}

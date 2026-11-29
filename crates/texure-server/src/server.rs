use crate::bridge_client::BridgeClient;
use crate::router::{RouteError, TunnelRouter};
use crate::transport::{
    resolve_transport, resolve_transport_excluding, SelectedTransport, Transport,
};
use crate::tunnel_server::TunnelHandle;
use crate::wait_for::execute_wait_for;
use crate::ws_supervisor::WsSupervisor;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use texure_contract::bridge::{KeyPressRequest, TapRequest, TypeRequest};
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

/// Stdio MCP server state.
pub struct McpServer {
    pub custom_config_path: Option<PathBuf>,
    pub profile_override: Option<String>,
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
}

impl McpServer {
    pub fn new(custom_config_path: Option<PathBuf>, profile_override: Option<String>) -> Self {
        Self {
            custom_config_path,
            profile_override,
            bridge: Arc::new(Mutex::new(None)),
            tunnel: None,
            lifecycle_probe: false,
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
        let selected = match resolve_transport(
            self.tunnel.as_ref(),
            self.custom_config_path.as_deref(),
            self.profile_override.as_deref(),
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

        let (bridge, ws) = match selected {
            SelectedTransport::ReverseWs(handle) => {
                let mut router = TunnelRouter::new(handle);
                if self.lifecycle_probe {
                    router = router.with_lifecycle_probe();
                }
                match router.route_transport(name, &parsed, verbose).await {
                    Ok(result) => return Ok(result),
                    Err(RouteError::Tool(result)) => return Ok(result),
                    Err(RouteError::Transport(error)) => {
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
                        let fallback = resolve_transport_excluding(
                            self.tunnel.as_ref(),
                            self.custom_config_path.as_deref(),
                            self.profile_override.as_deref(),
                            Some(Transport::ReverseWs),
                        )
                        .await;
                        match fallback {
                            Ok(SelectedTransport::Direct(client)) => {
                                self.get_or_init_bridge(client).await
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
            SelectedTransport::Direct(client) => self.get_or_init_bridge(client).await,
        };

        match parsed {
            ToolArgs::DeviceTree(dt_params) => {
                match bridge
                    .get_ui_tree(dt_params.max_depth, dt_params.subtree.as_deref())
                    .await
                {
                    Ok(tree) => {
                        let text = serde_json::to_string(&tree).unwrap_or_default();
                        Ok(CallToolResult::success_text(text))
                    }
                    Err(err) => {
                        Ok(err.to_mcp_result(verbose, &bridge.config.url, ws.is_connected()))
                    }
                }
            }
            ToolArgs::Tap(tap_params) => {
                let mut req = TapRequest::new(tap_params.rev);
                if let Some(n) = tap_params.node {
                    req = req.with_node(n);
                }
                if let Some(i) = tap_params.index {
                    req = req.with_index(i);
                }
                if let Some(h) = tap_params.hash {
                    req = req.with_hash(h);
                }

                match bridge.tap(&req).await {
                    Ok(resp) => {
                        let text = serde_json::to_string(&resp).unwrap_or_default();
                        Ok(CallToolResult::success_text(text))
                    }
                    Err(err) => {
                        Ok(err.to_mcp_result(verbose, &bridge.config.url, ws.is_connected()))
                    }
                }
            }
            ToolArgs::TypeText(type_params) => {
                let mut req = TypeRequest::new(type_params.text, type_params.rev);
                if let Some(n) = type_params.node {
                    req = req.with_node(n);
                }
                if let Some(i) = type_params.index {
                    req = req.with_index(i);
                }
                if let Some(h) = type_params.hash {
                    req = req.with_hash(h);
                }

                match bridge.type_text(&req).await {
                    Ok(resp) => {
                        let text = serde_json::to_string(&resp).unwrap_or_default();
                        Ok(CallToolResult::success_text(text))
                    }
                    Err(err) => {
                        Ok(err.to_mcp_result(verbose, &bridge.config.url, ws.is_connected()))
                    }
                }
            }
            ToolArgs::KeyPress(key_params) => {
                let req = KeyPressRequest::new(key_params.key);
                match bridge.keypress(&req).await {
                    Ok(resp) => {
                        let text = serde_json::to_string(&resp).unwrap_or_default();
                        Ok(CallToolResult::success_text(text))
                    }
                    Err(err) => {
                        Ok(err.to_mcp_result(verbose, &bridge.config.url, ws.is_connected()))
                    }
                }
            }
            ToolArgs::Screenshot(ss_params) => match bridge.screenshot(ss_params.scale).await {
                Ok(bytes) => {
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
                Err(err) => Ok(err.to_mcp_result(verbose, &bridge.config.url, ws.is_connected())),
            },
            ToolArgs::WaitFor(wf_params) => {
                match execute_wait_for(&wf_params, &bridge, &ws).await {
                    Ok(res) => Ok(res),
                    Err(err) => {
                        Ok(err.to_mcp_result(verbose, &bridge.config.url, ws.is_connected()))
                    }
                }
            }
        }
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
        if let Some((_, _, old_task)) = guard.replace((client.clone(), ws.clone(), task)) {
            old_task.abort();
        }
        (client, ws)
    }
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
        "wait_for" => Ok(ToolArgs::WaitFor(
            serde_json::from_value(args).map_err(invalid)?,
        )),
        _ => Err(JsonRpcError::invalid_params(&format!(
            "Unknown tool: {name}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}

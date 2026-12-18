use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;
use texure_contract::error::ErrorCode;
use tracing::{debug, warn};

/// Gateway tunnel RPC request envelope.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayRequest {
    #[serde(default = "default_version")]
    pub v: u32,
    pub seq: Option<u64>,
    #[serde(default)]
    pub auth: Option<Value>,
    pub payload: Option<GatewayPayload>,
    // JSON-RPC fallback fields
    #[serde(default)]
    pub jsonrpc: Option<String>,
    #[serde(default)]
    pub id: Option<Value>,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub params: Option<Value>,
    #[serde(default)]
    pub client_id: Option<String>,
}

fn default_version() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayPayload {
    #[serde(rename = "type", default = "default_rpc_type")]
    pub payload_type: String,
    pub rpc: String,
    #[serde(default)]
    pub args: Option<Value>,
    #[serde(default)]
    pub verify_at_execute: Option<bool>,
    /// Passive-observation label (`wait_for`, `inspect`). Forwarded to the
    /// bridge as `X-Texure-Observer` on GET reads so it can keep the
    /// HUMAN_STEERING latch (Map 43).
    #[serde(default)]
    pub observer: Option<String>,
}

fn default_rpc_type() -> String {
    "rpc".to_string()
}

/// Result of probing the local bridge target via `GET /ui-tree`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetProbe {
    Online,
    LanPermissionDenied { message: String, hint: String },
    Stopped,
}

/// Local loopback proxy router forwarding remote agent tool calls to target bridge at 127.0.0.1:8765.
#[derive(Clone)]
pub struct ProxyRouter {
    target_base_url: String,
    auth_token: Option<String>,
    client: Client,
}

impl Default for ProxyRouter {
    fn default() -> Self {
        Self::new("http://127.0.0.1:8765")
    }
}

/// Percent-encode a query component (unreserved bytes pass through).
fn encode_query_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Serialize scalar GET arguments (`device_tree` subtree/max_depth,
/// `screenshot` scale) as a query string. Returns `None` for empty or
/// non-object arguments so empty-argument requests stay unchanged.
fn args_query_string(args: &Value) -> Option<String> {
    let obj = args.as_object()?;
    let mut parts: Vec<String> = Vec::new();
    for (key, value) in obj {
        let raw = match value {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            Value::Bool(b) => b.to_string(),
            _ => continue,
        };
        parts.push(format!(
            "{}={}",
            encode_query_component(key),
            encode_query_component(&raw)
        ));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("&"))
    }
}

impl ProxyRouter {
    pub fn new(target_base_url: impl Into<String>) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(5))
            .connect_timeout(Duration::from_millis(800))
            .build()
            .expect("create reqwest client");

        Self {
            target_base_url: target_base_url.into().trim_end_matches('/').to_string(),
            auth_token: None,
            client,
        }
    }

    pub fn with_auth_token(mut self, token: impl Into<String>) -> Self {
        self.auth_token = Some(token.into());
        self
    }

    /// Configured base URL for target bridge.
    pub fn target_base_url(&self) -> &str {
        &self.target_base_url
    }

    /// Probe local bridge responsiveness and detect `403 LAN_PERMISSION_DENIED`.
    pub async fn probe_target_status(&self) -> TargetProbe {
        let url = format!("{}/ui-tree", self.target_base_url);
        let mut req = self.client.get(&url).header("X-Texure-Probe", "1");
        if let Some(ref tok) = self.auth_token {
            req = req.bearer_auth(tok);
        }
        let Ok(resp) = req.send().await else {
            return TargetProbe::Stopped;
        };
        if resp.status() == reqwest::StatusCode::FORBIDDEN {
            if let Ok(bytes) = resp.bytes().await {
                if let Ok(val) = serde_json::from_slice::<Value>(&bytes) {
                    if val
                        .get("error")
                        .and_then(|e| e.get("code"))
                        .and_then(|c| c.as_str())
                        == Some(ErrorCode::LanPermissionDenied.as_str())
                    {
                        let err = &val["error"];
                        let message = err
                            .get("message")
                            .and_then(|m| m.as_str())
                            .unwrap_or_else(|| ErrorCode::LanPermissionDenied.default_message())
                            .to_string();
                        let hint = err
                            .get("hint")
                            .and_then(|h| h.as_str())
                            .unwrap_or_else(|| ErrorCode::LanPermissionDenied.agent_hint())
                            .to_string();
                        return TargetProbe::LanPermissionDenied { message, hint };
                    }
                }
            }
        }
        TargetProbe::Online
    }

    /// Check whether local bridge is responsive (GET /ui-tree or health).
    pub async fn check_target_status(&self) -> bool {
        !matches!(self.probe_target_status().await, TargetProbe::Stopped)
    }

    /// Route incoming message string (from reverse tunnel) and return response string.
    pub async fn handle_message(&self, msg: &str) -> Option<String> {
        let trimmed = msg.trim();
        if trimmed.is_empty() {
            return None;
        }

        let parsed: Result<GatewayRequest, _> = serde_json::from_str(trimmed);
        let req = match parsed {
            Ok(r) => r,
            Err(_) => {
                // If it looks like JSON-RPC, reply with standard parse error
                if trimmed.contains("jsonrpc") {
                    let err_reply = json!({
                        "jsonrpc": "2.0",
                        "id": Value::Null,
                        "error": {
                            "code": -32700,
                            "message": "Parse error"
                        }
                    });
                    return Some(serde_json::to_string(&err_reply).unwrap_or_default());
                } else {
                    let err_reply = json!({
                        "v": 1,
                        "seq": 0,
                        "payload": {
                            "error": {
                                "code": ErrorCode::InjectFailed.as_str(),
                                "message": "Failed to parse request envelope",
                                "relayed": false
                            }
                        }
                    });
                    return Some(serde_json::to_string(&err_reply).unwrap_or_default());
                }
            }
        };

        // Determine if this is a Gateway RPC envelope or JSON-RPC 2.0
        if let Some(ref payload) = req.payload {
            let rpc = &payload.rpc;
            let mut args = payload.args.clone().unwrap_or_else(|| json!({}));
            if payload.verify_at_execute == Some(true) {
                if let Some(map) = args.as_object_mut() {
                    map.entry("verify_at_execute")
                        .or_insert_with(|| json!(true));
                }
            }
            let seq = req.seq.unwrap_or(0);

            let result = self
                .dispatch_tool_call(
                    rpc,
                    args,
                    req.client_id.as_deref(),
                    payload.observer.as_deref(),
                )
                .await;
            let reply = match result {
                Ok(val) => json!({
                    "v": req.v,
                    "seq": seq,
                    "payload": val,
                }),
                Err(err_payload) => json!({
                    "v": req.v,
                    "seq": seq,
                    "payload": {
                        "error": err_payload
                    }
                }),
            };
            return Some(serde_json::to_string(&reply).unwrap_or_default());
        }

        if let Some(ref method) = req.method {
            let id = req.id.clone().unwrap_or(json!(null));
            let params = req.params.clone().unwrap_or_else(|| json!({}));

            let result = self
                .dispatch_tool_call(method, params, req.client_id.as_deref(), None)
                .await;
            let reply = match result {
                Ok(val) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": val,
                }),
                Err(err_payload) => {
                    let code = if err_payload["code"] == "OFFLINE" {
                        -32001
                    } else if err_payload["code"] == "NODE_OUTDATED" {
                        -32002
                    } else {
                        -32603
                    };
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {
                            "code": code,
                            "message": err_payload["message"],
                            "data": err_payload
                        }
                    })
                }
            };
            return Some(serde_json::to_string(&reply).unwrap_or_default());
        }

        // Neither payload nor method specified
        let err_reply = json!({
            "v": req.v,
            "seq": req.seq.unwrap_or(0),
            "payload": {
                "error": {
                    "code": ErrorCode::InjectFailed.as_str(),
                    "message": "Malformed request: missing payload or method",
                    "relayed": false
                }
            }
        });
        Some(serde_json::to_string(&err_reply).unwrap_or_default())
    }

    /// Dispatch tool call to local HTTP bridge.
    async fn dispatch_tool_call(
        &self,
        rpc: &str,
        args: Value,
        client_id: Option<&str>,
        observer: Option<&str>,
    ) -> Result<Value, Value> {
        if rpc == "device_state" || rpc == "/device_state" {
            return match self.probe_target_status().await {
                TargetProbe::Online => Ok(json!({
                    "state": "ONLINE",
                    "battery_warning": false,
                })),
                TargetProbe::LanPermissionDenied { message, hint } => Ok(json!({
                    "state": ErrorCode::LanPermissionDenied.as_str(),
                    "battery_warning": false,
                    "lan_permission_denied": true,
                    "lan_permission_error": message,
                    "lan_permission_hint": hint,
                })),
                TargetProbe::Stopped => Ok(json!({
                    "state": "STOPPED",
                    "battery_warning": true,
                    "battery_warning_reason": "fgs_stopped",
                })),
            };
        }

        let (endpoint, is_post) = match rpc {
            "device_tree" | "ui_tree" | "/ui-tree" => ("/ui-tree".to_string(), false),
            "tap" | "/tap" => ("/tap".to_string(), true),
            "type" | "/type" => ("/type".to_string(), true),
            "screenshot" | "/screenshot" => ("/screenshot".to_string(), false),
            other => {
                let clean = other.trim_start_matches('/');
                if clean.contains("..")
                    || clean.contains('?')
                    || clean.contains('#')
                    || !clean
                        .chars()
                        .all(|c| c.is_alphanumeric() || c == '_' || c == '-' || c == '/')
                {
                    return Err(json!({
                        "code": ErrorCode::InjectFailed.as_str(),
                        "message": format!("Invalid RPC endpoint: {}", other),
                        "hint": "endpoint contains invalid characters or path traversal",
                        "relayed": false,
                    }));
                }
                let path = format!("/{}", clean);
                let has_args = !args.is_null() && args != json!({});
                (path, has_args)
            }
        };

        let mut target_url = format!("{}{}", self.target_base_url, endpoint);
        if !is_post {
            // GET reads carry arguments as query parameters on the bridge
            // (device_tree: subtree/max_depth, screenshot: scale); forwarding
            // without them silently returns defaults.
            if let Some(query) = args_query_string(&args) {
                target_url.push('?');
                target_url.push_str(&query);
            }
        }
        debug!(rpc, url = %target_url, "Proxying tool call to target bridge");

        let mut request_builder = if is_post {
            self.client.post(&target_url).json(&args)
        } else {
            self.client.get(&target_url)
        };

        request_builder = request_builder.header("X-Texure-Transport", "companion-tunnel");
        if let Some(cid) = client_id.filter(|id| !id.trim().is_empty()) {
            request_builder = request_builder.header("X-Texure-Client-Id", cid);
        }
        if let Some(obs) = observer.filter(|o| !o.trim().is_empty()) {
            request_builder = request_builder.header("X-Texure-Observer", obs);
        }

        if let Some(ref token) = self.auth_token {
            request_builder = request_builder.bearer_auth(token);
        }

        match request_builder.send().await {
            Ok(response) => {
                let status = response.status();
                let bytes = match response.bytes().await {
                    Ok(b) => b,
                    Err(e) => {
                        warn!(error = %e, "Failed to read response body from bridge");
                        return Err(json!({
                            "code": ErrorCode::CaptureFailed.as_str(),
                            "message": format!("Failed reading bridge response body: {}", e),
                            "hint": "target bridge dropped connection mid-read",
                            "relayed": true,
                        }));
                    }
                };
                let parsed: Result<Value, _> = serde_json::from_slice(&bytes);

                match parsed {
                    Ok(val) => {
                        if status.is_success() {
                            Ok(val)
                        } else {
                            // Target returned error envelope (e.g. NODE_OUTDATED)
                            let mut err_obj = if let Some(e) = val.get("error").cloned() {
                                e
                            } else {
                                val
                            };
                            if let Some(map) = err_obj.as_object_mut() {
                                map.insert("relayed".to_string(), json!(true));
                            }
                            Err(err_obj)
                        }
                    }
                    Err(_) => {
                        if status.is_success() {
                            if endpoint == "/screenshot" || bytes.starts_with(b"\x89PNG") {
                                use base64::engine::general_purpose::STANDARD;
                                use base64::Engine;
                                Ok(json!({
                                    "image": STANDARD.encode(&bytes),
                                    "mime": "image/png"
                                }))
                            } else {
                                Ok(json!({ "raw": String::from_utf8_lossy(&bytes) }))
                            }
                        } else {
                            Err(json!({
                                "code": ErrorCode::InjectFailed.as_str(),
                                "message": format!("HTTP error: status {}", status),
                                "hint": "check target bridge logs",
                                "relayed": true,
                            }))
                        }
                    }
                }
            }
            Err(e) => {
                warn!(error = %e, "Target bridge connection failed or timed out -> OFFLINE");
                Err(json!({
                    "code": ErrorCode::Offline.as_str(),
                    "message": "target bridge unreachable (app backgrounded or stopped)",
                    "hint": "bring target app to foreground or relaunch",
                    "relayed": false,
                }))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::convert::Infallible;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn test_proxy_relay_device_tree_and_tap() {
        // Mock target HTTP bridge
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let base_url = format!("http://127.0.0.1:{}", port);

        tokio::spawn(async move {
            use bytes::Bytes;
            use http_body_util::Full;
            use hyper::service::service_fn;
            use hyper::{Request, Response, StatusCode};
            use hyper_util::rt::TokioIo;

            while let Ok((stream, _)) = listener.accept().await {
                let io = TokioIo::new(stream);
                tokio::spawn(async move {
                    let service = service_fn(|req: Request<hyper::body::Incoming>| async move {
                        let path = req.uri().path();
                        if path == "/ui-tree" {
                            let observer_seen = req
                                .headers()
                                .get("x-texure-observer")
                                .and_then(|v| v.to_str().ok())
                                .unwrap_or("")
                                .to_string();
                            let body = json!({
                                "rev": 8,
                                "observer_seen": observer_seen,
                                "nodes": [{ "id": 1, "text": "Home" }]
                            });
                            Ok::<_, Infallible>(Response::new(Full::new(Bytes::from(
                                serde_json::to_vec(&body).unwrap(),
                            ))))
                        } else if path == "/tap" {
                            let body = json!({
                                "ok": true,
                                "rev": 9,
                                "verify_at_execute": true
                            });
                            Ok::<_, Infallible>(Response::new(Full::new(Bytes::from(
                                serde_json::to_vec(&body).unwrap(),
                            ))))
                        } else {
                            let mut not_found = Response::new(Full::new(Bytes::from("not found")));
                            *not_found.status_mut() = StatusCode::NOT_FOUND;
                            Ok::<_, Infallible>(not_found)
                        }
                    });

                    let _ = hyper_util::server::conn::auto::Builder::new(
                        hyper_util::rt::TokioExecutor::new(),
                    )
                    .serve_connection(io, service)
                    .await;
                });
            }
        });

        let proxy = ProxyRouter::new(&base_url);

        // 1. Gateway envelope GET ui-tree
        let tree_req = json!({
            "v": 1,
            "seq": 101,
            "payload": {
                "type": "rpc",
                "rpc": "device_tree",
                "args": {}
            }
        });
        let tree_res = proxy
            .handle_message(&tree_req.to_string())
            .await
            .expect("response");
        let tree_val: Value = serde_json::from_str(&tree_res).unwrap();
        assert_eq!(tree_val["v"], 1);
        assert_eq!(tree_val["seq"], 101);
        assert_eq!(tree_val["payload"]["rev"], 8);
        assert_eq!(tree_val["payload"]["nodes"][0]["text"], "Home");
        assert_eq!(tree_val["payload"]["observer_seen"], "");

        // 1b. An observer-labelled read forwards X-Texure-Observer (Map 43):
        // background wait_for polls must be distinguishable at the bridge.
        let observed_req = json!({
            "v": 1,
            "seq": 111,
            "payload": {
                "type": "rpc",
                "rpc": "device_tree",
                "args": {},
                "observer": "wait_for"
            }
        });
        let observed_res = proxy
            .handle_message(&observed_req.to_string())
            .await
            .expect("response");
        let observed_val: Value = serde_json::from_str(&observed_res).unwrap();
        assert_eq!(observed_val["payload"]["observer_seen"], "wait_for");

        // 2. Gateway envelope POST tap
        let tap_req = json!({
            "v": 1,
            "seq": 102,
            "payload": {
                "type": "rpc",
                "rpc": "tap",
                "args": { "node": 1, "rev": 8 },
                "verify_at_execute": true
            }
        });
        let tap_res = proxy
            .handle_message(&tap_req.to_string())
            .await
            .expect("response");
        let tap_val: Value = serde_json::from_str(&tap_res).unwrap();
        assert_eq!(tap_val["v"], 1);
        assert_eq!(tap_val["seq"], 102);
        assert_eq!(tap_val["payload"]["ok"], true);
        assert_eq!(tap_val["payload"]["verify_at_execute"], true);
    }

    #[tokio::test]
    async fn test_proxy_error_propagation_and_offline() {
        // Test OFFLINE detection when target port is closed
        let closed_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closed_port = closed_listener.local_addr().unwrap().port();
        drop(closed_listener);
        let closed_port_url = format!("http://127.0.0.1:{}", closed_port);
        let proxy = ProxyRouter::new(closed_port_url);

        let req = json!({
            "v": 1,
            "seq": 201,
            "payload": {
                "type": "rpc",
                "rpc": "tap",
                "args": { "node": 1, "rev": 1 }
            }
        });

        let res = proxy
            .handle_message(&req.to_string())
            .await
            .expect("response");
        let val: Value = serde_json::from_str(&res).unwrap();
        assert_eq!(val["seq"], 201);
        assert_eq!(val["payload"]["error"]["code"], "OFFLINE");
        assert_eq!(val["payload"]["error"]["relayed"], false);

        assert!(!proxy.check_target_status().await);
    }

    #[tokio::test]
    async fn test_proxy_input_sanitization_and_malformed() {
        let proxy = ProxyRouter::default();

        // 1. Path traversal rejected
        let traversal_req = json!({
            "v": 1,
            "seq": 301,
            "payload": {
                "type": "rpc",
                "rpc": "../../etc/passwd",
                "args": {}
            }
        });
        let res = proxy
            .handle_message(&traversal_req.to_string())
            .await
            .unwrap();
        let val: Value = serde_json::from_str(&res).unwrap();
        assert_eq!(val["payload"]["error"]["code"], "INJECT_FAILED");
        assert!(val["payload"]["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Invalid RPC endpoint"));

        // 2. Malformed JSON-RPC returns parse error
        let bad_jsonrpc = r#"{"jsonrpc": "2.0", "invalid..."#;
        let res2 = proxy.handle_message(bad_jsonrpc).await.unwrap();
        let val2: Value = serde_json::from_str(&res2).unwrap();
        assert_eq!(val2["jsonrpc"], "2.0");
        assert_eq!(val2["error"]["code"], -32700);

        // 3. Empty string returns None
        assert!(proxy.handle_message("   ").await.is_none());
    }

    #[tokio::test]
    async fn test_proxy_device_state_online_and_stopped() {
        // 1. Live bridge responds to /ui-tree -> ONLINE with battery_warning: false
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let live_url = format!("http://127.0.0.1:{}", port);

        let server_task = tokio::spawn(async move {
            use bytes::Bytes;
            use http_body_util::Full;
            use hyper::service::service_fn;
            use hyper::{Request, Response, StatusCode};
            use hyper_util::rt::TokioIo;

            while let Ok((stream, _)) = listener.accept().await {
                let io = TokioIo::new(stream);
                tokio::spawn(async move {
                    let service = service_fn(|req: Request<hyper::body::Incoming>| async move {
                        if req.uri().path() == "/ui-tree" {
                            let body = json!({ "rev": 1, "nodes": [] });
                            Ok::<_, Infallible>(Response::new(Full::new(Bytes::from(
                                serde_json::to_vec(&body).unwrap(),
                            ))))
                        } else {
                            let mut not_found = Response::new(Full::new(Bytes::from("not found")));
                            *not_found.status_mut() = StatusCode::NOT_FOUND;
                            Ok::<_, Infallible>(not_found)
                        }
                    });
                    let _ = hyper_util::server::conn::auto::Builder::new(
                        hyper_util::rt::TokioExecutor::new(),
                    )
                    .serve_connection(io, service)
                    .await;
                });
            }
        });

        let online_proxy = ProxyRouter::new(&live_url);
        let req = json!({
            "v": 1,
            "seq": 401,
            "payload": {
                "type": "rpc",
                "rpc": "device_state",
                "args": {}
            }
        });
        let online_res = online_proxy
            .handle_message(&req.to_string())
            .await
            .expect("online response");
        let online_val: Value = serde_json::from_str(&online_res).unwrap();
        assert_eq!(online_val["v"], 1);
        assert_eq!(online_val["seq"], 401);
        assert_eq!(online_val["payload"]["state"], "ONLINE");
        assert_eq!(online_val["payload"]["battery_warning"], false);
        assert!(online_val["payload"]
            .get("battery_warning_reason")
            .is_none());

        server_task.abort();

        // 2. Locked device (HTTP 400 DEVICE_LOCKED) still proves bridge is alive -> ONLINE
        let locked_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let locked_port = locked_listener.local_addr().unwrap().port();
        let locked_task = tokio::spawn(async move {
            use bytes::Bytes;
            use http_body_util::Full;
            use hyper::service::service_fn;
            use hyper::{Request, Response, StatusCode};
            use hyper_util::rt::TokioIo;

            if let Ok((stream, _)) = locked_listener.accept().await {
                let io = TokioIo::new(stream);
                let service = service_fn(|_req: Request<hyper::body::Incoming>| async move {
                    let body = json!({ "error": { "code": "DEVICE_LOCKED" } });
                    let mut resp =
                        Response::new(Full::new(Bytes::from(serde_json::to_vec(&body).unwrap())));
                    *resp.status_mut() = StatusCode::BAD_REQUEST;
                    Ok::<_, Infallible>(resp)
                });
                let _ = hyper_util::server::conn::auto::Builder::new(
                    hyper_util::rt::TokioExecutor::new(),
                )
                .serve_connection(io, service)
                .await;
            }
        });
        let locked_proxy = ProxyRouter::new(format!("http://127.0.0.1:{}", locked_port));
        let locked_res = locked_proxy
            .handle_message(&req.to_string())
            .await
            .expect("locked response");
        let locked_val: Value = serde_json::from_str(&locked_res).unwrap();
        assert_eq!(locked_val["payload"]["state"], "ONLINE");
        assert_eq!(locked_val["payload"]["battery_warning"], false);
        locked_task.abort();

        // 3. Unreachable bridge -> STOPPED with battery_warning: true and reason
        let closed_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closed_port = closed_listener.local_addr().unwrap().port();
        drop(closed_listener);
        let offline_proxy = ProxyRouter::new(format!("http://127.0.0.1:{}", closed_port));

        let stopped_req = json!({
            "v": 1,
            "seq": 402,
            "payload": {
                "type": "rpc",
                "rpc": "device_state",
                "args": {}
            }
        });
        let stopped_res = offline_proxy
            .handle_message(&stopped_req.to_string())
            .await
            .expect("stopped response");
        let stopped_val: Value = serde_json::from_str(&stopped_res).unwrap();
        assert_eq!(stopped_val["v"], 1);
        assert_eq!(stopped_val["seq"], 402);
        assert_eq!(stopped_val["payload"]["state"], "STOPPED");
        assert_eq!(stopped_val["payload"]["battery_warning"], true);
        assert_eq!(
            stopped_val["payload"]["battery_warning_reason"],
            "fgs_stopped"
        );
    }

    #[tokio::test]
    async fn test_proxy_device_state_surfaces_lan_permission_denied() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let task = tokio::spawn(async move {
            use bytes::Bytes;
            use http_body_util::Full;
            use hyper::service::service_fn;
            use hyper::{Request, Response, StatusCode};
            use hyper_util::rt::TokioIo;

            if let Ok((stream, _)) = listener.accept().await {
                let io = TokioIo::new(stream);
                let service = service_fn(|_req: Request<hyper::body::Incoming>| async move {
                    let body = json!({
                        "error": {
                            "code": "LAN_PERMISSION_DENIED",
                            "message": ErrorCode::LanPermissionDenied.default_message(),
                            "hint": ErrorCode::LanPermissionDenied.agent_hint(),
                        }
                    });
                    let mut resp =
                        Response::new(Full::new(Bytes::from(serde_json::to_vec(&body).unwrap())));
                    *resp.status_mut() = StatusCode::FORBIDDEN;
                    Ok::<_, Infallible>(resp)
                });
                let _ = hyper_util::server::conn::auto::Builder::new(
                    hyper_util::rt::TokioExecutor::new(),
                )
                .serve_connection(io, service)
                .await;
            }
        });

        let proxy = ProxyRouter::new(format!("http://127.0.0.1:{port}"));
        let req = json!({
            "v": 1,
            "seq": 403,
            "payload": {
                "type": "rpc",
                "rpc": "device_state",
                "args": {}
            }
        });
        let res = proxy
            .handle_message(&req.to_string())
            .await
            .expect("lan_permission_denied response");
        let val: Value = serde_json::from_str(&res).unwrap();
        assert_eq!(val["payload"]["state"], "LAN_PERMISSION_DENIED");
        assert_eq!(val["payload"]["battery_warning"], false);
        assert_eq!(val["payload"]["lan_permission_denied"], true);
        assert!(val["payload"]["lan_permission_hint"]
            .as_str()
            .unwrap()
            .contains("ACCESS_LOCAL_NETWORK"));
        task.abort();
    }

    #[tokio::test]
    async fn test_proxy_forwards_companion_transport_and_client_id_headers() {
        let probe_seen = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let dispatch_had_probe = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let probe_seen_srv = std::sync::Arc::clone(&probe_seen);
        let dispatch_had_probe_srv = std::sync::Arc::clone(&dispatch_had_probe);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let task = tokio::spawn(async move {
            use bytes::Bytes;
            use http_body_util::Full;
            use hyper::service::service_fn;
            use hyper::{Request, Response, StatusCode};
            use hyper_util::rt::TokioIo;

            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let probe_seen_req = std::sync::Arc::clone(&probe_seen_srv);
                let dispatch_had_probe_req = std::sync::Arc::clone(&dispatch_had_probe_srv);
                let io = TokioIo::new(stream);
                let service = service_fn(move |req: Request<hyper::body::Incoming>| {
                    let probe_seen_req = std::sync::Arc::clone(&probe_seen_req);
                    let dispatch_had_probe_req = std::sync::Arc::clone(&dispatch_had_probe_req);
                    async move {
                        let via_companion = req
                            .headers()
                            .get("x-texure-transport")
                            .and_then(|v| v.to_str().ok())
                            == Some("companion-tunnel");
                        let is_probe = req
                            .headers()
                            .get("x-texure-probe")
                            .and_then(|v| v.to_str().ok())
                            == Some("1");
                        let has_client_id = req.headers().contains_key("x-texure-client-id");
                        let client_id = req
                            .headers()
                            .get("x-texure-client-id")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("");
                        if via_companion {
                            if is_probe {
                                dispatch_had_probe_req
                                    .store(true, std::sync::atomic::Ordering::SeqCst);
                            }
                            let body = json!({
                                "rev": 7,
                                "window": client_id,
                                "nodes": []
                            });
                            Ok::<_, Infallible>(Response::new(Full::new(Bytes::from(
                                serde_json::to_vec(&body).unwrap(),
                            ))))
                        } else {
                            if is_probe && !has_client_id {
                                probe_seen_req.store(true, std::sync::atomic::Ordering::SeqCst);
                            }
                            let body = json!({
                                "error": {
                                    "code": "LAN_PERMISSION_DENIED",
                                    "message": ErrorCode::LanPermissionDenied.default_message(),
                                    "hint": ErrorCode::LanPermissionDenied.agent_hint(),
                                }
                            });
                            let mut resp = Response::new(Full::new(Bytes::from(
                                serde_json::to_vec(&body).unwrap(),
                            )));
                            *resp.status_mut() = StatusCode::FORBIDDEN;
                            Ok::<_, Infallible>(resp)
                        }
                    }
                });
                let _ = hyper_util::server::conn::auto::Builder::new(
                    hyper_util::rt::TokioExecutor::new(),
                )
                .serve_connection(io, service)
                .await;
            }
        });

        let proxy = ProxyRouter::new(format!("http://127.0.0.1:{port}"));
        let state_req = json!({
            "v": 1,
            "seq": 1,
            "payload": { "type": "rpc", "rpc": "device_state", "args": {} }
        });
        let state_res: Value = serde_json::from_str(
            &proxy
                .handle_message(&state_req.to_string())
                .await
                .expect("device_state reply"),
        )
        .unwrap();
        assert_eq!(state_res["payload"]["state"], "LAN_PERMISSION_DENIED");
        assert!(probe_seen.load(std::sync::atomic::Ordering::SeqCst));

        let tree_req = json!({
            "v": 1,
            "seq": 2,
            "client_id": "mcp-owner-42",
            "payload": { "type": "rpc", "rpc": "device_tree", "args": {} }
        });
        let tree_res: Value = serde_json::from_str(
            &proxy
                .handle_message(&tree_req.to_string())
                .await
                .expect("device_tree reply"),
        )
        .unwrap();
        assert_eq!(tree_res["payload"]["rev"], 7);
        assert_eq!(tree_res["payload"]["window"], "mcp-owner-42");
        assert!(!dispatch_had_probe.load(std::sync::atomic::Ordering::SeqCst));
        task.abort();
    }

    #[test]
    fn test_args_query_string_forwards_get_read_arguments() {
        // device_tree subtree/max_depth and screenshot scale reach the bridge
        // as query parameters; values are percent-encoded.
        let q = args_query_string(&json!({"subtree": "a/b c", "max_depth": 1})).unwrap();
        assert!(q.contains("subtree=a%2Fb%20c"), "query was: {q}");
        assert!(q.contains("max_depth=1"), "query was: {q}");
        let q = args_query_string(&json!({"scale": 0.25})).unwrap();
        assert_eq!(q, "scale=0.25");
        // Empty / non-object / non-scalar arguments stay unchanged.
        assert_eq!(args_query_string(&json!({})), None);
        assert_eq!(args_query_string(&Value::Null), None);
        assert_eq!(args_query_string(&json!({"nested": {"x": 1}})), None);
    }
}

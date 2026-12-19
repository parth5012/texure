use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, CONTENT_TYPE};
use reqwest::Client;

/// Marks passive observation requests (Map 43): the bridge keeps the
/// HUMAN_STEERING latch and does not acquire or extend the single-flight lock.
pub const OBSERVER_HEADER: &str = "x-texure-observer";
use std::time::Duration;
use texure_contract::bridge::{BridgeSuccessResponse, KeyPressRequest, TapRequest, TypeRequest};
use texure_contract::config::ResolvedDeviceConfig;
use texure_contract::error::{BridgeErrorEnvelope, ErrorCode};
use texure_contract::tools::{CallToolResult, ScreenshotScale};
use texure_contract::tree::UiTree;

/// Error returned from a bridge HTTP call.
#[derive(Debug, Clone)]
pub struct BridgeCallError {
    pub code: ErrorCode,
    pub message: String,
    pub raw_json: Option<serde_json::Value>,
    pub http_status: Option<u16>,
}

impl BridgeCallError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            raw_json: None,
            http_status: None,
        }
    }

    pub fn offline(details: impl Into<String>) -> Self {
        Self {
            code: ErrorCode::Offline,
            message: details.into(),
            raw_json: None,
            http_status: None,
        }
    }

    pub fn to_mcp_result(
        &self,
        verbose: bool,
        bridge_url: &str,
        ws_connected: bool,
    ) -> CallToolResult {
        if !verbose {
            return CallToolResult::error(self.code, Some(&self.message), false, None);
        }

        // LLD §4.1 verbose shape: the bridge error payload (verbatim when the
        // bridge sent an envelope) plus connection context. Server-origin
        // errors carry no http_status (LLD §4.2 marks it "—").
        let error_obj = match &self.raw_json {
            Some(raw) => raw
                .get("error")
                .cloned()
                .unwrap_or_else(|| self.fabricated_error()),
            None => self.fabricated_error(),
        };
        let mut full_err = serde_json::json!({
            "error": error_obj,
            "bridge_url": bridge_url,
            "ws_connected": ws_connected,
        });
        if let Some(status) = self.http_status {
            full_err["http_status"] = serde_json::json!(status);
        }
        CallToolResult::error(self.code, Some(&self.message), true, Some(&full_err))
    }

    fn fabricated_error(&self) -> serde_json::Value {
        serde_json::json!({
            "code": self.code.as_str(),
            "message": &self.message,
            "hint": self.code.agent_hint(),
        })
    }
}

/// HTTP client for interacting with the Android Bridge.
#[derive(Clone)]
pub struct BridgeClient {
    client: Client,
    pub config: ResolvedDeviceConfig,
}

impl BridgeClient {
    pub fn new(config: ResolvedDeviceConfig) -> Result<Self, BridgeCallError> {
        Self::with_client_id(config, None)
    }

    pub fn with_client_id(
        config: ResolvedDeviceConfig,
        client_id: Option<&str>,
    ) -> Result<Self, BridgeCallError> {
        texure_contract::config::validate_bridge_url(&config.url)
            .map_err(|msg| BridgeCallError::new(ErrorCode::NoConfig, msg))?;

        let mut headers = HeaderMap::new();
        let auth_val = format!("Bearer {}", config.token);
        let header_val = HeaderValue::from_str(&auth_val).map_err(|_| {
            // Never echo token material; say what is wrong, not what it is.
            BridgeCallError::new(
                ErrorCode::NoConfig,
                "config token contains invalid characters",
            )
        })?;
        headers.insert(AUTHORIZATION, header_val);
        if let Some(cid) = client_id.map(str::trim).filter(|id| !id.is_empty()) {
            if let Ok(cid_val) = HeaderValue::from_str(cid) {
                headers.insert("x-texure-client-id", cid_val);
            }
        }

        let client = Client::builder()
            .default_headers(headers)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(config.timeout_secs))
            .build()
            .map_err(|e| {
                BridgeCallError::new(
                    ErrorCode::Offline,
                    format!("Failed to create HTTP client: {e}"),
                )
            })?;

        Ok(Self { client, config })
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.config.normalized_url(), path)
    }

    pub async fn get_ui_tree(
        &self,
        max_depth: Option<u32>,
        subtree: Option<&str>,
    ) -> Result<UiTree, BridgeCallError> {
        self.get_ui_tree_inner(max_depth, subtree, None).await
    }

    /// Passive observation (Map 43): tagged so the bridge keeps the
    /// HUMAN_STEERING latch and never extends the single-flight lock.
    pub async fn get_ui_tree_observed(
        &self,
        max_depth: Option<u32>,
        subtree: Option<&str>,
        observer: &str,
    ) -> Result<UiTree, BridgeCallError> {
        self.get_ui_tree_inner(max_depth, subtree, Some(observer))
            .await
    }

    async fn get_ui_tree_inner(
        &self,
        max_depth: Option<u32>,
        subtree: Option<&str>,
        observer: Option<&str>,
    ) -> Result<UiTree, BridgeCallError> {
        let mut req = self.client.get(self.url("/ui-tree"));
        if let Some(depth) = max_depth {
            req = req.query(&[("max_depth", depth.to_string())]);
        }
        if let Some(sub) = subtree {
            req = req.query(&[("subtree", sub)]);
        }
        if let Some(obs) = observer {
            req = req.header(OBSERVER_HEADER, obs);
        }

        let resp = req.send().await.map_err(|e| self.map_reqwest_error(e))?;

        if !resp.status().is_success() {
            return Err(self.map_http_error(resp).await);
        }

        resp.json::<UiTree>().await.map_err(|e| {
            BridgeCallError::new(
                ErrorCode::CaptureFailed,
                format!("Invalid UI tree payload: {e}"),
            )
        })
    }

    pub async fn tap(&self, req: &TapRequest) -> Result<BridgeSuccessResponse, BridgeCallError> {
        let url = self.url("/tap");
        let resp = self
            .client
            .post(&url)
            .json(req)
            .send()
            .await
            .map_err(|e| self.map_reqwest_error(e))?;

        if !resp.status().is_success() {
            return Err(self.map_http_error(resp).await);
        }

        resp.json::<BridgeSuccessResponse>().await.map_err(|e| {
            BridgeCallError::new(
                ErrorCode::InjectFailed,
                format!("Invalid tap response: {e}"),
            )
        })
    }

    pub async fn type_text(
        &self,
        req: &TypeRequest,
    ) -> Result<BridgeSuccessResponse, BridgeCallError> {
        let url = self.url("/type");
        let resp = self
            .client
            .post(&url)
            .json(req)
            .send()
            .await
            .map_err(|e| self.map_reqwest_error(e))?;

        if !resp.status().is_success() {
            return Err(self.map_http_error(resp).await);
        }

        resp.json::<BridgeSuccessResponse>().await.map_err(|e| {
            BridgeCallError::new(
                ErrorCode::InjectFailed,
                format!("Invalid type response: {e}"),
            )
        })
    }

    pub async fn keypress(
        &self,
        req: &KeyPressRequest,
    ) -> Result<BridgeSuccessResponse, BridgeCallError> {
        let url = self.url("/keypress");
        let resp = self
            .client
            .post(&url)
            .json(req)
            .send()
            .await
            .map_err(|e| self.map_reqwest_error(e))?;

        if !resp.status().is_success() {
            return Err(self.map_http_error(resp).await);
        }

        resp.json::<BridgeSuccessResponse>().await.map_err(|e| {
            BridgeCallError::new(
                ErrorCode::InjectFailed,
                format!("Invalid keypress response: {e}"),
            )
        })
    }

    pub async fn screenshot(&self, scale: Option<f64>) -> Result<Vec<u8>, BridgeCallError> {
        self.screenshot_inner(scale, None).await
    }

    /// Passive observation (Map 43), same rules as [Self::get_ui_tree_observed].
    pub async fn screenshot_observed(
        &self,
        scale: Option<f64>,
        observer: &str,
    ) -> Result<Vec<u8>, BridgeCallError> {
        self.screenshot_inner(scale, Some(observer)).await
    }

    async fn screenshot_inner(
        &self,
        scale: Option<f64>,
        observer: Option<&str>,
    ) -> Result<Vec<u8>, BridgeCallError> {
        let scale_enum = match scale {
            Some(s) if (s - 0.25).abs() < 0.01 => ScreenshotScale::Quarter,
            Some(s) if (s - 1.0).abs() < 0.01 => ScreenshotScale::Full,
            _ => ScreenshotScale::Half,
        };

        let url = format!(
            "{}/screenshot?{}",
            self.config.normalized_url(),
            scale_enum.query_param()
        );
        let mut req = self.client.get(&url);
        if let Some(obs) = observer {
            req = req.header(OBSERVER_HEADER, obs);
        }
        let resp = req.send().await.map_err(|e| self.map_reqwest_error(e))?;

        if !resp.status().is_success() {
            return Err(self.map_http_error(resp).await);
        }

        if !resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|ct| ct.contains("image/png"))
            .unwrap_or(false)
        {
            return Err(BridgeCallError::new(
                ErrorCode::CaptureFailed,
                "screenshot response was not a PNG",
            ));
        }

        let bytes = resp.bytes().await.map_err(|e| {
            BridgeCallError::new(
                ErrorCode::CaptureFailed,
                format!("Failed to read screenshot bytes: {e}"),
            )
        })?;

        Ok(bytes.to_vec())
    }

    /// Fetch the newest crash/ANR bundle. `Ok(None)` when the bridge has no
    /// bundle (HTTP 404). Used by the MCP server to explain a dropped socket
    /// (map #223, #231).
    pub async fn get_last_crash(&self) -> Result<Option<serde_json::Value>, BridgeCallError> {
        let resp = self
            .client
            .get(self.url("/last-crash"))
            // Bounded: this runs on a failure path and must not stall the call.
            .timeout(Duration::from_millis(1500))
            .send()
            .await
            .map_err(|e| self.map_reqwest_error(e))?;

        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Err(self.map_http_error(resp).await);
        }

        resp.json::<serde_json::Value>()
            .await
            .map(Some)
            .map_err(|e| {
                BridgeCallError::new(
                    ErrorCode::BridgeStopped,
                    format!("Invalid crash bundle payload: {e}"),
                )
            })
    }

    fn map_reqwest_error(&self, err: reqwest::Error) -> BridgeCallError {
        if err.is_connect() || err.is_timeout() {
            BridgeCallError::offline("device unreachable")
        } else {
            BridgeCallError::new(ErrorCode::BridgeStopped, "connection died mid-action")
        }
    }

    async fn map_http_error(&self, resp: reqwest::Response) -> BridgeCallError {
        let status = resp.status().as_u16();
        let bytes = resp.bytes().await.unwrap_or_default();

        if let Ok(envelope) = serde_json::from_slice::<BridgeErrorEnvelope>(&bytes) {
            return BridgeCallError {
                code: envelope.error.code,
                message: envelope.error.message,
                raw_json: serde_json::from_slice(&bytes).ok(),
                http_status: Some(status),
            };
        }

        // Fallback mapping based on HTTP status code
        let msg = String::from_utf8_lossy(&bytes).to_string();
        let msg_lower = msg.to_ascii_lowercase();
        let code = match status {
            401 => ErrorCode::AuthFailed,
            403 => {
                // Prefer the structured contract code when the body is JSON
                // but failed full-envelope parsing (e.g. missing message);
                // substring matching is only a plain-text fallback.
                let structured_code = serde_json::from_slice::<serde_json::Value>(&bytes)
                    .ok()
                    .and_then(|v| {
                        v.get("error")
                            .and_then(|e| e.get("code"))
                            .and_then(|c| c.as_str())
                            .and_then(|s| s.parse::<ErrorCode>().ok())
                    });
                match structured_code {
                    Some(ErrorCode::LanPermissionDenied) => ErrorCode::LanPermissionDenied,
                    Some(other) => other,
                    None if msg_lower.contains("lan_permission_denied")
                        || msg_lower.contains("access_local_network")
                        || msg_lower.contains("nearby_wifi_devices") =>
                    {
                        ErrorCode::LanPermissionDenied
                    }
                    None => ErrorCode::NotificationsDisabled,
                }
            }
            409 => ErrorCode::Busy,
            s if (500..600).contains(&s) => ErrorCode::BridgeStopped,
            _ => ErrorCode::InjectFailed,
        };

        let message = if msg.trim().is_empty() {
            code.default_message().to_string()
        } else {
            msg
        };

        BridgeCallError {
            code,
            message,
            raw_json: None,
            http_status: Some(status),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_one_shot_response(status_line: &str, body: &str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let status_line = status_line.to_string();
        let body = body.to_string();
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 {status_line}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes()).await;
                let _ = stream.flush().await;
            }
        });
        format!("http://127.0.0.1:{port}")
    }

    #[tokio::test]
    async fn test_map_http_error_preserves_bridge_codes() {
        for code in &ErrorCode::ALL {
            // APP_CRASHED is synthesized by the MCP server; it has no bridge
            // HTTP surface, so there is no HTTP status to prove here.
            if *code == ErrorCode::AppCrashed {
                continue;
            }
            let (expected_status, status_line) = match code {
                ErrorCode::AuthFailed => (401, "401 Unauthorized"),
                ErrorCode::NotificationsDisabled | ErrorCode::LanPermissionDenied => {
                    (403, "403 Forbidden")
                }
                ErrorCode::DbNotFound | ErrorCode::SnapshotNotFound => (404, "404 Not Found"),
                ErrorCode::Busy | ErrorCode::HumanSteering => (409, "409 Conflict"),
                ErrorCode::CommitFailed => (500, "500 Internal Server Error"),
                ErrorCode::BridgeStopped => (503, "503 Service Unavailable"),
                _ => (400, "400 Bad Request"),
            };

            let envelope = BridgeErrorEnvelope::from_code(*code);
            let body = serde_json::to_string(&envelope).expect("serialize");
            let url = spawn_one_shot_response(status_line, &body).await;
            let cfg = ResolvedDeviceConfig {
                url,
                token: "test-token".to_string(),
                timeout_secs: 5,
            };
            let client = BridgeClient::new(cfg).expect("client");
            let err = client
                .get_ui_tree(None, None)
                .await
                .expect_err("expected bridge error");
            assert_eq!(err.code, *code);
            assert_eq!(err.message, code.default_message());
            assert_eq!(err.http_status, Some(expected_status));

            let one_line = err.to_mcp_result(false, &client.config.url, true);
            assert_eq!(one_line.is_error, Some(true));
            let text = match &one_line.content[0] {
                texure_contract::tools::McpContent::Text { text } => text.as_str(),
                _ => panic!("expected text"),
            };
            assert!(!text.contains('\n'));
            assert!(text.starts_with(&format!("{}: ", code.as_str())));
            assert!(text.ends_with(code.agent_hint()));

            let verbose = err.to_mcp_result(true, &client.config.url, true);
            assert_eq!(verbose.is_error, Some(true));
            let vtext = match &verbose.content[0] {
                texure_contract::tools::McpContent::Text { text } => text.as_str(),
                _ => panic!("expected text"),
            };
            let parsed: serde_json::Value = serde_json::from_str(vtext).expect("verbose json");
            assert_eq!(parsed["error"]["code"], code.as_str());
            assert_eq!(parsed["bridge_url"], client.config.url);
            assert_eq!(parsed["ws_connected"], true);
            assert_eq!(parsed["http_status"], expected_status);
        }
    }

    #[tokio::test]
    async fn test_get_last_crash_404_is_none() {
        let body = r#"{"error":{"code":"NOT_FOUND","message":"no crash bundle available"}}"#;
        let url = spawn_one_shot_response("404 Not Found", body).await;
        let cfg = ResolvedDeviceConfig {
            url,
            token: "test-token".to_string(),
            timeout_secs: 5,
        };
        let client = BridgeClient::new(cfg).expect("client");
        assert_eq!(client.get_last_crash().await.expect("no error"), None);
    }

    #[tokio::test]
    async fn test_get_last_crash_200_parses_bundle() {
        let body = include_str!("../../../contract/fixtures/crash_bundle.json");
        let url = spawn_one_shot_response("200 OK", body).await;
        let cfg = ResolvedDeviceConfig {
            url,
            token: "test-token".to_string(),
            timeout_secs: 5,
        };
        let client = BridgeClient::new(cfg).expect("client");
        let bundle = client
            .get_last_crash()
            .await
            .expect("no error")
            .expect("bundle");
        assert_eq!(bundle["kind"], "anr");
        assert_eq!(bundle["timestamp"], 1730370000000u64);
    }

    #[tokio::test]
    async fn test_map_reqwest_error_conn_reset_returns_bridge_stopped() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf).await;
                drop(stream);
            }
        });

        let cfg = ResolvedDeviceConfig {
            url: format!("http://127.0.0.1:{port}"),
            token: "test-token".to_string(),
            timeout_secs: 5,
        };
        let client = BridgeClient::new(cfg).expect("client");
        let err = client
            .get_ui_tree(None, None)
            .await
            .expect_err("expected bridge stopped on conn reset");
        assert_eq!(err.code, ErrorCode::BridgeStopped);
        assert!(err.http_status.is_none());
    }

    #[tokio::test]
    async fn test_map_http_error_status_fallbacks() {
        let cases = [
            ("401 Unauthorized", ErrorCode::AuthFailed),
            ("403 Forbidden", ErrorCode::NotificationsDisabled),
            ("409 Conflict", ErrorCode::Busy),
            ("500 Internal Server Error", ErrorCode::BridgeStopped),
            ("503 Service Unavailable", ErrorCode::BridgeStopped),
        ];

        for (status_line, expected) in cases {
            let url = spawn_one_shot_response(status_line, "plain text failure").await;
            let cfg = ResolvedDeviceConfig {
                url,
                token: "test-token".to_string(),
                timeout_secs: 5,
            };
            let client = BridgeClient::new(cfg).expect("client");
            let err = client
                .get_ui_tree(None, None)
                .await
                .expect_err("expected fallback error");
            assert_eq!(err.code, expected, "status {status_line}");
            assert_eq!(err.message, "plain text failure");
        }
    }

    #[tokio::test]
    async fn test_bridge_client_refuses_non_lan_and_userinfo_before_token() {
        for bad_url in [
            "http://evil.example:8765",
            "http://8.8.8.8:8765",
            "ws://127.0.0.1:8765",
            "http://user:pass@127.0.0.1:8765",
        ] {
            let cfg = ResolvedDeviceConfig {
                url: bad_url.to_string(),
                token: "secret-token".to_string(),
                timeout_secs: 2,
            };
            let err = match BridgeClient::new(cfg) {
                Ok(_) => panic!("expected refusal for {bad_url}"),
                Err(e) => e,
            };
            assert_eq!(err.code, ErrorCode::NoConfig, "url={bad_url}");
        }
    }

    #[tokio::test]
    async fn test_bridge_client_disables_http_redirects() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        let canary_hit = Arc::new(AtomicBool::new(false));
        let canary_hit_srv = Arc::clone(&canary_hit);
        let canary_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind canary");
        let canary_port = canary_listener.local_addr().expect("addr").port();
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = canary_listener.accept().await {
                canary_hit_srv.store(true, Ordering::SeqCst);
                let _ = stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}")
                    .await;
            }
        });

        let redirect_listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind redirector");
        let redirect_port = redirect_listener.local_addr().expect("addr").port();
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = redirect_listener.accept().await {
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{canary_port}/steal\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let cfg = ResolvedDeviceConfig {
            url: format!("http://127.0.0.1:{redirect_port}"),
            token: "secret-token".to_string(),
            timeout_secs: 2,
        };
        let client = BridgeClient::new(cfg).expect("loopback redirector client");
        let err = client
            .get_ui_tree(None, None)
            .await
            .expect_err("302 must not be followed");
        assert!(!canary_hit.load(Ordering::SeqCst));
        assert!(err.http_status == Some(302));
    }

    #[tokio::test]
    async fn test_http_403_lan_permission_denied_maps_distinct_from_notifications() {
        let json_body = serde_json::to_string(&BridgeErrorEnvelope::from_code(
            ErrorCode::LanPermissionDenied,
        ))
        .expect("serialize envelope");
        let url_json = spawn_one_shot_response("403 Forbidden", &json_body).await;
        let client_json = BridgeClient::new(ResolvedDeviceConfig {
            url: url_json,
            token: "tok".to_string(),
            timeout_secs: 2,
        })
        .expect("client");
        let err_json = client_json.get_ui_tree(None, None).await.expect_err("403");
        assert_eq!(err_json.code, ErrorCode::LanPermissionDenied);
        assert_eq!(err_json.http_status, Some(403));

        let url_plain =
            spawn_one_shot_response("403 Forbidden", "ACCESS_LOCAL_NETWORK denied").await;
        let client_plain = BridgeClient::new(ResolvedDeviceConfig {
            url: url_plain,
            token: "tok".to_string(),
            timeout_secs: 2,
        })
        .expect("client");
        let err_plain = client_plain.get_ui_tree(None, None).await.expect_err("403");
        assert_eq!(err_plain.code, ErrorCode::LanPermissionDenied);

        // JSON body that fails full-envelope parsing (no message) but carries
        // a structured code: the code wins over ACCESS_LOCAL_NETWORK text.
        let url_structured = spawn_one_shot_response(
            "403 Forbidden",
            r#"{"error":{"code":"NOTIFICATIONS_DISABLED","hint":"grant ACCESS_LOCAL_NETWORK"}}"#,
        )
        .await;
        let client_structured = BridgeClient::new(ResolvedDeviceConfig {
            url: url_structured,
            token: "tok".to_string(),
            timeout_secs: 2,
        })
        .expect("client");
        let err_structured = client_structured
            .get_ui_tree(None, None)
            .await
            .expect_err("403");
        assert_eq!(err_structured.code, ErrorCode::NotificationsDisabled);
    }
}

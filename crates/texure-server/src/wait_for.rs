use crate::bridge_client::{BridgeCallError, BridgeClient};
use crate::ws_supervisor::WsSupervisor;
use std::time::Duration;
use texure_contract::error::ErrorCode;
use texure_contract::tools::{CallToolResult, WaitForParams, WaitForWhere};
use texure_contract::tree::UiTree;
use tokio::time::Instant;

/// Poll and retry interval for `wait_for` HTTP fallback and transient retries.
pub const WAIT_FOR_POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Maximum consecutive transient mid-poll fetch errors tolerated before aborting.
/// Counter resets to 0 on any successful fetch; the 4th consecutive error aborts.
pub const WAIT_FOR_MAX_CONSECUTIVE_TRANSIENT_ERRORS: u32 = 3;

/// Standard non-error timeout hint (`WAIT_TIMEOUT`).
pub const WAIT_FOR_TIMEOUT_HINT: &str = "re-fetch device_tree and re-plan";

/// Mid-poll transient error classification (Map 39 #210 decision 3B):
/// only `Offline` and `Busy` are retried; `BridgeStopped` and all other codes abort.
pub const fn is_transient_fetch_error(code: ErrorCode) -> bool {
    matches!(code, ErrorCode::Offline | ErrorCode::Busy)
}

/// Build the `ok: true` result payload for a satisfied `wait_for` condition.
pub fn build_ok_payload(rev: u64) -> CallToolResult {
    let ok_payload = serde_json::json!({
        "ok": true,
        "rev": rev
    });
    CallToolResult::success_text(ok_payload.to_string())
}

/// Build the non-error `WAIT_TIMEOUT` result payload with fresh tree snapshot.
pub fn build_timeout_payload(last_rev: u64, tree: &UiTree) -> CallToolResult {
    let timeout_payload = serde_json::json!({
        "ok": false,
        "last_rev": last_rev,
        "hint": WAIT_FOR_TIMEOUT_HINT,
        "tree": serde_json::to_value(tree).unwrap_or(serde_json::Value::Null),
    });
    CallToolResult::success_text(timeout_payload.to_string())
}

/// Evaluate a wait_for condition against a given UI tree.
pub fn evaluate_condition(tree: &UiTree, where_: WaitForWhere, value: &str) -> bool {
    match where_ {
        WaitForWhere::Text | WaitForWhere::Visible => {
            !tree.find_by_text_substring(value).is_empty()
        }
        WaitForWhere::Tag => tree
            .find_by_id(value)
            .map(|n| n.is_visible())
            .unwrap_or(false),
        WaitForWhere::Hidden => tree.find_by_text_substring(value).is_empty(),
    }
}

/// Execute `wait_for` logic combining immediate fail-fast evaluation, WS events,
/// 500ms HTTP fallback, and bounded transient mid-poll retries.
pub async fn execute_wait_for(
    params: &WaitForParams,
    bridge: &BridgeClient,
    ws: &WsSupervisor,
) -> Result<CallToolResult, BridgeCallError> {
    // Internal-only guard; MCP wire callers receive JSON-RPC -32602 via `parse_tool_args`.
    params
        .validate()
        .map_err(|msg| BridgeCallError::new(ErrorCode::InjectFailed, msg))?;

    let timeout_secs = params.effective_timeout_secs();
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);

    // Subscribe before the initial fetch: a tree change landing between the
    // snapshot and a later subscribe would be broadcast to nobody.
    let mut ws_rx = ws.subscribe();

    // 1. Initial snapshot check (fail-fast: never retried)
    let initial_tree = bridge.get_ui_tree_observed(None, None, "wait_for").await?;
    if evaluate_condition(&initial_tree, params.where_, &params.value) {
        return Ok(build_ok_payload(initial_tree.rev));
    }

    let mut consecutive_transient_errors: u32 = 0;
    // Set after a WS-triggered transient failure so the next iteration retries
    // the HTTP fetch after the backoff sleep even if no new `tree_changed` arrives.
    let mut retry_pending = false;

    // 2. Loop until deadline
    while Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }

        let should_fetch = if ws.is_connected() && !retry_pending {
            // WS active: wait for tree_changed broadcast, but tick at most
            // 500ms so a disconnect mid-wait re-enters the loop and reaches
            // the HTTP poll fallback instead of sleeping to the deadline.
            let tick = WAIT_FOR_POLL_INTERVAL.min(remaining);
            tokio::select! {
                _ = tokio::time::sleep(tick) => false,
                msg = ws_rx.recv() => {
                    match msg {
                        Ok(_event) => true,
                        Err(_) => {
                            // Flap / lagging: retry through the standard 500ms backoff branch.
                            retry_pending = true;
                            false
                        }
                    }
                }
            }
        } else {
            // WS disconnected (or retrying after a transient WS-triggered error):
            // wait 500ms (capped by remaining deadline) and poll HTTP.
            let poll_delay = WAIT_FOR_POLL_INTERVAL.min(remaining);
            tokio::time::sleep(poll_delay).await;
            true
        };

        if !should_fetch {
            continue;
        }

        match bridge.get_ui_tree_observed(None, None, "wait_for").await {
            Ok(tree) => {
                consecutive_transient_errors = 0;
                retry_pending = false;
                if evaluate_condition(&tree, params.where_, &params.value) {
                    return Ok(build_ok_payload(tree.rev));
                }
            }
            Err(e) => {
                if is_transient_fetch_error(e.code) {
                    consecutive_transient_errors += 1;
                    if consecutive_transient_errors > WAIT_FOR_MAX_CONSECUTIVE_TRANSIENT_ERRORS {
                        return Err(e);
                    }
                    retry_pending = true;
                    continue;
                }
                return Err(e);
            }
        }
    }

    // 3. Deadline reached: fetch one final snapshot and propagate any error
    // rather than swallowing it into `ok: false`.
    let final_tree = bridge.get_ui_tree_observed(None, None, "wait_for").await?;
    Ok(build_timeout_payload(final_tree.rev, &final_tree))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use texure_contract::config::ResolvedDeviceConfig;
    use texure_contract::tree::UiNode;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_sequence_bridge(
        responses: Vec<(&'static str, String)>,
    ) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_srv = Arc::clone(&calls);
        let responses = Arc::new(responses);
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf).await;
                let idx = calls_srv.fetch_add(1, Ordering::SeqCst);
                let (status, body) = responses
                    .get(idx)
                    .or_else(|| responses.last())
                    .expect("at least one response");
                let resp = format!(
                    "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
                let _ = stream.flush().await;
            }
        });
        (format!("http://127.0.0.1:{port}"), calls)
    }

    fn make_bridge_and_ws(url: String) -> (BridgeClient, WsSupervisor) {
        let cfg = ResolvedDeviceConfig {
            url,
            token: "test-token".to_string(),
            timeout_secs: 5,
        };
        let bridge = BridgeClient::new(cfg.clone()).expect("bridge");
        let ws = WsSupervisor::new(cfg);
        (bridge, ws)
    }

    fn tree_json(rev: u64, text: Option<&str>) -> String {
        let nodes = match text {
            Some(t) => serde_json::json!([{
                "id": "txt",
                "text": t,
                "cls": "TextView",
                "bounds": [0, 0, 100, 40],
                "clickable": false,
                "editable": false
            }]),
            None => serde_json::json!([]),
        };
        serde_json::json!({
            "rev": rev,
            "window": "MainActivity",
            "nodes": nodes
        })
        .to_string()
    }

    fn error_json(code: ErrorCode, msg: &str) -> String {
        serde_json::json!({
            "error": {
                "code": code.as_str(),
                "message": msg,
                "hint": code.agent_hint()
            }
        })
        .to_string()
    }

    #[test]
    fn test_predicate_evaluation() {
        let tree = UiTree::new(
            42,
            "MainActivity",
            vec![
                UiNode {
                    id: Some("btn_login".to_string()),
                    text: Some("Log in now".to_string()),
                    cd: None,
                    cls: Some("Button".to_string()),
                    bounds: Some([0, 0, 100, 50]),
                    clickable: true,
                    editable: false,
                    scrollable: false,
                    index: Some(0),
                    hash: None,
                    clipped: None,
                    children: Vec::new(),
                },
                UiNode {
                    id: Some("spinner".to_string()),
                    text: Some("Loading...".to_string()),
                    cd: None,
                    cls: Some("ProgressBar".to_string()),
                    bounds: Some([0, 50, 100, 50]),
                    clickable: false,
                    editable: false,
                    scrollable: false,
                    index: Some(1),
                    hash: None,
                    clipped: None,
                    children: Vec::new(),
                },
            ],
        );

        // Text condition
        assert!(evaluate_condition(&tree, WaitForWhere::Text, "log in"));
        assert!(!evaluate_condition(&tree, WaitForWhere::Text, "Sign Out"));

        // Tag condition
        assert!(evaluate_condition(&tree, WaitForWhere::Tag, "btn_login"));
        assert!(!evaluate_condition(&tree, WaitForWhere::Tag, "nonexistent"));

        // Hidden condition
        assert!(!evaluate_condition(&tree, WaitForWhere::Hidden, "Loading"));
        assert!(evaluate_condition(
            &tree,
            WaitForWhere::Hidden,
            "MissingSpinner"
        ));
    }

    #[test]
    fn test_transient_error_classification() {
        assert!(is_transient_fetch_error(ErrorCode::Offline));
        assert!(is_transient_fetch_error(ErrorCode::Busy));

        assert!(!is_transient_fetch_error(ErrorCode::BridgeStopped));
        assert!(!is_transient_fetch_error(ErrorCode::AuthFailed));
        assert!(!is_transient_fetch_error(ErrorCode::CaptureFailed));
        assert!(!is_transient_fetch_error(ErrorCode::ScreenOff));
        assert!(!is_transient_fetch_error(ErrorCode::DeviceLocked));
        assert!(!is_transient_fetch_error(ErrorCode::HumanSteering));
    }

    #[tokio::test]
    async fn test_execute_wait_for_rejects_empty_value_defensively() {
        let (url, calls) = spawn_sequence_bridge(vec![("200 OK", tree_json(1, Some("Hi")))]).await;
        let (bridge, ws) = make_bridge_and_ws(url);
        let params = WaitForParams {
            where_: WaitForWhere::Text,
            value: "   ".to_string(),
            timeout: Some(1),
            verbose: None,
        };
        let err = execute_wait_for(&params, &bridge, &ws)
            .await
            .expect_err("empty value must fail defensively");
        assert_eq!(
            err.message,
            texure_contract::tools::WAIT_FOR_EMPTY_VALUE_ERROR
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn test_execute_wait_for_initial_snapshot_is_fail_fast() {
        let (url, calls) = spawn_sequence_bridge(vec![(
            "409 Conflict",
            error_json(ErrorCode::Busy, "busy on initial"),
        )])
        .await;
        let (bridge, ws) = make_bridge_and_ws(url);
        let params = WaitForParams {
            where_: WaitForWhere::Text,
            value: "Ready".to_string(),
            timeout: Some(5),
            verbose: None,
        };
        let err = execute_wait_for(&params, &bridge, &ws)
            .await
            .expect_err("initial snapshot must fail fast");
        assert_eq!(err.code, ErrorCode::Busy);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn test_execute_wait_for_retries_three_transient_errors_then_succeeds() {
        let (url, calls) = spawn_sequence_bridge(vec![
            ("200 OK", tree_json(1, None)),
            ("409 Conflict", error_json(ErrorCode::Busy, "busy 1")),
            ("409 Conflict", error_json(ErrorCode::Busy, "busy 2")),
            ("409 Conflict", error_json(ErrorCode::Busy, "busy 3")),
            ("200 OK", tree_json(2, Some("ReadyNow"))),
        ])
        .await;
        let (bridge, ws) = make_bridge_and_ws(url);
        let params = WaitForParams {
            where_: WaitForWhere::Text,
            value: "ReadyNow".to_string(),
            timeout: Some(5),
            verbose: None,
        };
        let res = execute_wait_for(&params, &bridge, &ws)
            .await
            .expect("should recover on 4th mid-poll fetch");
        assert_eq!(res.structured_content.unwrap()["ok"], true);
        assert_eq!(calls.load(Ordering::SeqCst), 5);
    }

    #[tokio::test]
    async fn test_execute_wait_for_aborts_on_fourth_consecutive_transient_error() {
        let (url, calls) = spawn_sequence_bridge(vec![
            ("200 OK", tree_json(1, None)),
            ("409 Conflict", error_json(ErrorCode::Busy, "busy")),
        ])
        .await;
        let (bridge, ws) = make_bridge_and_ws(url);
        let params = WaitForParams {
            where_: WaitForWhere::Text,
            value: "ReadyNow".to_string(),
            timeout: Some(10),
            verbose: None,
        };
        let err = execute_wait_for(&params, &bridge, &ws)
            .await
            .expect_err("4th consecutive transient error must abort");
        assert_eq!(err.code, ErrorCode::Busy);
        assert_eq!(calls.load(Ordering::SeqCst), 5);
    }

    #[tokio::test]
    async fn test_execute_wait_for_aborts_immediately_on_bridge_stopped() {
        let (url, calls) = spawn_sequence_bridge(vec![
            ("200 OK", tree_json(1, None)),
            (
                "503 Service Unavailable",
                error_json(ErrorCode::BridgeStopped, "stopped"),
            ),
        ])
        .await;
        let (bridge, ws) = make_bridge_and_ws(url);
        let params = WaitForParams {
            where_: WaitForWhere::Text,
            value: "ReadyNow".to_string(),
            timeout: Some(5),
            verbose: None,
        };
        let err = execute_wait_for(&params, &bridge, &ws)
            .await
            .expect_err("BridgeStopped must abort immediately");
        assert_eq!(err.code, ErrorCode::BridgeStopped);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn test_execute_wait_for_propagates_final_deadline_error() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_srv = Arc::clone(&calls);
        // Start clock before `execute_wait_for` so request latency cannot push
        // the deadline check past the 1s timeout; 850ms sits past the ~500ms
        // first poll and catches deadline-window error propagation without a
        // fixed request-count assumption.
        let started_at = std::time::Instant::now();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf).await;
                let _ = calls_srv.fetch_add(1, Ordering::SeqCst);
                let (status, body) = if started_at.elapsed() >= Duration::from_millis(850) {
                    (
                        "401 Unauthorized",
                        error_json(ErrorCode::AuthFailed, "token rotated"),
                    )
                } else {
                    ("200 OK", tree_json(10, None))
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
                let _ = stream.flush().await;
            }
        });

        let (bridge, ws) = make_bridge_and_ws(format!("http://127.0.0.1:{port}"));
        let params = WaitForParams {
            where_: WaitForWhere::Text,
            value: "Never".to_string(),
            timeout: Some(0), // clamped to 1s
            verbose: None,
        };
        let err = execute_wait_for(&params, &bridge, &ws)
            .await
            .expect_err("deadline-window error must not be swallowed");
        assert_eq!(err.code, ErrorCode::AuthFailed);
        assert!(calls.load(Ordering::SeqCst) >= 2);
    }

    #[tokio::test]
    async fn test_execute_wait_for_resets_transient_counter_on_success() {
        let (url, calls) = spawn_sequence_bridge(vec![
            ("200 OK", tree_json(1, None)),
            ("409 Conflict", error_json(ErrorCode::Busy, "busy 1")),
            ("409 Conflict", error_json(ErrorCode::Busy, "busy 2")),
            ("409 Conflict", error_json(ErrorCode::Busy, "busy 3")),
            ("200 OK", tree_json(2, None)),
            ("409 Conflict", error_json(ErrorCode::Busy, "busy 4")),
            ("409 Conflict", error_json(ErrorCode::Busy, "busy 5")),
            ("409 Conflict", error_json(ErrorCode::Busy, "busy 6")),
            ("200 OK", tree_json(3, Some("ReadyNow"))),
        ])
        .await;
        let (bridge, ws) = make_bridge_and_ws(url);
        let params = WaitForParams {
            where_: WaitForWhere::Text,
            value: "ReadyNow".to_string(),
            timeout: Some(10),
            verbose: None,
        };
        let res = execute_wait_for(&params, &bridge, &ws)
            .await
            .expect("counter must reset after non-matching Ok fetch");
        assert_eq!(res.structured_content.unwrap()["ok"], true);
        assert_eq!(calls.load(Ordering::SeqCst), 9);
    }

    #[tokio::test]
    async fn test_execute_wait_for_ws_retries_after_transient_error_without_second_event() {
        let (url, calls) = spawn_sequence_bridge(vec![
            ("200 OK", tree_json(1, None)),
            ("409 Conflict", error_json(ErrorCode::Busy, "busy once")),
            ("200 OK", tree_json(2, Some("ReadyNow"))),
        ])
        .await;
        let (bridge, ws) = make_bridge_and_ws(url);
        ws.set_connected_for_test(true);

        let ws_sender = ws.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let _ = ws_sender.notify(texure_contract::bridge::TreeChangedEvent::new(2));
        });

        let params = WaitForParams {
            where_: WaitForWhere::Text,
            value: "ReadyNow".to_string(),
            timeout: Some(5),
            verbose: None,
        };
        let res = execute_wait_for(&params, &bridge, &ws)
            .await
            .expect("WS transient error must retry via HTTP even without another WS event");
        let body = res.structured_content.expect("structured content");
        assert_eq!(body["ok"], true);
        assert_eq!(body["rev"], 2);
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }
}

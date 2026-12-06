use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{watch, Semaphore};
use tokio::task::JoinSet;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::frame::coding::{Data, OpCode};
use tokio_tungstenite::tungstenite::protocol::frame::Frame;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, error, info, warn};

/// Maximum concurrent per-message RPC handler tasks spawned by the tunnel reader.
pub const MAX_IN_FLIGHT_RPC: usize = 16;
/// Maximum assembled WebSocket message size (16 MiB).
pub const MAX_TUNNEL_MESSAGE_SIZE: usize = 16 * 1024 * 1024;
/// Maximum single WebSocket frame size (4 MiB).
pub const MAX_TUNNEL_FRAME_SIZE: usize = 4 * 1024 * 1024;

/// Build a correlated error envelope for an incoming tunnel RPC message.
fn correlated_error_reply(raw_msg: &str, code: &str, message: &str, hint: &str) -> String {
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw_msg) {
        if let Some(seq) = val.get("seq").cloned() {
            return serde_json::json!({
                "v": 1,
                "seq": seq,
                "payload": {
                    "error": {
                        "code": code,
                        "message": message,
                        "hint": hint
                    }
                }
            })
            .to_string();
        }
        if val.get("jsonrpc").is_some() || val.get("id").is_some() {
            let id = val.get("id").cloned().unwrap_or(serde_json::Value::Null);
            return serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32000,
                    "message": format!("{code}: {message}")
                }
            })
            .to_string();
        }
    }
    serde_json::json!({
        "v": 1,
        "payload": {
            "error": {
                "code": code,
                "message": message,
                "hint": hint
            }
        }
    })
    .to_string()
}

/// Build a correlated `BUSY` backpressure reply when the per-message concurrency cap is full.
fn busy_backpressure_reply(raw_msg: &str) -> String {
    correlated_error_reply(
        raw_msg,
        "BUSY",
        "companion RPC concurrency limit reached",
        "retry after active tunnel RPC completes",
    )
}

/// Build a correlated error reply when an RPC response exceeds `MAX_TUNNEL_MESSAGE_SIZE`.
fn oversized_reply_error(raw_msg: &str, len: usize) -> String {
    correlated_error_reply(
        raw_msg,
        "CAPTURE_FAILED",
        &format!(
            "tunnel reply size ({len} bytes) exceeds maximum message limit ({MAX_TUNNEL_MESSAGE_SIZE} bytes)"
        ),
        "reduce screenshot or payload size below 16 MiB",
    )
}

/// Send an outbound tunnel message, fragmenting oversized text payloads into
/// `<= MAX_TUNNEL_FRAME_SIZE` WebSocket continuation frames so no single frame
/// exceeds the gateway's frame cap (and never interleaving text heartbeats).
async fn send_tunnel_message<S>(
    write: &mut S,
    msg: Message,
) -> Result<(), tokio_tungstenite::tungstenite::Error>
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    match msg {
        Message::Text(txt) if txt.len() > MAX_TUNNEL_FRAME_SIZE => {
            if txt.len() > MAX_TUNNEL_MESSAGE_SIZE {
                return Err(tokio_tungstenite::tungstenite::Error::Capacity(
                    tokio_tungstenite::tungstenite::error::CapacityError::MessageTooLong {
                        size: txt.len(),
                        max_size: MAX_TUNNEL_MESSAGE_SIZE,
                    },
                ));
            }
            let bytes = txt.into_bytes();
            let total_chunks = bytes.len().div_ceil(MAX_TUNNEL_FRAME_SIZE);
            for (idx, chunk) in bytes.chunks(MAX_TUNNEL_FRAME_SIZE).enumerate() {
                let opcode = if idx == 0 {
                    OpCode::Data(Data::Text)
                } else {
                    OpCode::Data(Data::Continue)
                };
                let is_final = idx + 1 == total_chunks;
                let frame = Frame::message(chunk.to_vec(), opcode, is_final);
                write.send(Message::Frame(frame)).await?;
            }
            Ok(())
        }
        other => write.send(other).await,
    }
}

/// Connection state of the reverse WebSocket tunnel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum TunnelState {
    Connected,
    Connecting,
    Disconnected,
    Error,
}

impl std::fmt::Display for TunnelState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TunnelState::Connected => write!(f, "CONNECTED"),
            TunnelState::Connecting => write!(f, "CONNECTING"),
            TunnelState::Disconnected => write!(f, "DISCONNECTED"),
            TunnelState::Error => write!(f, "ERROR"),
        }
    }
}

/// Initial registration handshake sent upon WebSocket connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterHandshake {
    pub action: String,
    pub token: String,
}

impl RegisterHandshake {
    pub fn new(token: impl Into<String>) -> Self {
        Self {
            action: "register".to_string(),
            token: token.into(),
        }
    }
}

/// Configuration for the reverse WebSocket tunnel.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TunnelConfig {
    pub url: String,
    pub token: String,
    #[serde(default = "default_heartbeat_interval_secs")]
    pub heartbeat_interval_secs: u64,
    #[serde(default = "default_backoff_delays")]
    pub backoff_delays_secs: Vec<u64>,
}

fn default_heartbeat_interval_secs() -> u64 {
    15
}

fn default_backoff_delays() -> Vec<u64> {
    vec![1, 3, 10]
}

impl Default for TunnelConfig {
    fn default() -> Self {
        Self {
            url: "ws://127.0.0.1:8766/tunnel".to_string(),
            token: String::new(),
            heartbeat_interval_secs: default_heartbeat_interval_secs(),
            backoff_delays_secs: default_backoff_delays(),
        }
    }
}

pub type MessageHandler = Arc<dyn Fn(String) -> Option<String> + Send + Sync>;
pub type StateListener = Arc<dyn Fn(TunnelState) + Send + Sync>;

/// Handle to control the running tunnel supervisor.
pub struct TunnelHandle {
    stop_tx: watch::Sender<bool>,
    state_rx: watch::Receiver<TunnelState>,
    running: Arc<AtomicBool>,
    join_handle: Arc<tokio::sync::Mutex<Option<tokio::task::JoinHandle<()>>>>,
    latency_ms: Arc<std::sync::atomic::AtomicU32>,
}

impl TunnelHandle {
    /// Request graceful shutdown of the tunnel and await task completion (with bounded timeout).
    pub async fn stop(&self) {
        let _ = self.stop_tx.send(true);
        let mut guard = self.join_handle.lock().await;
        if let Some(mut handle) = guard.take() {
            if tokio::time::timeout(Duration::from_secs(5), &mut handle)
                .await
                .is_err()
            {
                handle.abort();
            }
        }
    }

    /// Check current connection state.
    pub fn current_state(&self) -> TunnelState {
        *self.state_rx.borrow()
    }

    /// Obtain a receiver to watch state changes.
    pub fn watch_state(&self) -> watch::Receiver<TunnelState> {
        self.state_rx.clone()
    }

    /// Whether supervisor is actively running.
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// Measured heartbeat round-trip latency in milliseconds.
    pub fn latency_ms(&self) -> u32 {
        self.latency_ms.load(Ordering::Relaxed)
    }
}

/// Outbound Reverse WebSocket Tunnel Client.
pub struct ReverseTunnel {
    config: TunnelConfig,
    state_tx: watch::Sender<TunnelState>,
    state_rx: watch::Receiver<TunnelState>,
    state_listener: Option<StateListener>,
    message_handler: Option<MessageHandler>,
    proxy_router: Option<Arc<crate::proxy::ProxyRouter>>,
}

impl ReverseTunnel {
    pub fn new(config: TunnelConfig) -> Self {
        let (state_tx, state_rx) = watch::channel(TunnelState::Disconnected);
        Self {
            config,
            state_tx,
            state_rx,
            state_listener: None,
            message_handler: None,
            proxy_router: None,
        }
    }

    pub fn with_state_listener(
        mut self,
        listener: impl Fn(TunnelState) + Send + Sync + 'static,
    ) -> Self {
        self.state_listener = Some(Arc::new(listener));
        self
    }

    pub fn with_message_handler(
        mut self,
        handler: impl Fn(String) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        self.message_handler = Some(Arc::new(handler));
        self
    }

    pub fn with_proxy_router(mut self, proxy_router: Arc<crate::proxy::ProxyRouter>) -> Self {
        self.proxy_router = Some(proxy_router);
        self
    }

    fn notify_state(&self, state: TunnelState) {
        let _ = self.state_tx.send(state);
        if let Some(ref listener) = self.state_listener {
            listener(state);
        }
    }

    /// Launch supervisor background loop and return control handle.
    pub fn start(self) -> TunnelHandle {
        let (stop_tx, mut stop_rx) = watch::channel(false);
        let state_rx = self.state_rx.clone();
        let running = Arc::new(AtomicBool::new(true));
        let running_clone = running.clone();
        let latency_ms = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let latency_clone = latency_ms.clone();

        let join_handle = tokio::spawn(async move {
            if let Err(reason) = texure_contract::config::validate_tunnel_url(&self.config.url) {
                error!(error = %reason, "Refusing to attach bearer token to invalid tunnel URL");
                self.notify_state(TunnelState::Error);
                running_clone.store(false, Ordering::SeqCst);
                return;
            }

            let backoff_schedule = if self.config.backoff_delays_secs.is_empty() {
                vec![1, 3, 10]
            } else {
                self.config.backoff_delays_secs.clone()
            };

            let mut backoff_idx = 0;

            while !*stop_rx.borrow() {
                self.notify_state(TunnelState::Connecting);
                info!(url = %self.config.url, "Attempting reverse WebSocket connection");

                let connect_fut = async {
                    let mut request = match self.config.url.as_str().into_client_request() {
                        Ok(r) => r,
                        Err(e) => {
                            return Err(tokio_tungstenite::tungstenite::Error::Io(
                                std::io::Error::new(
                                    std::io::ErrorKind::InvalidInput,
                                    e.to_string(),
                                ),
                            ));
                        }
                    };
                    if !self.config.token.is_empty() {
                        match format!("Bearer {}", self.config.token).parse() {
                            Ok(val) => {
                                request.headers_mut().insert("Authorization", val);
                            }
                            Err(e) => {
                                warn!(error = %e, "Failed to construct Authorization header for tunnel dial");
                            }
                        }
                    }
                    let ws_config = WebSocketConfig {
                        max_message_size: Some(MAX_TUNNEL_MESSAGE_SIZE),
                        max_frame_size: Some(MAX_TUNNEL_FRAME_SIZE),
                        ..Default::default()
                    };
                    tokio_tungstenite::connect_async_with_config(request, Some(ws_config), false)
                        .await
                };

                let connect_timed = tokio::time::timeout(Duration::from_secs(10), connect_fut);

                let connect_result = tokio::select! {
                    res = stop_rx.changed() => {
                        if res.is_err() || *stop_rx.borrow() {
                            break;
                        }
                        continue;
                    }
                    res = connect_timed => res,
                };

                match connect_result {
                    Ok(Ok((ws_stream, _response))) => {
                        info!("Reverse WebSocket connection established, sending handshake");
                        self.notify_state(TunnelState::Connected);
                        backoff_idx = 0; // Reset backoff on successful connect

                        let (mut write, mut read) = ws_stream.split();
                        let (outbound_tx, mut outbound_rx) =
                            tokio::sync::mpsc::channel::<Message>(64);
                        let (busy_tx, mut busy_rx) = tokio::sync::mpsc::channel::<Message>(128);
                        let (control_tx, mut control_rx) =
                            tokio::sync::mpsc::channel::<Message>(16);

                        // 1. Send register handshake
                        let handshake = RegisterHandshake::new(&self.config.token);
                        let handshake_json = serde_json::to_string(&handshake)
                            .unwrap_or_else(|_| "{\"action\":\"register\"}".to_string());

                        if let Err(e) = write.send(Message::Text(handshake_json)).await {
                            error!(error = %e, "Failed to send register handshake");
                            self.notify_state(TunnelState::Error);
                        } else {
                            // 2. Run session loop with heartbeat ping/pong & pong deadline
                            let mut ping_interval = tokio::time::interval(Duration::from_secs(
                                self.config.heartbeat_interval_secs.max(1),
                            ));
                            ping_interval.tick().await; // Initial tick
                            let mut last_pong = std::time::Instant::now();
                            let mut last_ping_sent: Option<std::time::Instant> = None;
                            let pong_timeout =
                                Duration::from_secs(self.config.heartbeat_interval_secs.max(1) * 2)
                                    .max(Duration::from_secs(10));

                            let mut session_active = true;
                            let rpc_semaphore = Arc::new(Semaphore::new(MAX_IN_FLIGHT_RPC));
                            let mut rpc_tasks: JoinSet<()> = JoinSet::new();

                            while session_active && !*stop_rx.borrow() {
                                while let Ok(ctrl_msg) = control_rx.try_recv() {
                                    if let Err(e) = write.send(ctrl_msg).await {
                                        warn!(error = %e, "Failed to write heartbeat WebSocket message");
                                        session_active = false;
                                        break;
                                    }
                                }
                                if !session_active {
                                    break;
                                }

                                tokio::select! {
                                    res = stop_rx.changed() => {
                                        if res.is_err() || *stop_rx.borrow() {
                                            info!("Stop signal received, closing WebSocket tunnel");
                                            let _ = write.send(Message::Close(None)).await;
                                            session_active = false;
                                        }
                                    }
                                    Some(ctrl_msg) = control_rx.recv() => {
                                        if let Err(e) = write.send(ctrl_msg).await {
                                            warn!(error = %e, "Failed to write heartbeat WebSocket message");
                                            session_active = false;
                                        }
                                    }
                                    Some(busy_msg) = busy_rx.recv() => {
                                        if let Err(e) = write.send(busy_msg).await {
                                            warn!(error = %e, "Failed to write BUSY backpressure message");
                                            session_active = false;
                                        }
                                    }
                                    Some(out_msg) = outbound_rx.recv() => {
                                        if let Err(e) = send_tunnel_message(&mut write, out_msg).await {
                                            warn!(error = %e, "Failed to write outbound WebSocket message");
                                            session_active = false;
                                        }
                                    }
                                    _ = rpc_tasks.join_next(), if !rpc_tasks.is_empty() => {}
                                    _ = ping_interval.tick() => {
                                        if last_pong.elapsed() > pong_timeout {
                                            warn!("Heartbeat pong timeout exceeded; terminating tunnel to reconnect");
                                            session_active = false;
                                        } else {
                                            debug!("Sending heartbeat ping");
                                            last_ping_sent = Some(std::time::Instant::now());
                                            if let Err(e) = write.send(Message::Ping(vec![])).await {
                                                warn!(error = %e, "Failed to send ping heartbeat");
                                                session_active = false;
                                            }
                                        }
                                    }
                                    msg = read.next() => {
                                        match msg {
                                            Some(Ok(Message::Text(txt))) => {
                                                let trimmed = txt.trim();
                                                if trimmed == "tunnel.ping" {
                                                    debug!("Received text-framed heartbeat ping; replying with tunnel.pong");
                                                    last_pong = std::time::Instant::now();
                                                    let _ = control_tx.try_send(Message::Text("tunnel.pong".to_string()));
                                                } else if trimmed == "tunnel.pong" {
                                                    debug!("Received text-framed heartbeat pong ACK");
                                                    last_pong = std::time::Instant::now();
                                                    if let Some(sent) = last_ping_sent.take() {
                                                        let rtt = sent.elapsed().as_millis() as u32;
                                                        latency_clone.store(rtt, Ordering::Relaxed);
                                                    }
                                                } else {
                                                    debug!(len = txt.len(), "Received RPC message over tunnel");
                                                    match Arc::clone(&rpc_semaphore).try_acquire_owned() {
                                                        Ok(permit) => {
                                                            let router = self.proxy_router.clone();
                                                            let handler = self.message_handler.clone();
                                                            let tx = outbound_tx.clone();
                                                            rpc_tasks.spawn(async move {
                                                                let _permit = permit;
                                                                let reply = if let Some(ref r) = router {
                                                                    r.handle_message(&txt).await
                                                                } else if let Some(ref h) = handler {
                                                                    h(txt.clone())
                                                                } else {
                                                                    None
                                                                };
                                                                if let Some(reply) = reply {
                                                                    let bounded = if reply.len() > MAX_TUNNEL_MESSAGE_SIZE {
                                                                        warn!(
                                                                            len = reply.len(),
                                                                            max = MAX_TUNNEL_MESSAGE_SIZE,
                                                                            "Tunnel RPC reply exceeds max message size; returning correlated error"
                                                                        );
                                                                        oversized_reply_error(&txt, reply.len())
                                                                    } else {
                                                                        reply
                                                                    };
                                                                    let _ = tx.send(Message::Text(bounded)).await;
                                                                }
                                                            });
                                                        }
                                                        Err(_) => {
                                                            warn!("Tunnel RPC concurrency bound ({MAX_IN_FLIGHT_RPC}) saturated; sending BUSY backpressure");
                                                            let busy = busy_backpressure_reply(&txt);
                                                            if busy_tx.try_send(Message::Text(busy)).is_err() {
                                                                warn!("BUSY backpressure queue saturated; dropping excess BUSY reply");
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            Some(Ok(Message::Ping(payload))) => {
                                                debug!("Received ping, replying with pong");
                                                let _ = control_tx.try_send(Message::Pong(payload));
                                            }
                                            Some(Ok(Message::Pong(_))) => {
                                                debug!("Received pong heartbeat ACK");
                                                last_pong = std::time::Instant::now();
                                                if let Some(sent) = last_ping_sent.take() {
                                                    let rtt = sent.elapsed().as_millis() as u32;
                                                    latency_clone.store(rtt, Ordering::Relaxed);
                                                }
                                            }
                                            Some(Ok(Message::Close(reason))) => {
                                                info!(?reason, "Server closed WebSocket connection");
                                                session_active = false;
                                            }
                                            Some(Err(e)) => {
                                                warn!(error = %e, "WebSocket stream error");
                                                session_active = false;
                                            }
                                            None => {
                                                info!("WebSocket stream EOF reached");
                                                session_active = false;
                                            }
                                            _ => {}
                                        }
                                    }
                                }
                            }
                            rpc_tasks.abort_all();
                        }
                    }
                    Ok(Err(e)) => {
                        warn!(error = %e, "Failed to connect reverse WebSocket tunnel");
                        self.notify_state(TunnelState::Error);
                    }
                    Err(_) => {
                        warn!("Reverse WebSocket connection attempt timed out");
                        self.notify_state(TunnelState::Error);
                    }
                }

                if *stop_rx.borrow() {
                    break;
                }

                // Disconnected from server
                self.notify_state(TunnelState::Disconnected);

                // Compute exponential backoff delay
                let delay_secs = backoff_schedule
                    .get(backoff_idx)
                    .copied()
                    .unwrap_or(*backoff_schedule.last().unwrap_or(&10));

                if backoff_idx + 1 < backoff_schedule.len() {
                    backoff_idx += 1;
                }

                info!(delay_secs, "Backing off before reconnect attempt");
                tokio::select! {
                    res = stop_rx.changed() => {
                        if res.is_err() || *stop_rx.borrow() {
                            break;
                        }
                    }
                    _ = tokio::time::sleep(Duration::from_secs(delay_secs)) => {}
                }
            }

            self.notify_state(TunnelState::Disconnected);
            running_clone.store(false, Ordering::SeqCst);
            info!("Reverse WebSocket tunnel supervisor stopped");
        });

        TunnelHandle {
            stop_tx,
            state_rx,
            running,
            join_handle: Arc::new(tokio::sync::Mutex::new(Some(join_handle))),
            latency_ms,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use tokio::net::TcpListener;
    use tokio::sync::Mutex;

    #[tokio::test]
    async fn test_handshake_and_ping_pong() {
        // Start mock WS server
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server_url = format!("ws://127.0.0.1:{}", port);

        let received_handshake = Arc::new(Mutex::new(None));
        let received_handshake_clone = received_handshake.clone();
        let ping_count = Arc::new(AtomicUsize::new(0));
        let ping_count_clone = ping_count.clone();

        tokio::spawn(async move {
            if let Ok((stream, _)) = listener.accept().await {
                if let Ok(mut ws_stream) = tokio_tungstenite::accept_async(stream).await {
                    while let Some(msg) = ws_stream.next().await {
                        match msg {
                            Ok(Message::Text(txt)) => {
                                let mut slot = received_handshake_clone.lock().await;
                                *slot = Some(txt);
                            }
                            Ok(Message::Ping(_)) => {
                                ping_count_clone.fetch_add(1, Ordering::SeqCst);
                                let _ = ws_stream.send(Message::Pong(vec![])).await;
                            }
                            Ok(Message::Close(_)) => break,
                            _ => {}
                        }
                    }
                }
            }
        });

        // Start client tunnel with 1s heartbeat
        let config = TunnelConfig {
            url: server_url,
            token: "test-auth-token-42".to_string(),
            heartbeat_interval_secs: 1,
            backoff_delays_secs: vec![1, 2],
        };

        let tunnel = ReverseTunnel::new(config);
        let handle = tunnel.start();

        // Wait for connect and handshake
        let start = std::time::Instant::now();
        while handle.current_state() != TunnelState::Connected
            && start.elapsed() < Duration::from_secs(5)
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(handle.current_state(), TunnelState::Connected);

        while received_handshake.lock().await.is_none() && start.elapsed() < Duration::from_secs(5)
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        let handshake_val = received_handshake
            .lock()
            .await
            .clone()
            .expect("handshake received");
        let parsed: RegisterHandshake =
            serde_json::from_str(&handshake_val).expect("valid handshake json");
        assert_eq!(parsed.action, "register");
        assert_eq!(parsed.token, "test-auth-token-42");

        // Wait for at least one ping
        while ping_count.load(Ordering::SeqCst) < 1 && start.elapsed() < Duration::from_secs(5) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(ping_count.load(Ordering::SeqCst) >= 1);

        // Stop tunnel cleanly
        handle.stop().await;
        let stop_start = std::time::Instant::now();
        while (handle.is_running() || handle.current_state() != TunnelState::Disconnected)
            && stop_start.elapsed() < Duration::from_secs(5)
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(handle.current_state(), TunnelState::Disconnected);
        assert!(!handle.is_running());
    }

    #[tokio::test]
    async fn test_reconnect_backoff_schedule() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server_url = format!("ws://127.0.0.1:{}", port);
        drop(listener); // Immediately drop so connections fail

        let state_transitions = Arc::new(std::sync::Mutex::new(Vec::new()));
        let st_clone = state_transitions.clone();

        let config = TunnelConfig {
            url: server_url,
            token: "tok".to_string(),
            heartbeat_interval_secs: 5,
            backoff_delays_secs: vec![1, 2],
        };

        let tunnel = ReverseTunnel::new(config).with_state_listener(move |st| {
            let mut list = st_clone.lock().unwrap();
            list.push(st);
        });

        let handle = tunnel.start();

        // Dynamically wait for failure transitions (Connecting -> Error -> Disconnected)
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            let list = state_transitions.lock().unwrap().clone();
            if list.contains(&TunnelState::Connecting)
                && list.contains(&TunnelState::Error)
                && list.contains(&TunnelState::Disconnected)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        let list = state_transitions.lock().unwrap().clone();
        // Should have transitioned through Connecting -> Error -> Disconnected
        assert!(list.contains(&TunnelState::Connecting));
        assert!(list.contains(&TunnelState::Error));
        assert!(list.contains(&TunnelState::Disconnected));

        handle.stop().await;
        let stop_start = std::time::Instant::now();
        while (handle.is_running() || handle.current_state() != TunnelState::Disconnected)
            && stop_start.elapsed() < Duration::from_secs(5)
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(handle.current_state(), TunnelState::Disconnected);
        assert!(!handle.is_running());
    }

    #[tokio::test]
    async fn test_drop_handle_terminates_supervisor() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);

        let config = TunnelConfig {
            url: format!("ws://127.0.0.1:{}", port),
            token: "tok".to_string(),
            heartbeat_interval_secs: 5,
            backoff_delays_secs: vec![1, 2],
        };

        let tunnel = ReverseTunnel::new(config);
        let handle = tunnel.start();
        let running_clone = handle.running.clone();
        assert!(running_clone.load(Ordering::SeqCst));

        // Dropping the handle drops stop_tx, which must terminate the supervisor
        drop(handle);

        let start = std::time::Instant::now();
        while running_clone.load(Ordering::SeqCst) && start.elapsed() < Duration::from_secs(5) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(!running_clone.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn test_rejects_http_and_non_loopback_ws_before_attaching_token() {
        let canary_hit = Arc::new(AtomicBool::new(false));
        let canary_hit_srv = Arc::clone(&canary_hit);
        let canary = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let canary_port = canary.local_addr().unwrap().port();
        let canary_task = tokio::spawn(async move {
            if canary.accept().await.is_ok() {
                canary_hit_srv.store(true, Ordering::SeqCst);
            }
        });

        for bad_url in [
            format!("http://127.0.0.1:{canary_port}/tunnel"),
            "ws://192.168.1.50:8766/tunnel".to_string(),
        ] {
            let tunnel = ReverseTunnel::new(TunnelConfig {
                url: bad_url.clone(),
                token: "secret-token".to_string(),
                heartbeat_interval_secs: 5,
                backoff_delays_secs: vec![1],
            });
            let handle = tunnel.start();
            let start = std::time::Instant::now();
            while handle.is_running() && start.elapsed() < Duration::from_secs(2) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            assert!(!handle.is_running(), "must stop immediately on {bad_url}");
            assert_eq!(handle.current_state(), TunnelState::Error);
        }

        tokio::time::sleep(Duration::from_millis(50)).await;
        canary_task.abort();
        assert!(!canary_hit.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn test_bounded_rpc_spawn_with_busy_backpressure() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let in_flight = Arc::new(AtomicUsize::new(0));
        let peak_in_flight = Arc::new(AtomicUsize::new(0));
        let in_flight_srv = Arc::clone(&in_flight);
        let peak_srv = Arc::clone(&peak_in_flight);

        let bridge_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let bridge_port = bridge_listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = bridge_listener.accept().await {
                let inf = Arc::clone(&in_flight_srv);
                let pk = Arc::clone(&peak_srv);
                tokio::spawn(async move {
                    let cur = inf.fetch_add(1, Ordering::SeqCst) + 1;
                    pk.fetch_max(cur, Ordering::SeqCst);
                    let mut buf = [0u8; 1024];
                    let _ = stream.read(&mut buf).await;
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    let body = r#"{"rev":42,"window":"com.example/.Main","nodes":[]}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                    inf.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });

        let ws_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ws_port = ws_listener.local_addr().unwrap().port();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<(usize, usize, bool)>();
        tokio::spawn(async move {
            let (stream, _) = ws_listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            // Consume register frame.
            let _ = ws.next().await;

            // Flood 90 concurrent device_tree RPCs (exceeding both the 16-task cap
            // and 64-slot outbound queue) plus a heartbeat ping to prove no select! deadlock.
            for seq in 1..=90u64 {
                let frame = serde_json::json!({
                    "v": 1,
                    "seq": seq,
                    "payload": { "type": "rpc", "rpc": "device_tree", "args": {} }
                })
                .to_string();
                ws.send(Message::Text(frame)).await.unwrap();
            }
            ws.send(Message::Text("tunnel.ping".to_string()))
                .await
                .unwrap();

            let mut ok_count = 0usize;
            let mut busy_count = 0usize;
            let mut pong_seen = false;
            let deadline = std::time::Instant::now() + Duration::from_secs(4);
            while (ok_count + busy_count < 90 || !pong_seen) && std::time::Instant::now() < deadline
            {
                if let Ok(Some(Ok(Message::Text(txt)))) =
                    tokio::time::timeout(Duration::from_millis(500), ws.next()).await
                {
                    if txt.trim() == "tunnel.pong" {
                        pong_seen = true;
                    } else if let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) {
                        if v["payload"]["error"]["code"].as_str() == Some("BUSY") {
                            busy_count += 1;
                        } else if v["payload"]["rev"].as_u64() == Some(42) {
                            ok_count += 1;
                        }
                    }
                }
            }
            let _ = done_tx.send((ok_count, busy_count, pong_seen));
        });

        let router = Arc::new(crate::proxy::ProxyRouter::new(format!(
            "http://127.0.0.1:{bridge_port}"
        )));
        let tunnel = ReverseTunnel::new(TunnelConfig {
            url: format!("ws://127.0.0.1:{ws_port}/tunnel"),
            token: "tok".to_string(),
            heartbeat_interval_secs: 10,
            backoff_delays_secs: vec![1],
        })
        .with_proxy_router(router);
        let handle = tunnel.start();

        let (ok_count, busy_count, pong_seen) = done_rx.await.expect("test server outcome");
        handle.stop().await;

        assert!(pong_seen, "heartbeat must remain responsive during flood");
        assert!(
            busy_count >= 14,
            "expected BUSY backpressure, got {busy_count}"
        );
        assert!(
            ok_count > 0 && ok_count <= MAX_IN_FLIGHT_RPC,
            "expected bounded completed RPCs, got {ok_count}"
        );
        assert!(
            peak_in_flight.load(Ordering::SeqCst) <= MAX_IN_FLIGHT_RPC,
            "peak in-flight {} exceeded bound {}",
            peak_in_flight.load(Ordering::SeqCst),
            MAX_IN_FLIGHT_RPC
        );
    }

    #[tokio::test]
    async fn test_fragments_oversized_reply_within_frame_cap() {
        let ws_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ws_port = ws_listener.local_addr().unwrap().port();
        let reply_payload = "A".repeat(MAX_TUNNEL_FRAME_SIZE + 1024 * 1024);
        let expected_len = reply_payload.len();

        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<(usize, bool)>();
        tokio::spawn(async move {
            let (stream, _) = ws_listener.accept().await.unwrap();
            let ws_cfg = WebSocketConfig {
                max_message_size: Some(MAX_TUNNEL_MESSAGE_SIZE),
                max_frame_size: Some(MAX_TUNNEL_FRAME_SIZE),
                ..Default::default()
            };
            let mut ws = tokio_tungstenite::accept_async_with_config(stream, Some(ws_cfg))
                .await
                .unwrap();
            let _ = ws.next().await; // register

            ws.send(Message::Text(
                serde_json::json!({ "v": 1, "seq": 77, "payload": { "type": "rpc", "rpc": "screenshot" } })
                    .to_string(),
            ))
            .await
            .unwrap();

            let mut received_len = 0usize;
            let pong_seen;
            let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
            loop {
                match tokio::time::timeout_at(deadline, ws.next()).await {
                    Ok(Some(Ok(Message::Text(txt)))) => {
                        if txt.trim() == "tunnel.pong" {
                            pong_seen = true;
                            break;
                        }
                        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) {
                            if v["seq"] == 77 {
                                received_len =
                                    v["payload"]["image"].as_str().map(str::len).unwrap_or(0);
                                ws.send(Message::Text("tunnel.ping".to_string()))
                                    .await
                                    .unwrap();
                            }
                        }
                    }
                    Ok(Some(Ok(Message::Ping(_)))) | Ok(Some(Ok(Message::Pong(_)))) => {}
                    other => panic!("unexpected ws.next() in fragment test: {other:?}"),
                }
            }
            let _ = done_tx.send((received_len, pong_seen));
        });

        let tunnel = ReverseTunnel::new(TunnelConfig {
            url: format!("ws://127.0.0.1:{ws_port}/tunnel"),
            token: "tok".to_string(),
            heartbeat_interval_secs: 10,
            backoff_delays_secs: vec![1],
        })
        .with_message_handler(move |_req| {
            Some(
                serde_json::json!({
                    "v": 1,
                    "seq": 77,
                    "payload": { "image": reply_payload }
                })
                .to_string(),
            )
        });
        let handle = tunnel.start();

        let (received_len, pong_seen) = done_rx.await.expect("fragment test result");
        handle.stop().await;

        assert_eq!(received_len, expected_len);
        assert!(
            pong_seen,
            "tunnel session must remain healthy after fragmented reply"
        );
    }

    #[tokio::test]
    async fn test_oversized_reply_above_message_cap_returns_correlated_error() {
        let ws_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ws_port = ws_listener.local_addr().unwrap().port();
        let oversized = "B".repeat(MAX_TUNNEL_MESSAGE_SIZE + 1024);

        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<(Option<String>, bool)>();
        tokio::spawn(async move {
            let (stream, _) = ws_listener.accept().await.unwrap();
            let ws_cfg = WebSocketConfig {
                max_message_size: Some(MAX_TUNNEL_MESSAGE_SIZE),
                max_frame_size: Some(MAX_TUNNEL_FRAME_SIZE),
                ..Default::default()
            };
            let mut ws = tokio_tungstenite::accept_async_with_config(stream, Some(ws_cfg))
                .await
                .unwrap();
            let _ = ws.next().await; // register

            ws.send(Message::Text(
                serde_json::json!({ "v": 1, "seq": 88, "payload": { "type": "rpc", "rpc": "screenshot" } })
                    .to_string(),
            ))
            .await
            .unwrap();

            let mut error_code = None;
            let pong_seen;
            let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
            loop {
                match tokio::time::timeout_at(deadline, ws.next()).await {
                    Ok(Some(Ok(Message::Text(txt)))) => {
                        if txt.trim() == "tunnel.pong" {
                            pong_seen = true;
                            break;
                        }
                        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) {
                            if v["seq"] == 88 {
                                error_code =
                                    v["payload"]["error"]["code"].as_str().map(str::to_string);
                                ws.send(Message::Text("tunnel.ping".to_string()))
                                    .await
                                    .unwrap();
                            }
                        }
                    }
                    Ok(Some(Ok(Message::Ping(_)))) | Ok(Some(Ok(Message::Pong(_)))) => {}
                    other => panic!("unexpected ws.next() in oversized reply test: {other:?}"),
                }
            }
            let _ = done_tx.send((error_code, pong_seen));
        });

        let tunnel = ReverseTunnel::new(TunnelConfig {
            url: format!("ws://127.0.0.1:{ws_port}/tunnel"),
            token: "tok".to_string(),
            heartbeat_interval_secs: 10,
            backoff_delays_secs: vec![1],
        })
        .with_message_handler(move |_req| {
            Some(
                serde_json::json!({
                    "v": 1,
                    "seq": 88,
                    "payload": { "image": oversized }
                })
                .to_string(),
            )
        });
        let handle = tunnel.start();

        let (error_code, pong_seen) = done_rx.await.expect("oversized reply test result");
        handle.stop().await;

        assert_eq!(error_code.as_deref(), Some("CAPTURE_FAILED"));
        assert!(
            pong_seen,
            "tunnel session must stay alive on >16MiB reply error"
        );
    }
}

use futures_util::StreamExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use texure_contract::bridge::TreeChangedEvent;
use texure_contract::config::ResolvedDeviceConfig;
use tokio::sync::broadcast;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, error, info, warn};

/// Upper bound for a single WebSocket dial (connect + handshake).
const DIAL_TIMEOUT: Duration = Duration::from_secs(10);

/// Supervisor managing background WebSocket connection to the Android Bridge.
#[derive(Clone)]
pub struct WsSupervisor {
    connected: Arc<AtomicBool>,
    disconnected: Arc<AtomicBool>,
    sender: broadcast::Sender<TreeChangedEvent>,
    config: ResolvedDeviceConfig,
}

impl WsSupervisor {
    pub fn new(config: ResolvedDeviceConfig) -> Self {
        let (sender, _) = broadcast::channel(64);
        Self {
            connected: Arc::new(AtomicBool::new(false)),
            disconnected: Arc::new(AtomicBool::new(false)),
            sender,
            config,
        }
    }

    /// Whether the background WebSocket connection is currently active.
    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub(crate) fn set_connected_for_test(&self, connected: bool) {
        self.connected.store(connected, Ordering::SeqCst);
    }

    /// Consume a "the live socket dropped" signal. The MCP server uses it to
    /// check `GET /last-crash` after an app crash (map #223, #231).
    pub fn take_disconnected(&self) -> bool {
        self.disconnected.swap(false, Ordering::SeqCst)
    }

    /// Subscribe to incoming tree_changed events.
    pub fn subscribe(&self) -> broadcast::Receiver<TreeChangedEvent> {
        self.sender.subscribe()
    }

    /// Notify subscribers of a tree change event (used for manual refresh or testing).
    pub fn notify(
        &self,
        event: TreeChangedEvent,
    ) -> Result<usize, broadcast::error::SendError<TreeChangedEvent>> {
        self.sender.send(event)
    }

    /// Spawn the background supervisor loop.
    pub fn spawn(&self) -> tokio::task::JoinHandle<()> {
        let connected = Arc::clone(&self.connected);
        let disconnected = Arc::clone(&self.disconnected);
        let sender = self.sender.clone();
        let config = self.config.clone();

        tokio::spawn(async move {
            let mut parsed =
                match texure_contract::config::validate_bridge_url(config.normalized_url()) {
                    Ok(url) => url,
                    Err(reason) => {
                        error!(error = %reason, "Refusing to dial invalid bridge WebSocket URL");
                        return;
                    }
                };
            let ws_scheme = match parsed.scheme() {
                "https" => "wss",
                "http" => "ws",
                _ => return,
            };
            let _ = parsed.set_scheme(ws_scheme);
            let mut backoff = Duration::from_secs(1);
            let ws_base = parsed.as_str().trim_end_matches('/');
            let ws_url = format!("{ws_base}/ws");

            loop {
                debug!("Attempting WebSocket dial to {ws_url}...");
                let mut req = match ws_url.clone().into_client_request() {
                    Ok(r) => r,
                    Err(e) => {
                        error!("Failed to create WS request: {e}");
                        tokio::time::sleep(backoff).await;
                        continue;
                    }
                };

                let auth_header = format!("Bearer {}", config.token);
                if let Ok(val) = auth_header.parse() {
                    req.headers_mut().insert("Authorization", val);
                }

                // connect_async has no internal timeout: a bridge that accepts
                // TCP but never completes the handshake would stall the
                // supervisor before the backoff sleep, stopping reconnection.
                match tokio::time::timeout(DIAL_TIMEOUT, connect_async(req)).await {
                    Ok(Ok((ws_stream, _))) => {
                        info!("Connected to bridge WebSocket at {ws_url}");
                        connected.store(true, Ordering::SeqCst);
                        backoff = Duration::from_secs(1);

                        let (_, mut read) = ws_stream.split();
                        while let Some(msg_result) = read.next().await {
                            match msg_result {
                                Ok(Message::Text(text)) => {
                                    if let Ok(event) =
                                        serde_json::from_str::<TreeChangedEvent>(&text)
                                    {
                                        let _ = sender.send(event);
                                    }
                                }
                                Ok(Message::Close(_)) => break,
                                Err(e) => {
                                    warn!("WebSocket read error: {e}");
                                    break;
                                }
                                _ => {}
                            }
                        }

                        connected.store(false, Ordering::SeqCst);
                        disconnected.store(true, Ordering::SeqCst);
                        warn!("Bridge WebSocket disconnected; beginning reconnection loop");
                    }
                    Ok(Err(e)) => {
                        connected.store(false, Ordering::SeqCst);
                        debug!("WebSocket connection attempt failed: {e}");
                    }
                    Err(_) => {
                        connected.store(false, Ordering::SeqCst);
                        warn!("WebSocket handshake timed out after {DIAL_TIMEOUT:?}");
                    }
                }

                // Exponential backoff: 1s -> 5s -> 15s (cap at 15s)
                tokio::time::sleep(backoff).await;
                backoff = match backoff.as_secs() {
                    1 => Duration::from_secs(5),
                    5 => Duration::from_secs(15),
                    _ => Duration::from_secs(15),
                };
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_ws_supervisor_refuses_non_lan_url_before_dial() {
        let cfg = ResolvedDeviceConfig {
            url: "http://evil.example:8765".to_string(),
            token: "secret-token".to_string(),
            timeout_secs: 2,
        };
        let sup = WsSupervisor::new(cfg);
        let handle = sup.spawn();
        let res = tokio::time::timeout(Duration::from_secs(1), handle).await;
        assert!(
            res.is_ok(),
            "supervisor should exit immediately on invalid URL"
        );
        assert!(!sup.is_connected());
    }
}

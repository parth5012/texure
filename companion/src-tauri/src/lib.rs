//! Texure Companion Tauri Backend.
//!
//! Provides the outbound reverse WebSocket tunnel engine, local loopback proxy router,
//! and Tauri IPC bridge connecting the React frontend with Android bridge infrastructure.

pub mod commands;
pub mod proxy;
pub mod tunnel;

pub use commands::AppState;
pub use proxy::ProxyRouter;
pub use tunnel::{ReverseTunnel, TunnelConfig, TunnelHandle, TunnelState};

pub use texure_contract as contract;
pub use texure_contract::{
    ErrorCode, JsonRpcError, JsonRpcRequest, JsonRpcResponse, ResolvedDeviceConfig, TapRequest,
    TexureConfig, TypeRequest, UiNode, UiTree,
};

#[cfg(feature = "tauri-app")]
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            use tauri::{Emitter, Manager};
            let handle = app.handle().clone();
            let state = app.state::<AppState>();
            state.set_event_sink(move |event, payload| {
                let _ = handle.emit(event, payload);
            });
            Ok(())
        })
        .manage(AppState::new())
        .invoke_handler(tauri::generate_handler![
            commands::start_tunnel,
            commands::stop_tunnel,
            commands::get_tunnel_status,
            commands::get_target_status,
            commands::get_device_state,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(not(feature = "tauri-app"))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct HeadlessTunnelArgs {
    tunnel_url: String,
    token: String,
    bridge_url: String,
}

#[cfg(not(feature = "tauri-app"))]
fn parse_headless_tunnel_args<I>(args: I) -> Result<Option<HeadlessTunnelArgs>, String>
where
    I: IntoIterator<Item = String>,
{
    let mut iter = args.into_iter().skip(1);
    let mut headless_tunnel = false;
    let mut tunnel_url: Option<String> = None;
    let mut token: Option<String> = None;
    let mut bridge_url = "http://127.0.0.1:8765".to_string();
    let mut unknown_args = Vec::new();

    while let Some(arg) = iter.next() {
        if arg == "--headless-tunnel" {
            headless_tunnel = true;
        } else if let Some(val) = arg.strip_prefix("--tunnel-url=") {
            tunnel_url = Some(val.to_string());
        } else if arg == "--tunnel-url" {
            tunnel_url = Some(
                iter.next()
                    .ok_or_else(|| "missing value for --tunnel-url".to_string())?,
            );
        } else if let Some(val) = arg.strip_prefix("--token=") {
            token = Some(val.to_string());
        } else if arg == "--token" {
            token = Some(
                iter.next()
                    .ok_or_else(|| "missing value for --token".to_string())?,
            );
        } else if let Some(val) = arg.strip_prefix("--bridge-url=") {
            bridge_url = val.to_string();
        } else if arg == "--bridge-url" {
            bridge_url = iter
                .next()
                .ok_or_else(|| "missing value for --bridge-url".to_string())?;
        } else {
            unknown_args.push(arg);
        }
    }

    if !headless_tunnel {
        return Ok(None);
    }

    if let Some(first_unknown) = unknown_args.first() {
        return Err(format!("unknown argument: {first_unknown}"));
    }

    let raw_tunnel_url = tunnel_url
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "--tunnel-url is required with --headless-tunnel".to_string())?;
    let validated_tunnel_url = texure_contract::config::validate_tunnel_url(&raw_tunnel_url)?;
    let token = token
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "--token is required with --headless-tunnel".to_string())?;
    let normalized_bridge_url = bridge_url.trim_end_matches('/');
    let validated_bridge_url = texure_contract::config::validate_bridge_url(normalized_bridge_url)?;

    Ok(Some(HeadlessTunnelArgs {
        tunnel_url: validated_tunnel_url.to_string(),
        token,
        bridge_url: validated_bridge_url
            .to_string()
            .trim_end_matches('/')
            .to_string(),
    }))
}

#[cfg(all(not(feature = "tauri-app"), unix))]
async fn wait_for_shutdown() {
    use tokio::signal::unix::{signal, SignalKind};
    let mut sigterm = signal(SignalKind::terminate()).ok();
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = async {
            if let Some(ref mut s) = sigterm {
                s.recv().await;
            } else {
                std::future::pending::<()>().await;
            }
        } => {}
    }
}

#[cfg(all(not(feature = "tauri-app"), not(unix)))]
async fn wait_for_shutdown() {
    let _ = tokio::signal::ctrl_c().await;
}

#[cfg(not(feature = "tauri-app"))]
pub fn run() {
    let parsed = match parse_headless_tunnel_args(std::env::args()) {
        Ok(Some(cfg)) => cfg,
        Ok(None) => {
            eprintln!(
                "Texure Companion running in headless/core mode (tauri-app feature disabled)."
            );
            return;
        }
        Err(err) => {
            eprintln!("Invalid headless tunnel arguments: {err}");
            std::process::exit(2);
        }
    };

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("create tokio runtime for headless tunnel");

    rt.block_on(async move {
        let router =
            std::sync::Arc::new(ProxyRouter::new(parsed.bridge_url).with_auth_token(&parsed.token));
        let tunnel_config = TunnelConfig {
            url: parsed.tunnel_url,
            token: parsed.token,
            ..TunnelConfig::default()
        };
        let handle = ReverseTunnel::new(tunnel_config)
            .with_proxy_router(router)
            .start();

        wait_for_shutdown().await;
        handle.stop().await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_core_types_integration() {
        // Verify wire types and error codes from texure-contract
        let err = ErrorCode::Offline;
        assert_eq!(err.as_str(), "OFFLINE");

        let req = JsonRpcRequest {
            jsonrpc: "2.0".to_string(),
            id: Some(serde_json::json!(1)),
            method: "ui_tree".to_string(),
            params: None,
        };
        let serialized = serde_json::to_string(&req).expect("serialize jsonrpc request");
        assert!(serialized.contains("ui_tree"));

        let tap = TapRequest::new(42).with_index(5);
        assert_eq!(tap.rev, 42);
        assert_eq!(tap.index, Some(5));
    }

    #[cfg(not(feature = "tauri-app"))]
    #[test]
    fn test_parse_headless_tunnel_args() {
        let none = parse_headless_tunnel_args(["companion".to_string()]).unwrap();
        assert_eq!(none, None);

        let parsed = parse_headless_tunnel_args([
            "companion".to_string(),
            "--headless-tunnel".to_string(),
            "--tunnel-url".to_string(),
            "ws://127.0.0.1:9000/tunnel".to_string(),
            "--token".to_string(),
            "secret-tok".to_string(),
            "--bridge-url".to_string(),
            "http://127.0.0.1:8765".to_string(),
        ])
        .unwrap()
        .expect("parsed args");
        assert_eq!(parsed.tunnel_url, "ws://127.0.0.1:9000/tunnel");
        assert_eq!(parsed.token, "secret-tok");
        assert_eq!(parsed.bridge_url, "http://127.0.0.1:8765");

        let err = parse_headless_tunnel_args([
            "companion".to_string(),
            "--headless-tunnel".to_string(),
            "--tunnel-url".to_string(),
            "ws://127.0.0.1:9000/tunnel".to_string(),
        ])
        .unwrap_err();
        assert!(err.contains("--token"));

        let bad_bridge = parse_headless_tunnel_args([
            "companion".to_string(),
            "--headless-tunnel".to_string(),
            "--tunnel-url=ws://127.0.0.1:9000/tunnel".to_string(),
            "--token=secret-tok".to_string(),
            "--bridge-url=https://evil.example.com:8765".to_string(),
        ])
        .unwrap_err();
        assert!(bad_bridge.contains("Guardrail G11"));

        let bad_tunnel = parse_headless_tunnel_args([
            "companion".to_string(),
            "--headless-tunnel".to_string(),
            "--tunnel-url=ws://192.168.1.50:9000/tunnel".to_string(),
            "--token=secret-tok".to_string(),
        ])
        .unwrap_err();
        assert!(bad_tunnel.contains("Guardrail G11"));

        let missing_host = parse_headless_tunnel_args([
            "companion".to_string(),
            "--headless-tunnel".to_string(),
            "--tunnel-url=file:///tmp/tunnel".to_string(),
            "--token=secret-tok".to_string(),
        ])
        .unwrap_err();
        assert!(missing_host.contains("missing a valid host"));

        let bad_scheme = parse_headless_tunnel_args([
            "companion".to_string(),
            "--headless-tunnel".to_string(),
            "--tunnel-url=http://127.0.0.1:9000/tunnel".to_string(),
            "--token=secret-tok".to_string(),
        ])
        .unwrap_err();
        assert!(bad_scheme.contains("unsupported tunnel scheme"));

        let unknown_before = parse_headless_tunnel_args([
            "companion".to_string(),
            "--bogus".to_string(),
            "--headless-tunnel".to_string(),
            "--tunnel-url=ws://127.0.0.1:9000/tunnel".to_string(),
            "--token=secret-tok".to_string(),
        ])
        .unwrap_err();
        assert!(unknown_before.contains("--bogus"));
    }
}

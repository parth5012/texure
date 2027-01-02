pub mod client_http;
pub mod client_mcp;
pub mod fake_bridge;
pub mod fake_companion;
pub mod fake_mcp;
pub mod history;
pub mod junit;
pub mod recording;
pub mod runner;
pub mod scenario;
pub mod trace;

use clap::{Parser, Subcommand};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::BufRead;
use std::path::Path;
use std::path::PathBuf;
use std::time::Instant;

#[derive(Parser, Debug)]
#[command(
    name = "texure-blackbox",
    about = "Texure blackbox test runner + workflow record/replay"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Record a human workflow on a live bridge: triggers
    /// POST /recording/start, waits for Enter or --duration-secs, then
    /// exports the trace to a scenario JSON + codemode script.
    Record {
        /// Bridge HTTP URL
        #[arg(long, default_value = "http://127.0.0.1:8765")]
        url: String,

        /// Auth token for bridge
        #[arg(long)]
        token: Option<String>,

        /// Output scenario JSON path
        #[arg(long)]
        out: PathBuf,

        /// Record for this many seconds instead of waiting for Enter
        #[arg(long)]
        duration_secs: Option<u64>,

        /// Codemode script output (default: <out>.codemode.ts)
        #[arg(long)]
        codemode_out: Option<PathBuf>,

        /// Maestro-style YAML flow output (default: <out>.yaml unless --out is .yaml/.yml)
        #[arg(long)]
        yaml_out: Option<PathBuf>,
    },

    /// Deterministically replay a recorded scenario and report pass-rate.
    Replay {
        /// Scenario JSON or YAML path
        #[arg(long)]
        scenario: PathBuf,

        /// Replay target: http (live bridge) | mcp-fake (built-in FakeBridge)
        #[arg(long, default_value = "mcp-fake")]
        target: String,

        /// Bridge HTTP URL (http target only)
        #[arg(long, default_value = "http://127.0.0.1:8765")]
        url: String,

        /// Auth token (http target)
        #[arg(long)]
        token: Option<String>,

        /// Optional JSON ReplayReport output
        #[arg(long)]
        report: Option<PathBuf>,
    },

    /// Serve FakeBridge over a loopback or private LAN TCP socket with bearer auth.
    Serve {
        /// TCP port to bind
        #[arg(long, default_value_t = 8765)]
        port: u16,

        /// FakeBridge scenario name
        #[arg(long, default_value = "static_screen")]
        scenario: String,

        /// Bind IP (loopback or RFC1918 private LAN only; rejects wildcard/public IPs per G11)
        #[arg(long, default_value = "127.0.0.1")]
        bind: String,

        /// Bearer auth token (precedence: --token -> TEXURE_TOKEN -> config.toml)
        #[arg(long)]
        token: Option<String>,

        /// Repository root directory (for fixture resolution)
        #[arg(long, default_value = ".")]
        root: PathBuf,
    },
}

#[derive(Parser, Debug)]
#[command(
    name = "texure-blackbox",
    about = "Texure blackbox test runner & regression tracking"
)]
struct Args {
    /// Target mode: all | mcp | http | mcp-fake | mcp-real | mcp-tunnel
    #[arg(long, default_value = "all")]
    target: String,

    /// Filter by scenario name or test ID
    #[arg(long)]
    scenario: Option<String>,

    /// Path to emit machine-readable JSON report
    #[arg(long)]
    report: Option<PathBuf>,

    /// Path to emit JUnit XML report
    #[arg(long)]
    junit: Option<PathBuf>,

    /// Maximum number of scenarios to run in parallel (0 is clamped to 1)
    #[arg(long, default_value_t = 1)]
    jobs: usize,

    /// Bridge HTTP URL for device/live testing
    #[arg(long, default_value = "http://127.0.0.1:8765")]
    url: String,

    /// Auth token for bridge
    #[arg(long)]
    token: Option<String>,

    /// Scenarios directory
    #[arg(long, default_value = "tests/blackbox/scenarios")]
    scenarios_dir: PathBuf,

    /// Repository root directory
    #[arg(long, default_value = ".")]
    root: PathBuf,

    /// Run in fake MCP stdio mode (used for MCP testing)
    #[arg(long)]
    fake_mcp: bool,

    /// Query regression run history from SQLite
    #[arg(long)]
    history: bool,

    /// History query limit (default: 20)
    #[arg(long, default_value = "20")]
    limit: usize,

    /// History output format: table | json (default: table)
    #[arg(long, default_value = "table")]
    format: String,

    /// Path to custom history SQLite database (default: .texure/history.db)
    #[arg(long)]
    history_db: Option<PathBuf>,

    /// Render self-contained HTML trace for a run: run ID in the history DB,
    /// or a path to a history DB file (renders its newest run)
    #[arg(long)]
    trace: Option<String>,

    /// Render regression trend HTML dashboard from run history
    #[arg(long)]
    trend: bool,

    /// Output HTML path for --trace / --trend (default: trace.html | trend.html)
    #[arg(long)]
    out: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestDef {
    pub id: String,
    pub name: String,
    pub scenario_file: String,
    pub target: String,
    pub is_device: bool,
    #[serde(default)]
    pub write_first: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestResult {
    pub id: String,
    pub name: String,
    pub target: String,
    pub status: String, // "pass" | "fail" | "skip" | "device-skip"
    pub duration_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence_bundle: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Report {
    pub summary: ReportSummary,
    pub tests: Vec<TestResult>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ReportSummary {
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    #[serde(default)]
    pub xfail: usize,
    pub skipped: usize,
    pub device_skipped: usize,
    pub duration_ms: u64,
}

pub fn get_all_tests() -> Vec<TestDef> {
    vec![
        // Group A: Contract shape
        TestDef {
            id: "BB-A0".to_string(),
            name: "MCP handshake: tool list and capabilities".to_string(),
            scenario_file: "mcp_handshake.json".to_string(),
            target: "mcp".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-A1".to_string(),
            name: "/ui-tree shape: rev, nodes, depth cap".to_string(),
            scenario_file: "static_screen.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-A2".to_string(),
            name: "/tap, /type, /keypress, /back return {ok: true}".to_string(),
            scenario_file: "mutating_actions.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-A3".to_string(),
            name: "Error envelope conforms to taxonomy".to_string(),
            scenario_file: "error_envelope.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-A4".to_string(),
            name: "/screenshot PNG magic bytes & scale".to_string(),
            scenario_file: "screenshot_contract.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-A5".to_string(),
            name: "/ws emits tree_changed {rev} strictly increasing".to_string(),
            scenario_file: "ws_events.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-A6".to_string(),
            name: "Token budget on deep gauntlet screen".to_string(),
            scenario_file: "token_budget.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-A7".to_string(),
            name: "Dynamic tagging: POST /tag surfaces tag as id".to_string(),
            scenario_file: "map8_tagging.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-A8".to_string(),
            name: "Semantic hash targeting: stale index fallback + unknown hash".to_string(),
            scenario_file: "map8_hash_targeting.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-A9".to_string(),
            name: "Partial-region screenshot: region + scale".to_string(),
            scenario_file: "map8_screenshot_region.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        // Group B: State machine behaviors
        TestDef {
            id: "BB-B1".to_string(),
            name: "Unconfigured server -> NO_CONFIG + fix hint".to_string(),
            scenario_file: "no_config.json".to_string(),
            target: "mcp".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-B2".to_string(),
            name: "Unreachable device -> OFFLINE + WS reconnect".to_string(),
            scenario_file: "device_offline.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-B3".to_string(),
            name: "Token mismatch -> AUTH_FAILED".to_string(),
            scenario_file: "auth_reject.json".to_string(),
            target: "http".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-B4".to_string(),
            name: "Stale rev tap -> NODE_OUTDATED".to_string(),
            scenario_file: "stale_screen.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-B5".to_string(),
            name: "Backgrounded app mutations -> APP_NOT_FOREGROUND".to_string(),
            scenario_file: "backgrounded.json".to_string(),
            target: "device".to_string(),
            is_device: true,
            write_first: false,
        },
        TestDef {
            id: "BB-B6".to_string(),
            name: "Screen off / locked -> SCREEN_OFF / DEVICE_LOCKED".to_string(),
            scenario_file: "lock_screen.json".to_string(),
            target: "device".to_string(),
            is_device: true,
            write_first: false,
        },
        TestDef {
            id: "BB-B7".to_string(),
            name: "human_win digitizer touch latches HUMAN_STEERING".to_string(),
            scenario_file: "human_win.json".to_string(),
            target: "device".to_string(),
            is_device: true,
            write_first: false,
        },
        TestDef {
            id: "BB-B8".to_string(),
            name: "Single-flight lock: second client gets BUSY".to_string(),
            scenario_file: "busy_second_client.json".to_string(),
            target: "mcp".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-B18".to_string(),
            name: "Single-flight: a headerless per-connection owner is released at request end".to_string(),
            scenario_file: "headerless_owner_release.json".to_string(),
            target: "http-fake".to_string(),
            is_device: false,
            write_first: true,
        },
        TestDef {
            id: "BB-B9".to_string(),
            name: "Lock release on disconnect and idle timeout".to_string(),
            scenario_file: "lock_release.json".to_string(),
            target: "mcp".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-B10".to_string(),
            name: "verbose:true full JSON error vs one-liner".to_string(),
            scenario_file: "verbose_errors.json".to_string(),
            target: "mcp".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-B11".to_string(),
            name: "Optional device flow: rotate token via overlay".to_string(),
            scenario_file: "token_rotation.json".to_string(),
            target: "device".to_string(),
            is_device: true,
            write_first: false,
        },
        TestDef {
            id: "BB-B12".to_string(),
            name: "Recording session lifecycle: start/stop, RECORDING_IDLE, idempotent".to_string(),
            scenario_file: "recording_lifecycle.json".to_string(),
            target: "http".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-B13".to_string(),
            name: "Mutations execute cleanly while recording (no hijack)".to_string(),
            scenario_file: "record_replay.json".to_string(),
            target: "http".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-B14".to_string(),
            name: "Recorded event mapping: tap/type/keypress buffered to export".to_string(),
            scenario_file: "record_replay.json".to_string(),
            target: "http".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-B15".to_string(),
            name: "DELETE clears recording buffer; export count 0".to_string(),
            scenario_file: "recording_export.json".to_string(),
            target: "http".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-B16".to_string(),
            name: "recording_race: rapid start->stop->start keeps one active session and excludes synthetic tap".to_string(),
            scenario_file: "recording_race.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-B17".to_string(),
            name: "recording_synthetic_key: agent-injected key with synthetic deviceId is not recorded".to_string(),
            scenario_file: "recording_synthetic_key.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        // Group C: Goal flows
        TestDef {
            id: "BB-C1".to_string(),
            name: "login_flow completes unattended on VelaVoice".to_string(),
            scenario_file: "login_flow.json".to_string(),
            target: "device".to_string(),
            is_device: true,
            write_first: false,
        },
        TestDef {
            id: "BB-C2".to_string(),
            name: "slow_screen wait_for timeout <= 30s + HTTP fallback".to_string(),
            scenario_file: "slow_screen.json".to_string(),
            target: "mcp".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-C3".to_string(),
            name: "steer_flow cooperative steering".to_string(),
            scenario_file: "steer_flow.json".to_string(),
            target: "device".to_string(),
            is_device: true,
            write_first: false,
        },
        TestDef {
            id: "BB-C4".to_string(),
            name: "slow_main_back: main-thread timeout on /keypress BACK refuses with INJECT_FAILED and preserves rev".to_string(),
            scenario_file: "slow_main_back.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-C5".to_string(),
            name: "wait_for rejects empty or whitespace-only value with -32602 across all where variants".to_string(),
            scenario_file: "wait_for_empty_value.json".to_string(),
            target: "mcp-real".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-C6".to_string(),
            name: "wait_for clamps timeout < 1 to 1s and returns ok: false with last_rev and tree".to_string(),
            scenario_file: "wait_for_timeout_clamp.json".to_string(),
            target: "mcp-real".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-C7".to_string(),
            name: "wait_for retries transient mid-poll BUSY error and returns ok: true before deadline".to_string(),
            scenario_file: "wait_for_transient_retry.json".to_string(),
            target: "mcp-real".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-C8".to_string(),
            name: "wait_for WS-down HTTP fallback returns fresh tree with last_rev and propagates deadline errors".to_string(),
            scenario_file: "wait_for_ws_fallback_tree.json".to_string(),
            target: "mcp-real".to_string(),
            is_device: false,
            write_first: false,
        },
        // Group R: remote tunnel & gateway (write-first suite, map 9 #41).
        // Flipped green by ticket #63 via the `--target mcp-tunnel` full
        // round-trip (real server binary + in-process fake companion).
        TestDef {
            id: "BB-R1".to_string(),
            name: "Reverse WS handshake with valid bearer token".to_string(),
            scenario_file: "reverse_ws_handshake.json".to_string(),
            target: "mcp-tunnel".to_string(),
            is_device: false,
            write_first: true,
        },
        TestDef {
            id: "BB-R2".to_string(),
            name: "Reverse WS auth rejection on mismatched token".to_string(),
            scenario_file: "reverse_ws_auth_reject.json".to_string(),
            target: "mcp-tunnel".to_string(),
            is_device: false,
            write_first: true,
        },
        TestDef {
            id: "BB-R3".to_string(),
            name: "Reverse WS reconnect after drop (backoff is companion L3 scope)".to_string(),
            scenario_file: "reverse_ws_reconnect.json".to_string(),
            target: "mcp-tunnel".to_string(),
            is_device: false,
            write_first: true,
        },
        TestDef {
            id: "BB-R4".to_string(),
            name: "Gateway proxies device_tree RPC across tunnel".to_string(),
            scenario_file: "gateway_proxy_tree.json".to_string(),
            target: "mcp-tunnel".to_string(),
            is_device: false,
            write_first: true,
        },
        TestDef {
            id: "BB-R5".to_string(),
            name: "Gateway proxies mutating tap with rev check".to_string(),
            scenario_file: "gateway_proxy_tap.json".to_string(),
            target: "mcp-tunnel".to_string(),
            is_device: false,
            write_first: true,
        },
        TestDef {
            id: "BB-R6".to_string(),
            name: "Gateway relays bridge NODE_OUTDATED error".to_string(),
            scenario_file: "gateway_error_propagation.json".to_string(),
            target: "mcp-tunnel".to_string(),
            is_device: false,
            write_first: true,
        },
        TestDef {
            id: "BB-R7".to_string(),
            name: "Shizuku wake & keyguard dismiss".to_string(),
            scenario_file: "shizuku_wake_keyguard.json".to_string(),
            target: "mcp-tunnel".to_string(),
            is_device: false,
            write_first: true,
        },
        TestDef {
            id: "BB-R8".to_string(),
            name: "Shizuku cold app launch (am start)".to_string(),
            scenario_file: "shizuku_cold_start.json".to_string(),
            target: "mcp-tunnel".to_string(),
            is_device: false,
            write_first: true,
        },
        TestDef {
            id: "BB-R9".to_string(),
            name: "Shizuku runtime permission grant (pm grant)".to_string(),
            scenario_file: "shizuku_pm_grant.json".to_string(),
            target: "mcp-tunnel".to_string(),
            is_device: false,
            write_first: true,
        },
        TestDef {
            id: "BB-R10".to_string(),
            name: "Shizuku fallback system tap injection".to_string(),
            scenario_file: "shizuku_input_tap.json".to_string(),
            target: "mcp-tunnel".to_string(),
            is_device: false,
            write_first: true,
        },
        TestDef {
            id: "BB-R11".to_string(),
            name: "Pairing QR payload generation & validation".to_string(),
            scenario_file: "pairing_qr.json".to_string(),
            target: "mcp-tunnel".to_string(),
            is_device: false,
            write_first: true,
        },
        TestDef {
            id: "BB-R12".to_string(),
            name: "Transport fallback reverse_ws -> lan_direct".to_string(),
            scenario_file: "transport_fallback.json".to_string(),
            target: "mcp-tunnel".to_string(),
            is_device: false,
            write_first: true,
        },
        TestDef {
            id: "BB-R13".to_string(),
            name: "Single-flight lock across remote tunnel (BUSY)".to_string(),
            scenario_file: "tunnel_single_flight.json".to_string(),
            target: "mcp-tunnel".to_string(),
            is_device: false,
            write_first: true,
        },
        TestDef {
            id: "BB-R14".to_string(),
            name: "Tunnel upgrade Origin allowlist, constant-time auth & frame cap".to_string(),
            scenario_file: "tunnel_origin_auth_guard.json".to_string(),
            target: "mcp-tunnel".to_string(),
            is_device: false,
            write_first: true,
        },
        TestDef {
            id: "BB-R15".to_string(),
            name: "Pre-token URL validation and redirect block (G11 boundary)".to_string(),
            scenario_file: "tunnel_url_validation.json".to_string(),
            target: "mcp-tunnel".to_string(),
            is_device: false,
            write_first: true,
        },
        TestDef {
            id: "BB-R16".to_string(),
            name: "Bounded tunnel connection/message flood with responsive gateway".to_string(),
            scenario_file: "tunnel_flood_bound.json".to_string(),
            target: "mcp-tunnel".to_string(),
            is_device: false,
            write_first: true,
        },
        TestDef {
            id: "BB-R17".to_string(),
            name: "MIUI battery-killer warning: device_state surfaces battery_warning when FGS/bridge is stopped".to_string(),
            scenario_file: "battery_warning.json".to_string(),
            target: "mcp-tunnel".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-R18".to_string(),
            name: "LAN permission denied refuses with LAN_PERMISSION_DENIED and permission hint".to_string(),
            scenario_file: "lan_permission_denied.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-R19".to_string(),
            name: "mDNS discovery unavailable surfaces diagnostics, manual URL works, and tunnel fallback succeeds".to_string(),
            scenario_file: "mdns_unavailable_fallback.json".to_string(),
            target: "mcp-tunnel".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-R20".to_string(),
            name: "Device LAN HTTP connectivity & tree reachability probe".to_string(),
            scenario_file: "lnp_device_probe.json".to_string(),
            target: "device".to_string(),
            is_device: true,
            write_first: false,
        },
        // Group N: in-app network mocking & inspection (map 14 #69)
        TestDef {
            id: "BB-N1".to_string(),
            name: "Register mock rule, execute request, verify synthetic response".to_string(),
            scenario_file: "network_mock_response.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-N2".to_string(),
            name: "Query /network/history to verify request payload assertion".to_string(),
            scenario_file: "network_history.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-N3".to_string(),
            name: "Disable mocking via /network/mode, verify passthrough".to_string(),
            scenario_file: "network_mode_passthrough.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        // Group S: application state seeding & snapshot engine (map 15 #74)
        TestDef {
            id: "BB-S1".to_string(),
            name: "Trigger /state/reset, verify clean-slate preferences".to_string(),
            scenario_file: "state_reset.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-S2".to_string(),
            name: "Seed preferences via /state/prefs, verify updated values".to_string(),
            scenario_file: "state_prefs.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-S3".to_string(),
            name: "Save snapshot, mutate state, restore snapshot, verify reverted state"
                .to_string(),
            scenario_file: "state_snapshots.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        // Group L: logcat ring buffer & diagnostic query (map 17 #82)
        TestDef {
            id: "BB-L1".to_string(),
            name: "Query /logs with level=ERROR, verify filtered output".to_string(),
            scenario_file: "logs_level_filter.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-L2".to_string(),
            name: "Query /logs with since=<timestamp>, verify timestamp filtering".to_string(),
            scenario_file: "logs_since_filter.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-L3".to_string(),
            name: "Clear logs via DELETE /logs, verify subsequent query is empty".to_string(),
            scenario_file: "logs_clear.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        // Group D: deep-link & push notification simulation (map 18 #87)
        TestDef {
            id: "BB-D1".to_string(),
            name: "Dispatch deep-link intent POST /intent, verify simulated activity screen change"
                .to_string(),
            scenario_file: "deep_link_intent.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-D2".to_string(),
            name: "Simulate notification via POST /notification/simulate, verify successful dispatch payload"
                .to_string(),
            scenario_file: "notification_simulate.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-D3".to_string(),
            name: "Verify cross-package intent rejection (Guardrail G6 check)".to_string(),
            scenario_file: "cross_package_intent.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        // Group X: accessibility & layout stress simulation (map 19 #91)
        TestDef {
            id: "BB-X1".to_string(),
            name: "Apply font_scale=1.5, verify tree extraction reflects updated node measurements and clipped flags"
                .to_string(),
            scenario_file: "font_scale_clipping.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-X2".to_string(),
            name: "Apply dark_mode=true and RTL locale, verify configuration update"
                .to_string(),
            scenario_file: "dark_mode_locale.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-X3".to_string(),
            name: "Reset configuration via DELETE /config/stress, verify return to baseline"
                .to_string(),
            scenario_file: "config_stress_reset.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        // Group P: MCP protocol & typed tool results alignment (map #20 / #135, write-first)
        TestDef {
            id: "BB-P1".to_string(),
            name: "initialize negotiates protocolVersion (2024-11-05, 2025-06-18); refuses unsupported with -32602".to_string(),
            scenario_file: "mcp_protocol_version.json".to_string(),
            target: "mcp-real".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-P2".to_string(),
            name: "tools/list returns 6 frozen tools with outputSchema and readOnly/destructive annotations".to_string(),
            scenario_file: "mcp_tools_metadata.json".to_string(),
            target: "mcp-real".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-P3".to_string(),
            name: "tools/call success carries structuredContent conforming to outputSchema plus text fallback".to_string(),
            scenario_file: "mcp_structured_content.json".to_string(),
            target: "mcp-real".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-P4".to_string(),
            name: "tools/call failure returns isError with frozen code in structuredContent; server stays alive".to_string(),
            scenario_file: "mcp_is_error.json".to_string(),
            target: "mcp-real".to_string(),
            is_device: false,
            write_first: false,
        },
        // Group E: uncovered error taxonomy & state-error surfaces (map 23 #145)
        TestDef {
            id: "BB-E1".to_string(),
            name: "Node checks & injection errors: NODE_NOT_CLICKABLE, NODE_NOT_EDITABLE, NODE_NOT_FOUND, INJECT_FAILED".to_string(),
            scenario_file: "node_checks.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-E2".to_string(),
            name: "Capture & device/app state errors: CAPTURE_FAILED, APP_NOT_FOREGROUND, SCREEN_OFF, DEVICE_LOCKED".to_string(),
            scenario_file: "capture_failed.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-E3".to_string(),
            name: "State DB, snapshot, and prefs errors: DB_NOT_FOUND, SQL_ERROR, SNAPSHOT_NOT_FOUND, SNAPSHOT_ERROR, RESTORE_ERROR, COMMIT_FAILED".to_string(),
            scenario_file: "state_errors.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-E4".to_string(),
            name: "Notification permissions: NOTIFICATIONS_DISABLED & cancel non-existent".to_string(),
            scenario_file: "notification_permissions.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        // Group F: flow export & FakeBridge TCP serve (map 40 #220, write-first #215)
        TestDef {
            id: "BB-F1".to_string(),
            name: "Versionable YAML + codemode flow export and deterministic replay via mcp-fake".to_string(),
            scenario_file: "flow_export_replay.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
        TestDef {
            id: "BB-F2".to_string(),
            name: "texure-blackbox serve: loopback TCP auth, /health, /ui-tree, and /ws rev semantics".to_string(),
            scenario_file: "fake_bridge_serve.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        },
    ]
}

#[tokio::main]
async fn main() {
    // Subcommand mode (record/replay) — ticket #24. No subcommand ⇒ the
    // original flag-driven suite run below.
    let argv: Vec<String> = std::env::args().collect();
    if matches!(
        argv.get(1).map(String::as_str),
        Some("record") | Some("replay") | Some("serve")
    ) {
        let cli = Cli::parse();
        let exit = match cli.command {
            Commands::Record {
                url,
                token,
                out,
                duration_secs,
                codemode_out,
                yaml_out,
            } => run_record(&url, token, out, duration_secs, codemode_out, yaml_out).await,
            Commands::Replay {
                scenario,
                target,
                url,
                token,
                report,
            } => run_replay(&scenario, &target, &url, token, report).await,
            Commands::Serve {
                port,
                scenario,
                bind,
                token,
                root,
            } => run_serve(port, scenario, &bind, token, root).await,
        };
        std::process::exit(exit);
    }

    let args = Args::parse();

    // HTML report modes (--trace / --trend): read-only over the history DB,
    // zero-config default .texure/history.db (issue #27).
    if args.trace.is_some() || args.trend {
        if args.trace.is_some() && args.trend && args.out.is_some() {
            eprintln!(
                "--out is ambiguous when both --trace and --trend are given; run them separately"
            );
            std::process::exit(2);
        }
        if let Some(ref trace_arg) = args.trace {
            if let Err(e) = run_trace_command(trace_arg, &args) {
                eprintln!("Error rendering trace: {e}");
                std::process::exit(1);
            }
        }
        if args.trend {
            if let Err(e) = run_trend_command(&args) {
                eprintln!("Error rendering trend: {e}");
                std::process::exit(1);
            }
        }
        std::process::exit(0);
    }

    // Check if querying history
    if args.history {
        let db_path = args
            .history_db
            .clone()
            .unwrap_or_else(|| args.root.join(history::HistoryStore::DEFAULT_DB_PATH));
        match history::HistoryStore::open_at(db_path) {
            Ok(store) => match store.render_history_cli(args.limit, &args.format) {
                Ok(output) => {
                    print!("{output}");
                    std::process::exit(0);
                }
                Err(e) => {
                    eprintln!("Error rendering history: {e}");
                    std::process::exit(1);
                }
            },
            Err(e) => {
                eprintln!("Error opening history store: {e}");
                std::process::exit(1);
            }
        }
    }

    // Check if running as fake MCP stdio server
    if args.fake_mcp {
        let sc = args.scenario.unwrap_or_else(|| "static_screen".to_string());
        let server = fake_mcp::FakeMcpServer::new(sc, Some(args.url));
        if let Err(e) = server.run_stdio() {
            eprintln!("fake-mcp stdio error: {e}");
            std::process::exit(1);
        }
        return;
    }

    let start_time = Instant::now();
    let all_tests = get_all_tests();

    // Filter tests by target and scenario
    let mut selected_tests: Vec<TestDef> = all_tests
        .into_iter()
        .filter(|t| {
            if let Some(ref sc) = args.scenario {
                if !t.id.to_lowercase().contains(&sc.to_lowercase())
                    && !t.name.to_lowercase().contains(&sc.to_lowercase())
                    && !t.scenario_file.contains(sc)
                {
                    return false;
                }
            }

            match args.target.as_str() {
                "all" => true,
                "mcp" => t.target == "mcp",
                "http" => t.target == "http",
                "mcp-fake" | "fake" => {
                    t.target == "mcp-fake" || t.target == "fake" || t.target == "mcp"
                }
                "mcp-real" => {
                    t.target == "mcp"
                        || t.target == "mcp-fake"
                        || t.target == "http"
                        || t.target == "mcp-real"
                }
                "mcp-tunnel" => t.target == "mcp-tunnel",
                other => t.target == other,
            }
        })
        .collect();

    // mcp-real runs the same scenario suite through the real texure-server
    // binary; `--target all` appends those runs alongside the fake ones.
    match args.target.as_str() {
        "mcp-real" => {
            for test in &mut selected_tests {
                test.target = "mcp-real".to_string();
            }
        }
        "all" => {
            let real_runs: Vec<TestDef> = selected_tests
                .iter()
                .filter(|t| t.target == "mcp" || t.target == "mcp-fake" || t.target == "http")
                .map(|t| TestDef {
                    target: "mcp-real".to_string(),
                    ..t.clone()
                })
                .collect();
            selected_tests.extend(real_runs);
        }
        _ => {}
    }

    let jobs = effective_jobs(args.jobs);

    println!("================================================================================");
    println!("Texure Blackbox Test Suite");
    println!(
        "Target filter: {} | Selected tests: {} | Jobs: {}",
        args.target,
        selected_tests.len(),
        jobs
    );
    println!("================================================================================");
    println!(
        "{:<8} {:<10} {:<12} {:>8}   REASON",
        "ID", "TARGET", "STATUS", "DURATION"
    );
    println!("--------------------------------------------------------------------------------");

    let scenarios_dir = args.scenarios_dir.clone();
    let root_dir = args.root.clone();
    let bridge_url = args.url.clone();
    let bridge_token = args.token.clone();

    let outcomes = execute_tests(
        selected_tests,
        jobs,
        move |test| {
            let scenarios_dir = scenarios_dir.clone();
            let root_dir = root_dir.clone();
            let bridge_url = bridge_url.clone();
            let bridge_token = bridge_token.clone();
            async move {
                let (mut result, steps) = runner::run_test(
                    &test,
                    &scenarios_dir,
                    &root_dir,
                    &bridge_url,
                    bridge_token.as_deref(),
                )
                .await;

                if test.write_first
                    && result.status == "fail"
                    && is_feature_absent(result.reason.as_deref())
                {
                    result.status = "xfail".to_string();
                }

                (result, steps)
            }
        },
        |result| {
            println!(
                "{:<8} {:<10} {:<12} {:>6}ms   {}",
                result.id,
                result.target,
                result.status.to_uppercase(),
                result.duration_ms,
                result.reason.as_deref().unwrap_or("")
            );
        },
    )
    .await;

    let mut results = Vec::with_capacity(outcomes.len());
    let mut step_traces: Vec<(String, Vec<runner::StepTrace>)> = Vec::with_capacity(outcomes.len());
    for (result, steps) in outcomes {
        step_traces.push((result.id.clone(), steps));
        results.push(result);
    }

    let total_duration_ms = start_time.elapsed().as_millis() as u64;
    let passed = results.iter().filter(|r| r.status == "pass").count();
    let failed = results.iter().filter(|r| r.status == "fail").count();
    let xfail = results.iter().filter(|r| r.status == "xfail").count();
    let skipped = results.iter().filter(|r| r.status == "skip").count();
    let device_skipped = results.iter().filter(|r| r.status == "device-skip").count();

    println!("--------------------------------------------------------------------------------");
    println!(
        "Summary: {} total | {} passed | {} failed | {} xfail | {} skipped | {} device-skipped | Duration: {}ms",
        results.len(),
        passed,
        failed,
        xfail,
        skipped,
        device_skipped,
        total_duration_ms
    );
    let slowest = top_slowest(&results, 5);
    if !slowest.is_empty() {
        println!("Slowest scenarios (top {}):", slowest.len());
        for r in slowest {
            println!(
                "  {:<8} {:<10} {:>6}ms   {}",
                r.id, r.target, r.duration_ms, r.name
            );
        }
    }
    println!("================================================================================");

    let report = Report {
        summary: ReportSummary {
            total: results.len(),
            passed,
            failed,
            xfail,
            skipped,
            device_skipped,
            duration_ms: total_duration_ms,
        },
        tests: results.clone(),
    };

    if let Some(ref report_path) = args.report {
        if let Some(parent) = report_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json_str) = serde_json::to_string_pretty(&report) {
            let _ = fs::write(report_path, json_str);
            println!("Report written to: {}", report_path.display());
        }
    }

    let mut junit_write_failed = false;
    if let Some(ref junit_path) = args.junit {
        match junit::write_junit_xml(junit_path, &report) {
            Ok(()) => println!("JUnit XML written to: {}", junit_path.display()),
            Err(e) => {
                eprintln!("Error writing JUnit XML to {}: {e}", junit_path.display());
                junit_write_failed = true;
            }
        }
    }

    // Auto-record to SQLite history store
    let db_path = args
        .history_db
        .clone()
        .unwrap_or_else(|| args.root.join(history::HistoryStore::DEFAULT_DB_PATH));
    match history::HistoryStore::open_at(db_path) {
        Ok(store) => {
            let run_id = history::generate_run_id();
            // Git metadata must come from the repository the caller targeted
            // via --root, not the process's current directory.
            let git_meta = |git_args: &[&str]| -> Option<String> {
                let out = std::process::Command::new("git")
                    .args(git_args)
                    .current_dir(&args.root)
                    .output()
                    .ok()?;
                if !out.status.success() {
                    return None;
                }
                let s = String::from_utf8(out.stdout).ok()?;
                let s = s.trim();
                if s.is_empty() {
                    None
                } else {
                    Some(s.to_string())
                }
            };
            let branch = git_meta(&["rev-parse", "--abbrev-ref", "HEAD"]);
            let build_hash = git_meta(&["rev-parse", "--short", "HEAD"]);

            let run_record = history::RunRecord {
                run_id: run_id.clone(),
                timestamp: chrono::Utc::now().to_rfc3339(),
                app_version_name: None,
                build_hash,
                branch,
                total_scenarios: results.len(),
                passed,
                failed,
                duration_ms: total_duration_ms,
            };

            let scenario_records: Vec<history::ScenarioResultRecord> = results
                .iter()
                .map(|r| history::ScenarioResultRecord {
                    id: None,
                    run_id: run_id.clone(),
                    scenario_id: r.id.clone(),
                    name: r.name.clone(),
                    status: r.status.to_uppercase(),
                    target: Some(r.target.clone()),
                    duration_ms: r.duration_ms,
                    // Only recognized error codes; skip/scenario-load
                    // reasons are free text and must not become codes.
                    error_code: r
                        .reason
                        .as_deref()
                        .and_then(runner::extract_error_code)
                        .map(|s| s.to_string()),
                    error_message: r.reason.clone(),
                    evidence_bundle_path: r.evidence_bundle.clone(),
                })
                .collect();

            let step_records: Vec<history::StepRecord> = results
                .iter()
                .zip(step_traces.iter())
                .flat_map(|(r, (_, steps))| {
                    let run_id = run_id.clone();
                    steps.iter().map(move |st| history::StepRecord {
                        id: None,
                        run_id: run_id.clone(),
                        scenario_id: r.id.clone(),
                        target: Some(r.target.clone()),
                        step_index: st.step_index,
                        tool_name: st.tool_name.clone(),
                        params_json: st.params_json.clone(),
                        result_json: st.result_json.clone(),
                        rev_before: st.rev_before,
                        rev_after: st.rev_after,
                        timestamp_offset_ms: st.timestamp_offset_ms,
                    })
                })
                .collect();

            if let Err(e) = store.record_run(&run_record, &scenario_records, &step_records) {
                eprintln!("Warning: failed to record run history into SQLite: {e}");
            }
        }
        Err(e) => {
            eprintln!("Warning: failed to initialize SQLite history store: {e}");
        }
    }

    // Exit code: 0 iff no unskipped-or-device-skipped FAIL; nonzero otherwise.
    if failed > 0 || junit_write_failed {
        std::process::exit(1);
    } else {
        std::process::exit(0);
    }
}

async fn run_record(
    url: &str,
    token: Option<String>,
    out: PathBuf,
    duration_secs: Option<u64>,
    codemode_out: Option<PathBuf>,
    yaml_out: Option<PathBuf>,
) -> i32 {
    let token = match token {
        Some(t) if !t.is_empty() => t,
        _ => {
            eprintln!("record: --token is required (auth on all bridge routes)");
            return 2;
        }
    };

    let out_is_yaml = out
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("yaml") || e.eq_ignore_ascii_case("yml"));
    if out_is_yaml && yaml_out.is_some() {
        eprintln!("record: --yaml-out cannot be combined with a .yaml/.yml --out path");
        return 2;
    }

    let client = client_http::HttpBridgeClient::new(url.to_string(), Some(token))
        .with_client_id("texure-blackbox-record");

    if let Err(e) = client.recording_start().await {
        eprintln!("record: start failed: {e}");
        return 1;
    }
    println!("recording started on {url} …");

    match duration_secs {
        Some(secs) if secs > 0 => {
            tokio::time::sleep(std::time::Duration::from_secs(secs)).await;
        }
        _ => {
            println!("press Enter to stop recording");
            let stdin = std::io::stdin();
            let mut line = String::new();
            let _ = stdin.lock().read_line(&mut line);
        }
    }

    if let Err(e) = client.recording_stop().await {
        eprintln!("record: stop failed: {e}");
        return 1;
    }
    let trace = match client.recording_export().await {
        Ok(t) => t,
        Err(e) => {
            eprintln!("record: export failed: {e}");
            return 1;
        }
    };

    let name = out
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("recorded_workflow");
    let scenario = match recording::export_to_scenario(&trace, name) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("record: scenario export failed: {e}");
            return 1;
        }
    };

    if let Some(parent) = out.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let yaml_text = recording::export_scenario_to_yaml(&scenario);

    if out_is_yaml {
        if let Err(e) = fs::write(&out, &yaml_text) {
            eprintln!("record: failed to write {}: {e}", out.display());
            return 1;
        }
        println!("yaml flow written to {}", out.display());
    } else {
        if let Err(e) = fs::write(
            &out,
            serde_json::to_string_pretty(&scenario).unwrap_or_default(),
        ) {
            eprintln!("record: failed to write {}: {e}", out.display());
            return 1;
        }
        println!("scenario written to {}", out.display());

        let yaml_path = yaml_out.unwrap_or_else(|| {
            let mut p = out.clone();
            p.set_extension("yaml");
            p
        });
        if let Some(parent) = yaml_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Err(e) = fs::write(&yaml_path, &yaml_text) {
            eprintln!(
                "record: failed to write yaml flow {}: {e}",
                yaml_path.display()
            );
            return 1;
        }
        println!("yaml flow written to {}", yaml_path.display());
    }

    let codemode_path = codemode_out.unwrap_or_else(|| {
        let mut p = out.clone();
        p.set_extension("codemode.ts");
        p
    });
    let script = recording::export_to_codemode(&trace, name);
    if let Err(e) = fs::write(&codemode_path, script) {
        eprintln!(
            "record: failed to write codemode script {}: {e}",
            codemode_path.display()
        );
        return 1;
    }
    println!("codemode script written to {}", codemode_path.display());

    0
}

/// Replays a scenario against `target`. `--target mcp-fake` runs the
/// built-in FakeBridge in-process (L2); `http` drives the bridge at --url.
/// Deterministic pass-rate is printed; failures emit an evidence bundle
/// under tmp/evidence/replay-<scenario>/ and exit 1.
async fn run_replay(
    scenario_path: &Path,
    target: &str,
    url: &str,
    token: Option<String>,
    report: Option<PathBuf>,
) -> i32 {
    let scenario = match recording::load_scenario_from_path(scenario_path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!(
                "replay: failed to load scenario {}: {e}",
                scenario_path.display()
            );
            return 1;
        }
    };

    let mut fake_server: Option<fake_bridge::FakeBridgeServer> = None;
    let client = match target {
        "mcp-fake" => {
            let mut server =
                match fake_bridge::FakeBridgeServer::start(fake_bridge::FakeBridgeConfig {
                    scenario_name: "static_screen".to_string(),
                    root_dir: ".".to_string(),
                    port: 0,
                    token: "test-token".to_string(),
                })
                .await
                {
                    Ok(s) => s,
                    Err(e) => {
                        eprintln!("replay: failed to start FakeBridge: {e}");
                        return 1;
                    }
                };
            let base = format!("http://127.0.0.1:{}", server.addr.port());
            let _ = &mut server;
            fake_server = Some(server);
            client_http::HttpBridgeClient::new(base, Some("test-token".to_string()))
                .with_client_id("texure-blackbox-replay")
        }
        "http" => {
            let token = match token {
                Some(t) if !t.is_empty() => t,
                _ => {
                    eprintln!("replay: --token is required for --target http");
                    return 2;
                }
            };
            client_http::HttpBridgeClient::new(url.to_string(), Some(token))
                .with_client_id("texure-blackbox-replay")
        }
        other => {
            eprintln!("replay: unsupported --target '{other}' (http | mcp-fake)");
            return 2;
        }
    };

    let result = recording::replay_scenario(&scenario, &client).await;
    if let Some(mut s) = fake_server.take() {
        s.stop();
    }

    println!(
        "Replay '{}': {}/{} steps passed (pass-rate {:.0}%)",
        result.scenario,
        result.passed,
        result.total,
        (result.pass_rate * 100.0).round()
    );
    for outcome in &result.outcomes {
        if !outcome.ok {
            println!(
                "  FAIL step {} ({}) : {}",
                outcome.index,
                outcome.action,
                outcome.reason.as_deref().unwrap_or("")
            );
        }
    }

    if let Some(report_path) = report {
        if let Some(parent) = report_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json_str) = serde_json::to_string_pretty(&result) {
            let _ = fs::write(&report_path, json_str);
            println!("Replay report written to {}", report_path.display());
        }
    }

    if result.pass_rate < 1.0 {
        let bundle =
            std::path::Path::new("tmp/evidence").join(format!("replay-{}", result.scenario));
        let _ = fs::create_dir_all(&bundle);
        let _ = fs::write(
            bundle.join("replay-report.json"),
            serde_json::to_string_pretty(&result).unwrap_or_default(),
        );
        println!("Evidence bundle written to {}", bundle.display());
        return 1;
    }

    0
}

pub(crate) fn validate_bind_ip(raw: &str) -> Result<std::net::IpAddr, String> {
    let ip: std::net::IpAddr = raw
        .parse()
        .map_err(|_| format!("invalid --bind IP '{raw}' (expected loopback or RFC1918 LAN IP)"))?;
    let allowed = match ip {
        std::net::IpAddr::V4(v4) => v4.is_loopback() || v4.is_private(),
        std::net::IpAddr::V6(v6) => v6.is_loopback(),
    };
    if !allowed {
        return Err(format!(
            "refusing --bind '{raw}': Guardrail G11 allows loopback or RFC1918 private LAN addresses only (wildcard and public IPs rejected)"
        ));
    }
    Ok(ip)
}

fn strip_toml_comment(raw: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in raw.char_indices() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else {
            match ch {
                '"' => in_double = true,
                '\'' => in_single = true,
                '#' => return &raw[..idx],
                _ => {}
            }
        }
    }
    raw
}

fn strip_toml_string(val: &str) -> String {
    let t = val.trim();
    if t.starts_with('"') && t.ends_with('"') && t.len() >= 2 {
        if let Ok(unescaped) = serde_json::from_str::<String>(t) {
            return unescaped;
        }
        return t[1..t.len() - 1].to_string();
    }
    if let Some(inner) = t.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        return inner.to_string();
    }
    t.to_string()
}

fn parse_profile_section(rest: &str) -> Option<String> {
    let r = rest.trim();
    if r.starts_with('"') && r.ends_with('"') && r.len() >= 2 {
        return serde_json::from_str::<String>(r).ok();
    }
    if let Some(inner) = r.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        if inner.contains('\'') {
            return None;
        }
        return Some(inner.to_string());
    }
    // Reject nested sub-tables such as `[profiles.phone.extra]`.
    if r.is_empty() || r.contains('.') {
        return None;
    }
    Some(r.to_string())
}

pub(crate) fn parse_config_token_with_profile(
    content: &str,
    profile_override: Option<&str>,
) -> Option<String> {
    let mut section = String::new();
    let mut active_profile: Option<String> = None;
    let mut top_level_token: Option<String> = None;
    let mut profile_tokens = std::collections::HashMap::<String, String>::new();

    for raw in content.lines() {
        let line = strip_toml_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if let Some(header) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = header.trim().to_string();
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim();
            let val = strip_toml_string(v).trim().to_string();
            if val.is_empty() {
                continue;
            }
            if section.is_empty() {
                if key == "token" {
                    top_level_token = Some(val);
                } else if key == "active_profile" {
                    active_profile = Some(val);
                }
            } else if let Some(prof_rest) = section.strip_prefix("profiles.") {
                if key == "token" {
                    if let Some(prof_name) = parse_profile_section(prof_rest) {
                        profile_tokens.insert(prof_name, val);
                    }
                }
            }
        }
    }

    let explicit_profile = profile_override.map(str::trim).filter(|p| !p.is_empty());
    if let Some(prof) = explicit_profile {
        return profile_tokens.remove(prof);
    }
    if let Some(prof) = active_profile {
        if let Some(tok) = profile_tokens.remove(&prof) {
            return Some(tok);
        }
    }
    top_level_token
}

#[cfg(test)]
pub(crate) fn parse_config_token(content: &str) -> Option<String> {
    parse_config_token_with_profile(content, None)
}

fn default_config_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("TEXURE_CONFIG") {
        let t = p.trim();
        if !t.is_empty() {
            return Some(PathBuf::from(t));
        }
    }
    #[cfg(target_os = "windows")]
    {
        return std::env::var("APPDATA")
            .ok()
            .filter(|a| !a.trim().is_empty())
            .map(|a| PathBuf::from(a).join("texure").join("config.toml"));
    }
    #[cfg(target_os = "macos")]
    {
        return std::env::var("HOME")
            .ok()
            .filter(|h| !h.trim().is_empty())
            .map(|h| {
                PathBuf::from(h)
                    .join("Library")
                    .join("Application Support")
                    .join("texure")
                    .join("config.toml")
            });
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            let t = xdg.trim();
            if !t.is_empty() {
                return Some(PathBuf::from(t).join("texure").join("config.toml"));
            }
        }
        std::env::var("HOME")
            .ok()
            .filter(|h| !h.trim().is_empty())
            .map(|h| {
                PathBuf::from(h)
                    .join(".config")
                    .join("texure")
                    .join("config.toml")
            })
    }
}

fn resolve_serve_token(cli_token: Option<String>) -> Result<String, String> {
    if let Some(t) = cli_token {
        let trimmed = t.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    if let Ok(t) = std::env::var("TEXURE_TOKEN") {
        let trimmed = t.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    let env_profile = std::env::var("TEXURE_PROFILE").ok();
    if let Some(path) = default_config_path() {
        if let Ok(content) = fs::read_to_string(&path) {
            if let Some(t) = parse_config_token_with_profile(&content, env_profile.as_deref()) {
                let trimmed = t.trim();
                if !trimmed.is_empty() {
                    return Ok(trimmed.to_string());
                }
            }
        }
    }
    Err("serve: no bearer token configured (pass --token, set TEXURE_TOKEN, or set token in config.toml)".to_string())
}

async fn run_serve(
    port: u16,
    scenario: String,
    bind: &str,
    token: Option<String>,
    root: PathBuf,
) -> i32 {
    let bind_ip = match validate_bind_ip(bind) {
        Ok(ip) => ip,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let token = match resolve_serve_token(token) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };

    let mut server = match fake_bridge::FakeBridgeServer::start_with_bind(
        fake_bridge::FakeBridgeConfig {
            scenario_name: scenario.clone(),
            root_dir: root.to_string_lossy().to_string(),
            port,
            token,
        },
        bind_ip,
    )
    .await
    {
        Ok(s) => s,
        Err(e) => {
            eprintln!("serve: failed to bind {bind_ip}:{port}: {e}");
            return 1;
        }
    };

    use std::io::Write;
    println!(
        "texure-blackbox serve listening on http://{} (scenario: {})",
        server.addr, scenario
    );
    let _ = std::io::stdout().flush();

    let _ = tokio::signal::ctrl_c().await;
    server.stop();
    0
}

/// Render the trace HTML for one recorded run, gathering all its scenario
/// results and steps (target-disambiguated). Shared by `--trace` and `--trend`
/// (which writes one trace artifact per run so trend links stay accurate).
fn build_trace_html(store: &history::HistoryStore, run_id: &str) -> Result<String, String> {
    let (run, scenarios) = store
        .get_run(run_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("Run '{run_id}' not found in history DB"))?;

    let mut steps = Vec::new();
    for s in &scenarios {
        steps.extend(
            store
                .get_scenario_steps(run_id, &s.scenario_id, s.target.as_deref())
                .map_err(|e| e.to_string())?,
        );
    }

    Ok(trace::render_trace_html(&run, &scenarios, &steps))
}

/// `--trace <run-id|db-path>`: render the self-contained HTML trace viewer for
/// one recorded run. A filesystem path is treated as a history DB and renders
/// its newest run; anything else is a run ID resolved against the default (or
/// --history_db) database.
fn run_trace_command(trace_arg: &str, args: &Args) -> Result<(), String> {
    let arg_path = PathBuf::from(trace_arg);
    // Any existing file is accepted as a history DB path, regardless of
    // extension; opening it validates its contents. Only nonexistent paths
    // are treated as run IDs.
    let is_db_file = arg_path.is_file();

    let (db_path, run_id) = if is_db_file {
        (arg_path, None) // newest run in the given DB
    } else {
        (
            args.history_db
                .clone()
                .unwrap_or_else(|| args.root.join(history::HistoryStore::DEFAULT_DB_PATH)),
            Some(trace_arg.to_string()),
        )
    };

    let store = history::HistoryStore::open_at(db_path).map_err(|e| e.to_string())?;

    let run_id = match run_id {
        Some(id) => id,
        None => store
            .list_runs(1)
            .map_err(|e| e.to_string())?
            .into_iter()
            .next()
            .map(|r| r.run_id)
            .ok_or_else(|| "History DB contains no runs".to_string())?,
    };

    let html = build_trace_html(&store, &run_id)?;
    write_html_output(html, args.out.as_deref(), "trace.html")
}

/// `--trend`: render the regression trend HTML dashboard from the history DB.
fn run_trend_command(args: &Args) -> Result<(), String> {
    let db_path = args
        .history_db
        .clone()
        .unwrap_or_else(|| args.root.join(history::HistoryStore::DEFAULT_DB_PATH));
    let store = history::HistoryStore::open_at(db_path).map_err(|e| e.to_string())?;

    let runs = store.list_runs(args.limit).map_err(|e| e.to_string())?;
    let stats = store
        .get_scenario_stats(args.limit)
        .map_err(|e| e.to_string())?;

    // Every trend row links to that run's own trace artifact, written next
    // to the trend output; trace.html embeds exactly one run, so a shared
    // link would open the wrong run for all but one row.
    let out_path = args
        .out
        .clone()
        .unwrap_or_else(|| PathBuf::from("trend.html"));
    let out_dir = out_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }
    let mut trace_files: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    for r in &runs {
        let file = format!("trace-{}.html", r.run_id);
        let html = build_trace_html(&store, &r.run_id)?;
        fs::write(out_dir.join(&file), html)
            .map_err(|e| format!("failed to write {}: {e}", out_dir.join(&file).display()))?;
        trace_files.insert(r.run_id.clone(), file);
    }

    let html = trace::render_trend_html(&runs, &stats, &|run_id: &str| {
        trace_files.get(run_id).cloned().unwrap_or_default()
    });
    write_html_output(html, Some(&out_path), "trend.html")
}

fn write_html_output(html: String, out: Option<&Path>, default_name: &str) -> Result<(), String> {
    let path = out
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(default_name));
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }
    fs::write(&path, html).map_err(|e| format!("failed to write {}: {e}", path.display()))?;
    println!("HTML written to: {}", path.display());
    Ok(())
}

fn effective_jobs(jobs: usize) -> usize {
    jobs.max(1)
}

/// Run tests with bounded parallelism (`effective_jobs(jobs)` in flight) while
/// emitting callbacks and returning outcomes in exact input order.
async fn execute_tests<F, Fut, Emit>(
    tests: Vec<TestDef>,
    jobs: usize,
    run_one: F,
    mut on_result: Emit,
) -> Vec<(TestResult, Vec<runner::StepTrace>)>
where
    F: Fn(TestDef) -> Fut,
    Fut: std::future::Future<Output = (TestResult, Vec<runner::StepTrace>)> + Send + 'static,
    Emit: FnMut(&TestResult),
{
    let concurrency = effective_jobs(jobs);
    let total = tests.len();
    let mut slots: Vec<Option<(TestResult, Vec<runner::StepTrace>)>> =
        (0..total).map(|_| None).collect();
    let mut next_to_emit = 0usize;

    let flush = |slots: &[Option<(TestResult, Vec<runner::StepTrace>)>],
                 next: &mut usize,
                 emit: &mut Emit| {
        while *next < total {
            let Some(ref entry) = slots[*next] else {
                break;
            };
            emit(&entry.0);
            *next += 1;
        }
    };

    if concurrency == 1 {
        for (idx, test) in tests.into_iter().enumerate() {
            let outcome = run_one(test).await;
            slots[idx] = Some(outcome);
            flush(&slots, &mut next_to_emit, &mut on_result);
        }
    } else {
        let mut iter = tests.into_iter().enumerate();
        let mut join_set = tokio::task::JoinSet::new();

        for _ in 0..concurrency {
            if let Some((idx, test)) = iter.next() {
                let fut = run_one(test);
                join_set.spawn(async move { (idx, fut.await) });
            }
        }

        while let Some(joined) = join_set.join_next().await {
            match joined {
                Ok((idx, outcome)) => {
                    slots[idx] = Some(outcome);
                    flush(&slots, &mut next_to_emit, &mut on_result);
                }
                Err(join_err) => {
                    panic!("blackbox test task failed to join: {join_err}");
                }
            }
            if let Some((idx, test)) = iter.next() {
                let fut = run_one(test);
                join_set.spawn(async move { (idx, fut.await) });
            }
        }
    }

    slots
        .into_iter()
        .map(|s| s.expect("every scheduled test slot must be populated"))
        .collect()
}

fn top_slowest(results: &[TestResult], limit: usize) -> Vec<&TestResult> {
    let mut sorted: Vec<&TestResult> = results.iter().collect();
    sorted.sort_by(|a, b| {
        b.duration_ms
            .cmp(&a.duration_ms)
            .then_with(|| a.id.cmp(&b.id))
            .then_with(|| a.target.cmp(&b.target))
    });
    sorted.truncate(limit);
    sorted
}

pub(crate) fn is_feature_absent(reason: Option<&str>) -> bool {
    reason.is_some_and(|r| {
        r.starts_with("Unsupported action in")
            || r.contains("FEATURE_ABSENT")
            || r.contains("not yet implemented")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_all_scenario_files_exist() {
        let tests = get_all_tests();
        let scenarios_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("tests/blackbox/scenarios");
        for t in tests {
            let p = if t.scenario_file.ends_with(".json") {
                scenarios_dir.join(&t.scenario_file)
            } else {
                scenarios_dir.join(format!("{}.json", t.scenario_file))
            };
            assert!(
                p.exists(),
                "Registered test {} references non-existent scenario file: {:?}",
                t.id,
                p
            );
        }
    }

    #[test]
    fn test_write_first_xfail_predicate() {
        // Unsupported action on fake or real runner -> converted to xfail
        assert!(is_feature_absent(Some(
            "Unsupported action in MCP test: tunnel_connect"
        )));
        assert!(is_feature_absent(Some(
            "Unsupported action in mcp-real test: tunnel_connect"
        )));
        assert!(is_feature_absent(Some(
            "feature is FEATURE_ABSENT in this build"
        )));

        // IO / load / parse errors -> NOT converted, remain real fails
        assert!(!is_feature_absent(Some(
            "Failed to load scenario: IO error reading scenario: No such file or directory"
        )));
        assert!(!is_feature_absent(Some("JSON parse error at line 12")));
        assert!(!is_feature_absent(None));
    }

    #[test]
    fn test_validate_bind_ip_enforces_g11() {
        assert!(validate_bind_ip("127.0.0.1").is_ok());
        assert!(validate_bind_ip("::1").is_ok());
        assert!(validate_bind_ip("192.168.1.42").is_ok());
        assert!(validate_bind_ip("10.0.0.5").is_ok());
        assert!(validate_bind_ip("172.16.0.1").is_ok());

        assert!(validate_bind_ip("0.0.0.0").is_err());
        assert!(validate_bind_ip("::").is_err());
        assert!(validate_bind_ip("8.8.8.8").is_err());
        assert!(validate_bind_ip("not-an-ip").is_err());
    }

    #[test]
    fn test_parse_config_token_reads_profile_and_top_level() {
        let cfg = r#"
token = "top-tok"
active_profile = "phone"

[profiles.phone]
token = "prof-tok"
"#;
        assert_eq!(parse_config_token(cfg).as_deref(), Some("prof-tok"));

        let top_only = "token = \"only-top\"\n";
        assert_eq!(parse_config_token(top_only).as_deref(), Some("only-top"));

        let quoted = r#"
active_profile = "phone"

[profiles."phone"]
token = "quoted-prof-tok"
"#;
        assert_eq!(
            parse_config_token(quoted).as_deref(),
            Some("quoted-prof-tok")
        );

        let quoted_with_top = r#"
token = "top-tok"
active_profile = "phone"

[profiles."phone"]
token = "quoted-prof-tok"
"#;
        assert_eq!(
            parse_config_token(quoted_with_top).as_deref(),
            Some("quoted-prof-tok")
        );

        assert_eq!(
            parse_config_token("token = \"abc#def\" # trailing\n").as_deref(),
            Some("abc#def")
        );
        assert_eq!(
            parse_config_token("token = \"a\\\"b\\\\c\"\n").as_deref(),
            Some("a\"b\\c")
        );
        assert_eq!(parse_config_token("token = \"   \"\n"), None);
        assert_eq!(
            parse_config_token("token = \"  padded  \"\n").as_deref(),
            Some("padded")
        );

        let nested_and_override = r#"
active_profile = "phone"

[profiles.phone]
token = "phone-tok"

[profiles.phone.extra]
token = "wrong-nested-tok"

[profiles.tablet]
token = "tablet-tok"
"#;
        assert_eq!(
            parse_config_token(nested_and_override).as_deref(),
            Some("phone-tok")
        );
        assert_eq!(
            parse_config_token_with_profile(nested_and_override, Some("tablet")).as_deref(),
            Some("tablet-tok")
        );
        // Quoted nested sub-table rejected; explicit missing TEXURE_PROFILE does not fall back.
        assert_eq!(parse_profile_section("\"phone\".\"extra\""), None);
        assert_eq!(parse_profile_section("'phone'.'extra'"), None);
        assert_eq!(
            parse_config_token_with_profile(
                "token = \"top\"\n[profiles.phone]\ntoken = \"p\"\n",
                Some("phnoe"),
            ),
            None
        );
    }

    fn dummy_test(id: &str) -> TestDef {
        TestDef {
            id: id.to_string(),
            name: format!("test {id}"),
            scenario_file: "static_screen.json".to_string(),
            target: "mcp-fake".to_string(),
            is_device: false,
            write_first: false,
        }
    }

    fn dummy_result(id: &str, target: &str, duration_ms: u64) -> TestResult {
        TestResult {
            id: id.to_string(),
            name: format!("name {id}"),
            target: target.to_string(),
            status: "pass".to_string(),
            duration_ms,
            reason: None,
            evidence_bundle: None,
        }
    }

    #[test]
    fn test_effective_jobs_clamps_zero_to_one() {
        assert_eq!(effective_jobs(0), 1);
        assert_eq!(effective_jobs(1), 1);
        assert_eq!(effective_jobs(4), 4);
    }

    #[tokio::test]
    async fn test_execute_tests_preserves_order_and_bounds_concurrency() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use std::time::Duration;

        let tests: Vec<TestDef> = (0..6).map(|i| dummy_test(&format!("BB-T{i}"))).collect();
        let expected_ids: Vec<String> = tests.iter().map(|t| t.id.clone()).collect();
        let active = Arc::new(AtomicUsize::new(0));
        let max_active = Arc::new(AtomicUsize::new(0));
        let mut emitted = Vec::new();

        let outcomes = execute_tests(
            tests,
            2,
            |test| {
                let active = Arc::clone(&active);
                let max_active = Arc::clone(&max_active);
                async move {
                    let cur = active.fetch_add(1, Ordering::SeqCst) + 1;
                    max_active.fetch_max(cur, Ordering::SeqCst);
                    // Earlier tests finish slower to force out-of-order completion.
                    let idx: u64 = test.id["BB-T".len()..].parse().unwrap();
                    tokio::time::sleep(Duration::from_millis((6 - idx) * 10)).await;
                    active.fetch_sub(1, Ordering::SeqCst);
                    (dummy_result(&test.id, &test.target, (6 - idx) * 10), vec![])
                }
            },
            |r| emitted.push(r.id.clone()),
        )
        .await;

        let returned_ids: Vec<String> = outcomes.into_iter().map(|(r, _)| r.id).collect();
        assert_eq!(returned_ids, expected_ids);
        assert_eq!(emitted, expected_ids);
        assert!(max_active.load(Ordering::SeqCst) <= 2);
        assert!(max_active.load(Ordering::SeqCst) >= 2);
    }

    #[test]
    fn test_top_slowest_sorts_desc_with_deterministic_tie_break() {
        let results = vec![
            dummy_result("BB-A1", "mcp-fake", 10),
            dummy_result("BB-A2", "mcp-fake", 500),
            dummy_result("BB-A3", "mcp-fake", 200),
            dummy_result("BB-A4", "mcp-real", 200),
            dummy_result("BB-A4", "mcp-fake", 200),
            dummy_result("BB-A5", "mcp-fake", 50),
            dummy_result("BB-A6", "mcp-fake", 900),
        ];
        let top: Vec<(&str, &str, u64)> = top_slowest(&results, 5)
            .into_iter()
            .map(|r| (r.id.as_str(), r.target.as_str(), r.duration_ms))
            .collect();
        assert_eq!(
            top,
            vec![
                ("BB-A6", "mcp-fake", 900),
                ("BB-A2", "mcp-fake", 500),
                ("BB-A3", "mcp-fake", 200),
                ("BB-A4", "mcp-fake", 200),
                ("BB-A4", "mcp-real", 200),
            ]
        );
    }
}

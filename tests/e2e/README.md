# Texure End-to-End (E2E) Test Suite

Modular end-to-end verification layer for Texure (`texure-server`, Android `bridge`/`sample`, Gradle plugin, Companion Web UI/APK). This layer orchestrates existing Rust/Gradle/Vitest checks (`texure-lint`, `cargo test`, `texure-blackbox --target all`, `companion` Vitest) and adds live multi-process, WebSocket tunnel, Playwright browser, and real-device L3 journeys without duplicating the 62-scenario FakeBridge DSL.

## Layout

- `run_e2e.py`: CLI entry point (`--tier`, `--suite`, `--with-browser`, `--serial`, `--agent-device`, `--record`, `--dry-run`, `--list`)
- `harness/`:
  - `models.py`: `CaseSpec`, `Status`, `Tier`, `E2EContext`
  - `adb.py`: Setup-only ADB commands + optional T3 `agent-device` launcher/screenshot/recorder
  - `bridge_client.py`: Stdlib HTTP client + tree node lookup
  - `ws_client.py`: Stdlib RFC 6455 WebSocket client
  - `mcp_client.py`: Line-delimited JSON-RPC stdio client for `texure-server`
  - `fake_bridge.py`: Ephemeral FakeBridge + WS `/tunnel` proxy for phone-free `texure-server` verification
  - `evidence.py`: Deterministic failure evidence bundles (`.tmp/evidence/e2e-<ts>-<case>/`) containing `step.md`, `tree.json`, `screenshot.png`, `logcat.txt`
- `suites/`:
  - `suite_fast_l0_l2.py`: Parallel L0-L2 gate + `--tier full` Gradle G1 release-leak & connected instrumentation
  - `suite_mcp_e2e.py`: Phone-free `Tier.FAST` `wait_for` validation/clamping/transient-retry/deadline-error checks against ephemeral `FakeBridge` + live `texure-server` MCP stdio (2025-06-18, `--config`/`--profile`, 6 tools, rev guard, hash fallback, scales)
  - `suite_bridge_e2e.py`: Direct HTTP/WS bridge contract, `409 BUSY` isolation, AGP ASM OkHttp mocks, prefs/DB/snapshots/reset, logs, intents/notifications, config stress, recording + `texure-blackbox replay --target http`
  - `suite_server_browser_e2e.py`: `texure-blackbox serve` loopback auth/`GET /health`/G11 bind refusal, `X-Texure-Observer` lock-free bypass parity, `GET /last-crash` auth/schema contract, `texure-blackbox --jobs/--junit` XML determinism, YAML flow export/replay round-trip smoke, `pair`, `auto` mDNS timeout, `--enable-tunnel` WS RPC routing, `inspect` HTTP/WS/action + 403 origin guard, Playwright Chromium tests for `inspect.html` and `companion/` Vite dashboard
  - `suite_device_lifecycle_e2e.py`: Overlay G2 single-attach/QR/Rotate Token/Stop-Start, `APP_NOT_FOREGROUND`, `POST /back`, `SCREEN_OFF`, `/last-crash`, Companion APK smoke, and honest `BLOCKED` probes (`NsdManager` code 0, `HUMAN_STEERING` prod wiring, Shizuku `R7-R10`, `--lifecycle-probe`)
- `test_e2e_unit.py`: Zero-device unit suite

## Quick Commands

```bash
# Self-test the E2E harness (no phone required)
python -m unittest discover -s tests/e2e -p "test_*_unit.py"

# List all registered test cases across all tiers
python tests/e2e/run_e2e.py --tier full --list

# Fast phone-free gate (L0 lint + cargo test + blackbox --target all + companion Vitest + fake-bridge server E2E)
python tests/e2e/run_e2e.py --tier fast

# Browser Playwright tests (inspect.html + companion Vite UI)
python tests/e2e/run_e2e.py --tier browser

# Full on-device suite against a running emulator / device
python tests/e2e/run_e2e.py --tier device --serial emulator-5554 --agent-device <path-to-agent-device>
```

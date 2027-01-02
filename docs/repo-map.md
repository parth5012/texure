# Repo map

Updated as the codebase updates. AGENTS.md points here instead of duplicating.

## Current layout

```
texure/
  AGENTS.md               # agent-facing rules
  README.md               # product one-liner + status
  ARCHITECTURE.md         # three-seam design, risks, target layout
  ROADMAP.md              # now / next / later / not-doing tiers
  DECISIONS.md            # append-only decision log
  LOG.md                  # session-by-session log
  docs/
    bridge-contract.md    # transport seam: HTTP routes + MCP tool note
    behavior-spec.md      # observable behaviors + shared state machine
    spike-injection.md    # injection research verdict + spike spec
    testing-architecture.md
    blackbox-plan.md
    linting-plan.md       # texure-lint + ast-grep rule design (issue #5)
    lld-ci.md             # CI gates, OS matrix, dist recipes, release flow
    lld-outline.md        # resolved/open LLD tracker with item status
    runbook-device.md     # per-session ladder B0..B7 (phone prep + probes)
    release-runbook.md    # release matrix, cut steps, CI publish, yank recovery
    agent-test-loop.md    # verification protocol for implementation agents (L0..L3)
    repo-map.md           # this file
    guardrails.md
    framework-adapters.md # multi-framework architecture: RN, Flutter, Tauri, Capacitor, CDP
  contract/               # fixtures land here with issue #3
```

## Implemented layout

```
texure/
  crates/
    texure-server/        # Rust MCP stdio server
    texure-blackbox/      # blackbox runner + clients + FakeBridge (src/fake_bridge.rs)
    texure-contract/      # fixture loader / schema checks
  android/
    bridge/               # Bridge SDK (Kotlin AAR -> mavenLocal)
    gradle-plugin/        # 1-line adoption seam
    sample/               # gauntlet sample app (also the spike target)
  companion/
    src-tauri/            # Tauri 2.0 Rust backend (reverse tunnel, loopback proxy)
      gen/android/        # Android companion native harness & daemon
        app/              # Android companion application (Shizuku plugin, daemon service)
    src/                  # React + TypeScript frontend (QR pairing, status dashboard)
  contract/
    fixtures/             # golden JSON, shared Kotlin<->Rust
  tests/
    blackbox/             # scenario JSONs (schema_version 1)
    e2e/                  # modular Python E2E suite (fast/browser/device/full)
```

## Commands

| Task | Command | Status |
|------|---------|--------|
| E2E unit self-test | `python -m unittest discover -s tests/e2e -p "test_*_unit.py"` | live |
| E2E fast gate (L0-L2 + FakeBridge) | `python tests/e2e/run_e2e.py --tier fast` | live |
| E2E browser Playwright checks | `python tests/e2e/run_e2e.py --tier browser` | live |
| E2E live device suite (L3) | `python tests/e2e/run_e2e.py --tier device --serial <id> [--agent-device <cmd>]` | live |
| Docs-gate lint (L0) | `cargo run -p texure-lint` | live (#5 P0) |
| Lint report only | `cargo run -p texure-lint -- --report lint-report.json` | live (#5 P0) |
| Blackbox full run | `cargo run -p texure-blackbox -- --target all [--jobs <n>] [--report out.json] [--junit out.xml]` | live (#3, #17, #19, #560, #561) |
| Blackbox, CI only (L2) | `cargo run -p texure-blackbox -- --target mcp-fake [--jobs <n>] [--junit out.xml]` | live (#3, #17, #560, #561) |
| Blackbox real server (L2) | `cargo build -p texure-server` then `cargo run -p texure-blackbox -- --target mcp-real` | live (#19) |
| Blackbox full tunnel round-trip (L2) | `cargo build -p texure-server -p companion` then `cargo run -p texure-blackbox -- --target mcp-tunnel` | live (#63, #159) — BB-R1..R16 via real server + fake companion over reverse tunnel; BB-R17 directly probes headless `companion --headless-tunnel` over local WS (companion protocol only; server relay not exercised; keep `companion` headless without `tauri-app`) |
| Standalone MCP probe (L2) | `python3 tools/test_mcp_client.py --no-build` | live (#94) |
| Blackbox HTTP fake runner (L2) | `cargo run -p texure-blackbox -- --target http` | FakeBridge-only (#1, #216) — ignores `--url`/`--token`; use `texure-blackbox replay --target http --url http://<phone-ip>:<port> --token <token>` for live device HTTP replay |
| Server unit tests | `cargo test -p texure-server` | live (#19) |
| Pairing QR command | `cargo run -p texure-server -- pair [--tunnel-url <wss://host[:port]/path\|domain>]` | live (#59) |
| Reverse tunnel listener | `cargo run -p texure-server -- --enable-tunnel [--tunnel-port <port>] [--lifecycle-probe]` | live (#60/#61) — opt-in, default port 8766; companion `device_state` RPC shipped in #159 (#121 tracks flipping default) |
| Tunnel tool routing (tunnel vs direct per call) | `cargo test -p texure-server router::tests` | live (#61) — 13 router tests, connected companion → gateway RPC |
| Configurable transport resolution (`transport.rs`) | `cargo test -p texure-server transport::tests` | live (#62) — ordered fallback, invalid-name config error, tailscale-only-when-configured |
| Contract fixture check | `cargo test -p texure-contract` | live (#18) |
| Release contract check (Python >= 3.11) | `python3 tools/release_contract.py` | live (#165, #166) |
| Release contract unit tests (Python >= 3.11) | `python3 -m unittest discover -s tools -p "test_*.py" -v` | live (#165, #166) |
| Bridge unit tests | `./gradlew :bridge:testDebug` | live (#1, #4) |
| Companion Android tests | `cd companion/src-tauri/gen/android && ./gradlew :app:testDebugUnitTest` | live (#53-#57) |
| Sample app build | `./gradlew :sample:assembleDebug` | live (#1) |
| Plugin publish (mavenLocal) | `./gradlew :gradle-plugin:publishToMavenLocal` | live (#21) |
| Sample (with plugin) debug build | `./gradlew :sample:assembleDebug` | live (#21) — bridge via plugin injection |
| Sample (with plugin) release + G1 | `./gradlew :sample:assembleRelease` | live (#21) — 0 bridge classes, hard-fail leak check |
| Device mechanism regression | `./gradlew :sample:connectedDebugAndroidTest` | live (#1 harness ready) |

Keep this table honest: flip status to "live" only when the command actually runs in this repo.

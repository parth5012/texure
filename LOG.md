# Log

## 2026-12-13 (session) — Wayfinder map 28 (#167): Real release pipeline artifacts (#164, #165, #166)
- Scope: Executed Wayfinder Map #167 end-to-end on branch `wf/167-real-release-pipeline-artifacts` in single-PR mode (< 5 code-changing AFK tickets: #165, #166).
- HITL #164 (`46d5296`): Grilled all 6 release decisions and recorded them in `DECISIONS.md` + `docs/lld-ci.md` (zero code changes): (1) 3 Rust server targets (`x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`, `x86_64-pc-windows-msvc`; macOS `aarch64-apple-darwin` dropped, Android stays `mavenLocal` for v1); (2) `-p texure-server`, binaries `texure-server`/`texure-server.exe`, versioned archives `texure-server-<tag>-<target>.tar.gz`/`.zip`; (3) combined `SHA256SUMS.txt`; (4) rendered `tools/fixtures/release_body_template.md` + GitHub `--generate-notes` (no mandatory `CHANGELOG.md`); (5) automated CI `cargo publish` (`texure-contract` then `texure-server` via `CARGO_REGISTRY_TOKEN`) with `texure-contract` version pin; (6) `docs/release-runbook.md` SemVer + 7-section outline. Closed #164.
- AFK #165 (`f37d122`): Authored stdlib-only deterministic release contract test suite in `tools/` (`tools/release_contract.py`, `tools/test_release_contract.py`, `tools/fixtures/release_body_template.md`, `tools/fixtures/release_contract_manifest.json`) with `WRITE_FIRST = True` / `"write_first": true` and zero edits to `.github/workflows/ci.yml`, `crates/`, or `docs/`. Self-review (`Code Reviewer` flagged 3 blockers on multi-step publish position tracking, `.tar.gz`/`.zip` upload short-circuit, and `gh release create` ordering; all 3 fixed with regression tests and re-checked `CLEAN`; `ocr review` timed out at 2m on `freellmapi/auto`). Verified RED (`7 ok`, `6 FAIL`, `EXIT_CODE=1`) into `tmp/evidence/165/red-run.txt`. Closed #165.
- AFK #166:
  - `.github/workflows/ci.yml`: Replaced the `-p texure` placeholder with the 3-target `release` matrix (`ubuntu-latest`, `ubuntu-24.04-arm`, `windows-latest`), stripping Linux binaries and packaging `.tar.gz`/`.zip` archives via `actions/upload-artifact@v4`, plus `release-publish` (`permissions: contents: write`) generating sorted `SHA256SUMS.txt`, rendering `dist/release-body.md` via `python3 tools/release_contract.py --render-body`, creating the GitHub Release via `gh release create --generate-notes --notes-file`, and publishing `texure-contract` then `texure-server` via `CARGO_REGISTRY_TOKEN` (omitting `--locked` since `Cargo.lock` is gitignored).
  - `crates/texure-server/Cargo.toml`: Pinned `texure-contract = { path = "../texure-contract", version = "0.1.0" }`.
  - `docs/release-runbook.md` & `docs/repo-map.md`: Authored the 7-section release runbook and registered `docs/release-runbook.md` + `tools/` release contract commands in `docs/repo-map.md`.
  - `tools/release_contract.py`, `tools/test_release_contract.py`, `tools/fixtures/release_contract_manifest.json`: Added `--render-body` CLI mode + unit test and flipped `WRITE_FIRST = False` / `"write_first": false`.
- Self-Review & Verification:
  - `Code Reviewer` subagent returned `CLEAN` (also verified `cargo package --allow-dirty -p texure-contract`, `cargo package --list --allow-dirty -p texure-server`, and `gh` CLI `--generate-notes --notes-file` flag acceptance).
  - PR #472 CodeRabbit Review Remediation (19 inline + 1 additional finding addressed):
    - `.github/workflows/ci.yml`: Made `release-publish` retry-idempotent (`gh release view` -> `gh release upload --clobber`, crates.io version precheck + `"is already uploaded"` fallback before `texure-server` index retry) and added `actions/setup-python@v5` (`3.12`) before `--render-body`.
    - `docs/release-runbook.md` & `docs/repo-map.md`: Updated Section 4 to fetch/fast-forward `main` and verify workspace version after merging the version-bump PR before tagging, documented Python >= 3.11 for pre-flight checks, and updated Section 5/6 (`sha256sum --ignore-missing -c`).
    - `tools/fixtures/release_body_template.md`: Added `{{CRATE_VERSION}}` (`cargo install texure-server --version {{CRATE_VERSION}} --locked`), `sha256sum --ignore-missing -c SHA256SUMS.txt` single-archive guidance, and tag-pinned runbook URL (`https://github.com/parth5012/texure/blob/{{VERSION}}/docs/release-runbook.md`).
    - `tools/release_contract.py` & `tools/test_release_contract.py`: Added Python >= 3.11 guard, duplicate YAML key rejection across all 3 mapping paths, YAML 1.2 single-`\n` paragraph folding in `_fold_block_lines`, required-placeholder checks in `render_release_body`, strict `v*` tag / positive `if` / `--target ${{ matrix.target }}` / tag-expression / non-echo checksum / `gh release` arg / effective `env` / `needs`-graph ordering / `path`+`version` pin / `docs/repo-map.md` checks, and split/expanded regression tests (`15/15 OK`).
  - `ocr review` timed out at 2m on `freellmapi/auto`; `openqodex review --agent --offline` ran gitleaks/secret checks (0 security findings; 1 minor `# noqa: E402` candidate matching `tests/e2e/test_e2e_unit.py`); `ocr-review` UI inspection skipped (no UI changed).
  - L0: `cargo fmt --all -- --check` clean · `cargo run --offline -p texure-lint` 0 findings (`0 FAIL | 0 WARN`) · `cargo clippy -p texure-contract -p texure-lint -p texure-server -p texure-blackbox -p companion --all-targets -- -D warnings` 0 warnings · `git diff --check` clean.
  - L1: `cargo test --offline --workspace` passed (`texure-server` 98/98, workspace all green) · `python3 tools/release_contract.py` `[PASS]` (6/6) · `python3 -m unittest discover -s tools -p "test_*.py" -v` 15/15 `OK` · `python3 -m unittest discover -s tests/e2e -p "test_*_unit.py" -v` 7/7 `OK` · `cargo package --allow-dirty -p texure-contract` passed.
  - L2: `cargo run -p texure-blackbox -- --target mcp-fake` 40/40 passed (`0 failed | 0 xfail`).
  - L3 / Browser: n/a (CI workflow, Cargo manifest pin, runbook, and `tools/` tests only; live GitHub Actions runners & crates.io publish verified only when `v*` tag runs).
VERIFY: L0 pass · L1 pass · L2 pass(mcp-fake 40/40) · L3 n/a
EVIDENCE: tmp/evidence/165/red-run.txt
FLIPS: tools/test_release_contract.py TestLiveRepoReleaseContract (6 RED -> GREEN, 15/15 OK)

## 2026-12-07 (session) — Wayfinder map 27 (#163): Android 16 Local Network Protection readiness (#160, #161, #162)
- Scope: Executed Wayfinder Map #163 end-to-end on branch `wf/163-android16-lnp` in single-PR mode (< 5 code-changing AFK tickets: #161, #162).
- HITL #160 (`5c998f5`): Grilled and recorded human-confirmed decisions in `DECISIONS.md`: (1) declare `NEARBY_WIFI_DEVICES` (`neverForLocation`) + `ACCESS_LOCAL_NETWORK` in `android/bridge/src/main/AndroidManifest.xml` (debug-injected via `debugImplementation`) and `companion/src-tauri/gen/android/app/src/main/AndroidManifest.xml` without bumping `compileSdk`; (2) auto-prompt once on `BridgeOverlay.attach()` via `requestPermissions` + recovery button + SDK-differentiated `BridgeService` startup (`LanBlocked` on API 37+ vs `MdnsDenied` on API 33–36); (3) add `LAN_PERMISSION_DENIED` (HTTP `403`, 27th `ErrorCode`, `schema_version` stays `1`, loopback `127.0.0.1` refusal on API 37+); (4) symmetric `lan_direct -> reverse_ws` failover (preserving `keypress` non-retry safety) and mDNS-unavailable diagnostics (`TEXURE_URL` + `reverse_ws`). Closed #160.
- AFK #161 (`6de4c16`): Registered `BB-R18`, `BB-R19`, and `BB-R20` in `docs/behavior-spec.md` and `crates/texure-lint/src/docs_gate.rs`, added protocol-only RED scenarios `lan_permission_denied.json` (`BB-R18`), `mdns_unavailable_fallback.json` (`BB-R19`), and device-tagged `lnp_device_probe.json` (`BB-R20`) in `tests/blackbox/scenarios/` + `crates/texure-blackbox/src/{main,runner}.rs`, and verified RED (`BB-R18` fail in `mcp-fake`, `BB-R19` fail in `mcp-tunnel`, `BB-R20` `DEVICE-SKIP`) in `tmp/evidence/{161,BB-R18,BB-R19}/red-run.txt` with zero production edits. Closed #161.
- AFK #162:
  - Contract & docs: Added `ErrorCode::LanPermissionDenied` (27th code) in `crates/texure-contract/src/error.rs`, `contract/fixtures/error_lan_permission_denied.json`, `docs/bridge-contract.md`, and `docs/behavior-spec.md` §5.1.
  - Android bridge (`android/bridge/`): Declared `NEARBY_WIFI_DEVICES` (`neverForLocation`) and `ACCESS_LOCAL_NETWORK` in `AndroidManifest.xml`; added `LanPermissionChecker.kt` + Robolectric `LanPermissionCheckerTest.kt` (4/4); updated `BridgeModels.kt`, `BridgeService.kt` (`127.0.0.1` loopback bind & mDNS skip on `LanBlocked`, non-fatal mDNS skip on `MdnsDenied`, `restartForPermissionChange`), `BridgeServer.kt` (`401 AUTH_FAILED` before `403 LAN_PERMISSION_DENIED` on WS upgrade and HTTP), `BridgeOverlay.kt` (prompt-once, error/warning banner, `"Grant LAN Perm"` / App Info recovery), and `TexureInitProvider.kt` (`refreshPermissionState()` on resume).
  - Rust server (`crates/texure-server/`): Added mDNS-unavailable diagnostic naming `TEXURE_URL` & `reverse_ws` in `config.rs`, preserved non-stub diagnostics over absent-tunnel stubs in `transport.rs`, added `403` `LAN_PERMISSION_DENIED` vs `NOTIFICATIONS_DISABLED` mapping in `bridge_client.rs`, and added symmetric `Direct -> ReverseWs` failover on `OFFLINE` / `LAN_PERMISSION_DENIED` (never retrying `keypress`) in `server.rs`.
  - Companion (`companion/`): Declared permissions in `AndroidManifest.xml`; added `TargetProbe::LanPermissionDenied` in `proxy.rs` + `lan_permission_denied`/`lan_permission_hint` in `commands.rs`, `types/index.ts`, `CompanionContext.tsx`, and `StatusDashboard.tsx` (`role="alert"` banner) + `lan-permission.test.tsx`.
  - Blackbox (`crates/texure-blackbox/`): Added `lan_permission_denied` route handling in `fake_bridge.rs` and flipped `BB-R18..BB-R20` `write_first: false` in `main.rs`.
- Review & Verification:
  - Self-review: Code Reviewer subagent returned `CLEAN`; `ocr` flagged `test_map_http_error_preserves_all_26_codes` missing `ErrorCode::LanPermissionDenied => (403, "403 Forbidden")` in `crates/texure-server/src/bridge_client.rs`, which was fixed and renamed to `test_map_http_error_preserves_all_27_codes`.
  - PR #470 CodeRabbit Review Remediation:
    - `LanPermissionChecker.kt`, `LanPermissionCheckerTest.kt`, `BridgeModels.kt`, `error.rs`, `DECISIONS.md`, `docs/{behavior-spec,bridge-contract}.md`, `StatusDashboard.tsx`, `lan-permission.test.tsx`, `contract/fixtures/error_lan_permission_denied.json`, `tests/blackbox/scenarios/lan_permission_denied.json`: Moved `ACCESS_LOCAL_NETWORK` threshold from API 36 to API 37 (Android 17+); kept API 33–36 on `NEARBY_WIFI_DEVICES` (`MdnsDenied` non-fatal); separated API 37+ refusal vs API 33–36 warning in `docs/behavior-spec.md`.
    - `BridgeServer.kt`, `companion/src-tauri/src/proxy.rs`, `BridgeService.kt`: Preserved authenticated Companion loopback access (`X-Texure-Transport: companion-tunnel` on `127.0.0.1`/`::1`) while keeping plain `device_state` probes & direct calls refused with `403 LAN_PERMISSION_DENIED`; kept stopped `BridgeService` stopped during `restartForPermissionChange()`; preserved `RecordingController` across permission-change restart via `BridgeServer.stop(preserveRecording = true)`; attempted `registerMdns()` on `MdnsDenied` and reported warning only if registration returns `null`.
    - `crates/texure-server/src/{server,transport,bridge_client,router}.rs` + `fake_bridge.rs`: Retained actual `Transport` kind after `ReverseWs` fallback, looped over remaining candidates in `Direct` failover while preserving original error if all fallbacks fail, and shared stable per-`McpServer` `X-Texure-Client-Id` across direct and Companion-tunneled requests to avoid `409 BUSY` on failover.
    - `crates/texure-contract/src/config.rs`, `crates/texure-server/src/config.rs`, `crates/texure-blackbox/src/{fake_companion,main,runner}.rs`, `tests/blackbox/scenarios/lnp_device_probe.json`: Added `[network].mdns_enabled` for deterministic `BB-R19` mDNS-off probes, asserted `companion.seen_count() > 0` on `BB-R19` tunnel fallbacks, and narrowed `BB-R20` description/spec to device HTTP connectivity & tree reachability.
  - PR #470 Council Round 1 Remediation (`Hy4 flash Free` 9/10 `SATISFIED`, `DeepSeek V4.1 Flash Free` 8/10 `SATISFIED`, `Gemini 4 Hydrogen` 7/10 `REQUEST CHANGES`, `SubQ Savant 1.4 Free` 6/10 `REQUEST CHANGES`, `Seaglass Alpha Free` 5/10 `REQUEST CHANGES`):
    - `companion/src-tauri/src/proxy.rs`, `android/bridge/src/main/kotlin/com/texure/bridge/server/BridgeServer.kt`, `LanPermissionCheckerTest.kt`: Tagged Companion `probe_target_status` (`device_state`) with `X-Texure-Probe: 1` (never `X-Texure-Transport` or `X-Texure-Client-Id`); handled loopback `X-Texure-Probe: 1` `GET /ui-tree` in `BridgeServer.serveHttp` after `401 AUTH_FAILED` and `403 LAN_PERMISSION_DENIED` (keeping permission-denied surface intact) and before `checkSingleFlightLock` with `200 {"ok":true,"probe":true}` so periodic Companion polling cannot hijack or extend the `"127.0.0.1"` single-flight lease against MCP callers; also made WS upgrade (`/ws`) honor `isCompanionLoopbackBypass` symmetrically with HTTP.
    - `android/bridge/src/main/kotlin/com/texure/bridge/service/BridgeService.kt`, `MdnsAdvertiser.kt`, `MdnsAdvertiserTest.kt`: Added per-registration `onFailure` callback on `MdnsAdvertiser.register` so async `NsdManager.RegistrationListener.onRegistrationFailed` transitions `MdnsDenied` to the mDNS-disabled warning notification; preserved `RecordingController` across failed `restartForPermissionChange` (`preserveRecordingOnFailure = true`).
    - `android/bridge/src/main/kotlin/com/texure/bridge/overlay/BridgeOverlay.kt`: Triggered `refreshPermissionState()` on `onServiceConnected`, retained `$recordingStatus` on `LanBlocked` overlay display, and encoded `127.0.0.1` in `updateQr()` when `LanBlocked`.
    - `crates/texure-server/src/transport.rs`, `crates/texure-server/src/server.rs`, `docs/{bridge-contract,lld-server,blackbox-plan}.md`: Removed unused `resolve_transport_excluding`, cleaned up `test_multi_hop_direct_failover_preserves_original_error_and_client_id` to use `169.254.254.254` without dead port binding, documented `[network].mdns_enabled`, and updated `ErrorCode` count to `27` in `docs/blackbox-plan.md`.
  - L0: `cargo fmt --all -- --check` clean · `cargo run --offline -p texure-lint` 0 findings · `cargo clippy --offline -p texure-contract -p texure-lint -p texure-server -p texure-blackbox -p companion --all-targets -- -D warnings` 0 warnings · `git diff --check` clean.
  - L1: `cargo test --offline --workspace` pass (`companion` 17, `texure-blackbox` 49, `texure-contract` 34, `texure-lint` 9+6, `texure-server` 95) · Companion `tsc --noEmit`, `vitest run` (9 files, 46/46), `vite build` pass · Android `:bridge:testDebugUnitTest` (162/162 incl. `LanPermissionCheckerTest` 6/6 and `MdnsAdvertiserTest` 5/5), `:sample:checkTexureReleaseLeakRelease`, and `:sample:assembleRelease` pass.
  - L2: `cargo run --offline -p texure-blackbox -- --target all` pass (`119 total | 88 passed | 0 failed | 0 xfail | 24 skipped | 7 device-skipped`).
  - Browser: Verified Companion live `vite preview` in Chromium (`chromium_headless_shell-1234`, `tmp/evidence/162/companion-chromium-verified.png`).
  - L3: `BB-R20` `DEVICE-SKIP` (`adb devices -l` empty; hardware Android 16 LNP / `NsdManager` probe blocked on no connected phone).
VERIFY: L0 pass · L1 pass · L2 pass(119 total: 88 passed, 24 skipped, 7 device-skipped) · L3 blocked:no-device
EVIDENCE: tmp/evidence/161/red-run.txt, tmp/evidence/162/blackbox-report.json, tmp/evidence/162/companion-chromium-verified.png
FLIPS: BB-R18, BB-R19, LanPermissionCheckerTest, lan-permission.test.tsx (RED -> GREEN)

## 2026-12-06 (session) — Wayfinder map 26 (#159): MIUI/HyperOS battery-killer warning in Companion (#156, #157, #158)
- Scope: Executed Wayfinder Map #159 end-to-end on branch `wf/159-miui-battery-warning` in single-PR mode (< 5 code-changing AFK tickets: #157, #158).
- HITL #156: Grilled and recorded human-confirmed decisions (Companion warning banner only; triggered automatically when target FGS/bridge is `STOPPED` or offline with additive `battery_warning`/`battery_warning_reason` in `device_state` RPC plus secondary manual "Battery checklist" toggle; per-incident dismissal resetting on recovery/reload; guidance-only stance with zero settings mutation or runtime ADB; exact copy + `BB-R17` spec row drafted). Closed #156.
- AFK #157: Updated `docs/behavior-spec.md` (§1.1 `Foreground service`, §3R `BB-R17`, §5), authored protocol-only WebSocket blackbox scenario `tests/blackbox/scenarios/battery_warning.json` (`BB-R17`, `write_first: true`) via `device_state_probe` in `texure-blackbox` + `texure-lint`, and added `companion/src/__tests__/battery-warning.test.tsx`. Self-reviewed (`code-review` + `ocr review`: removed internal `companion` crate dependency in `texure-blackbox` in favor of real WS probing over the `companion` binary, relaxed brittle copy regexes, added non-blocking assertions and `act(...)` settling). Captured RED evidence (`BB-R17` `XFAIL` via `FEATURE_ABSENT`, Vitest `2 failed | 38 passed`) in `tmp/evidence/157/red-run.txt` and `tmp/evidence/BB-R17/red-run.txt`. Closed #157 (`5990338`).
- AFK #158: Implemented `device_state` RPC (`ONLINE`/`battery_warning: false` vs `STOPPED`/`battery_warning: true`/`battery_warning_reason: "fgs_stopped"`) in `companion/src-tauri/src/proxy.rs`, `--headless-tunnel` runner in `companion/src-tauri/src/lib.rs`, `batteryWarning`/`batteryWarningReason`/`batteryWarningActive`/`batteryWarningDismissed` state plumbing in `companion/src/{types/index.ts,context/CompanionContext.tsx,lib/mock-backend.ts}`, and `MiuiBatteryWarningBanner.tsx` + `StatusDashboard.tsx` (`Battery checklist` toggle, exact checklist copy, `docs/runbook-device.md` link, per-incident dismissal resetting on recovery and persisting across tab navigation). Flipped `BB-R17` `write_first: false` in `crates/texure-blackbox/src/main.rs`.
- Self-review (#158): Fixed `code-review` Guardrail G11 finding (`validate_bridge_url` + `validate_tunnel_url` + pre-flag unknown-arg check in `parse_headless_tunnel_args`), lifted per-incident dismissal into `CompanionContext` so tab switches preserve dismissal, and eliminated duplicate `warningActive` calculation flagged by `ocr review`.
- PR #469 Review Remediation (CodeRabbit + OCR):
  - `companion/src-tauri/src/{commands.rs,lib.rs}` + `companion/src/context/CompanionContext.tsx`: Registered native Tauri `get_device_state` IPC command returning camelCase `DeviceState` (including `batteryWarning`/`batteryWarningReason`), normalized snake_case/camelCase in `CompanionContext`, added Tauri `tunnel_state_changed` + 5s poll refresh, and moved dismissal reset into incoming-state `applyDeviceState` so batched recovery+stop updates never hide a new incident.
  - `companion/src-tauri/src/proxy.rs`: Updated `check_target_status()` so any HTTP response (`2xx`, `400 DEVICE_LOCKED`, `401 AUTH_FAILED`) counts as alive/responsive and only transport failures map to `STOPPED`/`fgs_stopped`.
  - `companion/src/components/StatusDashboard.tsx` + `battery-warning.test.tsx`: Added persistent `role="status"` `aria-live="polite"` incident announcement region and regression test for batched recovery+stop + live-region behavior.
  - `crates/texure-blackbox/src/runner.rs`, `docs/{blackbox-plan.md,repo-map.md}`, `companion/src-tauri/src/lib.rs`: Bounded `tokio_tungstenite::accept_async` with a 3s timeout, documented `cargo build -p texure-server -p companion` prerequisite for `--target mcp-tunnel`, trimmed `bridge_url` trailing slash before `validate_bridge_url`, and added `file://` / `http://` scheme tests.
- Council Round 1 Remediation (`Gemini 4 Hydrogen` 9/10 `SATISFIED`, `DeepSeek V4.1 Flash Free` 8/10 `REQUEST CHANGES`, `Hy4 flash Free` 7/10 `REQUEST CHANGES`, `Seaglass Alpha Free` 7/10 `REQUEST CHANGES`; `Subq quant free` unavailable in `orchestrator_capabilities`, not substituted):
  - `docs/bridge-contract.md`, `DECISIONS.md`, `docs/repo-map.md`, `docs/blackbox-plan.md`: Documented companion-synthesized `device_state` gateway RPC (`schema_version` 1, not forwarded to bridge), added Map #159 decision record (including deliberate `check_target_status` `Ok(_) => true` semantics and `#121` status), and clarified that `BB-R17` probes `companion --headless-tunnel` directly over local WS without `texure-server` relay.
  - `companion/src/context/CompanionContext.tsx` + `companion/src/__tests__/battery-warning.test.tsx`: Added monotonic `stateGenerationRef` + `mountedRef` guard so stale out-of-order `get_device_state` responses cannot overwrite newer state or reset dismissal, plus deferred-promise race tests and snake_case `battery_warning` normalization coverage.
  - `companion/src/components/{StatusDashboard.tsx,MiuiBatteryWarningBanner.tsx}`, `crates/texure-lint/src/docs_gate.rs`, `crates/texure-blackbox/src/runner.rs`: Cleared `role="status"` live region on dismissal, reused `handleDismissBanner()` in `handleToggleChecklist`, guarded `aria-controls` on `showBanner`, added `aria-hidden="true"` on decorative icons, restored `// Group N:` comment placement in `docs_gate.rs`, and added `!scenario.steps.is_empty()` guard in `runner.rs`.
- Verification:
  - L0: `cargo fmt --check` clean · `cargo clippy --workspace --all-targets -- -D warnings` 0 warnings · `cargo run -p texure-lint` 0 findings (0 FAIL | 0 WARN).
  - L1: `cargo test --workspace` 204/204 passed (`companion` 15/15, `texure-blackbox` 49/49, `texure-contract` 34/34, `texure-lint` 9/9 + 6/6, `texure-server` 91/91); `pnpm --dir companion typecheck`, `pnpm --dir companion test` (8/8 files, 44/44 tests), and `pnpm --dir companion build` passed. (`cargo check -p companion --features tauri-app` skipped locally due to missing `glib-2.0`; verified via `get_device_state_impl` tests and CI.)
  - L2: `mcp-tunnel` 17/17 passed (`BB-R1..BB-R17`, 0 failed, 0 xfail) · `mcp-fake` 39/39 passed.
  - Browser (Playwright Chromium `chromium_headless_shell-1234` against live `vite preview`): verified `FOREGROUND` suppression, manual checklist toggle, `STOPPED` incident banner + `fgs_stopped` badge + `docs/runbook-device.md` link + `role="status"` announcement & clear-on-dismiss + non-blocking controls, dismissal persistence across `Live Logs` tab switch, and automatic resurfacing on `FOREGROUND -> STOPPED`.
  - L3: n/a (Companion UI + protocol surface; no Android device attached).
VERIFY: L0 pass · L1 pass · L2 pass(mcp-tunnel 17/17, mcp-fake 39/39) · L3 n/a
EVIDENCE: tmp/evidence/157/red-run.txt, tmp/evidence/BB-R17/red-run.txt, tmp/evidence/158/companion-banner.png
FLIPS: BB-R17 + companion/src/__tests__/battery-warning.test.tsx (RED -> GREEN)

## 2026-12-04 (session) — Wayfinder map 25 (#155): Reverse tunnel hardening (#152, #153, #154)
- Scope: Executed Wayfinder Map #155 end-to-end on branch `wf/155-tunnel-hardening` in single-PR mode (< 5 code-changing AFK tickets: #153, #154).
- HITL #152: Grilled and recorded human-confirmed threat model, Origin allowlist policy (absent `Origin` allowed for native clients; any present `Origin` rejected with `403` unless in explicit `allowed_origins`, empty by default), constant-time token comparison, WebSocket caps (`16 MiB` message / `4 MiB` frame / `16` concurrent connections), pre-token URL validation preserving Guardrail G11, bounded `MAX_IN_FLIGHT_RPC = 16` per-message spawn with `BUSY` backpressure, and drafted `BB-R14..BB-R16` rows in `DECISIONS.md` (`2df5d25`, zero code changes). Closed #152.
- AFK #153: Authored write-first protocol-only RED scenarios `BB-R14` (`tunnel_origin_auth_guard.json`), `BB-R15` (`tunnel_url_validation.json`), and `BB-R16` (`tunnel_flood_bound.json`) under `--target mcp-tunnel` (`d631f9f`, zero production edits). Fixed `FakeCompanion::flood_test` review finding (`accepted_idle > 0` guard against vacuous pass). Captured RED evidence (`13 passed | 3 failed`, `BB-R14..BB-R16` failing) in `tmp/evidence/153/red-run.txt`. Note: `ocr review` timed out at 90s on the local LLM endpoint (`OCR_TIMEOUT_OR_ERR:124`); no UI changed (`ocr-review` UI inspection n/a). Closed #153.
- AFK #154: Implemented tunnel guards across `crates/texure-contract/src/config.rs` (`validate_bridge_url`, `validate_tunnel_url` via `url = "2.5"`), `crates/texure-server/src/{bridge_client,ws_supervisor,tunnel_server}.rs` (pre-token URL validation + `Policy::none()` redirect disable -> `NO_CONFIG`; `Origin` `get_all` allowlist check -> `403`; `subtle` constant-time token comparison on upgrade header and `register` frame; `16 MiB`/`4 MiB` `WebSocketConfig` limits; `handshake_timeout` around `accept_hdr_async_with_config`; 16-connection `Semaphore` cap; prioritized `control_tx` heartbeat channel), and `companion/src-tauri/src/tunnel.rs` (pre-token `validate_tunnel_url`, `16 MiB`/`4 MiB` `WebSocketConfig`, `MAX_IN_FLIGHT_RPC = 16` via `Semaphore::try_acquire_owned()` + `JoinSet` + `abort_all()` + correlated `BUSY` backpressure, prioritized `control_tx` heartbeat channel).
- Self-review (3 iterations):
  - Iter 1 caught `outbound_tx.send().await` deadlock inside `select!`, missing `accept_hdr_async_with_config` timeout, and multi-`Origin` header bypass (`get` vs `get_all`).
  - Iter 2 caught missing prioritized `control_tx` channel in `tunnel_server.rs`.
  - Iter 3 caught `biased;` starving `read.next()` and `heartbeat.tick()` under continuous outbound load; replaced `biased;` with top-of-loop `control_rx.try_recv()` draining + fair `select!` in both `tunnel_server.rs` and `tunnel.rs` and strengthened `outbound_saturation_preserves_heartbeat`.
- PR #468 Review Remediation (CodeRabbit + OCR):
  - `companion/src-tauri/src/tunnel.rs` + `DECISIONS.md`: Added `send_tunnel_message` atomic WebSocket continuation fragmentation (`<= MAX_TUNNEL_FRAME_SIZE` chunks for `4 MiB..=16 MiB` replies, e.g., large base64 `/screenshot` PNGs) plus correlated `CAPTURE_FAILED` error via `oversized_reply_error` for replies `> MAX_TUNNEL_MESSAGE_SIZE`, removed redundant inner `validate_tunnel_url` inside `connect_fut`, and added L1 tests (`test_fragments_oversized_reply_within_frame_cap`, `test_oversized_reply_above_message_cap_returns_correlated_error`).
  - `crates/texure-blackbox/src/fake_companion.rs` + `runner.rs` + `tests/blackbox/scenarios/tunnel_url_validation.json`: Mapped only HTTP `401` to `AUTH_FAILED` (returning error on unexpected HTTP statuses), checked `raw_tx.send` errors in `probe_oversized_frame`/`flood_test`, aborted `canary_task`/`redirect_task` on early-return errors in `run_url_token_probe`, and surfaced `http_status` so `BB-R15`'s `redirect_canary` step asserts `code: "INJECT_FAILED"` + `http_status: 302` + `canary_hit: false`.
  - `crates/texure-server/src/tunnel_server.rs` + `DECISIONS.md`: Tightened `connection_cap_and_frame_limit_enforced` to fail on timeout and verify `!server.is_connected()`, and aligned `DECISIONS.md` `BB-R15` redirect wording with `docs/behavior-spec.md`.
- Council Round 1 Remediation (`Seaglass Alpha Free` 9/10 `SATISFIED`, `Gemini 4 Hydrogen` 9/10 `SATISFIED`, `Hy4 flash Free` 8/10 `SATISFIED`, `DeepSeek V4.1 Flash Free` 7/10 `REQUEST CHANGES`):
  - `crates/texure-server/src/tunnel_server.rs`: Added `auth_bypass_permits` (authenticated `Authorization: Bearer` overflow lane with 250ms upgrade timeout, released upon registration) so idle raw TCP sockets cannot lock out a legitimate companion; switched `Authorization` check to `get_all` (rejecting duplicate headers); added server->companion `send_tunnel_message` fragmentation across `<= max_frame_size` continuation frames + `TunnelHandle::request` `max_message_size` guard; added 3 L1 tests (`authenticated_companion_connects_immediately_despite_saturated_preauth_sockets`, `assembled_message_cap_rejects_multi_fragment_payload`, `outbound_oversized_request_is_fragmented_within_frame_cap`).
  - `crates/texure-server/src/ws_supervisor.rs`: Constructed WebSocket URL directly from the `Url` returned by `validate_bridge_url(config.normalized_url())`.
  - `companion/src-tauri/src/tunnel.rs`: Added dedicated `busy_tx`/`busy_rx` (128-slot channel) so `BUSY` backpressure is not displaced by a full `outbound_tx` queue.
  - `docs/behavior-spec.md`, `DECISIONS.md`, `tests/blackbox/scenarios/tunnel_url_validation.json`: Clarified L1 vs L2 coverage boundaries on `BB-R14..R16`, documented pre-DNS residual risk and redirect stripping nuance, and removed vacuous `canary_hit` check from `static_url` probes.
- Verification:
  - L0: `cargo fmt --check` clean · `cargo run -p texure-lint` 0 findings (0 FAIL | 0 WARN) · `cargo clippy --workspace --all-targets -- -D warnings` 0 warnings.
  - L1: `cargo test --workspace` 202/202 passed (`companion` 13/13, `texure-blackbox` 49/49, `texure-contract` 34/34, `texure-lint` 9/9 + 6/6, `texure-server` 91/91).
  - L2: `mcp-tunnel` 16/16 passed (`BB-R1..BB-R16`, 0 failed, 0 xfail) · `mcp-fake` 39/39 passed · `mcp-real` 24 passed, 0 failed, 24 skipped (bridge-HTTP routes).
  - L3: n/a (server + companion protocol/unit surface; no Android device attached).
VERIFY: L0 pass · L1 pass · L2 pass(mcp-tunnel 16/16, mcp-fake 39/39, mcp-real 24/24+24 skip) · L3 n/a
EVIDENCE: tmp/evidence/153/red-run.txt
FLIPS: BB-R14, BB-R15, BB-R16 (RED -> GREEN)

## 2026-12-02 (session) — Modular E2E Test Suite (`tests/e2e/`), Playwright Browser E2E & Live `Small_Phone` Run
- Scope: Built modular E2E orchestration & live-device/browser test suite under `tests/e2e/` (`run_e2e.py`, `harness/`, `suites/`, `test_e2e_unit.py`, `README.md`) incorporating Council Round 1 reviews (`opencode/beam-free` 7/10, `gemini-4-hydrogen` 8.5/10; `gemini-3.8-flash` unavailable in provider capability advertisement). Updated `docs/repo-map.md`.
- Suites & Harness Added:
  - `tests/e2e/harness/`: stdlib `McpClient` (env-scrubbed, timeout-guarded), HTTP/tree helper (`bridge_client.py`), stdlib RFC 6455 `WsClient` (`ws_client.py`), `FakeBridge` + WS `/tunnel` proxy (`fake_bridge.py`), setup-only ADB + optional `agent-device` controller (`adb.py`), deterministic failure evidence writer (`.tmp/evidence/e2e-<ts>-<case>/` -> `step.md`, `tree.json`, `screenshot.png`, `logcat.txt`).
  - `tests/e2e/suites/`: `suite_fast_l0_l2.py` (L0 `texure-lint`, core Rust unit tests, `texure-blackbox --target all`, Companion Vitest 7/7 files / 37/37 tests, plus `--tier full` Gradle G1 release-leak & connected tests), `suite_mcp_e2e.py`, `suite_bridge_e2e.py` (`409 BUSY` `10.0.2.15` isolation, AGP ASM OkHttp `btn_network` interception, DB/prefs/snapshots/reset, `pm revoke` -> 403 `NOTIFICATIONS_DISABLED` recovery, `/config/stress`, `texure-blackbox record` + `replay --target http`), `suite_server_browser_e2e.py` (`pair`, `auto` OFFLINE, `--enable-tunnel` WS RPC routing, `inspect` + 403 origin guard, Playwright Chromium tests for `inspect.html` & `companion/` Vite dashboard), `suite_device_lifecycle_e2e.py`.
- Key Defects / Blockers Observed by Live E2E:
  - **Pre-existing Companion APK launch crash**: `companion/src-tauri/gen/android/app/src/main/AndroidManifest.xml:25` declares `Theme.DeviceDefault.NoActionBar` while `MainActivity` extends `AppCompatActivity`, throwing `IllegalStateException` (`Theme.AppCompat` required) seconds after launch (`lifecycle.companion_apk_launch` reported `BLOCKED` cleanly).
  - Unimplemented / emulator-blocked surfaces surfaced honestly as `BLOCKED`: `NsdManager` `code 0` on `_texure._tcp.local.`, `BridgeServer.setHumanSteering()` missing production caller, Shizuku `R7-R10` (no daemon), `texure-server --lifecycle-probe` (`device_state` pending).
- Verification:
  - Unit (`test_e2e_unit.py`): 6/6 OK (`python -m unittest discover -s tests/e2e -p "test_*_unit.py"`).
  - Fast Gate (`--tier fast`): 5/5 PASS (`fast.l0_l2_parallel_gate`, `server.pair_qr_cli`, `server.mdns_auto_offline`, `server.reverse_tunnel_routing`, `server.inspect_http_ws_and_origin`).
  - Browser (`--tier browser`): 2/2 PASS (Chromium Playwright on `inspect.html` & `companion/` Vite UI).
  - Live Device (`--tier device --with-browser --serial emulator-5554`): 27 total — **25 PASS, 0 FAIL, 2 BLOCKED** (`lifecycle.companion_apk_launch`, `lifecycle.blocked_surface_probes`), recorded to `e2e_device_run.mp4`.
VERIFY: L0 pass (`texure-lint`, `git diff --check`) · L1/L2 pass (`--tier fast` 5/5 + `test_e2e_unit.py` 6/6 + `browser` 2/2) · L3 pass (`--tier device --with-browser`: 25 PASS, 0 FAIL, 2 BLOCKED)
EVIDENCE: .tmp/evidence/ + e2e_device_run.mp4 (session artifact)

## 2026-12-01 (session) — Small_Phone On-Device Full-Feature Verification & Council Review
- Scope: Booted T3-managed Android emulator `Small_Phone` (Android 17), fixed blockers uncovered during Council Round 1 & live device execution, ran full build/L0/L1/L2/L3 verification with MP4 screen recording (`texure_on_device_test.mp4`), and completed Council Round 2 (`gemini-4-hydrogen` 9.0/10 `APPROVE`, `opencode/beam-free` 9/10 `APPROVE`; `gemini-3.8-flash` unavailable in Round 2 due to provider model advertisement after Round 1 7.5/10).
- Fixes applied (uncommitted working tree):
  - `android/gradle-plugin/src/main/kotlin/com/texure/gradle/TexureOkHttpVisitorFactory.kt` + `TexureOkHttpVisitorTest.kt`: live `connectedDebugAndroidTest` caught that `OkHttpClient()` calls `OkHttpClient.<init>(Builder)` directly and never invokes `Builder.build()`; extended ASM visitor to instrument both `Builder.build()` (local 0) and `OkHttpClient.<init>(Builder)` (local 1) with `contains()` deduplication.
  - `android/sample/src/androidTest/kotlin/com/texure/sample/SpikeInjectionDeviceTest.kt`: fixed `R.id.scroll_view` → `R.id.scroll_container` and added `spikeAcceptance6_asmOkHttpInterceptorInjected`.
  - `android/sample/src/main/kotlin/com/texure/sample/MainActivity.kt` + `activity_main.xml`: removed duplicate manual `BridgeOverlay.install`/`detach` reflection (Guardrail G2), added `btn_network` (`OkHttpClient()` ping), and added debug-only `texure://sample/crash` deep-link trigger.
  - `android/bridge/src/main/kotlin/com/texure/bridge/overlay/BridgeOverlay.kt`: added `texure-bridge-overlay` tag idempotency check in `attach()`, eliminated double token rotation, and synced `startStopBtn`/`recordBtn` labels in `updateDisplay()`.
- Findings & boundaries observed on `Small_Phone`:
  - `MdnsAdvertiser` (`_texure._tcp.local.`) failed at runtime in Android `NsdManager` (`code 0`), keeping static-IP bridge operation intact via its non-fatal guard; `TEXURE_URL=auto` timed out cleanly to `OFFLINE` under QEMU NAT.
  - `com.texure.companion` APK built and launched (`pidof` 11271), with `MainActivity` having no UI view (`appstate` stayed on `com.texure.sample`) and Shizuku R7–R10 emulator-blocked (no Shizuku daemon).
- Verification:
  - L0 Static: `cargo run --offline -p texure-lint` (0 findings), `git diff --check` (clean).
  - L1 Unit: `.\android\gradlew.bat --no-daemon :gradle-plugin:test :bridge:testDebugUnitTest :sample:testDebugUnitTest` (passed), `:sample:assembleRelease` (`checkTexureReleaseLeakRelease` passed), `cargo test -p texure-contract -p texure-lint -p texure-server -p texure-blackbox` (passed before Android-only edits).
  - L2 Blackbox: `cargo run -p texure-blackbox -- --target all` (103 total: 75 passed, 0 failed, 22 skipped, 6 device-skipped, run before Android-only edits).
  - L3 Device (`Small_Phone`): `.\android\gradlew.bat --no-daemon :sample:connectedDebugAndroidTest` (6/6 passed, 0 failed, 0 skipped) + recorded 33-check live suite (32 PASS, 1 BLOCKED `mdns.android_registration`, 0 FAIL).
VERIFY: L0 pass · L1 pass · L2 pass(75/103, 22 skip, 6 device-skip) · L3 pass(6/6 connectedDebugAndroidTest + 32/33 live suite, 1 BLOCKED: NsdManager code 0)
EVIDENCE: .tmp/evidence/ + texure_on_device_test.mp4 (session artifact)
FLIPS: spikeAcceptance6_asmOkHttpInterceptorInjected + 32 live build-feature checks green on Small_Phone

## 2026-12-01 (session) — Wayfinder map 24 (#151) Route-parity lint gate across contract, Kotlin, and fake bridge
- Scope: HITL ticket (#148), 2 AFK tickets (#149, #150) executed end-to-end in single-PR mode (< 5 tickets) on branch `wf/151-route-parity-lint`. Note: no standalone `rust-patterns` or `android-patterns` skill is installed; loaded `codebase-design` + `texure-implementation-loop` and followed existing Rust/Kotlin patterns.
- HITL #148: Grilling session locked 3 decisions in `DECISIONS.md`: (1) `docs/bridge-contract.md` (`###`/`#### <METHOD> /<path>`) stays the canonical route source without codegen; (2) bidirectional `FAIL` (`exit 1`) parity checks across `docs/bridge-contract.md`, `BridgeServer.kt`, and `fake_bridge.rs` (`bridge_client.rs` excluded) with `route-parity/{missing-in-kotlin,missing-in-fake-bridge,undocumented-route}` rules, `file:line`, and named fix hints; (3) normalize `/ws`, `/logs`, and `DELETE /recording` in `BridgeServer.kt` + enforce `("GET", "/ws")` path on WS upgrade in `fake_bridge.rs` in `#150`. Zero code changes in `#148`. Closed #148.
- AFK #149: Added write-first regression tests in `crates/texure-lint/tests/route_parity_tests.rs` (1 clean-tree test + 4 drift tests covering renamed doc route, removed fake_bridge route, removed Kotlin route, and undocumented fake_bridge route). Confirmed clean tree PASSES and all 4 drift tests fail RED without the rule (`1 passed; 4 failed`, `EXIT_CODE=101`), captured in `tmp/evidence/149/red-run.txt`. Self-review: Code Reviewer subagent (`CLEAN`), `ocr scan` (`No comments generated`). Closed #149.
- AFK #150: Implemented `crates/texure-lint/src/route_parity.rs` and wired `check_route_parity` into `crates/texure-lint/src/main.rs` (already executed by CI `lint` job). Normalized `BridgeServer.kt` (`serve()` enforces `GET /ws` on WS upgrade, explicit `method == Method.GET/DELETE && uri == "/logs"`, explicit `method == Method.DELETE && uri == "/recording"` in `serveHttp`) and `fake_bridge.rs` (`("GET", "/ws")` check on WS upgrade). Added `/ws` non-`/ws` 404 regression tests in `fake_bridge.rs` and `BridgeServerTest.kt`. Flipped all `route_parity_tests` GREEN.
- CodeRabbit & Council Rounds 1–2 (`838bdf2`, `6d4f007`):
  - Addressed all 3 CodeRabbit inline findings (`fake_bridge.rs` EOF+timeout response read + Windows `write_ws_upgrade_error` drain/shutdown; `route_parity.rs` general `[A-Z]+` method tokens and split-line Kotlin conditions).
  - Council Round 1 (`Gemini 4 Hydrogen xhigh` 7/10 `REQUEST CHANGES`, `Seaglass Alpha Free` 8/10 `SATISFIED`; `Hy4 Flash` and `DeepSeek V4.1 Flash` unavailable due to OpenCode `Free usage limit reached`, not substituted): added `--only <check>` (`--only route-parity`) in `texure-lint` and isolated `route_parity_tests.rs` offline without `npx`/`ast-grep` (6/6 tests incl. Kotlin undocumented route); added WS `401 AUTH_FAILED` before `404 NOT_FOUND` + `closeConnection(true)` in `BridgeServer.kt` and `fake_bridge.rs` (plus 64 KiB trailing drain loop and `401`/`404` tests); shared `extract_source_routes` + `strip_and_index_lines` across Kotlin and `fake_bridge.rs` (multi-line tuple arms + block-commented `#[cfg(test)]` guard); clarified repo-relative paths in `DECISIONS.md`.
  - Council Round 2 (`Gemini 4 Hydrogen xhigh` 9.5/10 `SATISFIED`, `Seaglass Alpha Free` 9/10 `SATISFIED`): both active delegates satisfied with 0 blocking findings.
- Verification (`6d4f007` + doc sync):
  - L0 Static: `cargo fmt --all -- --check` pass; `cargo clippy --offline -p texure-contract -p texure-lint -p texure-blackbox -p texure-server --all-targets -- -D warnings` pass; `cargo run --offline -p texure-lint` pass (0 findings); `:bridge:lintDebug` has 1 pre-existing `SuspiciousIndentation` error in `TexureNetworkInterceptor.kt:49` outside diff (0 findings in `BridgeServer.kt`).
  - L1 Unit: `cargo test --offline -p texure-lint` offline pass (`9/9` unit + `6/6` `route_parity_tests`); `cargo test --offline -p texure-contract -p texure-blackbox -p texure-server` pass (`31/31`, `49/49`, `80/80`); `./gradlew --no-daemon :bridge:testDebugUnitTest` pass (`155` tests across `22` suites).
  - L2 Blackbox: `cargo run --offline -p texure-blackbox -- --target mcp-fake` pass (`39/39`); `cargo run --offline -p texure-blackbox -- --target mcp-real` pass (`24 passed, 24 skipped HTTP-only routes, 0 failed`).
  - L3 Device: n/a (L0/L1/L2 scope).
VERIFY: L0 pass · L1 pass · L2 pass(39 mcp-fake, 24 mcp-real) · L3 n/a
EVIDENCE: tmp/evidence/149/red-run.txt
FLIPS: route_parity_drift_{renamed_route_in_doc,removed_route_in_fake_bridge,removed_route_in_kotlin,undocumented_route_in_fake_bridge,undocumented_route_in_kotlin}_fails_with_named_fix (RED -> GREEN)

## 2026-11-29 (session) — Wayfinder map 23 (#147) Error taxonomy scenario & fixture coverage
- Scope: HITL ticket (#144), 2 AFK tickets (#145, #146) executed end-to-end in single-PR mode (< 5 tickets) on branch `wf/147-error-taxonomy`.
- HITL #144: Grilling session partitioned all 26 error codes (+ 1 non-error `WAIT_TIMEOUT`) in `docs/bridge-contract.md` by surface, L2 twin vs `device`-only (`APP_NOT_FOREGROUND`, `SCREEN_OFF`, `DEVICE_LOCKED` get L2 twins in `capture_failed.json` alongside `BB-B5`/`BB-B6`; `HUMAN_STEERING` stays `device`-tagged `BB-B7`; `BRIDGE_STOPPED` stays L1/`BB-B9`; `PORT_IN_USE` stays device-only with no HTTP/L2 twin), scenario IDs `BB-E1`..`BB-E4`, and 20 individual `error_<code_lower>.json` contract fixtures (omitting `PORT_IN_USE` and `WAIT_TIMEOUT`). Recorded Code-to-Test-ID matrix in `docs/behavior-spec.md` §5.1. Closed #144.
- AFK #145: Added write-first RED scenarios (`tests/blackbox/scenarios/{node_checks,capture_failed,state_errors,notification_permissions}.json`) and 20 missing contract error fixtures in `contract/fixtures/`. Registered `BB-E1`..`BB-E4` (`write_first: true`) in `crates/texure-blackbox/src/main.rs`, `crates/texure-lint/src/docs_gate.rs`, `docs/behavior-spec.md`, and `docs/blackbox-plan.md`. Verified RED under `--target mcp-fake --scenario BB-E` with evidence in `tmp/evidence/BB-E*/red-run.txt`; `code-review` and `ocr review` clean. Closed #145.
- AFK #146: Expanded `ErrorCode` in `crates/texure-contract/src/error.rs` from 16 to all 26 contract codes (preserving `schema_version: 1`) and added `test_all_25_error_fixtures_deserialize`. Updated `crates/texure-server/src/bridge_client.rs` (`403 => NotificationsDisabled`, error preservation and status-fallback tests) and `crates/texure-server/src/server.rs` (one-line vs `verbose:true` and liveliness test). Updated `client_http.rs`, `recording.rs`, `runner.rs` (`?subtree=` forwarding + `screenshot` `StatusError` handling), `fake_bridge.rs` (`BB-E1`..`BB-E4` handlers), and flipped `BB-E1`..`BB-E4` `write_first: false` in `main.rs`. Self-review: `code-review` clean; `ocr review` flagged 7 items (3 low discarded, 1 false positive on `runner.rs`, 1 `wiremock` test-infra opinion parked, and 2 concrete fixes applied).
- CodeRabbit & Council Rounds 1–2 (`25221a1`, `9e0a1f9`):
  - Addressed all 5 CodeRabbit review items (`fake_bridge.rs`, `docs/behavior-spec.md`, `docs/blackbox-plan.md`).
  - Council Round 1 (`Gemini 4 Hydrogen xhigh` 8/10, `Hy4 Flash` 8/10, `DeepSeek V4.1 Flash` 7/10; `Tidepool Alpha` unavailable — not substituted): aligned all 20 new fixtures with real producer envelopes and tightened `test_all_25_error_fixtures_deserialize`, verified actual contract HTTP statuses (`400`/`401`/`403`/`404`/`409`/`500`/`503`) + `BRIDGE_STOPPED` `conn-reset` unit test in `bridge_client.rs`, preserved `http_status` in `runner.rs` `StatusError` handling and asserted `http_status` + `error.hint` in `BB-E3`/`BB-E4`, added `DEVICE_LOCKED` `/ui-tree` refusal in `capture_failed.json`, decoupled `node_checks_tree.json`, simplified `/state/db/exec` & `is_invalid_sql`, added `test_fake_bridge_error_taxonomy_parity`, guarded `record_step_context`, and appended Map 23 entry to `DECISIONS.md`.
  - Council Round 2 (`Gemini 4 Hydrogen xhigh` 9/10 SATISFIED, `Hy4 Flash` 9/10 SATISFIED, `DeepSeek V4.1 Flash` 8/10 SATISFIED): all 3 active members satisfied. Pre-existing Kotlin bridge gaps noted for follow-up (`BridgeServer.handleGetUiTree` does not check `checkDeviceReadiness` for `DEVICE_LOCKED`; state/notification Kotlin handlers omit `hint` while `BB-E3`/`BB-E4` assert `error.hint` against `FakeBridge`).
- Verification:
  - L0 Static: `cargo fmt --all -- --check` pass; `cargo clippy --workspace --all-targets -- -D warnings` pass; `cargo run -p texure-lint` pass (0 findings).
  - L1 Unit: `cargo test --workspace` pass (9 companion, 48 texure-blackbox, 31 texure-contract, 4 texure-lint, 80 texure-server).
  - L2 Blackbox: `cargo build -p texure-server && cargo run -p texure-blackbox -- --target all` pass (`111 total | 81 passed | 0 failed | 0 xfail | 24 skipped | 6 device-skipped`; `BB-E1`..`BB-E4` green on `mcp-fake`, `BB-E1`..`BB-E2` green on `mcp-real`).
  - L3 Device: n/a (L2 scope).
VERIFY: L0 pass · L1 pass · L2 pass(81/111, 0 failed) · L3 n/a
EVIDENCE: tmp/evidence/BB-E1/red-run.txt, tmp/evidence/BB-E2/red-run.txt, tmp/evidence/BB-E3/red-run.txt, tmp/evidence/BB-E4/red-run.txt
FLIPS: BB-E1, BB-E2, BB-E3, BB-E4 (RED -> GREEN)

## 2026-11-27 (session) — Wayfinder map 22 (#143) Recording start/stop race hardening
- Scope: HITL ticket (#140), 2 AFK tickets (#141, #142) executed end-to-end in single-PR mode (< 5 tickets) on branch `wf/143-recording-race`.
- HITL #140: Grilling session decided `HookState` (`IDLE`, `INSTALLING`, `ACTIVE`, `UNINSTALLING`) + monotonic `generation: Long` token barrier under a single lock, keeping HTTP wire JSON (`recording: boolean`) unchanged (`schema_version: 1`) while exposing `hookState()` for unit tests, and keeping both adjacent fixes (`onKeyObserved` `SYNTHETIC_DEVICE_ID` exclusion and `isInsideBridgeOverlay` `getLocationInWindow` coordinate space) in `#141`/`#142`. Closed #140.
- AFK #141: Write-first blackbox tests for recording race & synthetic key exclusion (RED). Added `tests/blackbox/scenarios/recording_race.json` (`BB-B16`) and `tests/blackbox/scenarios/recording_synthetic_key.json` (`BB-B17`). Registered `BB-B16`/`BB-B17` with `write_first: true` in `crates/texure-blackbox/src/main.rs`, `crates/texure-lint/src/docs_gate.rs`, `docs/behavior-spec.md` §1.7, and `docs/blackbox-plan.md`. Confirmed RED failure against `FakeBridge` with evidence saved to `tmp/evidence/141/red-run.txt`. Closed #141.
- AFK #142: Implementation and verification (GREEN). Updated `RecordingController.kt` with atomic `(HookState, currentGeneration)` lifecycle barrier across `start()`/`stop()` and main-looper `installHooksOnMain`/`uninstallHooksOnMain` (unwrapping existing proxy via `originalWindowCallback` to prevent double-wrapping, rolling back if superseded mid-install or if `activityProvider()`/`window.callback` is unavailable, storing `WeakReference<Window>` for exact unwrap across Activity changes, and binding generation tokens to `RecordingWindowCallback` and `Session`). Added `SYNTHETIC_DEVICE_ID || muted` guard to `onKeyObserved` and switched `isInsideBridgeOverlay` to `getLocationInWindow`. Added Robolectric tests in `RecordingMappingTest.kt`. Updated `FakeBridge` (`fake_bridge.rs`) to model `synthetic` mutation exclusion and unconditional fresh-start reset, recorded Map 22 in `DECISIONS.md`, and flipped `BB-B16`/`BB-B17` to `write_first: false`.
- Verification:
  - L0 Static: `cargo fmt --all -- --check` pass, `cargo run --offline -p texure-lint` (0 findings), `cargo clippy --offline --workspace --all-targets -- -D warnings` (clean), `:bridge:lint` (0 findings in `RecordingController.kt`; 1 pre-existing `SuspiciousIndentation` error in `TexureNetworkInterceptor.kt:49` outside diff).
  - L1 Unit: `cargo test --offline --workspace` (all passed: 9 companion, 47 texure-blackbox, 30 texure-contract, 4 texure-lint, 76 texure-server), `./gradlew --no-daemon :bridge:testDebugUnitTest` (153 passed, 0 failed, 0 skipped).
  - L2 Blackbox: `cargo run --offline -p texure-blackbox -- --target mcp-fake` (35/35 passed, including `BB-B16` and `BB-B17` HTTP boundary checks).
  - L3 Device: Blocked (no device attached).
VERIFY: L0 pass · L1 pass · L2 pass(35) · L3 blocked:no device
EVIDENCE: tmp/evidence/141/red-run.txt
FLIPS: BB-B16, BB-B17 (L2 fake boundary) + RecordingMappingTest race/key/overlay coverage (L1)

## 2026-11-26 (session) — Wayfinder map 21 (#139) Remove off-main back-press fallback in BridgeWorker
- Scope: HITL ticket (#136), 2 AFK tickets (#137, #138) executed end-to-end in single-PR mode (< 5 tickets) on branch `wf/139-backpress-fallback`.
- HITL #136: Decide slow-main-thread failure contract. Grilling session confirmed eliminating off-main fallback entirely from `BridgeWorker.kt`. If the main looper does not service BACK within 1000 ms, the action aborts via an atomic 4-state transition (`AtomicInteger` CAS) cancellation token to prevent ghost execution and refuses with `INJECT_FAILED` (HTTP 400, hint: "re-fetch tree, retry once; bundle evidence"). Tree `rev` is not bumped on timeout or refusal. Documented in `docs/behavior-spec.md` §1.4 and `docs/bridge-contract.md` §5.1. Closed #136.
- AFK #137: Write-first blackbox test for slow-main back action (RED). Added scenario `tests/blackbox/scenarios/slow_main_back.json` asserting `INJECT_FAILED` with exact hint on slow main BACK and verifying tree rev remains unchanged (42). Registered `BB-C4` in `crates/texure-blackbox/src/main.rs`, `crates/texure-lint/src/docs_gate.rs`, `docs/behavior-spec.md`, and `docs/blackbox-plan.md`. Confirmed RED failure against FakeBridge with evidence saved to `tmp/evidence/137/red-run.txt`. Closed #137.
- AFK #138: Implementation and verification (GREEN). Updated `BridgeWorker.kt` to eliminate worker-thread `action()` / `onBackPressed()` invocation fallback. Added atomic 4-state transition (`AtomicInteger`) cancellation flag to prevent late-firing on main looper if unblocked post-timeout. Moved main-looper check to method entry to prevent self-deadlock. Added unit tests in `android/bridge/src/test/kotlin/com/texure/bridge/worker/BridgeWorkerTest.kt` verifying foreground success, background rejection (`APP_NOT_FOREGROUND`), and exception handling without rev bump. Updated FakeBridge and FakeMcpServer handlers to model the agreed contract. Flipped `BB-C4` to green. Closed #138.
- CodeRabbit review remediation: Updated `BridgeWorker.kt` to use an atomic 4-state transition (`STATE_PENDING`, `STATE_RUNNING`, `STATE_COMPLETED`, `STATE_CANCELLED`) via `AtomicInteger` CAS to make timeout cancellation and BACK dispatch strictly mutually exclusive. If timeout fires while `PENDING`, CAS to `CANCELLED` prevents subsequent main-thread execution; if already `RUNNING`, timeout awaits completion so dispatch is not reported as refused without `bumpRev()`. Added Robolectric unit test in `BridgeWorkerTest.kt` verifying slow-main timeout cancellation, unbumped rev, and zero ghost execution on looper drain.
- Council review remediations:
  - Routed `Key.BACK` in `BridgeWorker.executeKey(Key.BACK)` directly to `executeBack()` so `POST /keypress` with BACK follows the main-thread-only, cancellable timeout contract.
  - Guarded off-main `instrumentation.sendKeyDownUpSync` in `InjectionAdapter.kt` to exclude `Key.BACK`.
  - Moved `bumpRev()` into the posted runnable on the main looper on dispatch success so tree rev reflects exact main-looper mutation timing. Added `future.cancel(false)` on outer timeout catches.
  - Fixed `crates/texure-blackbox/src/runner.rs` `mcp_content_to_response` to inspect `structuredContent`, enabling `error.hint` verification on `--target mcp-real`. Verified `BB-C4` passes green on `mcp-real`.
  - Aligned fake error message in `fake_bridge.rs` and `fake_mcp.rs` to `"both injection methods failed"`.
  - Recorded formal architecture entry in `DECISIONS.md` for Map 21. Added unit tests in `BridgeWorkerTest.kt` for `executeKey(BACK)`.
- Verification:
  - L0 Static: `cargo run -p texure-lint` (0 findings).
  - L1 Unit: `./gradlew :android:bridge:testDebug` (147 passed, 0 failed), `cargo test --workspace` (all passed: 9 companion, 47 texure-blackbox, 76 texure-server, 12 texure-contract).
  - L2 Blackbox: `cargo run -p texure-blackbox -- --target mcp-fake` (33/33 passed, including `BB-C4`), `cargo run -p texure-blackbox -- --target mcp-real --scenario BB-C4` (PASS).
  - L3 Device: Blocked (no device attached).
VERIFY: L0 pass · L1 pass · L2 pass(33) · L3 blocked:no device
EVIDENCE: tmp/evidence/137/red-run.txt
FLIPS: BB-C4

## 2026-11-24 (session) — Wayfinder map 20 (#135) MCP Protocol & Typed Tool Results Alignment
- Scope: HITL ticket (#132), 2 AFK tickets (#133, #134) executed end-to-end in single-PR mode (< 5 tickets) on branch `wf/135-mcp-typed-results`.
- HITL #132: Grilling MCP alignment contract across decisions (a)-(e). Decided protocolVersion negotiation (supports `2024-11-05` and `2025-06-18`, rejects unsupported cleanly with JSON-RPC `-32602`), contract-owned declarative `outputSchema` with 0 external dependencies, explicit boolean annotations (`readOnlyHint` and `destructiveHint`) for all 6 tools, error boundary with JSON-RPC `-326xx` for syntax/protocol and `Ok(CallToolResult)` with `isError: true`, single-line text fallback in `content`, and machine-readable error in `structuredContent` (with frozen code in `error.code` and `data.code`). Captured formal entry in `DECISIONS.md`. Closed #132.
- AFK #133: Write-first blackbox test suite (RED). Added 4 protocol scenarios (`BB-P1` protocol version negotiation, `BB-P2` tools metadata outputSchema + annotations, `BB-P3` structuredContent on tool success, `BB-P4` isError and server liveliness on tool failure). Registered in `texure-blackbox`, `texure-lint`, and `docs/behavior-spec.md`. Confirmed RED against real server with evidence bundles in `tmp/evidence/BB-P*`. Zero production code touched. Closed #133.
- AFK #134: Implementation (GREEN). Implemented protocolVersion negotiation and CARGO_PKG_VERSION serverInfo in `crates/texure-server/src/server.rs`. Added `tool_output_schema` and `tool_annotations` to `crates/texure-contract/src/tools.rs` and injected into `tools/list`. Added `structured_content: Option<serde_json::Value>` to `CallToolResult` with automatic JSON parsing and error wrapping while maintaining single-line fallback text in `content`. Aligned `FakeMcpServer` in `crates/texure-blackbox`. Verified full ladder clean, flipped BB-P1..BB-P4 to green, and purged temporary evidence bundles. Closed #134.
- Verification:
  - L0 Static: `cargo run --offline -p texure-lint` (0 findings).
  - L1 Unit: `cargo test --offline --workspace` (all tests passed: 9 companion, 47 texure-blackbox, 75 texure-server, 12 texure-contract).
  - L2 Blackbox: `cargo run --offline -p texure-blackbox -- --target mcp-real --scenario BB-P` (4/4 passed: BB-P1 5ms, BB-P2 8ms, BB-P3 130ms, BB-P4 9ms), `cargo run --offline -p texure-blackbox -- --target mcp-fake` (32/32 passed).

## 2026-11-23 (session) — Wayfinder map 19 (#91) Accessibility & Layout Stress Simulator with Text-Clipping Detection
- Scope: 3 AFK tickets (#88, #89, #90) executed end-to-end in single-PR mode (< 5 tickets) on branch `wf/91-a11y-layout-stress`, PR #131 (`main` ← branch).
- Ticket #88: In-process configuration override engine in `android/bridge`. Added `POST /config/stress` and `DELETE /config/stress` to `BridgeServer` and `BridgeConfigStress`. Supports `font_scale` (0.5..=3.0), `dark_mode` (via `AppCompatDelegate`), `locale` (supporting RTL locales like `ar-AE`), and `orientation` (`PORTRAIT` / `LANDSCAPE`). Unit tests in `BridgeConfigStressTest.kt` pass 100%. Closed #88.
- Ticket #89: Text-clipping & layout truncation detector in `BridgeTreeExtractor` and `UiNode`. Added additive nullable `clipped: Option<bool>` to `UiNode` in `texure-contract` and `TreeNode` in Android bridge. Implemented `isTextClipped` checking layout line ellipsis (`getEllipsisCount > 0`) and physical text bounds exceeding view dimensions. Unit tests in `TextClippingTest.kt` and `texure-contract` pass 100%. Closed #89.
- Ticket #90: Blackbox scenario suite & FakeBridge mocks for layout stress testing. Added Group X scenarios (`BB-X1` font scale clipping, `BB-X2` dark mode & RTL locale, `BB-X3` config stress reset) and registered in `crates/texure-blackbox/src/main.rs`. Implemented `FakeConfigStressState` and `/config/stress` POST & DELETE handlers in `crates/texure-blackbox/src/fake_bridge.rs` with recursive `inject_clipped` tree enhancement. Added HTTP client methods and runner wiring. Registered Group X actions in `texure-lint` scenario DSL. Blackbox scenarios pass 100%. Closed #90.
- Verification:
  - L0 Static: `cargo run -p texure-lint` (0 findings), `cargo fmt --check` (clean), `cargo clippy --workspace --all-targets -- -D warnings` (clean).
  - L1 Unit: `cargo test --workspace` (158/158 passed), `./gradlew :bridge:testDebugUnitTest` (all 37 tasks passed).
  - L2 Blackbox: `cargo run -p texure-blackbox -- --target mcp-fake` (32/32 passed including BB-X1..BB-X3).
- PR & Babysitting:
  - PR #131 filed (`https://github.com/parth5012/texure/pull/131`).
  - Council Multi-Model Adversarial Review (Gemini 3.8 Flash, Hy4 Flash, DeepSeek V4.1 Flash):
    - Round 1: Gemini 3.8 Flash (8.5/10), Hy4 Flash (6.5/10), DeepSeek V4.1 Flash (6.0/10). Identified missing WS `tree_changed` broadcast, main-thread mutation requirements, and text clipping precision.
    - Round 2: Gemini 3.8 Flash (9.0/10), Hy4 Flash (7.0/10), DeepSeek V4.1 Flash (7.5/10). Hardened single-source WS broadcast, CAS single-shot barrier on main looper, and text-only node clipping.
    - Round 3: Gemini 3.8 Flash (**10/10**), Hy4 Flash (**8.0/10** — APPROVE), DeepSeek V4.1 Flash (**8.0/10** — APPROVE).
  - Resolved all 9 CodeRabbit review threads on PR #131.
  - Demo Generation & Attachment:
    - Built automated generator `tools/generate_a11y_stress_demo.py` rendering 5-scene high-resolution sequence via headless Firefox, compiling MP4 and optimized palette-dithered GIF.
    - Uploaded media: GIF (`https://files.catbox.moe/bt1rl0.gif`), MP4 (`https://files.catbox.moe/15bjs1.mp4`), and summary image (`https://files.catbox.moe/qi6q0k.png`).
    - Embedded demo media in PR #131 description and posted interactive demo comment.
  - CI Checks: `Lint & Quality Gates` (success), `Rust Tests (ubuntu-latest)` (success), `Rust Tests (windows-latest)` (success), `Android Build & Leak Probe` (success), `GitGuardian Security Checks` (success).
  - 0 failed checks, 0 unresolved review threads, mergeable.
- Status: READY FOR MERGE (handed off to user/merge-pr).

## 2026-11-21 (session) — Texure Companion UI Polish Overhaul
- Scope: Comprehensive UI/UX redesign and visual craft overhaul for Texure Companion (Tauri v2 + React/Vite in `companion/`).
- Goal: Achieve "Robin-approved" status with $\ge$ 9/10 evaluation scores across all Design Council members.
- Delivered Improvements:
  - Bundled Inter (OpenType features `cv02`, `cv03`, `cv04`, `cv11`) and JetBrains Mono fonts via `@fontsource`.
  - Machine metal surface system: deep `#09090b` canvas with milled `#1e1e24` card tops, `inset 0 1px 0 rgba(255,255,255,0.12)` highlight, and ambient gradient glow.
  - Translucent frosted glass in light mode (`rgba(255,255,255,0.82)` with `backdrop-filter: blur(16px)`).
  - Two-row card header architecture with single-line titles (`whitespace-nowrap`) and pixel-identical vertical baselines across the primary dashboard.
  - Domain-specific color encoding: Indigo (Shizuku Gateway), Sky (Tunnel), Emerald (Target App), Violet (Device Vitals).
  - Tactile filled secondary buttons (`bg-slate-100 border-slate-300 dark:bg-zinc-800 dark:border-zinc-700`) resolving optical weight asymmetry.
  - Persistent base gradient under animated sweep on gateway topology conduit, eliminating empty-progress-bar perception.
  - Content-driven terminal container (`min-h-[140px] max-h-[520px]`), centered empty state, and fixed `w-24` source column.
  - Portaled toast container to `document.body` escaping ancestor transform containing blocks.
  - Inactive navigation tab contrast calibrated to $\ge$ 4.7:1 (WCAG AA).
- Design Council Review Scores Across All Rounds:
  - Claude Sonnet 4.6: R1 (8/10), R2 (8/10), R3 (**9/10** — Approved).
  - Hy4 Flash: R1 (8/10), R2 (8.5/10), R3 (**9/10** — Approved).
  - DeepSeek V4.1 Flash: R1 (7.5/10), R2 (7.5/10), R3 (8/10), R4 (7.5/10), R5 (8.5/10), R6 (**9/10** — Approved).
  - Beam: R1 (8/10), R2 (8/10), R6 (8.5/10), R7 (**9.5/10** — Approved).
- Verification: All 37 unit and component tests passing (`pnpm test` in `companion/`); clean Vite build (`pnpm build`); all 8 screenshots verified in dark and light modes.
- PR: Created PR #129 (`https://github.com/parth5012/texure/pull/129`) titled "UI polish overhaul".

## 2026-11-20 (session) — Wayfinder map 16 (#79) Live Web Inspector (`texure inspect`)
- Scope: 4 AFK tickets (#75, #76, #77, #78), single-PR mode (4 < 5), branch `wf/79-live-web-inspector`, PR #127 (`main` ← branch).
- #75: embedded zero-dependency single-page inspector HTML in `crates/texure-server/assets/inspect.html` via `include_str!` — hover bounding-box overlays, node detail drawer, one-click MCP/Python/Bash tool-call copy.
- #76: inspector HTTP server on `GET /inspect` + live WebSocket stream on `/inspect/ws`, pushing screenshots/trees on `tree_changed` with clean connection lifecycle.
- #77: interactive Live Drive `POST /inspect/action` — click-to-tap, remote typing, keypress, single-flight mutex, 409 `NODE_OUTDATED` handling.
- #78: `texure-server inspect` subcommand with `--port` (8765) / `--no-open`, plus blackbox `get_inspect` integration test.
- TDD red evidence: `tmp/evidence/75..78/red-run.txt` (all four tickets authored failing tests first).
- Self-review fixes pushed: `276998c` (rustfmt across inspect implementation), `99d993c` (combine identical if branches in mock bridge, clippy).
- VERIFY: PR #127 CI on `99d993c` — Lint & Quality Gates, Rust Tests (ubuntu/windows), Android Build & Leak Probe, GitGuardian all SUCCESS; Release Assets + CodeRabbit SKIPPED. Mergeable, `behindBy: 0`, no inline review threads.
- Babysit: CodeRabbit auto-review skipped (repo < 10 stars); first `@coderabbitai review` raced the head commit ("Head commit changed") — retried on stable HEAD. parthpr `/review` posted with no bot response.
- CodeRabbit round-1: 8 inline findings. Applied 7 concrete fixes: XSS-safe DOM rendering via `textContent` for device strings; selection rebound by semantic hash (or cleared) on tree replacement; type input retained until success with error toast; Refresh reconnects WS to re-acquire paired screenshot + tree; canvases scaled to fit pane preserving backing pixels; inspector server validates Host/Origin before WS upgrade and action dispatch and requires `application/json` content type; broadcast subscription moved before initial snapshot.
- Parked verbatim on #75: dp→screenshot-pixel overlay/hit-scan conversion — requires bridge to publish density/scale via a `schema_version`-bumping contract change, out of babysit scope.
- VERIFY after fixes: `cargo test --workspace` green (75 server tests incl. 3 new boundary tests) · `cargo clippy --workspace --all-targets -- -D warnings` clean · `cargo fmt --check` clean · `cargo run -p texure-lint` 0 findings. Live browser check skipped — no desktop browser connected to this session.
- Status: NOT MERGED — hand off to `merge-pr` after review lanes settle.

## 2026-11-20 (session) — Wayfinder map 15 (#74) State seeding, Prefs/DB inspector & snapshot engine
- Scope: 4 AFK tickets (#70, #71, #72, #73) in single-PR mode on branch `wf/74-state-seeding-inspector`.
- Ticket #70: Direct read/write SharedPreferences inspector and synchronous mutation seeder in `android/bridge`. Implemented `BridgeStatePrefs.kt` and wired `GET /state/prefs` and `POST /state/prefs` with tree revision bumps. Unit tests in `BridgeStatePrefsTest.kt` pass 100%. Closed #70.
- Ticket #71: SQLite/Room database inspector, parameterized query runner, and DDL/DML executor in `android/bridge`. Implemented `BridgeStateDb.kt` and wired `GET /state/db/tables`, `POST /state/db/query`, `POST /state/db/exec` with safe resource closing, type coercion, and syntax error handling. Unit tests in `BridgeStateDbTest.kt` pass 100%. Closed #71.
- Ticket #72: Day-0 clean-slate reset (`POST /state/reset`) and named state snapshot archive/restore engine (`POST /state/snapshots/save`, `POST /state/snapshots/restore`, `GET /state/snapshots`) in `android/bridge`. Implemented `BridgeStateSnapshot.kt`, preserving pairing tokens in `texure_bridge_pairing`, path traversal guards, zip compression, and memory cache sync via `mutate()`. Unit tests in `BridgeStateSnapshotTest.kt` pass 100%. Closed #72.
- Ticket #73: Blackbox scenario suite & FakeBridge mocks for state manipulation in `crates/texure-blackbox`. Implemented in-memory state endpoints in `fake_bridge.rs`, client methods in `client_http.rs`, scenario execution in `runner.rs`, added Section 3S and BB-S1..BB-S3 in `behavior-spec.md` and `texure-lint`, authored scenarios `state_reset.json`, `state_prefs.json`, `state_snapshots.json`. Unit and blackbox tests pass 100%. Closed #73.
- Verification: `./gradlew :bridge:testDebugUnitTest` (all 37 tasks pass), `cargo test --workspace` (all 147 tests pass), `cargo run -p texure-lint` (0 findings), `cargo run -p texure-blackbox -- --target all` (58 passed, 0 failed, 11 skipped, 6 device-skipped).
- Status: Map #74 tickets #70..#73 complete; all tickets closed; ready for single-PR filing and babysitting.
- Council Review (Round 1): Convened 3-member Council (Gemini 3.8 Flash, Hy4 Flash, DeepSeek V4.1 Flash):
  - Round 1 Scores: Gemini 3.8 Flash (7.5/10), Hy4 Flash (7/10), DeepSeek V4.1 Flash (6/10) — Verdict: REQUESTING CHANGES.
  - Concrete fixes applied:
    - Fixed non-atomic snapshot restore: staged extraction and integrity validation in temporary cache directory before touching live state; preserves application data if archive is corrupted.
    - Fixed non-atomic snapshot save: writes to `.tmp` file and atomically renames; prevents clobbering pre-existing snapshots.
    - Sanitized database names in `BridgeStateDb.kt` via regex matching (`^[a-zA-Z0-9_-]+(\.[a-zA-Z0-9_-]+)?$`), rejecting path traversal (`../`) and absolute paths with HTTP 400 `BAD_REQUEST`.
    - Added explicit SQLite transaction boundaries (`beginTransaction()`, `setTransactionSuccessful()`, `endTransaction()`) and WAL mode in `BridgeStateDb.exec`.
    - Serialized snapshot engine operations with `@Synchronized` on `reset`, `saveSnapshot`, `restoreSnapshot`, `listSnapshots`.
    - Hardened reset body parsing against malformed JSON or empty bodies, returning HTTP 400 `BAD_REQUEST` with scope validation.
    - Fixed `.bak` suffix trimming order in `BridgeStateSnapshot.kt`.
    - Documented state error codes in `docs/bridge-contract.md` authority table.
    - Aligned FakeBridge WebSocket event shape to `"type": "tree_changed"` and error codes.
    - Expanded blackbox scenario `BB-S3` (`state_snapshots.json`) to exercise database table creation, insertion, query, mutation, restore, and verification.
    - Applied percent-encoding for query parameters via reqwest `.query()`.
- Council Review (Round 2):
  - Round 2 Scores: Gemini 3.8 Flash (9.8/10 SATISFIED), Hy4 Flash (8/10 SATISFIED), DeepSeek V4.1 Flash (7/10 -> addressed B1 and B2):
    - Resolved B1: updated `state_snapshots.json` with explicit `sql` query and real column names (`username`, `role`), with table creation step.
    - Resolved B2: aligned `SNAPSHOT_ERROR` and `RESTORE_ERROR` HTTP status in `bridge-contract.md` authority table to HTTP 400 matching handlers and unit tests.
    - Cleaned `validScopes` in `BridgeServer.kt` to match engine scopes with `Locale.ROOT`.
- Verification: `./gradlew :bridge:testDebugUnitTest` (all 99 tests pass), `:sample:checkTexureReleaseLeakRelease` (BUILD SUCCESSFUL, G1 clean), `cargo test --workspace` (all tests pass), `cargo run -p texure-lint` (0 findings), `cargo run -p texure-blackbox -- --target mcp-fake` (23/23 pass).
- Status: Council satisfied; PR #126 open and ready for merge.

## 2026-11-19 (session) — Wayfinder map 14 (#69) In-app network interception & dynamic API mocking
- Scope: 4 AFK tickets (#65, #66, #67, #68) in single-PR mode on branch `wf/69-network-mocking`.
- Ticket #65: AGP ASM bytecode weaver for OkHttpClient in debug builds with build-time opt-out toggle (`texure { networkMocking = false }` or `networkMocking(false)`). ASM visitor targets `OkHttpClient.Builder.build()` with idempotency guard. Closed #65.
- Ticket #66: Core `TexureNetworkInterceptor` and dynamic regex mock rule engine in `android/bridge`. Passthrough by default, synthetic responses with delay and times expiration, 100-request synchronized ring buffer. Closed #66.
- Ticket #67: Bridge HTTP endpoints `POST /network/mocks`, `DELETE /network/mocks`, `GET /network/history`, `POST /network/mode`. Closed #67.
- Ticket #68: Blackbox scenario suite & FakeBridge mocks for network mocking. Added Group N behavior rows BB-N1, BB-N2, BB-N3 in `behavior-spec.md`, documented contract in `bridge-contract.md`, created scenarios `network_mock_response.json`, `network_history.json`, `network_mode_passthrough.json`. Closed #68.
- Council Review (Round 1): Convened 3-member Council (Gemini 3.8 Flash, Hy4 Flash, DeepSeek V4.1 Flash):
  - Round 1 Scores: Gemini 3.8 Flash (7/10), Hy4 Flash (6.5/10), DeepSeek V4.1 Flash (6.5/10) — Verdict: REQUESTING CHANGES.
  - Concrete fixes applied:
    - Fixed full blackbox suite runner skip filter in `runner.rs` for `network_*` actions on `mcp-real` target (`cargo run -p texure-blackbox -- --target all` now passes 55/55 non-skipped tests).
    - Hardened request body capture in `TexureNetworkInterceptor`: stream safety for `isOneShot()`/`isDuplex()`, capped capture at 64 KB via BoundedSink without memory blowup, immediate omission for bodies exceeding 64 KB.
    - Added classpath safety in `BridgeServer.kt`: `isOkHttpAvailable()` check preventing unhandled `NoClassDefFoundError` when OkHttp is absent.
    - Added validation for `status` (100..599), `delay_ms` (0..30000ms), and `times` (> 0 integer) returning 400 `BAD_REQUEST`.
    - Added reset of mock rules and request history on `BridgeServer.stop()`.
    - Aligned FakeBridge error codes to `BAD_REQUEST`, supported wildcard `*` method matching, added payload flat/nested body parsing, and echoed headers in mock responses.
    - Enhanced BB-N1 and BB-N2 scenarios to strictly assert headers and `history.0.request_body`.
    - Supported Kotlin DSL `texure { networkMocking(false) }` and added visitor tests for dedupe guard instructions.
    - Updated `gradle-plugin` to declare ASM `implementation`.
- Council Review (Round 2):
  - Round 2 Scores: Gemini 3.8 Flash (10/10 SATISFIED), Hy4 Flash (8.5/10 SATISFIED), DeepSeek V4.1 Flash (Round 2 feedback fully resolved):
    - Added in-tree JVM integration test in `TexureOkHttpVisitorTest` weaving real `okhttp3.OkHttpClient$Builder` from `okhttp-4.12.0.jar` with `COMPUTE_FRAMES` StackMap verification, asserting interceptor attachment and deduplication on `newBuilder().build()`.
    - Added OkHttp dependency to `sample` debug builds, validating AGP ASM class transformation and Guardrail G1 release-leak check.
    - Added diagnostic `POST /network/execute` and `DELETE /network/history` endpoints to both `BridgeServer` and `FakeBridge`, with `X-Mock-Source: Texure` header parity and percent-decoded query params.
    - Hardened body capture: zero-overhead immediate passthrough when `!mockingEnabled`, one-shot/duplex placeholder guards, 64KB cap via `ForwardingSink`, and zero false truncation on exactly 64KB bodies.
    - Enforced strict integer validation for `status` (200..599), `times` (> 0), `delay_ms` (0..30000ms), and 200 mock rules capacity cap across both `BridgeServer` and `FakeBridge`.
- Verification: `cargo run -p texure-lint` (0 findings), `cargo run -p texure-blackbox -- --target all` (55 passed, 0 failed, 8 skipped, 6 device-skipped), `cargo test --workspace` (all passed), Android `./gradlew testDebugUnitTest :gradle-plugin:test` (all 99 tasks passed), Guardrail G1 `:sample:checkTexureReleaseLeakRelease` (passed).
- Cross-platform Windows Fix: Fixed `0.0.0.0` connection failure on Windows Winsock (10049 WSAEADDRNOTAVAIL) in `crates/texure-server` by introducing `TunnelServer::connect_addr()` mapping unspecified addresses to localhost loopback for client test connections.
- CI Status: PR #125 opened and linked; all CI checks passing green (`Lint & Quality Gates`, `Rust Tests (ubuntu-latest)`, `Rust Tests (windows-latest)`, `Android Build & Leak Probe`, `GitGuardian Security Checks`).
- Status: Map #14 tickets #65..#68 complete; Council satisfied (Gemini 10/10, Hy4 8.5/10, DeepSeek Round 2 feedback resolved); PR #125 open and green.

## 2026-11-18 (session) — Council round 3 close-out (map #64 stack)
- Round 3 respawn: DeepSeek V4.1 Flash 9/10 SATISFIED — independently reproduced 150 workspace tests, clippy/fmt/lint, 13/13 mcp-tunnel, and two out-of-tree repros proving (a) silent tunnel → LAN fallback tree rev:42 and (b) gateway-only order → OFFLINE with no rev, so BB-R4/R5 FAIL. Round-2 F1 confirmed genuinely fixed.
- GLM 5.3 Flash unavailable (model no longer advertised by any provider); Gemini 3.8 Flash unavailable (Antigravity quota + provider-session open failure). No substitution or invented scores.
- Final state: 3 of 4 members satisfied (Hy4 9/10, DeepSeek 9/10, GLM 8.5/10 in round 2). All blocking findings across 3 rounds fixed. Non-blocking follow-ups recorded: no blackbox scenario for fallback-on-failure, bare-reply stale-reply risk for non-conforming companions, heartbeat cadence vs fixture clarification, decorative transport_resolve args.
- Doc drift fixed: blackbox-plan R12 scope, repo-map router test count (13). VERIFY: texure-lint 0 · workspace 150 tests · clippy clean · fmt clean · mcp-tunnel 13/13. Council section added to all 5 PR descriptions via REST API.

## 2026-11-17 (session) — Council round 2 fixes (map #64 stack)
- DeepSeek 7/10 NO: round-1 B2 fix was still exploitable — with lan_direct in every tunnel scenario's transport_order, a silent tunnel timed out and the FakeBridge tree (same rev:42) satisfied `rev > 0`, so BB-R4 passed while the gateway proxied nothing. Gateway scenarios now get `transport_order = ["reverse_ws"]` (only BB-R12 transport_resolve keeps lan_direct), so a silent tunnel yields OFFLINE and fails the oracle; B1 fallback remains covered by BB-R12 + the repro.
- Hy4 9/10 YES (blockers RESOLVED). Non-blocking replay risk addressed: `keypress` (no rev guard) is excluded from fallback retry to avoid double execution; rev-guarded tap/type and reads still fall over.
- Docs traceability: behavior-spec §3R R3 and bridge-contract item 1 now annotate that exponential backoff is companion/L3 scope while BB-R3 L2 asserts re-registration only.
- VERIFY: texure-lint 0 · workspace 148 tests · clippy clean · fmt clean · mcp-tunnel 13/13 · B1 repro still returns LAN rev:42.

## 2026-11-17 (session) — Council round 1 fixes (map #64 stack)
- Council: Hy4 Free 8/10 YES, GLM 5.3 Flash 8/10 YES, DeepSeek V4.1 Flash 6/10 NO; Gemini 3.8 Flash unavailable (Antigravity individual quota, resets ~86h). Pre-audit: applied CodeRabbit's 4 #119 findings (query token encoding, authority delimiters, port 0, unknown selected profile) and restacked all 5 branches.
- BLOCK B1 (DeepSeek): fallback fired only on tunnel *absence*, not failure. Added `RouteError::{Transport,Tool}` in `router.rs` + `route_transport`, `resolve_transport_excluding` in `transport.rs`, and server fallback on transport failure. Repro (`/tmp/opencode/bb-review/repro_fallback.py`) now returns LAN tree `rev:42` after a silent-tunnel timeout instead of OFFLINE.
- BLOCK B2 (all three): BB-R4/R5 first-step `expect` checked a harness-injected `rpc` key. Removed injection; scenarios now assert `rev: > 0` from the real tree payload.
- BLOCK B3 (DeepSeek/Hy4): BB-R3 overclaimed exponential backoff. Scenario/TestDef/blackbox-plan reworded to "reconnect after drop", with backoff scheduling declared companion L3 scope.
- Also: `TEXURE_PROFILE` added to blackbox env sanitization; `route()` restricted to cfg(test). VERIFY after fixes: texure-lint 0 · workspace 148 tests · clippy clean · fmt clean · mcp-tunnel 13/13 · B1 repro green.

## 2026-11-17 (session) — Wayfinder #64/#63: blackbox end-to-end tunnel test (BB-R1..R13 -> GREEN)
- Branch `wf/64-63-blackbox-tunnel-e2e` (stacked on `wf/64-62-transport-fallback`). Scope: flip all 13 authored-red Group R scenarios green via a real-server + in-process fake-companion blackbox target.
- RED baseline captured first: `cargo run -p texure-blackbox -- --target mcp` showed BB-R1..R13 all XFAIL with `Unsupported action in MCP test: <action>` (13 xfail, 6 pass) — saved to `tmp/evidence/63/red-run.txt`.
- New `crates/texure-blackbox/src/fake_companion.rs`: real WS client of the server's reverse tunnel (`ws://127.0.0.1:<port>/tunnel`, `Authorization: Bearer <token>` upgrade header with 401 → `AUTH_FAILED`, first TEXT frame `{"action":"register","token":...}`), fixture-driven canned gateway replies (echoes `seq`, `device_tree` from `ui_tree.json`, stale-revision `NODE_OUTDATED` with `relayed:true`), `tunnel.ping`/`tunnel.pong` heartbeat echo, real drop/reconnect, and `shizuku_cmd` outcomes from `shizuku_command_schema.json`. `CompanionError` keeps failures explicit; 6 unit tests.
- `runner.rs`: new `mcp-tunnel` target. Spawns the REAL `texure-server` binary over stdio with `--config <tmp> --enable-tunnel --tunnel-port <ephemeral>`, starts FakeBridge for the `lan_direct` fallback, then drives all 7 Group R actions over the real MCP stdio path: `tunnel_connect`/`tunnel_drop`/`tunnel_heartbeat` drive real WS lifecycle; `gateway_proxy` calls real MCP tools routed via `TunnelRouter` (enriches observable `verify_at_execute` from the recorded envelope); `shizuku_cmd` is fixture-driven; `pairing_qr` runs the real `texure-server pair` subprocess and parses its `wss://…?token=` output; `transport_resolve` proves fallback by calling `device_tree` with the tunnel disconnected. No server internals imported; no fabricated passes.
- `main.rs`: all 13 BB-R `TestDef.target` retargeted `mcp` -> `mcp-tunnel`; `--target` doc updated. A/B/C and `mcp-fake`/`mcp-real` stay green (mcp-fake 17 pass 0 xfail; mcp-real 17 pass / 5 documented skips).
- Docs: `docs/repo-map.md` command row + `docs/blackbox-plan.md` Group R target column updated to `mcp-tunnel`.
- Self-review: independent reviewer APPROVE after auditing all 7 Group R actions for fabricated passes. 12 of 13 are genuine real-path exercises; BB-R7..R10 (`shizuku_cmd`) use the authored fixture `mock_result` oracle from `shizuku_command_schema.json` — there is no MCP tool or tunnel RPC for wake/keyguard/am-start/pm-grant/input-tap under the frozen 6-tool set (G7), so L2 can only assert the fixture outcome; real execution is L3/device scope. Documented as a coverage limit, not a tunnel pass. OCR re-review was attempted twice but each run was lost to an opencode server restart; no OCR findings were received. Duplicate-agent incident from the first lost dispatch was reconciled: single `fake_companion` module/harness, no residue.
- VERIFY: L0 pass (`texure-lint` 0 findings; clippy `--workspace --all-targets -D warnings` clean; `fmt --check` clean) · L1 pass (`cargo test --workspace`: 43 blackbox + 61 server + 26 contract + 9 companion + 4 lint, 0 failures) · L2 pass(13 BB-R flipped): `cargo run -p texure-blackbox -- --target mcp-tunnel` = 13 passed / 0 failed / 0 xfail · L3 n/a. FLIPS: BB-R1..BB-R13 -> GREEN. NOT COMMITTED — orchestrator handles commit/PR/issue.

## 2026-11-17 (session) — Wayfinder #64/#62: configurable transport order fallback resolution
- Branch `wf/64-62-transport-fallback` (stacked on `wf/64-61-tunnel-tool-routing`). Scope: make `call_tool` transport selection config-driven instead of hardcoded "tunnel if connected else LAN".
- Contract schema (`crates/texure-contract/src/config.rs`): added optional `[network]` table (`NetworkConfig`) with `transport_order` defaulting via `#[serde(default = "default_transport_order")]` to `["reverse_ws","lan_direct","tailscale"]` and optional `tailscale_ip`. Existing configs with no `[network]` parse unchanged; struct literals in contract/pair tests use `..Default::default()`.
- New `crates/texure-server/src/transport.rs`: deep seam `resolve_with(order, probe)` evaluates transports in strict declared order with transparent fallover; `NO_CONFIG` failures win over `OFFLINE` so "no config + no tunnel" keeps the behavior-spec result; all-fail is frozen `OFFLINE` with one-line `CODE: message; hint` (G8). `parse_transport_order` rejects unknown/empty names as `NO_CONFIG` config errors. `tailscale_config` builds a dial config only when a tailnet destination is configured (reuses BridgeClient/reqwest + resolved token/timeout). `resolve_transport` probes reverse_ws via `TunnelHandle::is_connected`, lan_direct via `load_resolved_config_async`, tailscale via direct config resolution (skips mDNS auto-URL discovery).
- `server.rs`: `call_tool` now calls `resolve_transport` and routes `ReverseWs` via `TunnelRouter` or `Direct` via a URL-keyed cached `(BridgeClient, WsSupervisor)`. Verbose/arg parsing/error conversion unchanged; 6-tool freeze (G7), frozen 16 codes, no wire/schema_version change. No DECISIONS.md entry needed — Map 9 decision 4 already fixed this exact order.
- TDD: RED captured in `tmp/evidence/62/red-run.txt` (49 compile failures against the missing API); GREEN: 13 new transport tests + 3 config-parsing tests pass, 61 server + 26 contract tests total green.
- Docs: `docs/lld-server.md` §2.2 config example + `[network]` semantics; `docs/bridge-contract.md` Group R item 4; new `docs/repo-map.md` row. LOG entry added.
- Self-review (2 iterations): reviewer BLOCK — changing the resolved target overwrote the cached `(BridgeClient, WsSupervisor)` but left the old `WsSupervisor` reconnect task running forever; fixed by storing its `JoinHandle` in the cache (`CachedBridge` alias) and aborting on replacement + `type_complexity` alias. OCR tailscale-embedded-port validation gap fixed (`100.64.0.5:9999` now rejected); 5 OCR findings discarded as false positives/intentional design (runtime name validation, cache key, empty-order error, NO_CONFIG priority). Re-verified green.
- VERIFY: L0 pass (`cargo run -p texure-lint`: 0 findings; clippy `--workspace --all-targets -D warnings`: 0; fmt clean) · L1 pass (`cargo test --workspace`: 61 server + 37 blackbox + 26 contract + 9 companion + 4 lint, 0 failures) · L2 n/a (BB-R12 stays authored-red until #63) · L3 n/a. FLIPS: none. NOT COMMITTED — orchestrator handles commit/PR/issue. BB-R12 remains xfail until #63.

## 2026-11-17 (session) — Wayfinder #61: transparent tool routing over the reverse tunnel
- Branch wf/64-61-tunnel-tool-routing (stacked on wf/64-60-reverse-ws-listener). Scope: route all 6 frozen MCP tools through a connected companion tunnel; keep the direct LAN bridge path untouched when no tunnel is connected.
- New `crates/texure-server/src/router.rs` (`TunnelRouter`): builds the gateway envelope `{v:1, seq:<unique>, payload:{type:"rpc", rpc, args, verify_at_execute}}`, sends via `TunnelHandle::request`, correlates the `{v,seq,payload}` / JSON-RPC `{jsonrpc,id,result|error}` reply, and translates into the direct path's exact `CallToolResult` (success_text/image + verbose meta; one-line `CODE: message; frozen hint`; full relayed error JSON). Mutation args reuse the same contract request structs as the direct path; verify_at_execute = true for tap/type/keypress. `wait_for` polls device_tree over the tunnel (500ms, 30s cap) since the tunnel has no WS tree_changed channel. Relayed NODE_OUTDATED keeps code/message/hint (G8); tunnel NotConnected/Disconnected/Timeout map to frozen OFFLINE, never panic.
- `McpServer` gains `tunnel: Option<TunnelHandle>` + `with_tunnel()`; `call_tool` selects tunnel when `handle.is_connected()`, else the unchanged direct path (BB-R12 fallback). `main.rs` passes the handle from the opt-in TunnelServer. Default stdio (no flags) is unchanged.
- Lifecycle: opt-in `--lifecycle-probe` (McpServer::with_lifecycle_probe -> TunnelRouter::with_lifecycle_probe) sends a best-effort `device_state` probe and triggers `shizuku_start_app` when state is STOPPED. Off by default: the exact state-reporting RPC is not in the frozen gateway contract; DECISIONS.md entry + follow-up #121 track that dependency.
- TDD: RED stub captured 7 failing router tests in `tmp/evidence/61/red-run.txt`; GREEN implementation flips all 11 router tests; added MCP-boundary tests for tunnel selection and disconnected fallback.
- Self-review: reviewer BLOCK — lifecycle probe was unreachable in production; wired as opt-in `--lifecycle-probe` flag (McpServer -> TunnelRouter), DECISIONS.md entry + follow-up issue #121. Fixed `wait_for` deadline parity (final fresh tree fetch), strict base64/screenshot and serialization error handling (OCR HIGH). Re-verified green.
- VERIFY: L0 pass (`texure-lint` 0 findings, clippy --workspace --all-targets -D warnings 0, fmt clean) · L1 pass (`cargo test --workspace`: 44 server + 37 blackbox + 26 contract + 9 companion + 4 lint) · L2 n/a (BB-R4/R5/R6 stay authored-red until #63) · L3 n/a. FLIPS: none. NOT COMMITTED (orchestrator review).

## 2026-11-17 (session) — Wayfinder map 13 (#64) ticket #60: Reverse WebSocket tunnel listener
- Ticket #60 (`wf/64-60-reverse-ws-listener`, stacked on `wf/64-59-pair-qr`): new module `crates/texure-server/src/tunnel_server.rs` implements the inbound `/tunnel` listener: raw `TcpListener` + `tokio_tungstenite::accept_hdr_async` (no axum/hyper), path + bearer-header validation at upgrade (401 `AUTH_FAILED`), first-frame `{"action":"register","token":...}` validation (post-upgrade `AUTH_FAILED` frame + close), native Ping/Pong + text `tunnel.ping`/`tunnel.pong` heartbeat (30s default timeout = 2x 15s interval, floor 10s), single-flight lock with `BUSY` + owner identity and release on teardown, and a cloneable `TunnelHandle` seam (`is_connected`, `owner`, `request(&str)` with `seq`/`id` correlation) for #61/#63.
- G11 note: production endpoint is `wss://` (TLS terminated externally); this module runs plain `ws://` on localhost for in-process tests/dev — no TLS deps added. 6-tool frozen list unchanged (G7); no new error codes.
- Startup wiring: opt-in `--enable-tunnel` / `--tunnel-port <u16>` (default `pair::DEFAULT_TUNNEL_PORT` 8766), binds `0.0.0.0`, token from `pair::resolve_token_from_config`. No flags ⇒ unchanged plain stdio MCP server (mcp-real blackbox preserved).
- TDD: 7 focused unit tests red on stubs (captured `tmp/evidence/60/red-run.txt`) → green (valid register, AUTH_FAILED first-frame, AUTH_FAILED header 401, heartbeat timeout, teardown release, BUSY + owner, enum `request` correlation).
- Self-review (2 iterations): reviewer found one BLOCK — `release()` mutated `connected` and `pending` unconditionally so a stale teardown could evict a newer owner; fixed by holding the `active` mutex across all three mutations + regression test `stale_release_does_not_disconnect_newer_owner_or_clear_pending`. OCR iteration-1 HIGH `std::sync::Mutex` deadlock claim disproved (no guard held across await), Relaxed `next_id`/best-effort error-frame-send findings parked; OCR iteration-2 run timed out (600s) after reviewer APPROVE. Re-verified green: L0 0 findings · L1 109 tests · clippy clean · fmt clean.
- NOT committed — orchestrator handles commit/PR/issue. BB-R1/R2/R3/R13 remain xfail until #63.

## 2026-11-17 (session) — Wayfinder map 13 (#64) ticket #59: `texure-server pair` ASCII QR + pairing secret
- Ticket #59 (`wf/64-59-pair-qr`): added `pair` subcommand to `texure-server` (crate `crates/texure-server`) rendering an ASCII QR (`#`/space, quiet zone) plus the raw `wss://<ip>:<port>/tunnel?token=<token>` connection string.
- New module `src/pair.rs`: `DEFAULT_TUNNEL_PORT=8766`, `DEFAULT_TUNNEL_PATH="/tunnel"` pub consts for #60 reuse; `--tunnel-url` normalization (full `wss://host[:port]/path` or bare domain, scheme forced to wss, default port 443); token reuse from config via `resolve_token_from_config` with an OS-CSPRNG (`getrandom`) 32-byte base64url fallback that errors rather than downgrading; JSON payload matches `contract/fixtures/pairing_qr_payload.json`.
- CLI keeps global `--config`/`--profile` (clap `global = true`) and defaults to the stdio MCP server with no subcommand; 6-tool frozen list unchanged (G7). Added `qrcode = "0.14"` dependency.
- RED: 10 focused unit tests failed on stubs (captured to `tmp/evidence/59/red-run.txt`). GREEN: 24/24 `texure-server` tests pass. Stdio smoke test with `--config`/`--profile` returned initialize + 6 tools. CLI smoke test rendered a readable QR.
- Self-review (2 iterations): reviewer APPROVE; OCR HIGH CSPRNG finding fixed (getrandom 0.3 + Result propagation), MEDIUM host-whitespace + localhost-warn findings fixed; 2 OCR findings discarded as invalid (read_config is not Result, profile lookup is not recursive); IDN/percent-encoding and CSPRNG-mock findings parked as non-blocking. Re-verified green: L0 0 findings · L1 101 tests · clippy clean · fmt clean.
- CodeRabbit review (PR #119) applied: percent-encode configured tokens in the URL query (JSON QR keeps raw token); stop authority parsing at `/`, `?`, `#`; reject port 0; return an error for an explicitly selected but unknown profile (signature now `Result<Option<String>, String>`). 4 new tests; `cargo test -p texure-server` 29 passed.
- NOT committed — orchestrator handles commit/PR/issue. BB-R11 remains xfail until #63.

## 2026-11-17 (session) — Wayfinder map 12 (#58): Android Shizuku native integration & lifecycle daemon
- Full-cycle execution of Map #58 in stacked-PR mode (5 AFK tickets #53–#57).
- Ticket #53 (`wf/58-53-android-gradle-shizuku`): Android Gradle configuration in `companion/src-tauri/gen/android` with Gradle 8.8, AGP 8.4.0, compileSdk 35, minSdk 26, targetSdk 35, Shizuku dependencies (`dev.rikka.shizuku:api:13.1.5`, `dev.rikka.shizuku:provider:13.1.5`). ShizukuProvider and permissions registered in AndroidManifest.xml. Automated tests: `ShizukuSetupTest.kt`. PR #114 filed into `main`. Linked via `link_pull_request`. All checks green. Issue #53 closed.
- Ticket #54 (`wf/58-54-shizuku-permission`): Shizuku permission check & request native Tauri plugin commands in `ShizukuPlugin.kt`. Implemented `shizuku_is_installed()`, `shizuku_is_running()`, `shizuku_has_permission()`, `shizuku_request_permission()`, and event emission `shizuku://binder-state` with binder listeners. Addressed OCR self-review findings (optimized listener checking). PR #115 filed into `wf/58-53-android-gradle-shizuku`. Linked via `link_pull_request`. All checks green. Issue #54 closed.
- Ticket #55 (`wf/58-55-lifecycle-supervisor`): Lifecycle supervisor commands (`shizuku_wake_screen`, `shizuku_dismiss_keyguard`, `shizuku_start_app`, `shizuku_stop_app`) wrapping IPC shell executions via Shizuku binder process runner reflection. Timeout and stream capture. Addressed OCR self-review findings (reflection try/catch containment, stream thread interruption, runner exception trapping). PR #116 filed into `wf/58-54-shizuku-permission`. Linked via `link_pull_request`. All checks green. Issue #55 closed.
- Ticket #56 (`wf/58-56-elevated-fallback`): Elevated system fallback commands (`shizuku_grant_permission`, `shizuku_system_tap`, `shizuku_press_key`) with strict input validation regexes (`PACKAGE_REGEX`, `PERMISSION_REGEX`, `KEYCODE_REGEX`) against command injection. Addressed OCR self-review findings (namespace checking, extracted safe execution helper `executeSafely`, bounds documentation). PR #117 filed into `wf/58-55-lifecycle-supervisor`. Linked via `link_pull_request`. All checks green. Issue #56 closed.
- Ticket #57 (`wf/58-57-foreground-service-daemon`): Android Foreground Service `connectedDevice` daemon (`CompanionDaemonService.kt`) with ongoing notification ("Texure Relay: Connected to PC"), action buttons ("Stop Relay", "Restart App"), and partial wake lock management with 1-hour safety timeout. Addressed OCR self-review findings (AtomicReference/AtomicBoolean state, START_NOT_STICKY policy, default wake lock safety timeout). PR #118 filed into `wf/58-56-elevated-fallback`. Linked via `link_pull_request`. All checks green. Issue #57 closed.
- Council Review (5 Members: Gemini 3.8 Flash, GLM 5.3 Flash, DeepSeek V4.1 Flash, Hy4, Claude Sonnet 4.6):
  - Round 1 Scores: Gemini 3.8 Flash (8/10), GLM 5.3 Flash (6/10), DeepSeek V4.1 Flash (5/10), Hy4 (6/10), Claude Sonnet 4.6 (7/10). Verdict: REQUESTING CHANGES across all members.
  - Concrete improvements applied:
    1. Added `<queries>` block in `AndroidManifest.xml` for `moe.shizuku.privileged.api` and `rikka.shizuku` ensuring package visibility on Android 11+ (API 30–35).
    2. Added `CHANGE_NETWORK_STATE` and `CHANGE_WIFI_STATE` to AndroidManifest.xml satisfying Android 14+ (API 34/35) `FOREGROUND_SERVICE_CONNECTED_DEVICE` runtime prerequisites.
    3. Added `ACTIVITY_REGEX` validation and package matching in `buildStartAppCommand` to eliminate command flag injection via `activityName`.
    4. Guarded `CompanionDaemonService.stop()` and `updateStatus()` against inactive execution; moved `isRunning` state mutation to post-`startForeground` success; added `ACTION_RESTART_APP` intent handler.
    5. Cleaned up process execution stream handling: closed stdin output stream immediately; closed streams on timeout; made reader threads daemon; bounded output capture buffer (256 KiB); mapped non-zero exit codes to `error = "NON_ZERO_EXIT"` with `errorHint`.
    6. Synchronized listener registrations via `AtomicBoolean` and wrapped listener removals in `runCatching`; dispatched `emitBinderState` to main looper.
    7. Hardened app security with `android:allowBackup="false"`.
    8. Created `companion/src-tauri/gen/android/app/proguard-rules.pro` keeping Shizuku reflection methods and daemon classes.
    9. Wired `ShizukuPlugin` into `MainActivity` lifecycle.
  - Round 2 Scores: Gemini 3.8 Flash (10/10), GLM 5.3 Flash (9/10), DeepSeek V4.1 Flash (8/10), Hy4 (8/10), Claude Sonnet 4.6 (8.5/10). Verdict: SATISFIED across all 5 council members.
  - Additional polish applied in commit `c14c129`: normalized fully-qualified activity names without slash prefix, aligned `errorHint` on `NON_ZERO_EXIT` result envelopes, and expanded regression test coverage.
- Verification: 47/47 Android unit tests passing across `ShizukuSetupTest` (3/3), `ShizukuPluginTest` (35/35), `CompanionDaemonServiceTest` (9/9). Workspace cargo check clean (89/89 tests passing, texure-lint 0 findings, clippy clean with 0 warnings).
- Status: Map #58 complete. Council unanimously SATISFIED (Rounds: 2). Stacked PRs #114..#118 ready for handoff to `merge-pr`.

## 2026-11-15 (session) — Wayfinder map 11 (#52): Tauri Rust backend & reverse WebSocket tunnel engine
- Full-cycle execution of Map #52 in Single-PR mode (4 AFK tickets #48–#51).
- Ticket #48: Tauri Rust workspace setup in `companion/src-tauri`, path dependency to `crates/texure-contract`, core wire type integration and test. Issue #48 closed.
- Ticket #49: Outbound reverse WebSocket client with exponential reconnect backoff (1s -> 3s -> 10s), 15s heartbeat ping/pong, and initial registration handshake (`{"action":"register","token":"..."}`). Mock server unit tests passing. Issue #49 closed.
- Ticket #50: Local loopback HTTP proxy client (`ProxyRouter`) forwarding reverse tunnel tool execution requests (`device_tree`, `tap`, `type`, `screenshot`) to target bridge on `127.0.0.1:8765`, with NODE_OUTDATED error envelope relay and clean OFFLINE status detection when target bridge is unreachable. Integration tests against mock HTTP server passing. Issue #50 closed.
- Ticket #51: Tauri IPC commands and state management (`start_tunnel`, `stop_tunnel`, `get_tunnel_status`, `get_target_status`) and streaming event dispatch to frontend. Unit tests verifying complete command lifecycle passing. Issue #51 closed.
- Verification: L0 texure-lint 0 findings, cargo clippy clean (0 warnings) · L1 9/9 Rust companion unit tests passing, 37/37 companion Vitest frontend tests passing · Workspace cargo check clean (88/88 workspace tests passing).
- Council Review Loop: Convened 3-member Council (Gemini 3.8 Flash, GLM 5.3 Flash, DeepSeek V4.1 Flash) across 3 review rounds:
  - Round 1 Scores: Gemini 3.8 Flash (8/10), GLM 5.3 Flash (7/10), DeepSeek V4.1 Flash (6/10).
  - Concrete improvements applied in commit `b90b26d`: Enabled `rustls-tls-native-roots` on `tokio-tungstenite` for `wss://` TLS support; decoupled WebSocket read/heartbeat from inbound RPC handling via outbound mpsc channel and spawned worker tasks (preventing false pong timeouts and HOL blocking); added `Authorization: Bearer <token>` to initial HTTP dial request; awaited join handle on tunnel stop to eliminate restart races; tracked real-time ping/pong RTT latency; added unknown RPC path traversal sanitization and structured error responses.
  - Round 2 Scores: Gemini 3.8 Flash (10/10), GLM 5.3 Flash (8.5/10), DeepSeek V4.1 Flash (8/10).
  - Concrete improvements applied in commit `a080225`: Enforced 5-second bounded grace period with abort fallback in `TunnelHandle::stop().await`; handled dropped handle/channel termination across all tokio::select loops; exposed live target bridge URL and authenticated target status probing; isolated client-initiated RTT telemetry.
  - Round 3 Scores: Gemini 3.8 Flash (10/10 - SATISFIED), GLM 5.3 Flash (9.5/10 - SATISFIED), DeepSeek V4.1 Flash (no score - rate limited; all Round 2 blocking requests verified fixed). Verdict: SATISFIED across council.
- Status: Map #52 tickets completed. All child issues #48-#51 resolved. PR #113 CI checks green (5/5). Ready for handoff to `merge-pr`.


## 2026-11-15 (session) — Wayfinder map 10 (#47): Companion Web UI & browser-testable shell
- Full-cycle execution of Map #47 in stacked-PR mode (5 AFK tickets #42–#46).
- Ticket #42 (`wf/47-42-companion-scaffold`): Tauri v2 + React/Vite app scaffolding, Tailwind CSS, TypeScript strict setup, CompanionContext with browser mock backend provider. PR #107 filed into `main`. Linked via `link_pull_request`. All checks green. Issue #42 closed.
- Ticket #43 (`wf/47-43-qr-scanner`): QR pairing code parser (BB-R11 golden pairing spec), QrScanner component with camera feed, BarcodeDetector API, ZXing fallback, and image drag-and-drop. PR #108 filed into `wf/47-42-companion-scaffold`. Linked via `link_pull_request`. All checks green. Issue #43 closed.
- Ticket #44 (`wf/47-44-status-dashboard`): Real-time StatusDashboard component with Shizuku status chips (AUTHORIZED/UNAUTHORIZED/SERVICE_DEAD), WebSocket tunnel states, target app status, and hardware vitals (battery gauge with thresholds, screen on/off, network type). Addressed OCR review findings (safe sanitization, unmount timeout cleanup, extracted subcomponents). PR #109 filed into `wf/47-43-qr-scanner`. Linked via `link_pull_request`. All checks green. Issue #44 closed.
- Ticket #45 (`wf/47-45-control-panel`): Manual device ControlPanel component for developer overrides: Screen Wake (`input keyevent 26/82`), Keyguard Dismiss (`wm dismiss-keyguard`), Cold Start Target App (`am start`), Force Stop Target App (`am force-stop`), and Reconnect Tunnel. Loading indicators on executing actions and accessible toast notification overlay. Addressed OCR review findings (toast sanitization, package name validation, memoized callbacks). PR #110 filed into `wf/47-44-status-dashboard`. Linked via `link_pull_request`. All checks green. Issue #45 closed.
- Ticket #46 (`wf/47-46-log-viewer`): Real-time streaming LogViewer component with monospace terminal view capped to 500 lines, auto-scroll toggle with scroll-detection lock, severity filter (ALL/INFO/WARN/ERROR/DEBUG), search query filter across messages and subsystem sources, Copy All / copy line, Export to formatted log file, and Clear buffer. Addressed OCR review findings (exhaustive level badge handling, clipboard error feedback, container scroll guard). PR #111 filed into `wf/47-45-control-panel`. Linked via `link_pull_request`. All checks green. Issue #46 closed.
- Council Review Loop: Convened 3-member Council (Gemini 3.8 Flash, GLM 5.3 Flash, DeepSeek V4.1 Flash) across 2 full review rounds:
  - Round 1 Scores: Gemini 3.8 Flash (8/10), GLM 5.3 Flash (7/10), DeepSeek V4.1 Flash (5/10) — Verdict: REQUESTING CHANGES.
  - Concrete improvements applied in commit `fdb634f`: QR parser URL token TypeError fix & IPv6 support, Tauri bridge listener disposal race fix & native error surfacing, QrScanner camera mount / rAF lifecycle decoupling, pair failure error state handling, Android package regex validation in ControlPanel, LogViewer scoped scroll with programmatic guard, CompanionContext memoization, lazy mock ticker, top-level ErrorBoundary, and StatusDashboard URL copy affordance.
  - Round 2 Scores: Gemini 3.8 Flash (10/10 - SATISFIED), GLM 5.3 Flash (8/10 - SATISFIED), DeepSeek V4.1 Flash (8/10 - SATISFIED) — Verdict: SATISFIED across all 3 delegates.
- Verification & Babysitting: 37/37 companion unit tests passing across 7 test suites (`App.test.tsx`, `mock-backend.test.ts`, `qr-scanner.test.tsx`, `status-dashboard.test.tsx`, `control-panel.test.tsx`, `log-viewer.test.tsx`, `error-boundary.test.tsx`). Clean TypeScript checks (`tsc --noEmit`) and Vite production bundle. All CI checks across PRs #107, #108, #109, #110, #111 are passing green.
- Status: Map #47 complete. Stacked PRs #107..#111 ready for handoff to `merge-pr`.

## 2026-11-12 (session) — Wayfinder map 7 (#28): PR #92 babysit + ticket #27 AFK ship
- Map 7 pre-flight: gh auth ok, git ok. OCR LLM gateway (100.87.250.35:20128, debian host) OFFLINE 15h → OCR lane ran degraded (`ocr delegate preview/rule`, rule-based, no LLM); findings applied by host agent. Both worktrees: wf-92-fix + wf-27-trace.
- PR #92 (ticket #26 history store) was OPEN + CONFLICTING + lint-gate red. Rebased onto main (4f9e252): resolved 3 conflicts keeping recording+history modules and Record/Replay CLI. Applied 6 CodeRabbit findings: unique sub-second run IDs, plain INSERT (no row clobber), git rev-parse status/non-empty checks, ast-grep extension-neutral-first + .cmd retry, npx.cmd→npx NotFound retry, cargo fmt. Separated unrelated texure-server fmt drift into its own style commit. L0 lint 0 + fmt clean · L1 blackbox 12/12 + workspace green · L2 mcp-fake 14/14. Pushed 2d6b336+90c3638.
- Babysit round: CI clippy 1.99 map_identity flagged 2 pre-existing texure-server sites (came from map 8 merges) → removed identity map_err (50c754a), server tests 13/13. Watching PR #92.
- Ticket #27 (trace viewer + trend) implemented by delegate agent on wf/28-27-trace-viewer (base 90c3638): trace.rs (707L, hand-rolled templates, embed_json script-safe escaping), runner StepTrace capture across mcp/mcp-real/http walks, step_records now persisted (was &[]), --trace/--trend/--out flags, get_scenario_stats flaky aggregation. TDD red: tmp/evidence/27/red-run.txt (7 failing).
- Self-review 2 findings applied (f000c01): detail pane + step list built via DOM textContent instead of innerHTML (embedded-JSON XSS hardening), new no-innerHTML unit test; clippy too_many_arguments allow on recorder, checked_div, needless deref. OCR delegate rule lane: nothing new.
- VERIFY: L0 fmt clean, texure-lint 0, clippy clean (1.99) · L1 blackbox 22/22, workspace 65/65 · L2 mcp-fake 14/14 · --trace run_20261112_044347.412 → tmp/evidence/27/trace.html (23KB, self-contained, 0 external URLs), --trend → tmp/evidence/27/trend.html.
- Status: #27 Done pending PR. NEXT: file stacked PR (base wf/28-26-history-store), babysit both PRs.

## 2026-11-10 (session) — Wayfinder map 8 (#36) ticket #33 QR overlay
- Branch wf/36-33-qr-overlay off wf/36-32-mdns 4ef4616 (stack leg 5/7). Implemented pure-Kotlin QR generator (versions 1-4, byte mode, ECC L) with Reed-Solomon over GF(256), plus "Show QR" toggle in BridgeOverlay rendering QR bitmap. Updated behavior-spec overlay row + ROADMAP.
- TDD red: QrCodeTest (square matrix, finder patterns, deterministic, too-large null, version growth) captured red-run at tmp/evidence/33/red-run.txt (4 failures before impl).
- VERIFY: L0 cargo run -p texure-lint 0 findings; cargo clippy 0; gradle lintDebug pass · L1 cargo test --workspace 12 passed; :bridge:testDebugUnitTest (QrCodeTest + existing) pass · L2 cargo run -p texure-blackbox --target mcp-fake 14/14 · G1 :sample:assembleRelease pass (0 bridge strings). L3 parked (no device).
- EVIDENCE: tmp/evidence/33/red-run.txt. FLIPS: 5 Robolectric (QrCodeTest) red→green. NEXT: orchestrator self-review; #34/#35 remain.

## 2026-11-09 (session) — Close Map 5 (#22) + Wayfinder map 8 (#36) ship start
- Issue #22 (Map 5 Gradle plugin) closed as completed: ticket #21 CLOSED, PR #95 MERGED 2026-11-08 (wf/22-gradle-plugin → main). Resolution comment posted.
- Map 8 (#36) pre-flight: gh auth ok, git inside work tree ok (HEAD db3ced1 == origin/main). OCR gateway omniroute.service was inactive → started; OCR config url fixed localhost:20128 → 100.87.250.35:20128 (gateway binds Tailscale IP only); model gemini-3.8-flash-tiered lacks antigravity creds → switched to auto/best-coding (command-a-reasoning). `ocr llm test` passes.
- Map 8 is pure AFK (7 code-changing tickets #29–#35) → stacked-PR mode (≥5). Frontier: #29–#34 unblocked, #35 blocked by #29,#30,#31. Topo order: #29,#30,#31,#32,#33,#34,#35.
- Stack branches: wf/36-29-semantic-hashes → wf/36-30-screenshot-region → wf/36-31-post-tag → wf/36-32-mdns → wf/36-33-qr-overlay → wf/36-34-multidevice-profiles → wf/36-35-blackbox-map8. No Rust/Android best-practice skill installed for this layer — proceeded with layer docs; gap noted per AGENTS.md.
- Ticket #29 (semantic hashes) implemented on wf/36-29-semantic-hashes (base origin/main db3ced1). FNV-1a 64 hex over ancestor path/id/text/cls; UiNode.hash additive nullable (schema 1); /tap|/type hash-or-index verify rev→index-on-hash→hash-resolve→NODE_OUTDATED; subtree ancestry preserved (ancestorPathTo). Self-review 2 iterations: B1 DECISIONS gate satisfied, B2 subtree resolve fixed + subtree-invariance test added (after fixing tag-ordering test bug + direct-child prefix edge). OCR 3 findings parked (perf/map suggestion, docs already satisfied, class-fallback collision tradeoff). VERIFY: L0 lint 0, clippy 0, gradle lint pass · L1 cargo 39 (22 contract) + bridge 39 (6 SemanticHash incl subtree, 6 HashTargeting) · L2 mcp-fake 14/14 · G1 release 0 bridge strings · L3 parked (no device). EVIDENCE: tmp/evidence/29/red-run.txt. FLIPS: 7 Rust + 11 Robolectric red→green.
- Status: Map 5 Done. Map 8 Phase 1 (HITL) none — Phase 2 AFK: #29 Done (PR filed, babysit), #30–#34 frontier, #35 blocked by #29/#30/#31 (now unblocked for #29 leg only — still blocked by #30/#31). NEXT: file stacked PR for #29 → babysit → branch #30.
- Ticket #30 (screenshot region) done on wf/36-30-screenshot-region (base wf/36-29). Crop-then-scale, clamp, 400 on malformed, recycle. Self-review code-clean iter1; OCR LLM failed (gateway timeout) → delegate preview (degraded mode, documented). VERIFY: L0 lint 0 · L1 cargo 39 + BridgeServerTest 13 · L2 mcp-fake 14/14 · G1 0 strings · L3 parked. EVIDENCE: tmp/evidence/30/. Issues #29/#30 closed, map #36 Decisions updated (2/7).
- Merge (stack 1-2/7): PR #97 (Stable semantic node hashes) + PR #98 (Partial-region screenshot) rebased bottom-up, merged into main (2821142). Branches deleted. Map #36 briefly closed per user (partial 2/7 note), then reopened per user — tickets #31–#35 remain open.
- Status: Map 8 Phase 2 in progress (2/7 merged). NEXT: ticket #31 Dynamic view tagging (POST /tag) on branch wf/36-31-post-tag off origin/main; then #32/#33/#34/#35 in topo order.

## 2026-11-07 (Wayfinder map 5 (#22) — Gradle plugin ticket #21, single-PR mode)
- branch `wf/22-gradle-plugin` off origin/main (b35619a); OCR note: local OCR LLM gateway (localhost:20128) unreachable, so the OCR lane ran in delegate mode (`ocr delegate preview/rule` — no LLM), findings applied by host agent; CodeRabbit/parthpr still requested on the PR.
- Ticket #21 (gradle-plugin) TDD: red detector tests → minimal impl → green. Module `android/gradle-plugin` standalone build (compose includeBuild): plugin ID com.texure.bridge, debugImplementation injection (G2), `checkTexureReleaseLeak<Variant>` per release variant + aggregate, scanning release runtime/compile classpaths + merged manifest, GradleException on hit/missing input, never upToDate-skip. Published marker+artifact to mavenLocal.
- Sample app adopted via one plugins-block line; direct project(":bridge") dep removed (G2 one-liner path).
- Self-review iterations: 2 (code-review Standards+Spec agents; concrete fixes applied: package/bundle hook point, missing-input loud failure, LLD-verbatim "Found dependency:" line, doc §refs). Parked (quoted on ticket): aggregate task + extra manifest token beyond LLD (both justified by acceptance command + stricter-than-LLD scan), stringly-typed config names, app/lib onVariants duplication.
- Gauntlet: L0 texure-lint 0 findings; L1 plugin tests green, :bridge:testDebugUnitTest green; L2 (command-surface equivalent for this surface): :gradle-plugin:publishToMavenLocal ok, :sample:assembleDebug includes bridge (82 dex markers), clean :sample:assembleRelease 0 bridge classes, leak-demo forced releaseImplementation → hard G1 failure with exact LLD diagnostics. L3 n/a (no device surface; blackbox has no Gradle scenario kind — BB-G1 mapping parked to blackbox suite scope, issue #3).
- Evidence: tmp/evidence/21/red-run.txt, leak-demo-fail.txt.
- Babysit round 1: Android CI job red — sample resolves the bridge AAR from mavenLocal but CI never published; added mavenLocal publish step (both modules, per lld-ci.md §3 recipe) before assembleDebug. Parked: adding assembleRelease + G1 leak-check to the CI job's surface (CI matrix contract, issue #10 scope).
- Babysit round 2: CodeRabbit 5 findings — applied project-component scan (Major: `project(":bridge")` in release now fails G1) + exclusiveContent mavenLocal filter (Minor); parked verbatim on ticket #21: config-cache input rewiring (Major, own follow-up ticket), shipping-buildtype DSL (Minor, LLD extension), CI release-leak test lane (Minor, issue #10 scope). Gauntlet re-run green (tests/publish/assembleDebug/assembleRelease 0 markers/bridge tests/lint).
- Merge: PR #95 merged into main (rebase, all 7 checks green on c6e5f23; mergeState CLEAN; user-ordered "merge"). Remote branch deleted by merge. Map 5 (#22) Destination reached — adopted-one-line plugin is distributed via mavenLocal; remaining parked items: config-cache rewiring + shipping-buildtype DSL + CI release-leak lane (candidates for follow-up tickets).
- Status: Done (ticket #21 close-out per full loop) — VERIFY: L0 pass · L1 pass · L2 pass(command surface) · L3 n/a. EVIDENCE: tmp/evidence/21/. FLIPS: none. NEXT: PR + babysit.

## 2026-11-07 (Standalone MCP probe + map 4 merge)
- Added `tools/test_mcp_client.py` (issue #94): stdlib-only test MCP client — in-process FakeBridge (auth, rev-guard, PNG, polling fallback) → real `texure-server` over stdio JSON-RPC; 19 checks covering handshake/tools-list, all 6 tools, NO_CONFIG/OFFLINE/AUTH_FAILED, verbose:true, -32602/-32700, daemon-survives-errors. Recorded run 19/19 PASS (2.1s); report at https://cron-system.vercel.app/mcp-probe/ (tmp/mcp-probe/ gitignored).
- Verified pre-commit: probe 19/19, `cargo run -p texure-lint` 0 findings, `cargo test --workspace` green (28 passed).
- Committed probe + LOG onto PR #93 branch for merge into main (map 4 #18+#19+#94).

## 2026-11-02 (Wayfinder Map 7 Ticket #26 AFK implementation & verification)
- Executed and resolved Map 7 Ticket #26 (Regression tracking datastore: embedded SQLite run history & query CLI) on branch `wf/28-26-history-store`:
  - SQLite storage engine in `crates/texure-blackbox/src/history.rs`:
    - Auto-initialized `.texure/history.db` with WAL mode, normal synchronous, foreign keys, and busy timeout.
    - Schema: `runs`, `scenario_results`, and `step_records` tables with query indexes.
    - Added `record_run`, `list_runs`, `get_run`, `get_scenario_steps`, and CLI table/JSON renderer.
  - Blackbox Runner Integration (`crates/texure-blackbox/src/main.rs`):
    - Added `--history`, `--limit`, `--format`, and `--history-db` CLI flags.
    - Auto-recorded run summary, test outcomes, error codes, and evidence paths into SQLite on suite execution.
  - Cross-platform Windows batch execution fix in `crates/texure-lint/src/ast_grep.rs` for `npx.cmd` and `ast-grep.cmd`.
  - Added `.texure/` to `.gitignore`.
  - Verification Matrix:
    - L0: `cargo run -p texure-lint` pass (0 findings).
    - L1: `cargo test -p texure-blackbox` pass (8 unit tests passed).
    - L2: `cargo run -p texure-blackbox -- --target mcp-fake` pass (14/14 passed) + `--history` verified.
- Status: Ticket #26 Done. Ready for PR.

## 2026-11-02 (Wayfinder map 3 tickets #3 & #5 AFK resolution)
- Executed and resolved remaining map 3 P1 tickets on branch `t3/wayfinder-map3-leftovers`:
  - Ticket #3 (BB-P0/P1: blackbox runner + FakeBridge scenario suite):
    - Implemented in-process HTTP and WebSocket FakeBridge in `crates/texure-blackbox/src/fake_bridge.rs` supporting all contract endpoints and scenario states.
    - Implemented `FakeMcpServer` in `crates/texure-blackbox/src/fake_mcp.rs` for stdio JSON-RPC 2.0 conformance testing with frozen 6-tool schema and scenario error simulation.
    - Implemented blackbox scenario runner in `crates/texure-blackbox/src/runner.rs`.
    - Applied concrete OCR review findings (bounded buffers, WebSocket peek consumption fix, notification handling).
    - Verified: `cargo run -p texure-blackbox -- --target mcp-fake`: 14/14 PASS (39ms); `cargo run -p texure-blackbox -- --target all`: 15 PASS, 6 DEVICE-SKIP, 0 FAIL.
    - Ticket closed and committed.
  - Ticket #5 (Custom linters: texure-lint P0 + ast-grep rules P1):
    - Authored YAML AST pattern rules in `lint/ast-grep/` (`g1-release-leak.yml`, `g4-no-adb-system-exec.yml`, `g5-g6-forbidden-injection.yml`) mapped to Guardrails G1, G4, G5/G6.
    - Created root `sgconfig.yml` pointing to `lint/ast-grep`.
    - Integrated Class C executor into `crates/texure-lint/src/ast_grep.rs` with perfgym dogfood attempt and CLI/npx `ast-grep scan --json` fallback.
    - Logged perfgym dogfood experiment evaluation in `DECISIONS.md`.
    - Verified: `cargo run -p texure-lint -- --report tmp/evidence/5/lint-report.json`: 0 findings (0 FAIL, 0 WARN).
- Verification: L0 (`texure-lint`, clippy 0 warnings), L1 (`cargo test --workspace` 9 passed), L2 (14/14 blackbox fake passed).
- Status: Map 3 Phase 2 AFK Done. Single PR ready to open.

## 2026-11-01 (Wayfinder map 2 Phase 2 Spike 2 on-device verification & resolution)
- Map 2 Phase 2 AFK Spike 2 (issue #2: VelaVoice integration proof + first agent flow) successfully executed and verified on physical Xiaomi test device (`IBFUSOZHCYJJ99JZ`, Android 15 / SDK 35) connected to Windows host `DESKTOP-IJO3ROS` via T3 Code linked environment:
  - Bridge Publication:
    - Added `maven-publish` plugin and configuration to `android/bridge/build.gradle.kts` with `minSdk 24`.
    - Added `TexureInitProvider` (`ContentProvider`) in `android/bridge/src/main/kotlin/com/texure/bridge/init/TexureInitProvider.kt` and `AndroidManifest.xml` registering `Application.ActivityLifecycleCallbacks` for zero-code automatic initialization (satisfying Guardrail G2).
    - Executed `./gradlew :bridge:publishToMavenLocal --no-daemon`, successfully producing `com.texure:bridge:0.1.0` in `~/.m2`.
  - Target App Integration (`velaboard` / VelaVoice):
    - Added single dependency line `debugImplementation("com.texure:bridge:0.1.0")` in `velaboard/app/build.gradle.kts` and whitelisted `com.texure` group in root mavenLocal repository filter (honoring Guardrail G1 & G2).
    - Assembled debug APK via `./gradlew :app:assembleDebug --no-daemon` and installed via `adb install -r`.
  - On-Device Execution & Lifecycle:
    - Launched `helium314.keyboard.debug/helium314.keyboard.settings.SettingsActivity`.
    - `TexureInitProvider` auto-started `BridgeService` and initialized `BridgeServer` on port `8765`, logging pairing token and binding to LAN (`10.151.242.208:8765`).
  - Bridge Wire Protocol & Mutation Verification:
    - Auth: Unauthenticated `curl http://127.0.0.1:8765/ui-tree` returned HTTP error `AUTH_FAILED` with token mismatch hint.
    - Extraction: Authenticated `curl -H "Authorization: Bearer <token>" http://127.0.0.1:8765/ui-tree` returned structured `AndroidComposeView` hierarchy + pinned debug overlay with bounds, classes, clickable states, and revision `rev: 1`.
    - Own-Window Tap Mutation: Injected `POST /tap` on node 4 ("Rotate Token"). Successfully invoked button click listener, rotated token to `2607648a9e494b26bbfb3be4d21b1a68`, and bumped tree revision to `rev: 2`. Second tap rotated token again to bump revision to `rev: 3`. No `SecurityException` thrown.
    - Screenshot: `GET /screenshot` successfully captured 360x800 PNG (56 KB).
  - Release Leak Verification: `:sample:assembleRelease` produced release APK with 0 bridge classes, server references, or overlay code.
- Verification Matrix:
  - L0: `texure-lint` pass (0 findings).
  - L1: `cargo test --workspace` pass (6 unit tests), `./gradlew testDebugUnitTest` pass (15 unit tests).
  - L2: FakeBridge n/a.
  - L3: Physical device ladder PASS on Xiaomi `IBFUSOZHCYJJ99JZ` running VelaVoice (`velaboard`).
- Status: Phase 2 Done. VERIFY: L0 pass · L1 pass · L3 pass on physical device. FLIPS: None. Map 2 fully completed!

## 2026-11-01 (Wayfinder map 2 Phase 1 HITL tickets #8 & #9 grilling & resolution)
- Map 2 Phase 1 grilling completed with human on branch `t3/wayfinder-map2-agent-flow`:
  - Ticket #8 (LLD C: MCP server internals):
    - MCP SDK choice: Hand-rolled stdio JSON-RPC 2.0 loop via `tokio` + `serde_json` (lean, ~4-6MB binary, fast compile, fits 6GB RAM; `rmcp` cut).
    - Config schema: `~/.config/texure/config.toml`, hybrid top-level keys (`url`, `token`, `timeout_secs`) + `[profiles.<name>]` table foundation for multi-device; env var override `TEXURE_*`.
    - Reconnect: Background WS supervisor with 1s->5s->15s backoff; lazy HTTP dial (3s timeout) returning `OFFLINE` if unreachable; `wait_for` falls back to 500ms HTTP polling.
    - Error map: Single-line formatted text with `isError: true` matching bridge-contract table; full JSON with `verbose: true`.
    - Screenshot: PNG bytes fetched and Base64 encoded into MCP image content block.
    - Crate layout: Workspace split into `crates/texure-contract` (shared wire types/errors) consumed by `crates/texure-server`, `crates/texure-blackbox`, and `crates/texure-lint`.
    - Deliverables: Authored `docs/lld-server.md`, updated `DECISIONS.md`, marked `docs/lld-outline.md` items 6 & 7 resolved, posted resolution comment on issue #8, closed issue #8, appended line to map #12 `Decisions so far`.
  - Ticket #9 (LLD B: Gradle plugin mechanics):
    - Debug-only wiring: Debug ContentProvider (`TexureInitProvider`) in `android/bridge` registering `Application.ActivityLifecycleCallbacks`. Zero user code required in target apps (honoring Guardrail G2), automatic overlay attachment on debug Activities, and 100% stripped in release builds.
    - Release-leak check: Dedicated `checkTexureReleaseLeak` Gradle task hooked into release build pipeline, scanning resolved compile/runtime configurations and merged manifest for `com.texure:bridge`. Hard build failure on leak (Guardrail G1).
    - Plugin distribution: Planned Gradle plugin ID `com.texure.bridge` (design in `docs/lld-plugin.md`). Not implemented: no `android/gradle-plugin` module or plugin marker exists. Only the library `com.texure:bridge:0.1.0` is published to `mavenLocal`.
    - Deliverables: Authored `docs/lld-plugin.md`, updated `DECISIONS.md`, marked `docs/lld-outline.md` item 5 resolved, posted resolution comment on issue #9, closed issue #9, appended line to map #12 `Decisions so far`.
- Phase 2 AFK unblocked: Ticket #2 (Spike 2: VelaVoice integration proof + first agent flow) is now unblocked.
- Verification: L0 (`cargo run -p texure-lint`) pass (0 findings), L1 (`cargo test --workspace` and `./gradlew testDebugUnitTest`) pass, release build `:sample:assembleRelease` pass (0 leak).
- Status: Phase 1 Done. VERIFY: L0 pass · L1 pass. NEXT: Ticket #2 AFK implementation (device required per runbook).


## 2026-10-31 (Wayfinder map 1 AFK tickets #1 & #4 implementation)
- Map 1 AFK tickets claimed and implemented on branch `wf/11-injection-spike`:
  - Ticket #1 (Spike 1 injection mechanism proof): Android library `android/bridge`, sample host app `android/sample`, root `gradlew` wrapper, embedded NanoHTTPD/NanoWSD server on fixed port 8765, serial single-thread `BridgeWorker` with verify-at-execute check, `DefaultInjectionAdapter` with `sendPointerSync` primary and `dispatchTouchEvent` fallback, `BridgeTreeExtractor` with depth cap 12 and interesting-node filtering, `BridgeOverlay` activity-scoped debug controls.
  - Ticket #4 (Crash/ANR capture): `BridgeCrashHandler` registering `UncaughtExceptionHandler`, app-private bundle export (timestamp, stack trace, last known ui-tree, last N actions, build info), `GET /last-crash` route documented in `docs/bridge-contract.md` and implemented with 200/404 semantics.
- Guardrail G1 verified: `:sample:assembleRelease` produces APK with 0 bridge classes, server references, or overlay code.
- Verification:
  - L0: `cargo run -p texure-lint` pass (0 findings), `cargo clippy --workspace` pass (0 warnings), Gradle lint vital pass.
  - L1: 15 Robolectric unit tests in `bridge` and `sample` pass, 6 cargo unit tests pass.
  - L2: n/a (FakeBridge runner target pending #3 P0).
  - L3: Blocked: device-disconnected (no adb device attached; full acceptance suite ready in `android/sample/src/androidTest/kotlin/com/texure/sample/SpikeInjectionDeviceTest.kt`).
- OCR review: completed with 21 findings, all addressed (MessageDigest constant-time token comparison, MotionEvent recycling, @Synchronized locks on token manager and single-flight lock, cleartext HTTP flag in AndroidManifest, lifecycle cleanup in MainActivity onDestroy).
- Status: Done. VERIFY: L0 pass · L1 pass · L2 n/a · L3 blocked:device-disconnected. EVIDENCE: tmp/evidence/1/red-run.txt, tmp/evidence/4/red-run.txt. FLIPS: none.

## 2026-10-30 (LLD E grilling session, orchestrator thread — same-day continuation)
- LLD E (ticket #7) claimed and grilled HITL, 5 questions, human confirmed. Decisions: verify-at-execute identity-chain recovery (mid-press refresh ⇒ NODE_OUTDATED, no semantic hashes); wait_for grammar frozen {text|tag|visible|hidden, int timeout default 10 cap 30, hidden=negative, no composition}; 16-code error table frozen + WAIT_TIMEOUT ok:false row + APP_BUSY deleted (BUSY wins) + BRIDGE_STOPPED/PORT_IN_USE/CAPTURE_FAILED/HUMAN_STEERING/NODE_NOT_FOUND given behavior rows; contract table = sole lint-parseable authority (A3 taxonomy retargeted); /ui-tree gains additive cd field (schema stays v1), security annotations rejected, scale default 0.5.
- bridge-contract.md: open questions ALL closed (port + node-id + tree-shape + scale bullets resolved). behavior-spec rows updated (1.1 shutdown+bind, 1.4 rev guard/human wins/node checks, 1.5 capture failure). lld-outline items 2+3 RESOLVED. DECISIONS.md round-8 entry.
- Tracker: #7 resolution comment + closed completed; map #11 Decisions-so-far second line. ERROR fixed again mid-flight: repeated the stray-PATCH body clobber on #7 (this time caught and restored immediately from the pre-patch body). Procedure fix adopted for next tickets: comment via POST only, PATCH never for bodies during close-out.
- Doc changes still UNCOMMITTED (attribution rule) — batch now spans LLD A + LLD E on orchestrator checkout.
- Map 1 Phase 1 CLEAR: both grilling tickets closed; Spike 1 (#1) + crash capture (#4) are frontier for the map-1 AFK worker (device required per runbook).
- Status: Done (ticket #7 closed) — VERIFY: docs-only, L0–L3 n/a; FLIPS: none. NEXT: map-1 AFK worker DISPATCH HELD by user (2026-10-30) — starts only when they say go.

## 2026-10-30 (LLD A grilling session, orchestrator thread)
- LLD A (ticket #6) claimed (`assignee: parth5012`) and grilled HITL, 8 questions, human confirmed. Decisions: NanoHTTPD+ws engine; serial bridge worker (sendPointerSync direct / dispatchTouchEvent+tree main-hop latch 1s); coords-in injection adapter, auto-fallback inside, no agent knob; activity-scoped overlay, zero grants; FGS specialUse; port fixed 8765 + SO_REUSEADDR + loud PORT_IN_USE (port bullet removed from #7 scope); token plain app-private prefs allowBackup=false; user Stop = hard abort, candidate code BRIDGE_STOPPED handed to #7 error table.
- Authored docs/lld-bridge.md; freeze rows + port open-question closure in docs/bridge-contract.md; lld-outline item 4 RESOLVED; DECISIONS.md round-7 entry.
- Tracker: #6 resolution comment posted + closed completed; map #11 Decisions-so-far first line appended; #7 scope updated (port resolved). ERROR fixed: a stray PATCH briefly overwrote ticket #6 body with the resolution text — restored from the original body I'd fetched at grill start.
- Doc changes UNCOMMITTED on orchestrator checkout (attribution rule: no commit without explicit ask) — batch after LLD E closes or as docs PR.
- Status: Done (ticket #6 closed) — VERIFY: docs-only, L0–L3 n/a; FLIPS: none. NEXT: LLD E (#7) grilling, then map-1 AFK spike.

## 2026-10-30 (orchestrator session, wayfinder ship)

- Data repair (docs-only, no issue): map bodies #11/#12/#13 were EMPTY (creation bug from the wayfinder-conversion session) — restored Destination/Notes/children/blocking/decisions/fog from LOG.md + docs. Inverted `blocked by:` footers on grilling tickets #6/#7 fixed (they had claimed to be blocked by the implementation tickets they feed; body Sequencing is canon). Map restored + footer fix noted in map bodies.
- Frontier computed: map 3 (#13) is the only pure-AFK map — #3 P0, #5 P0, #10 workflow-shell unblocked NOW; P1s + nightly gated on code from maps 1–2. Maps 1–2 open with HITL grilling tickets (LLD A #6, LLD E #7, then LLD C #8, LLD B #9).
- Worker thread #1 dispatched on user instruction (gemini flash child model: opencode/omniroute/gemini-flash, fresh worktree off main): wayfinder-ship map 3 end-to-end, single-PR mode, tickets one at a time with texure-implementation-loop. Thread link: <t3-thread://v2/1b2b1840-8750-47a4-a5cc-9ad9f5873c5b/mcp:1cef90f0-ad8b-4a49-a33e-82a0c4c6986b>. One thread at a time per orchestrator policy; next queue: map 1 Phase-1 grilling with the human.
- Status: Review (awaiting human).

## 2026-10-30
- Repo created from grilling session. Docs only: README, ARCHITECTURE, docs/bridge-contract.md, docs/lld-outline.md, DECISIONS.md.
- Status: Ready. Next: LLD dig-in starting with injection mechanism spike decision; code after contract freeze.
- Renamed to texure; GitHub repo created (parth5012/texure, public).
- LLD round 2 decisions baked into contract (rev guard, /ws + wait_for, fg service, overlay pairing, login/text flow).
- Injection research done inline (subagent infra failed twice): own-window injection needs no INJECT_EVENTS; AccessibilityService rejected; spike spec written.
- Spike placement corrected: throwaway code lives in texure/android/sample, never in VelaVoice.
- ROADMAP.md added (now/next/later/not-doing).
- Spike scaffold request PARKED by user as GitHub issues: #1 spike 1 (bridge + sample + 5 criteria), #2 spike 2 (VelaVoice one-liner + agent flow). Implementation deferred.
- AGENTS.md designed per agents-md skill with user merges. docs/repo-map.md (layout + commands with honest status column) and docs/guardrails.md (13 hard limits) split out per user call. Attribution omitted until toolchain setup completes.
- Custom linting designed via grilling round 4: two classes (docs-gate Rust crate + ast-grep YAML guardrails), perfgym dogfood time-boxed with sg fallback, FAIL/WARN tiers, in-repo lint/ rules. Plan in docs/linting-plan.md, parked as issue #5, ROADMAP.Next entry added. Skills section added to AGENTS.md (CLAUDE.md re-synced).
- NOTE: CLAUDE.md is a plain COPY of AGENTS.md (Windows symlink needs elevated privilege). Re-copy whenever AGENTS.md changes.
- docs/testing-architecture.md added: test plan through the three seams, FakeBridge second adapter, scenario DSL, agent eval harness; build order mapped to issues #1/#2.
- docs/blackbox-plan.md added + implementation parked as issue #3 (BB runner P0/P1). Suite is write-first: runs red before implementation, flips green across #1/#2 milestones.
- Blackbox design audited for completeness: 6 gaps found and closed (scenario/assertion DSL v0 schema, tool-freeze + token-budget + token-rotation test IDs A0/A6/B11, report/CI contract, sequential-per-target rule, plugin-guard ownership boundary). Issue #3 updated with the additions.- Behavior spec authored (docs/behavior-spec.md) via LLD round 3 grilling; DECISIONS carries 10+ entries; docs now: architecture, contract, behavior, spike, testing, blackbox plan.
- ROADMAP extended with user brainstorm: record+replay, regression tracking, crash capture, ADB bootstrap, screen mirroring (scrcpy MCP), config/deep-link matrices, perf probes, assertion SDK, trace viewer.
- User refinements applied: record+replay also exports codemode scripts for agent self-scripting; crash/ANR capture promoted to ASAP tier (issue #4); ADB confirmed optional-only, never a runtime dependency; deep-link matrix explained and kept Later.
- CI/CD + distribution and device runbook planned via grilling rounds 5+6. docs/lld-ci.md (gates: lint+rust-test PR gates, ubuntu+windows per PR, mac at tag, prebuilt+cargo Rust dist, mavenLocal+in-repo examples Android dist, tag release recipe, T3 scheduled tasks nightly opens issues) and docs/runbook-device.md (executable checklist, one-time MIUI hardening vs ladder B0..B7, WiFi+hotspot fallback, ADB setup-only, evidence bundles per red run). lld-outline items 8+9 resolved; ROADMAP.Later gains quickstart-repo + JitPack/Central + cargo-dist deferrals.
- Remaining planning surfaces parked as issues: #6 bridge internals LLD (A), #7 contract freeze leftovers (E), #8 MCP server internals LLD (C), #9 Gradle plugin LLD (B), #10 CI matrix + nightly implementation. All planning-only, gates + sequencing noted; do not run until user says go.
- Wayfinder conversion (session 2026-10-30): issues #1-#10 annotated as wayfinder tickets (labels wayfinder:task / wayfinder:grilling + type/mode/blocked-by metadata appended to bodies). Three maps created: #11 map 1 bridge+contract->spike proof, #12 map 2 server+plugin->first agent flow, #13 map 3 quality rails (pure AFK handover target). Maps encode the docs+skills each runner must load; maps run only when the user is present for HITL phases.
- Agent verification protocol defined: docs/agent-test-loop.md (L0 static -> L1 unit -> L2 fake blackbox self-serve; L3 device only via runbook ladder; red = evidence bundle + BLOCKED; verify block REQUIRED in ticket resolution comments). Wired into AGENTS.md/CLAUDE.md testing rules, repo-map doc list + commands table (device regression + lint commands added), and all three map bodies (#11-#13) as a Notes bullet.
- project-implementation-loop skill extracted (session 2026-10-30): full ticket-level implement+verify+review loop (red blackbox/unit -> minimum impl -> bounded L0-L3 gauntlet -> adversarial review lanes incl. ocr-review + openqodex + attack-brief subagents -> CodeRabbit/parthpr bot + babysit-pr -> close-out artifacts). Installed at C:/Users/DELL/.agents/skills/ and pushed to personal-skills (cda05be). Maps #11-#13 AFK runners should load it as the per-ticket execution playbook.
- implementation-loop-builder (meta skill) created: scans a project + grills forks + drafts/validates/installs a tailored <project>-implementation-loop skill. Retro-applied: texure-implementation-loop generated (L0-L3 ladder, blackbox write-first contract, texure-lint docs-gate, evidence bundles, wayfinder stacking) at .agents/skills/ + user-level + personal-skills. Generic project-implementation-loop replaced by builder in personal-skills. AGENTS.md Skills section points at the loop skill.
- Implementation run for Wayfinder map 3 (quality rails) via wayfinder-ship skill:
  - Branch wf/13-quality-rails created off main.
  - Ticket #3 P0 landed: crates/texure-blackbox CLI runner, scenario DSL v0 parser/validator, 21 BB-* scenario definitions (15 FAIL, 6 SKIP on unstarted bridge/device, exit code 1 as write-first red contract), golden fixtures under contract/fixtures/, machine-readable JSON report verified.
  - Ticket #5 P0 landed: crates/texure-lint with bidirectional docs-gate against docs/behavior-spec.md (all 21 BB test IDs mapped) and docs/bridge-contract.md routes, scenario DSL validation, hygiene checks. Clean 0 findings report verified.
  - Ticket #10 landed: .github/workflows/ci.yml matrix workflow shell with lint, rust-test (Ubuntu + Windows), android-build clean skip probe, and release tag targets. Issue #10 closed.
  - Clippy, rustfmt, cargo test, and texure-lint gauntlet green across workspace.
  - PR opened to main, bot reviews requested, babysit active.
- Wayfinder map 4 (#20) run via wayfinder-ship: ticket #18 (texure-contract, PR merged e837129) + ticket #19 (texure-server) on branch t3/fbaa7cb6.
  - Ticket #19 landed: crates/texure-server MCP stdio server (6 frozen tools, TOML config --config/TEXURE_CONFIG/env, lazy 3s dial, WS supervisor 1s/5s/15s pushing tree_changed into wait_for with 500ms HTTP poll fallback, single-flight daemon); blackbox --target mcp-real spawns the real binary against FakeBridge with temp-config isolation (NO_CONFIG via absent path, auth_reject via wrong token); workspace member added.
  - Gauntlet green: L0 texure-lint 0 findings + clippy clean; L1 26 unit tests; L2 mcp-real 15/15 (~2.1s), --target all 36 rows: 30 passed, 6 device-skipped, 0 failed. Evidence: tmp/evidence/19/.
  - Self-review (code-review Standards+Spec + OCR): fixed contract one-liner hint (CODE: msg; hint), verbose payload = bridge envelope verbatim + bridge_url/ws_connected/http_status-only-when-real, unknown-tool/bad-args -> JSON-RPC -32602 (no fabricated bridge codes), OFFLINE/BRIDGE_STOPPED split + 401/409/5xx fallback mapping, screenshot Content-Type PNG validation, malformed-TOML tracing::warn, lld-server.md config surface + deps. Parked findings quoted on ticket #19.

## 2026-11-08 (session) — Wayfinder map 6 (#25), ticket #23 via wayfinder-ship
- Status: Done (ticket #23). Branch wf/25-map6 (single-PR mode: 2 code-changing AFK tickets < 5).
- Pre-flight: gh auth ok; OCR LLM backend DOWN (localhost:20128 refused, no API keys) => documented degraded mode: ocr delegate (rules/preview, no LLM) + CodeReviewer lane. Delegated subagent execution also unavailable (provider connection refused) => implemented in-session instead of dispatching `general` coder agents.
- Commits: bc5e8a4 docs gate (contract /recording/* rows, behavior-spec 1.7 + BB-B12..BB-B15 mapping, DECISIONS entry — schema_version stays 1, additive); 9926c2b implementation.
- Design notes: capture = Window.Callback wrapper (dispatchTouchEvent + dispatchKeyEvent + KeyEvent.Callback fallback) — the pass-through capture-view design was abandoned after discovery that nested re-entrant decorView dispatch corrupts ViewGroup touch-target state (NPE, had failing evidence). Recording routes exempt from single-flight lock (control-plane). NanoHTTPD keep-alive requires draining POST bodies or the next request line breaks ("HTTP verb {}POST unhandled").
- VERIFY: L0 pass · L1 pass (27/27 bridge, 13 new) · L2 pass (mcp-fake 14/14) · L3 parked (no device) · G1 release leak check pass.
- Lint found BB-R group naming invalid (docs-gate regex only accepts BB-[A-C]) — renumbered to BB-B12..15 rather than extending the lint surface.
- OCR unused-found: SYNTHETIC_DEVICE_ID constant existed but was never stamped onto injections; stamped at craft time this session (completes behavior-spec 1.4 marker row).
- Next in session: ticket #24 (CLI record/replay + codemode export, FakeBridge mocks, blackbox scenarios).

## 2026-11-09 (session) — Wayfinder map 6 (#25), ticket #24 via wayfinder-ship
- Status: Done (ticket #24). Same branch `wf/25-map6` (completes single PR).
- Commits: b203c1c (recording.rs exporter+replay core, record/replay CLI, FakeBridge /recording mocks, DSL actions, BB-B12..B15 scenarios+TestDefs, lint allowed-actions) + one cosmetic amend.
- TDD: red evidence tmp/evidence/red-run-24.txt (25 compile errors + fake 404 test). Replay verify-at-execute caught node-2-out-of-range in draft record_replay.json (fixture has 2 nodes) — fixed scenario, then 7/7 pass-rate 100%.
- L2 notes: FakeBridge records mutations while recording as synthetic actions (deterministic replay source); real bridge excludes agent events (verified L1/L3 in #23). mcp-real skips recording tests with reason (HTTP-only routes).
- VERIFY: L0 pass (texure-lint 0) · L1 pass (9/9 blackbox + 4/4 lint unit) · L2 pass (--target all 34/0/4-skip/6-device-skip; --target http 5/5) · L3 parked (no device) · CLI record/replay smoke pass.
- Review: self-review (OCR backend down, documented degraded mode). Remaining: checkpoint PR.

## 2026-11-12 (session) — Wayfinder map 8, ticket #27 via wayfinder subagent
- Status: Done (ticket #27). Branch wf/28-27-trace-viewer stacked on 90c3638 (tip of wf/28-26-history-store). No push, no PR (per orchestrator instruction).
- Scope: HTML trace viewer CLI + regression trend dashboard + suite-runner per-step persistence into history step_records.
- TDD: red first — 7 failing tests (trace HTML scrubber/error/self-contained/escaping, trend flaky rows, scenario-stats aggregation) captured in tmp/evidence/27/red-run.txt; then GREEN.
- Files: crates/texure-blackbox/src/trace.rs (new, HTML templates + tests), history.rs (ScenarioTrend + get_scenario_stats + tests), runner.rs (StepTrace capture through all three walk targets), main.rs (--trace/--trend/--out flags + step record wiring).
- CLI decision (DECISIONS.md): --trend (not ticket's literal --report, which was taken by the JSON report flag).
- VERIFY: L0 pass (texure-lint 0 findings, cargo fmt clean, cargo check 0 warnings; clippy unavailable on this toolchain — not installed for stable-x86_64-pc-windows-gnu) · L1 pass (21 blackbox + 26 server + 4 lint + 13 contract) · L2 pass (--target mcp-fake 14/14, step records persisted: 19 rows verified in .texure/history.db with tool names/rev/offsets) · L3 n/a (no device surface touched) · artifacts tmp/evidence/27/{trace.html,trend.html,trace-db-path.html} with zero external URLs.

## 2026-11-13 - map 28 restack complete (PR #104)
- Rebased wf/28-27-trace-viewer onto wf/28-26-history-store (5a920ab, CodeRabbit round-2 fixes). Test-region conflict in history.rs resolved by keeping both PR suites (HEAD target-filter/format/migration tests + #104 stats tests, #104 literals adapted with target: None). One stray brace + duplicate #[test] cleaned after splice.
- Restack adaptations: StepRecord.target from results[i].target (zip results/step_traces), get_scenario_steps calls pass s.target.as_deref(), --trace/--trend default DB path now args.root-relative (deferred #92 fix applied), trace.rs fixtures gain target field.
- VERIFY: L1 pass (25 blackbox + 26 server + 4 lint + 13 contract) · clippy 0 · fmt clean · L2 pass (mcp-fake 14/14) · artifacts regenerated tmp/evidence/27/{trace.html,trend.html}, trace shows mcp-fake target labels, zero external URLs.
- Pushed 9d518ff --force-with-lease. PR #104 CI 2/2 green; CodeRabbit auto-review skipped (non-default base) -> manual @coderabbitai review triggered (comment 6843369206), watching for round-1 findings. Stale trace-db-path.html artifact removed.
- PR #92: CodeRabbit link-artifact comment only, CI green on 5a920ab, no action needed.

## 2026-11-13 - map 7 CodeRabbit round-1 findings on #104 (bd906e5)
- Applied all 9 findings: flaky requires actual failure; stats+trace keyed/grouped by (scenario_id, target); error_message shown without code; skipped-only verdict; --trace accepts any existing DB file; MCP/HTTP validation returns record failing action first; HTTP tap/type record resolved params; --trend writes per-run trace-<run_id>.html artifacts and links each row to its own trace (was shared trace.html?run= which never selected another run).
- Tests: 28 blackbox (3 new: flaky-requires-failure, stats group-by-target, skipped-only verdict), 26 server, 4 lint, 13 contract all green; clippy/fmt clean; L2 mcp-fake 14/14; artifacts regenerated, per-run links verified, 0 external URLs.

## 2026-11-13 (session) — Wayfinder map 9 (#41) shipped via wayfinder-ship
- Status: Done (tickets #37-#40). Branch wf/41-blackbox-map9 off origin/main, single-PR mode (4 AFK < 5).
- Scope: write-first RED blackbox suite BB-R1..R13 (reverse tunnel handshake/auth/reconnect, gateway proxy + error propagation, Shizuku lifecycle, pairing QR + transport fallback), Group R spec rows in behavior-spec.md §3R + blackbox-plan.md, DSL actions tunnel_connect/tunnel_drop/tunnel_heartbeat/gateway_proxy/shizuku_cmd/pairing_qr/transport_resolve (runner + lint), docs-gate R-group support (regex [A-C]→[A-R] + expected-ID list), 5 contract fixtures.
- TDD: the red suite IS the deliverable; BB-R1..R13 verified RED via --target mcp ("Unsupported action in MCP test: <action>") — clean fail-until-implemented per docs/agent-test-loop.md rule 2.
- VERIFY: L0 pass (texure-lint 0 findings) · L1 pass (28 blackbox + 4 lint unit tests green) · L2 pass-red (13/13 R scenarios authored red; existing A/B/C suites untouched) · L3 n/a (no device surface; maps 10-13 implement the real targets) · FLIPS: none (write-first; flip happens when maps 10-13 land).
- Review: independent reviewer subagent + OCR both DOWN (LLM endpoint conn refused / HTTP-to-HTTPS 400). Degraded mode: mechanical self-review checklist in-context — action lists identical, 13/13 registry/plan/spec/file consistency, no false-green paths (every R scenario starts on an unknown action), no duplicate IDs, no real credentials. GREEN, zero findings, no parked items.

## 2026-11-13 (session) — map 9 PR #105 babysit, CodeRabbit round-1
- CI 7/7 green on 95da3ef; CodeRabbit review triggered manually (repo <10 stars, no auto-review).
- Round-1: 3 Minor findings. Applied 2 concrete fixes (commit fix(#41)): stale-rev refusal path in gateway_proxy_tap (BB-R5); evaluate_assertion state-predicate no longer silently passes for unhandled targets (generic targets compare last-response `state` field, fail loudly otherwise) + 3 new assertion tests (31 total). Parked 1 verbatim on ticket #40: owner-identity field for tunnel BUSY refusal — needs bridge-contract field definition, map 10 decision.
- VERIFY after fixes: L0 lint 0 · L1 31 blackbox + 4 lint green · clippy 0 · fmt clean · L2 BB-R suite still authored red.

## 2026-11-14 - map 9 PR #105 merged
- Rebase-merged into main (1ba2361 tip); all 8 commits landed. CI 7/7 green on d97f720 pre-merge.
- Branch cleanup: remote deleted by gh, local wf/41-blackbox-map9 deleted. T3 session worktree kept (session cwd, platform-managed).
- PR watcher released (handback). Maps 10-13 unblocked.

## 2026-11-14 (session) — Council Reviews Round 1 & Round 2 (Map 9 Issue #41)
- Council review convened with 3 delegates: Gemini 3.8 Flash, GLM 5.3 Flash, DeepSeek V4.1 Flash.
- Round 1 scores: Gemini 7.5/10, GLM 7/10, DeepSeek 4/10.
- Applied Round 1 fixes (commit 08d3800):
  - Guardrail scoped exceptions G6/G10 documented in docs/guardrails.md and DECISIONS.md.
  - docs/behavior-spec.md §4 and §5 updated for Group R mappings.
  - Protocol fixtures updated with reply envelopes, verify_at_execute: true, and flat arg schemas.
  - Blackbox runner: write_first flag and xfail tracking so authored-red suite does not break L2 gate.
  - docs_gate regex tightened to BB-(?:[A-C]|R)[0-9]+ with bidirectional validation.
- Round 2 scores: Gemini 10/10, GLM 8.5/10, DeepSeek 6/10.
- Applied Round 2 fixes:
  - Guardrail G11 architectural boundary and threat model documented in docs/guardrails.md and DECISIONS.md item 4.
  - Runner xfail conversion strictly restricted to feature-absent reasons so scenario I/O and syntax errors fail loudly.
  - Extracted unified record_step_context function covering gateway_proxy device_tree and tunnel_heartbeat.
  - Generic verify_expect checks nested reply objects and token_present; evaluate_assertion supports reply.state.
  - Reconciled fixtures: pairing_qr_payload.json, reverse_ws_envelope.json, transport_order.json, and shizuku_command_schema.json.
  - docs_gate reports accurate line numbers for unknown blackbox IDs.
  - Added unit tests: test_all_scenario_files_exist, test_write_first_xfail_predicate, and runner context/assertion tests.
- VERIFY: L0 pass (texure-lint 0) · L1 pass (81 unit tests passing) · clippy clean · fmt clean · L2 pass (mcp-fake 14 passed / 13 xfail / 0 failed, exit 0).

## 2026-11-14 (session) — Council Review Round 3 & Target Parity Fixes (Map 9 Issue #41)
- Council Round 3 convened: Gemini 3.8 Flash scored 8.5/10. GLM 5.3 Flash and DeepSeek V4.1 Flash hit OpenCode free usage rate limits (`Free usage limit reached`).
- Applied Round 3 fixes (commit b96c7e1):
  - Extracted `is_feature_absent(reason: Option<&str>)` in `crates/texure-blackbox/src/main.rs` matching `"Unsupported action in"` prefix (handling both `mcp-fake` and `mcp-real` runner diagnostics), `"FEATURE_ABSENT"`, and `"not yet implemented"`.
  - Added test case for `mcp-real` runner prefix in `test_write_first_xfail_predicate`.
  - Explicitly aliased `state:pairing` for `pairing_qr` and `state:transport` for `transport_resolve` in `record_step_context` in `crates/texure-blackbox/src/runner.rs`.
- VERIFY: L0 pass (`cargo run -p texure-lint` 0 findings) · L1 pass (`cargo test --workspace` 80/80 passed: 37 blackbox, 26 contract, 4 lint, 13 server) · clippy clean (`cargo clippy --workspace --all-targets` 0 warnings) · fmt clean (`cargo fmt --check`) · L2 pass (`mcp-fake` 14 pass / 13 xfail / 0 fail; `mcp-real` 15 pass / 13 xfail / 4 skip / 0 fail).

## 2026-11-14 (session) — Map 8 / Map 9 Integration & Council Fixes
- Restored Map 9 blackbox runner capabilities alongside Map 8 additions (`POST /tag`, region screenshot, hash targeting).
- Applied Council review rounds 1-3 fixes: xfail write-first tracking, threat model documentation in DECISIONS.md/docs/guardrails.md, target parity, and test suite verification.
- VERIFY: L0 pass (`cargo run -p texure-lint` 0 findings) · L1 pass (`cargo test --workspace` 80/80 passed) · clippy clean (0 warnings) · fmt clean · L2 pass (`mcp-fake` 17 pass / 13 xfail / 0 fail; `mcp-real` 17 pass / 13 xfail / 5 skip / 0 fail).

## 2026-11-19 (session) — Wayfinder queue-keeper automation (T3 scheduled task)
- Modelled on the Vela keeper (`scheduled-task:95520c19-...`): hourly sequential ship queue, one worker thread at a time, each spawned in a fresh worktree on antigravity/gemini-3.8-flash, never auto-merge.
- Created `scheduled-task:a4ecba1e-aa39-4b0a-b9b1-64e5502bc25a` bound to the "Automate Wayfinder Map Shipping" thread in the texure T3 project (00287bf2-2b94-4189-8144-b8e12b16fa30); enabled, interval 1h, first run 2026-11-19T13:34Z.
- Queue: #64 (already landed — PRs #119/#120/#122/#123/#124 merged, children #59–#63 closed; issue open, keeper will close it), then 69 → 74 → 79 → 83 → 87 → 91. Worker detection covers both `Ship Wayfinder Map N` and `Wayfinder Ship N — ...` title forms while excluding the keeper thread.
- VERIFY: task listed as enabled with correct projectId/bound thread/interval; worker-title scan returns "Ship Wayfinder Map 64" as the newest non-keeper ship thread; self-disable step carries the explicit scheduledTaskId.
- Kicked the queue manually: closed map #64 (comment + `--reason completed`) after confirming PRs #119/#120/#122/#123/#124 merged and children #59–#63 closed; spawned [Wayfinder Ship 69 — Wayfinder map 14: In-app network interception & dynamic API mocking](t3-thread://v2/1b2b1840-8750-47a4-a5cc-9ad9f5873c5b/mcp:3fba8c40-8f32-44d0-b798-47458ab66a02) on `wf/69-network-mocking` (fresh worktree off `origin/main`, antigravity/gemini-3.8-flash). Status running; the queued keeper run will see it and hold instead of re-spawning.

## 2026-11-20 (session) — Wayfinder Map 17 / #83: In-app logcat ring buffer & diagnostic query API
- Executed Wayfinder Map 17 tickets end-to-end (#80, #81, #82):
  - Ticket #80: Implemented `BridgeLogcatReader` daemon thread reading `logcat -v threadtime --pid=<own_pid>`, regex parsing date, time, pid, tid, level, tag, and message; implemented memory-safe rolling `LogRingBuffer` capped at 2,000 entries with thread-safe synchronized access.
  - Ticket #81: Implemented `GET /logs` with `level`, `tag`, `since`, and `limit` query parameters, and `DELETE /logs` buffer clear; implemented WebSocket real-time `log_error` broadcast event.
  - Ticket #82: Implemented FakeBridge endpoints for `GET /logs` and `DELETE /logs`, scenario DSL actions `logs_query` and `logs_clear`, and blackbox scenarios BB-L1 (`logs_level_filter.json`), BB-L2 (`logs_since_filter.json`), and BB-L3 (`logs_clear.json`).
- VERIFY: L0 pass (`cargo run -p texure-lint` 0 findings, `cargo clippy --workspace -- -D warnings` 0 warnings) · L1 pass (`cargo test --workspace` all passed, `./gradlew :bridge:testDebugUnitTest` 37/37 tasks green) · L2 pass (`mcp-fake` 26/26 passed including BB-L1, BB-L2, BB-L3).

## 2026-11-21 (session) — Wayfinder Map 18 / #87: Deep-link & push notification simulator
- Executed Wayfinder Map 18 tickets end-to-end (#84, #85, #86):
  - Ticket #84: Implemented `BridgeIntentDispatcher` in `android/bridge` supporting `POST /intent` with strict package scoping (`intent.setPackage(context.packageName)`), cross-package intent rejection (Guardrail G6, HTTP 400 `CROSS_PACKAGE_FORBIDDEN`), primitive extras parsing (Boolean, Int, Long, Double, String), flag resolution, category resolution (`intent.addCategory()`), activity resolution validation (`PackageManager.MATCH_DEFAULT_ONLY`, HTTP 400 `ACTIVITY_NOT_FOUND`), and tree revision bump with WebSocket `tree_changed` notification. Added unit tests in `BridgeIntentDispatcherTest`.
  - Ticket #85: Implemented `BridgeNotificationSimulator` in `android/bridge` supporting `POST /notification/simulate` with auto-creation of debug channel `texure_debug_channel` (IMPORTANCE_HIGH), Android 13+ (API 33+) permission gate (`NOTIFICATIONS_DISABLED`, HTTP 403), pending intent attachment, tagged notification isolation (`BRIDGE_NOTIFICATION_TAG`), and required-parameter `DELETE /notification?id=<int>` cancellation (HTTP 400 on missing ID). Added unit tests in `BridgeNotificationSimulatorTest`.
  - Ticket #86: Implemented FakeBridge mock endpoints for `POST /intent`, `POST /notification/simulate`, and `DELETE /notification` in `crates/texure-blackbox/src/fake_bridge.rs` with channel fallback, active notification tracking, and error parity; added HTTP client methods to `client_http.rs`; added scenario DSL actions `intent_dispatch`, `notification_simulate`, and `notification_cancel` in `scenario.rs`, `runner.rs`, and `texure-lint/src/scenario_dsl.rs`; authored blackbox scenarios BB-D1 (`deep_link_intent.json`), BB-D2 (`notification_simulate.json`), and BB-D3 (`cross_package_intent.json`).
  - Docs gate: Added Group D to `docs/behavior-spec.md` (§3D), `docs/bridge-contract.md` (canonical error table: `CROSS_PACKAGE_FORBIDDEN`, `ACTIVITY_NOT_FOUND`, `NOTIFICATIONS_DISABLED`), and `crates/texure-lint/src/docs_gate.rs`.
- Council Review (3 delegates: Gemini 3.8 Flash, Hy4 Flash, DeepSeek V4.1 Flash):
  - Round 1: Gemini 3.8 Flash (7/10), Hy4 Flash (6/10), DeepSeek V4.1 Flash (7/10) → Requesting Changes.
  - Remediations: Android 13+ permission gate (403 `NOTIFICATIONS_DISABLED`), channel fallback strictly to `texure_debug_channel`, required `id` on DELETE (400 on missing), notification isolation tag (`texure_bridge_notification`), single-flight lock & device readiness on notification routes, `categories` array parsing, FakeBridge parity & active notification tracking, sample app runtime permission request and deep link intent filter.
  - Round 2: Gemini 3.8 Flash (**10/10** — Satisfied), Hy4 Flash (**8.5/10** — Satisfied), DeepSeek V4.1 Flash (7/10 → requested 4 refinements on device-fake cancellation parity, contract/fake ID validation, and activity resolution).
  - Round 3 Fixes:
    - Implemented active notification ID tracking in `BridgeNotificationSimulator` ensuring real bridge returns `cancelled: false` on unknown/duplicate IDs, achieving complete parity with `FakeBridge` and blackbox assertions.
    - Updated `docs/bridge-contract.md` documenting optional `id` parameter on `POST /notification/simulate` and unknown-ID `cancelled: false` behavior on `DELETE /notification`.
    - Added strict positive integer validation on `id` in both `BridgeNotificationSimulator` and `FakeBridge` (400 `BAD_REQUEST` on invalid/non-positive ID) with 4 new unit tests in `BridgeNotificationSimulatorTest` and step 4 in `notification_simulate.json`.
    - Replaced substring heuristics in `FakeBridge` with manifest route table resolution (`texure://sample` / `app://example`), and aligned BB-D1 step 3 to `texure://unregistered/nowhere`.
  - Round 3: DeepSeek V4.1 Flash (7/10 → requested raw-type ID validation preventing string coercion/float truncation and exact scheme+host route matching).
  - Round 4 Fixes:
    - Raw-type validation for `id` in `BridgeNotificationSimulator` and `FakeBridge`: strictly accepts only integer types in `1..Int.MAX_VALUE`, rejecting string coercion (e.g. `"5"`), float truncation (e.g. `5.5`), and 32-bit overflows (`3000000000L`). Added tests `testSimulateWithCoercedStringIdReturns400`, `testSimulateWithFloatIdReturns400`, and `testSimulateWithOverflowIdReturns400`.
    - Exact URI scheme and host matching via `reqwest::Url` parser in `FakeBridge` (`scheme == "texure" && host == "sample"` or `scheme == "app" && host == "example"`), rejecting host mismatches such as `texure://sampleevil/x`.
    - Registered `app://example` intent filter in `android/sample/src/main/AndroidManifest.xml` alongside `texure://sample`, and updated `docs/bridge-contract.md` examples. Added test `testHostMismatchReturns400ActivityNotFound`.
  - Round 4: DeepSeek V4.1 Flash (8/10 → requested L2 blackbox scenario coverage for host-collision and strict-id validation).
  - Round 5 Fixes:
    - Added host-collision verification to BB-D1 (`deep_link_intent.json`): step testing `texure://sampleevil/x` -> 400 `ACTIVITY_NOT_FOUND`, verifying FakeBridge route table host matching.
    - Added strict-id and custom-id verification to BB-D2 (`notification_simulate.json`): steps testing string id `"5"` -> 400 `BAD_REQUEST`, float id `5.5` -> 400 `BAD_REQUEST`, and valid custom id `42` -> `ok: true, id: 42`.
- VERIFY: L0 pass (`cargo run -p texure-lint` 0 findings, `cargo clippy --workspace --all-targets -- -D warnings` 0 warnings, `cargo fmt --check` clean) · L1 pass (`cargo test --workspace` 75/75 passed, `./gradlew :bridge:testDebugUnitTest` 37/37 tasks green, 137 tests) · L2 pass (`mcp-fake` 29/29 passed including BB-D1, BB-D2, BB-D3).
- PR: PR #130 (`https://github.com/parth5012/texure/pull/130`) on branch `wf/87-deeplink-notification-sim`.

## 2026-12-09 (session) — Map #163 council Round 2 low findings (PR #470)
- Council R2: Gemini 4 Hydrogen 9/10 SATISFIED, SubQ Savant 1.4 Free 9/10 SATISFIED; Hy4 Flash Free + DeepSeek V4.1 Flash Free failed on OpenCode free quota (both SATISFIED in R1); Seaglass Alpha Free R2 did not return.
- Fixed R2 lows: `BridgeService.registerMdns` now guards synchronous-early `onRegistrationFailed` (no clobbered warning, no stale registration retained) and ignores stale callbacks from superseded registrations via identity check under `mdnsLock`; `stopBridge()` stops a preserved recording when `server == null`; `getRecordingController()` stays non-null while a preserved recording is active; `DECISIONS.md` symbol corrected to `resolve_transport_excluding_any_with_kind`. Added `bridgeService_handlesSyncAsyncAndStaleMdnsFailuresAcrossGrantedAndDenied` + recording-preservation assertions in `LanPermissionCheckerTest`.
- VERIFY: `:bridge:testDebugUnitTest` (incl. new tests) + `:sample:checkTexureReleaseLeakRelease` + `:sample:assembleRelease` BUILD SUCCESSFUL. `:bridge:lintDebug` fails on pre-existing `SuspiciousIndentation` in untouched `TexureNetworkInterceptor.kt:49` (present on `main` commit `47a45f1`; CI Android job runs `assembleDebug`, not `lintDebug`) — not introduced by this branch.
- Council R3 dispatched to all five named members on the post-fix diff; PR #470 updated, not merged.
- Council loop completed 2026-12-10: Hy4 Flash Free 9/10 SATISFIED, DeepSeek V4.1 Flash Free 9/10 SATISFIED, SubQ Savant 1.4 Free 9/10 SATISFIED, Seaglass Alpha Free 9/10 SATISFIED (R4 re-check; scratch reproducer fails pre-fix, passes at head). Gemini 4 Hydrogen R2 was 9/10 SATISFIED; its R3/R4 re-checks were quota-blocked (Antigravity individual quota, resets ~57h from 2026-12-10) — its sole R2 low (mDNS sync-failure race) is fixed and independently verified by the other four members.
- Post-R3 fixes: collision-resistant MCP client_id (128-bit CSPRNG, fail-fast), structured 403 error.code parsing, Companion proxy GET query forwarding, FakeBridge LAN-denial ordering, frozen-27 docs, blackbox-plan BB-R18..R20 rows, recording preservation across permission restarts/failed restarts/manual retries/onDestroy with a real captured tap asserted in export. Parked verbatim on PR #470 cannot-fix-in-scope items: cross-instance recording persistence after explicit stop/destroy; MCP-disconnect ownership release (60s idle bound); caller-controlled X-Texure-Client-Id (debug bridge only).
- VERIFY at head `3728ad7`: CI all 7 checks passed; locally texure-lint 0, clippy clean, texure-server 98/98, texure-blackbox 88 passed/0 failed, companion 18/18, `:bridge:testDebugUnitTest` 163/163. PR #470 NOT MERGED.

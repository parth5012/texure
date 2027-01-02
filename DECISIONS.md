# Decisions Log

Append-only. One entry per decision: what, why, alternatives, what triggered it.

---

## 2026-10-30 (behavior spec, grilling round 3)

**Tree source: own view-hierarchy traversal only.** No accessibility service. Verified VelaVoice is Expo/React Native, which renders real native views, so generic traversal covers the first target. Compose = first parked framework adapter. Weak RN ids accepted; spike 1 judges them live.

**Foreground contract: refuse with `APP_NOT_FOREGROUND` + hint.** Bridge never auto-launches its own Activity (Android 10+ background-start rules + MIUI). Agent must bring the app forward as an explicit step.

**Screen state + human steering.** Screen-safe `FLAG_KEEP_SCREEN_ON` debug overlay while a client is active; screen-off and device-lock are hard refusals (`SCREEN_OFF`/`DEVICE_LOCKED`). Human physical touch during agent session ALWAYS wins: cancels injection, bumps rev, surfaces `HUMAN_STEERING` so the agent re-plans. Synthetic injections carry a marker deviceId to make this detectable.

**Tree shaping: interesting nodes + depth cap 12.** clickable/editable/scrollable/text/bearing containers only. Full trees rejected to protect agent token budgets.

**Error surface: one-line `CODE: message` + hint, with opt-in full JSON via `verbose:true` tool param.** Server daemon never dies from tool errors.

**Token lifecycle: stable per install.** Generated on first boot, stored, survives reboots/rebuilds. Manual rotation only (overlay button). Per-install and daily rotation rejected.

**Server config: TOML at standard config dir + `TEXURE_*` env overrides.** JSON-only and env-only rejected.

**Concurrency: single-flight lock.** Second MCP client gets `BUSY` + owner identity. Lock released on disconnect or 60s idle.

Full observable behavior table + shared state machine: [docs/behavior-spec.md](docs/behavior-spec.md).

## 2026-10-30 (spike placement correction)

**Spike code lives only in texure.** VelaVoice never receives test scaffolding. Spike 1 (mechanism proof) runs in `texure/android/bridge` + `texure/android/sample`, app on-device. Spike 2 (integration proof) publishes the bridge AAR to `mavenLocal` and adds one dependency line to VelaVoice's debug build, manually simulating the plugin. Rationale: throwaway code inside a product repo is future deletion work, and the product's core bet IS the one-line integration, so it should be exercised first, not last.

## 2026-10-30 (LLD grilling, round 2)

**Staleness guard: revision counter.** `/ui-tree` returns `rev`; `/tap` and `/type` must echo the rev they acted on. Bridge refuses on mismatch with `NODE_OUTDATED`; the agent re-fetches. Alternatives cut: resolve-late (silent wrong taps), re-fetch-on-tap (still racy), semantic hash (extra identity machinery for v1).

**Sync semantics: explicit `wait_for` MCP tool backed by WebSocket push.** 6 tools total now. Transport is WS (`tree_changed {rev}` pushed from bridge); webhook rejected for v1 because the PC is a NAT'd listener. `wait_for` timeout returns `ok:false` + one fresh `/ui-tree` snapshot so the agent can re-plan. Agent-layer polling is banned by design.

**Bridge process shape: debug-only foreground service.** Survives agent-driven backgrounding mid-flow. Autostart-on-boot rejected (MIUI autostart pain, parked).

**Pairing: in-app debug overlay, QR code deferred.** Dev copies URL + token once into MCP server config. QR is future polish.

**First milestone flow: login or simple text flow on VelaVoice.** Chosen over voice round-trip on past experience; voice path has more async to chew.

---

## 2026-10-30 (device runbook, LLD round 6)

**Form: executable checklist doc.** docs/runbook-device.md; every step carries probe command + expected output; pure-script verification rejected (MIUI battery dialogs are GUI-only).

**Structure: one-time vs per-session split.** A = MIUI hardening (battery No restrictions, autostart, recents lock, dev options, stays-alive), repeat trigger = MIUI update/app reinstall/reset. B = ordered ladder B0→B7 (device up → same network probe → app install → overlay probe → server connect → injection probe → flow). Straight-to-flow rejected: every red run would burn time rebuilding the ladder.

**Network doctrine: home WiFi + hotspot fallback.** Same-subnet ping is the network gate; no reply = phone hotspot with documented cost (PC loses internet). Home-WiFi-only rejected on AP-isolation debug risk.

**ADB position re-confirmed: setup-only inside the runbook** (install + logcat during sessions), never a runtime requirement; target is removal once pairing overlay covers install-less flows (product-claim guard, G4).

**App source: both paths documented, v1 = source path A** (assembleDebug + adb install from D:\work\projects\VelaVoice); plugin/mavenLocal path joins when #2 lands.

**Evidence bundles mandatory per red run** (logcat tail + screenshot + tree dump + step.md + issue), folder contract named in the runbook.

Full runbook: [docs/runbook-device.md](docs/runbook-device.md).

---

## 2026-10-30 (custom linters, grilling round 4)

**Lint surface: docs + code.** texure's top silent-failure mode is doc/code drift, so lints cover both. Class D (docs/contract/scenarios) = Rust crate `texure-lint` (serde); Class C (code anti-patterns) = ast-grep YAML rules indexing guardrails.md G1/G4/G5/G6, except release-leak final say stays with the Gradle-plugin check.

**Executor: perfgym dogfood, time-boxed 2 weeks.** Rules are portable YAML so perfgym's linter and plain `sg scan` are interchangeable executors; adoption criteria: runs full ruleset, stable exit codes, sg-baseline parity. No hard dependency on perfgym's version. Semgrep rejected (overlaps ast-grep capability, extra toolchain), detekt customs rejected (heavier per-language authoring).

**Severity: FAIL/WARN tiers.** Guardrail + contract + scenario-schema breaks = FAIL (nonzero exit). Doc freshness = WARN. Single orchestrator entrypoint (`texure-lint`) merges both engines into `lint-report.json`, parsed nightly into issues.

**Scope freeze v1:** docs-gate + scenario DSL + hygiene + fixture checks + 3 guardrail rule families. Architecture/lint defers (A6 token budget already enforced by blackbox; no duplicate).

**Where it runs:** CI job first in matrix + local; nightly cron opens issues from `lint-report.json`.

**Rule home:** in-repo `lint/ast-grep/`; rules versioned with the codebase they guard.

Full plan: [docs/linting-plan.md](docs/linting-plan.md).

---

## 2026-10-30 (CI/CD + distribution, LLD round 5)

**Rust dist: prebuilt + cargo.** Release-tag cross-builds (windows-msvc/linux-gnu/apple-darwin) + checksums on gh release; `cargo install --locked` secondary; quickstart shows prebuilt first. Semver, breaking MCP contract change = major.

**Android dist: mavenLocal + in-repo examples/.** No separate quickstart repo v1 (user call: convenience vs overhead; parked to Later with "secret repo" fallback). JitPack/Plugin Portal/Central = not-doing until post-spike.

**Nightly device runs: T3 Code scheduled tasks** own the schedule, run on this PC, FAILs open issues via gh. GitHub Actions has no device role (LAN-only). Not cron-system, not Task Scheduler — user preference for T3-native scheduling.

**Merge gates: lint + rust-test are gates;** android-build becomes a gate when plugin code lands. ubuntu+windows per PR (windows = ship platform, must stay green); mac at release tag only. Nightly never a gate.

Full LLD for the bridge itself plus the 8 decisions behind it: [docs/lld-bridge.md](docs/lld-bridge.md).

---

## 2026-10-30 (LLD A: bridge internals, grilling round 7)

Eight decisions, full detail in [docs/lld-bridge.md](docs/lld-bridge.md):

1. **Engine: NanoHTTPD + websocket module.** Route logic lives in the bridge core; engine swappable. Ktor rejected (dep-tree weight for debug-only), hand-rolled rejected (HTTP + RFC 6455 correctness risk).
2. **Threads: serial bridge worker.** All mutation verbs FIFO on one background thread; `sendPointerSync` runs directly (non-main-thread research law), `dispatchTouchEvent` replay + tree capture hop to main via Handler + result latch with 1s timeout. One concurrency contract at behavior-spec level.
3. **Injection seam: coords-in adapter.** Tree layer resolves index→coords; adapter is window-physics only (`tap/swipe/text/key`); `sendPointerSync`→`dispatchTouchEvent` auto-fallback frozen inside; no agent-visible mode knob.
4. **Overlay: activity-scoped debug view.** Zero user grants (no `SYSTEM_ALERT_WINDOW`); service notification carries status while backgrounded; FGS started only from foreground context. MIUI settings-maze avoided by construction.
5. **FGS type `specialUse`** with honest debug-bridge description. `dataSync` rejected — Android 15's 6h cap would kill long sessions.
6. **Port fixed `8765`, fail loud.** `SO_REUSEADDR`; bind conflict stops the service with `PORT_IN_USE`; no fallback range (silent config drift worse than loud failure). Port bullet marked resolved here and removed from ticket #7's scope.
7. **Token: plain app-private SharedPreferences, `allowBackup=false`.** Attacker model: other apps + LAN peers only. `EncryptedSharedPreferences` rejected (deprecated androidx crypto, MIUI Keystore quirks, no new attacker covered). Rotation-only semantics preserved.
8. **Stop = abort.** User Stop closes sockets immediately, in-flight job cancelled at step boundary; candidate code `BRIDGE_STOPPED` handed to ticket #7's error-table freeze. Uninstall/force-stop cost zero code.

Feeds: #1 (spike implements this), #4, #7, #8, #9.

---

## 2026-10-30 (LLD E: contract freeze leftovers, grilling round 8)

Five decisions, detail in bridge-contract.md:

1. **Mid-press recovery: verify-at-execute.** Mutations re-traverse the tree at dispatch and check the identity chain at the referenced index; mismatch ⇒ `NODE_OUTDATED`. Blind-tap hole closed without new id machinery; semantic-hash ids stay ROADMAP (round 2 rationale unchanged: same recovery UX, extra machinery).
2. **`wait_for` grammar frozen: `{where: text|tag|visible|hidden, value, timeout}`.** Case-insensitive contains for text, exact for tag, `hidden` = the negative predicate. Int seconds, default 10, cap 30. No and/or composition, no subtree scope, no `enabled` (agents already see per-node state; agents chain calls).
3. **Error table frozen: 16 codes + `WAIT_TIMEOUT` non-error row.** `APP_BUSY` deleted — `BUSY` wins (contract draft said both; one authority, no aliases). Statuses: 401/409/400 + conn-reset for `BRIDGE_STOPPED`. Hints frozen in-table.
4. **Authority: the table lives only in bridge-contract.md §Error shape.** Ground contract rule: behavior rows cite codes but never re-list them; `texure-lint` regex-parses the markdown rows (uppercase-snake, orphan check, every code referenced by ≥1 behavior row/scenario). A3's taxonomy updated to match.
5. **Node shape gains `cd` (contentDescription, nullable, additive — schema_version stays 1).** RN icon-only buttons become addressable. Security annotations: NOT exposed (own-app tree only). `scale` default `0.5` frozen into /screenshot. All four contract open questions closed.

Feeds: #1 (spike implements against frozen contract), #3 (A3 taxonomy + scenario grammar), #5 (docs-gate parses the table), #8 (error-map cross-references this table).

---

## 2026-10-30 (earlier planning rounds)

**Product scope: devs test their OWN apps.** In-app bridge model. Generic any-app control is explicitly cut.
*Why:* Kills the Xiaomi/INJECT_EVENTS problem by construction; defines a shippable product (one Gradle line) instead of a fragile universal controller. *Alternative cut:* accessibility APK sidecar / HID emulation; abandoned because vendor security makes them whack-a-mole.

**First target: VelaVoice** (Gradle Android project).
*Why:* Real first client for the seam; Gradle plugin story is natural. Expo/RN config plugin is a future adapter if needed.

**Framework support: Gradle (Android) v1; Rust-built apps on adapter roadmap.**
*Why:* Gradle covers VelaVoice now. Rust adapter (Tauri etc.) is a future implementation behind the same transport seam. Two plugin ecosystems in v1 was rejected (doubles surface, muddies interface).

**Server language: Rust** for the MCP server.
*Why:* Single static binary, ~15-20MB RAM, cross-platform. Fits the 6GB-RAM desktop constraint. Alternatives (TS/Node server) rejected on footprint and distribution friction. Note: OpenCode context briefly contradicted itself on this; resolved toward Rust.

**Agent seam: MCP over stdio.**
*Why:* OpenCode is the day-one client; stdio MCP is natively consumable by OpenCode, Claude Code, Cursor, etc. Streamable-HTTP parked.

**Transport: LAN HTTP/WS with token auth for v1.** Wireless via adb pairing, Tailscale, WireGuard: parked as later adapters at the same seam.
*Why:* v1 must not build infra. Phone and PC share a network is an acceptable documented constraint; error message explains failures.

**Adoption seam: Gradle plugin, debug-builds-only enforced.**
*Why:* One line for the dev is the difference between adoption and abandonment. Release leak would be a security incident, so the plugin fails builds, not just warns.

**First milestone: "one app, one flow."**
*Why:* Forced pick after "a mix of these" got rejected in grilling. Two weeks: spike injection mechanism, hand-wired bridge, MCP server + 4 tools, agent completes one real VelaVoice flow over LAN unattended. Gradle plugin built only after the spike proves injection.

**Product stance: OSS, MIT, free.**
*Why:* Adoption and portfolio/internship positioning now; monetization can be layered later without breaking an MIT core.

**Xiaomi any-app workarounds (HID/AOA, accessibility APK, scrcpy+xdotool): explicitly cut.**
*Why:* Not needed once the bridge runs in-process. Research report methods 2-4 parked; Method 1 (in-app bridge) IS the product.

**Naming: `texure`.** First working name was `devhand`, scrapped in discussion. `texure` is a coined word and we own that story. Renaming later is still cheap at this stage.

---

## 2026-10-31 (Spike 1 & Crash Capture implementation, issues #1 & #4)

1. **Spike 1 bridge architecture implemented in `android/bridge` and `android/sample`:**
   - Server: Embedded NanoHTTPD + NanoWSD on fixed port 8765.
   - Worker: Single-thread serial execution for mutation verbs with verify-at-execute identity checks to avoid race conditions.
   - Injection: `DefaultInjectionAdapter` with `sendPointerSync` primary and `dispatchTouchEvent` fallback on decor view, recycling all MotionEvent instances.
   - Extractor: `BridgeTreeExtractor` with depth cap 12, interesting nodes filtering, and stable resource-id resolution.
   - Overlay: Activity-scoped debug overlay with token rotation and manual controls.
   - Guardrail G1 verification: Strict verification that release builds (`:sample:assembleRelease`) contain 0 bridge classes or references.

2. **Crash/ANR capture implemented (ticket #4):**
   - Uncaught exception handler registered during bridge initialization.
   - Crash bundle exported to app-private storage: timestamp, stack trace, last known ui-tree, last bridge actions, and build info.
   - Contract addition `GET /last-crash` returns newest crash bundle (HTTP 200) or standard error envelope (HTTP 404).
   - Overlay surfaces last crash status directly in-app.

---

## 2026-11-01 (LLD C: MCP server internals, grilling round 9, issue #8)

1. **MCP SDK Choice: Hand-rolled Stdio JSON-RPC 2.0.**
   - *What:* Minimal asynchronous loop over stdin/stdout via `tokio` and `serde_json`.
   - *Why:* Zero bloat, ~4-6MB static binary, fast compile, fits 6GB desktop constraint, perfectly matches the 6 frozen tools.
   - *Alternatives cut:* `rmcp` SDK (heavier deps, slower compile, excessive abstractions for fixed tools).

2. **Config Schema: Hybrid Top-Level + Profiles.**
   - *What:* Flat `url`, `token`, `timeout_secs` top-level keys for v1 single-device simplicity, with an optional `active_profile` and `[profiles.<name>]` table reserved for multi-device.
   - *Why:* Zero friction for single-device while eliminating future migration breaking changes when multi-device lands.

3. **Reconnect & Mid-Call Strategy: Lazy HTTP + Background WS Backoff.**
   - *What:* Background tokio supervisor manages WS connection with 1s->5s->15s backoff; tool calls dial HTTP lazily with a 3-second timeout.
   - *Why:* Server daemon never blocks or terminates on device disconnect; mutating calls fail-fast with `OFFLINE` if unreachable, while `wait_for` falls back to 500ms HTTP polling when WS flaps.

4. **Crate Workspace Structure: Shared `texure-contract` Crate.**
   - *What:* Split into `crates/texure-contract` (shared wire types/errors), `crates/texure-server` (stdio MCP binary), `crates/texure-blackbox`, and `crates/texure-lint`.
   - *Why:* Strict single-source-of-truth for Rust data types, eliminating duplication between server, blackbox tester, and lint crates.

Full LLD for server internals: [docs/lld-server.md](docs/lld-server.md).

---

## 2026-11-01 (LLD B: Gradle plugin mechanics, grilling round 10, issue #9)

1. **Debug-Only Wiring: Debug ContentProvider (`TexureInitProvider`).**
   - *What:* Automatic registration of `Application.ActivityLifecycleCallbacks` on debug builds.
   - *Why:* Zero user code in target apps (honoring Guardrail G2), automatic overlay attachment to active Activities, and 100% stripped in release builds.
   - *Alternatives cut:* Bytecode transformations (fragile across AGP versions) and custom Application subclasses (violates zero-code-change requirement).

2. **Release Leak Enforcement: Dedicated `checkTexureReleaseLeak` Task.**
   - *What:* Inspection task attached to release build pipeline scanning resolved compile/runtime classpaths and merged manifest for `com.texure:bridge`.
   - *Why:* Guarantees hard build failure if bridge code leaks into release variants (Guardrail G1).

3. **Plugin Identity & Distribution: `com.texure.bridge` published to `mavenLocal`.**
   - *What:* Single Gradle plugin ID published via `publishToMavenLocal`, usable in both Groovy DSL and Kotlin DSL target projects.

Full LLD for Gradle plugin: [docs/lld-plugin.md](docs/lld-plugin.md).

---

## 2026-11-01 (Spike 2: VelaVoice on-device integration proof, issue #2)

1. **Auto-Initialization Seam: `TexureInitProvider`.**
   - *What:* Implemented `TexureInitProvider` (`ContentProvider`) in `android/bridge` registering `Application.ActivityLifecycleCallbacks` and auto-booting `BridgeService` upon first Activity resume.
   - *Why:* Proves Guardrail G2 in practice on a real third-party target application (`velaboard` / VelaVoice): exactly zero Kotlin/Java lines added to target app code.
   - *Alternatives cut:* Manual `TexureBridge.init(this)` call in target Application class (violates zero-code rule).

2. **Target App Seam: `debugImplementation` + MavenLocal Repository Filter.**
   - *What:* Integrated via a single `debugImplementation("com.texure:bridge:0.1.0")` line in target module and whitelisted `com.texure` group in root `mavenLocal`.
   - *Verification:* Verified on physical Xiaomi device (`IBFUSOZHCYJJ99JZ`, Android 15 / SDK 35): `/ui-tree` extraction, own-window tap injection on "Rotate Token" button, token rotation, and screenshot capturing executed cleanly without `SecurityException`.

---

## 2026-11-02 (Guardrail ast-grep rules & perfgym dogfood evaluation, issue #5)

1. **Guardrail ast-grep Rules: `lint/ast-grep/` (G1, G4, G5/G6).**
   - *What:* Authored declarative AST pattern rules in `lint/ast-grep/`:
     - `g1-release-leak.yml`: Tripwire detecting `com.texure.bridge` imports in non-debug or release source sets outside `android/bridge`.
     - `g4-no-adb-system-exec.yml`: Flags any `Runtime.getRuntime().exec` or `ProcessBuilder` shell calls.
     - `g5-g6-forbidden-injection.yml`: Detects `injectInputEvent`, reflection method lookup of `injectInputEvent`, and `AccessibilityService` inheritance outside `android/bridge/injection/`.
   - *Why:* Mechanically prevents architecture regressions and guardrail violations prior to CI/device execution.

2. **Perfgym Dogfood Evaluation & Executor Fallback Seam.**
   - *What:* Evaluated perfgym CLI (`node perfgym.js lint`) against texure's Kotlin codebase per the 2-week time-boxed dogfood policy in `docs/linting-plan.md`.
   - *Finding:* Perfgym v0.1 embeds `@ast-grep/napi` (0.51.0), which only compiles Tree-Sitter grammars for TS, JS, TSX, HTML, and CSS in-process. When presented with Kotlin AST rules, perfgym throws `Error: kotlin is not supported in napi`.
   - *Outcome:* Adopted the documented fallback policy with zero rule rewrites. `texure-lint` runs `ast-grep scan --json`, then `sg scan --json` when `sg` is ast-grep, then `npx -y -p @ast-grep/cli ast-grep scan --json`. It does not run perfgym.
   - *Report contract:* `texure-lint` unifies Class D (docs/DSL/hygiene) and Class C (ast-grep guardrails) into a single unified `lint-report.json`.


---

## 2026-11-05 (Rust MCP server: texure-server + blackbox mcp-real, issues #18/#19)

1. **Config surface: `--config` flag + `TEXURE_CONFIG` env.**
   - *What:* `texure-server` resolves its TOML via `--config <path>` CLI flag → `TEXURE_CONFIG` env → OS default dir (`~/.config/texure/config.toml`). Malformed/unreadable files log a `tracing::warn` and fall back to defaults instead of crashing the daemon.
   - *Why:* Blackbox mcp-real needs deterministic per-run config isolation (temp files / deliberately-absent paths for NO_CONFIG).

2. **Protocol-level vs tool-level error split.**
   - *What:* Unknown tool names and malformed `tools/call` arguments return JSON-RPC `-32602 Invalid params` errors (protocol level); bridge failures stay inside `CallToolResult` with `isError: true` and the frozen 16 error codes. Matches the fake MCP server's existing semantics.
   - *Why:* Fabricating bridge codes (e.g. `NODE_OUTDATED`) for a client's own argument mistakes conflates agent error with device state; MCP spec puts malformed requests at protocol level.

3. **Contract one-liner carries the hint.**
   - *What:* `ErrorCode::formatted_single_line` now emits `CODE: message; hint` (was `CODE: message (hint: ...)`); fake MCP server aligned to the same format.
   - *Why:* Guardrail #8 / LLD §4.2: the agent remediation hint must always be present, including the single-line non-verbose error path.

4. **Verbose error payload: bridge envelope verbatim + connection context.**
   - *What:* `verbose: true` error results return the bridge error envelope verbatim (when the bridge sent one) plus `bridge_url`, `ws_connected`, and `http_status` only when the server actually got an HTTP response (LLD §4.2 "—" rows omit the field).
   - *Why:* Server-origin errors must not fabricate an `http_status` that never happened.

5. **Transport-failure code mapping.**
   - *What:* Connect/timeout failures → `OFFLINE` ("device unreachable"); connection dying mid-response → `BRIDGE_STOPPED` ("connection died mid-action"). Non-envelope HTTP fallback: 401→`AUTH_FAILED`, 409→`BUSY`, 5xx→`BRIDGE_STOPPED`, other→`INJECT_FAILED`. Screenshot responses with non-`image/png` Content-Type → `CAPTURE_FAILED`.
   - *Why:* `NODE_OUTDATED` as the generic HTTP fallback was wrong (it means tree rev staleness); transport semantics needed their own mapping.

## 2026-11-07 (Workflow recording: bridge-side observer + HTTP control routes, map #6 ticket #23)

**Recording lives in the bridge as a passive own-window observer controlled by HTTP routes, NOT as a 7th MCP tool.** The 6-tool freeze (G7) holds: `POST /recording/start|stop`, `GET /recording/export`, `DELETE /recording` are the control surface, matching the grilling decision of 2026-11-02 (overlay button + HTTP endpoints). The observer attaches a pass-through sibling under the overlay bar on the app's own decorView and never consumes touch; agent-injected synthetic events (marker deviceId) are excluded so traces record human-originated interaction only. Contract addition is additive; `schema_version` stays 1. New error code `RECORDING_IDLE` added to the single error table. Alternatives rejected: accessibility-event capture (forbidden, G5), MCP tool access (tool freeze), MediaProjection (own-window law).

## 2026-11-09 (Semantic node hashes + hash targeting, map #8 ticket #29)

**Frozen wire definition: `hash` = FNV-1a 64-bit hex (16-char lowercase) over (ancestor path, stable tag/resource id, text snippet ≤1024 chars, class name); bounds/index/rev excluded.** `UiNode.hash` is additive nullable under `schema_version` 1 (legacy bridges without `hash` deserialize to `None`; Rust `skip_serializing_if None`). `/ui-tree` subtree queries now preserve full-ancestry path so subtree-obtained hashes resolve against the full-tree verify pass. Verify-at-execute order: `rev` guard → index-on-hash-match → tree-wide `hash` resolve → `NODE_OUTDATED`. MCP `tap`/`type` gained an optional `hash` param (inputSchema shape change) — 6-tool list untouched (G7 count holds), treated as DECISIONS-gated additive change per `cd` precedent; `schema_version` bump waived per map #36 decision. Alternatives rejected: sibling-index/bounds-in-hash (unstable under non-structural insertion), `cd` in hash (ticket input list omits it; twin collisions accepted, first-match wins), new MCP tool (freeze).

## 2026-11-12 (HTML trace viewer + regression trend, map #8 ticket #27)

**CLI naming: `--trace <run-id|db-path>` and `--trend` with shared `--out`, not the ticket's literal `--report` for the trend report.** `--report` was already the suite-run JSON report path; repurposing it as a bool would break the existing contract. `--trend` renders the regression dashboard, `--trace` the per-run trace viewer; both default to the zero-config `.texure/history.db`. `--trace` accepts a run ID or a history DB file path (renders that DB's newest run). Trace/trend HTML are hand-rolled single-file templates (string constants + `.replace()`, no template crates) with data as embedded JSON (`<`/`>`/`&` escaped so the payload cannot break out of the script tag). Step persistence fills the existing `step_records` table from PR #92's schema — additive only, `schema_version` untouched, no behavior-spec row touched. Step data stores only what actually executed: transport failures record an error envelope step; `mcp_handshake` records one step with `tools_count`; expect mismatches fold `EXPECT_MISMATCH` + full response into the step's result JSON.

---

## 2026-11-14 (Wayfinder Map 9: write-first red blackbox suite for remote companion & Shizuku gateway, issue #41)

1. **Write-First Group R Test Contract (BB-R1..BB-R13).**
   - *What:* Established write-first RED blackbox test suite standing for the entire remote mobile companion, Shizuku gateway, and reverse WebSocket tunnel ecosystem (BB-R1..BB-R13). Authored red prior to feature implementation in Maps 10–13, adhering to core TDD build order.
   - *Why:* Locks in the protocol envelopes and observable behavior rows before server and companion code is written.

2. **Scoped Exception to Guardrails G6 & G10 for Shizuku Remote Lifecycle Bootstrap.**
   - *What:* Formalized a strictly scoped architectural exception to Guardrail G6 (no injection outside own windows) and G10 (no interaction when screen is off/locked):
     - Shizuku integration is authorized exclusively for remote companion lifecycle management: remote `wake` and `keyguard_dismiss` (BB-R7), cold app start via `am start` (BB-R8), and runtime permission auto-grant via `pm grant` (BB-R9).
     - System-level `input tap` injection (BB-R10) is permitted solely for system permission dialogs outside the target app's window hierarchy when operating headlessly under agent control.
   - *Why:* Remote physical devices running unattended tests require bootstrap mechanisms to power on, unlock, start the target app, and dismiss OS-level permission dialogs that in-app view hierarchy injection cannot reach.
   - *Alternatives rejected:* Accessibility service (permanently banned by G5; MIUI kills services), adb runtime daemon (violates G4).

3. **Group R Naming & Capability Elevation.**
   - *What:* Reverses the temporary map 6 restriction that limited test groups to `BB-[A-C]`. Group R is elevated to a first-class capability group representing remote transport, companion gateway, and Shizuku lifecycle bootstrap. `docs_gate` linter regex explicitly updated to `BB-(?:[A-C]|R)[0-9]+`.
   - *Why:* Remote companion capabilities constitute a distinct architectural domain from local MCP server (Group A), in-app bridge internals (Group B), and injection mechanics (Group C). Elevating Group R enables clean separation of protocol boundaries without polluting core in-app test suites.

4. **Architectural Scoping of Guardrail G11 (Reverse WebSocket NAT Traversal for Remote Companions).**
   - *What:* Formalized network boundary for remote mobile companions under Guardrail G11:
     - The in-app debug bridge maintains its strict LAN-only boundary in v1, refusing direct off-LAN connections.
     - Remote physical devices running unattended tests connect outbound to the agent desktop host via an encrypted Reverse WebSocket tunnel (`wss://`) using bearer token authentication (`reverse_ws_envelope.json`).
     - Transport fallback resolves in strict priority order (`reverse_ws` primary, falling back to `lan_direct` on absence/failure per `transport_order.json`).
   - *Why:* Unattended test rigs operating across cellular networks or separate subnet VLANs cannot receive inbound LAN connections from the controller desktop. An outbound TLS reverse connection allows secure NAT traversal without opening in-app bridge ports to WAN traffic or relying on heavy VPN setups.
   - *Alternatives rejected:* In-app bridge exposing public internet ports (violates G11 and release hygiene G1); mandatory VPN/WireGuard daemon (burdens device setup).

---

## 2026-11-17 (Wayfinder Map #58: Android Shizuku Native Bridge & Daemon Hardening via Council Review)

1. **Android 11–15 Package Visibility Declarations (`<queries>`).**
   - *What:* Declared `<queries>` elements for `moe.shizuku.privileged.api` and `rikka.shizuku` in `companion/src-tauri/gen/android/app/src/main/AndroidManifest.xml`.
   - *Why:* Android 11+ (API 30–35) package visibility restrictions cause `packageManager.getPackageInfo()` to throw `NameNotFoundException` even when Shizuku is installed unless declared in `<queries>`.

2. **Android 14+ (API 34/35) Foreground Service Prerequisites for `connectedDevice`.**
   - *What:* Added `android.permission.CHANGE_NETWORK_STATE` and `android.permission.CHANGE_WIFI_STATE` to AndroidManifest.xml.
   - *Why:* Official Android 14+ requirements for `FOREGROUND_SERVICE_CONNECTED_DEVICE` mandate at least one network or device state modification permission at runtime, preventing `SecurityException` crashes upon service startup on physical API 34+ devices.

3. **Input Validation on Activity Components in `buildStartAppCommand`.**
   - *What:* Implemented `validateActivityName(activityName, expectedPackageName)` enforcing package prefix matching when `/` is present and validating class names against `ACTIVITY_REGEX` (`^[a-zA-Z][a-zA-Z0-9_]*(\.[a-zA-Z][a-zA-Z0-9_]*)*$`).
   - *Why:* Prevents arbitrary flag injection into `am start -n` and ensures the activity component targets only the validated target application package.

4. **Process Stream & Timeout Resource Hygiene.**
   - *What:* Explicitly closed `process.outputStream` on launch; closed `inputStream` and `errorStream` on timeout or completion; configured reader threads as daemon threads; bounded stdout/stderr capture buffer to 256 KiB; and mapped non-zero exit codes to `error = "NON_ZERO_EXIT"` with `errorHint`.
   - *Why:* Prevents file descriptor, thread, and memory leaks during repeated or hanging elevated shell commands.

---

## 2026-11-17 (Wayfinder Map #13 / #64: reverse tunnel tool routing)

1. **Lifecycle probe is opt-in and depends on a companion `device_state` RPC.**
   - *What:* `texure-server --lifecycle-probe` enables a best-effort STOPPED-state probe followed by `shizuku_start_app` before tunneled tool calls. It is OFF by default because the frozen gateway contract (`companion/src-tauri/src/proxy.rs`) does not yet publish a `device_state` RPC; until that lands, the probe times out harmlessly and no trigger fires. The Rust path and its test exist now so the feature is reachable the moment the companion ships the RPC.
   - *Why:* Ticket #61 asks for an *optional* lifecycle trigger, but inventing a state-reporting wire shape would change the frozen gateway contract without companion consensus. Keeping the probe behind a flag preserves the 6-tool freeze (G7) and avoids a 750 ms penalty on every call for companions that cannot answer it.
   - *Alternatives rejected:* enabling the probe by default (adds latency and sends unsupported RPCs); implementing `device_state` in the companion as part of this server-scoped ticket (out of scope).
   - *Follow-up:* [#121](https://github.com/parth5012/texure/issues/121) tracks adding `device_state` to the companion gateway and flipping the probe on by default. *(Update 2026-12-06: companion `device_state` RPC shipped in Map #159; see Map #159 entry below. `--lifecycle-probe` stays opt-in.)*

---

## 2026-11-19 (Wayfinder Map #14 / #69: In-app network interception & dynamic API mocking)

1. **Group N Naming & Capability Elevation for Network Mocking & Inspection.**
   - *What:* Added Group N (`BB-N1..BB-N3`) representing in-app network mocking, request history inspection, and runtime passthrough toggle. Updated `docs_gate` linter regex to `BB-(?:[A-C]|R|N)[0-9]+` and registered `BB-N1..N3` in the expected blackbox test suite list.
   - *Why:* In-app OkHttp bytecode transformation and dynamic API mocking constitutes an additive control-plane capability distinct from core UI interactions (Group B) and remote tunnels (Group R).
   - *Endpoints:* Additive HTTP routes `/network/mocks`, `/network/history`, and `/network/mode` authenticated with Bearer token; `schema_version` stays 1.

2. **AGP ASM Transformation in Debug Builds with Build-time and Runtime Toggles.**
   - *What:* Zero-code OkHttp bytecode instrumentation applies exclusively to debug variants (`onVariants.withBuildType("debug")`), leaving release builds 100% uninstrumented (Guardrail G1). Build-time opt-out provided via `texure { networkMocking.set(false) }` or `texure { networkMocking(false) }` in Kotlin DSL (`networkMocking = false` in Groovy DSL) in `TexureExtension`. Runtime mode toggle provided via `POST /network/mode` (`{ "enabled": false }`). Control routes (`/network/*`) are authenticated via Bearer token and exempt from single-flight locking as control-plane operations.
   - *Why:* Guarantees production release APKs remain completely free of interceptors and bridge artifacts while giving developers full control to disable mocking at build time or runtime.

3. **In-Tree JVM Verification of Real OkHttp Bytecode Transformation and Parity Hardening.**
   - *What:* Added in-tree JVM integration test in `TexureOkHttpVisitorTest` weaving real `okhttp3.OkHttpClient$Builder` from `okhttp-4.12.0.jar` with `COMPUTE_FRAMES` StackMap verification, asserting interceptor attachment and deduplication on `newBuilder().build()`. Added OkHttp dependency to `sample` debug builds, validating AGP ASM class transformation and Guardrail G1 release-leak check. Hardened request body safety (immediate passthrough when `!mockingEnabled`, one-shot/duplex placeholder guards, 64KB cap with `ForwardingSink`, and zero false truncation on exactly 64KB bodies). Enforced strict integer validation for `status` (200..599), `times` (> 0), and `delay_ms` (0..30000ms) with 200-rule capacity cap across both `BridgeServer` and `FakeBridge`. Added `DELETE /network/history` and diagnostic `POST /network/execute` to both `BridgeServer` and `FakeBridge`, with `X-Mock-Source: Texure` header parity.
   - *Why:* Closes adversarial Council review findings across all 3 delegates, ensuring 100% test proof in-tree and strict contract alignment without relying on mock-only endpoints.

---

## 2026-11-21 (Wayfinder Map #18 / #87: Deep-link & push notification simulator)

1. **Group D Capability Elevation & Strict Package Scoping (Guardrail G6).**
   - *What:* Added Group D (`BB-D1..BB-D3`) representing package-scoped deep-link intent routing and native push notification simulation. Updated `docs_gate` linter regex to `BB-(?:[A-C]|R|N|S|L|D)[0-9]+` and registered `BB-D1..D3` in expected blackbox tests.
   - *Security & Scoping:* Dispatched intents strictly enforce `intent.setPackage(context.packageName)`. Any request explicitly specifying a foreign package is rejected with 400 `CROSS_PACKAGE_FORBIDDEN` upholding Guardrail G6.
   - *Endpoints:* Additive HTTP routes `/intent`, `/notification/simulate`, and `DELETE /notification` authenticated via Bearer token; `schema_version` stays 1.

2. **Automatic Debug Notification Channel Fallback.**
   - *What:* `POST /notification/simulate` automatically registers debug notification channel `texure_debug_channel` with high importance if the requested channel does not exist, attaching deep-link PendingIntents for local notification traversal without external FCM services.

3. **Council Hardening & Notification Route Safety Semantics.**
   - *What:* Addressed Council adversarial reviews across Gemini 3.8 Flash, Hy4 Flash, and DeepSeek V4.1 Flash:
     - Notification routes (`POST /notification/simulate` and `DELETE /notification`) are protected under single-flight locking, crash-action recording, and mutating device readiness checks (`checkDeviceReadiness(mutating = true)`).
     - Android 13+ (API 33+) runtime notification permission is checked prior to simulation; disabled notifications return HTTP 403 `NOTIFICATIONS_DISABLED`.
     - `DELETE /notification` strictly requires integer `?id=<int>` query parameter (400 if missing or invalid), eliminating un-scoped `cancelAll()`.
     - Simulated notifications are isolated to tag `texure_bridge_notification` (`BRIDGE_NOTIFICATION_TAG`) to prevent collisions with host app notifications.
     - `POST /intent` accepts optional `categories` array attached via `intent.addCategory()`, and resolves activities via `PackageManager.MATCH_DEFAULT_ONLY` verifying `resolveInfo.activityInfo?.packageName == ownPackage`.
     - Canonical error codes `CROSS_PACKAGE_FORBIDDEN` (400), `ACTIVITY_NOT_FOUND` (400), and `NOTIFICATIONS_DISABLED` (403) documented in contract error table.


---

## 2026-11-23 (Wayfinder Map #19 / #91: Accessibility & layout stress simulator with text-clipping detection via Council Review)

1. **Group X Capability Elevation & Additive Node Shape (Guardrail G7).**
   - *What:* Added Group X (`BB-X1..BB-X3`) representing accessibility, locale, and layout stress simulation with automatic text-clipping detection. Updated `docs_gate` linter regex to `BB-(?:[A-C]|R|N|S|L|D|X)[0-9]+` and registered `BB-X1..X3` in expected blackbox tests.
   - *Node shape:* Added additive nullable `clipped: Option<bool>` to `UiNode` in `crates/texure-contract/src/tree.rs` and `TreeNode` in Android bridge. Present only on text-bearing nodes (`absent on non-text nodes`). Schema version stays 1 per additive backward-compatibility precedent.
   - *Endpoints:* Additive HTTP routes `/config/stress` (POST / DELETE) authenticated via Bearer token; MCP tools remain strictly frozen at 6 (Guardrail G7).

2. **In-Process Configuration & Locale Override Boundary.**
   - *What:* Configuration stress modifications (`font_scale` 0.5..=3.0, `dark_mode`, `locale` with RTL direction, `orientation`) apply exclusively in-process to the target Application and Activity resources. Device-wide developer settings are never modified. Baseline configuration is captured on first mutation and cleanly restored on `DELETE /config/stress` or app restart.

3. **Council Hardening Across All Three Delegates (Gemini 3.8 Flash, Hy4 Flash, DeepSeek V4.1 Flash).**
   - *What:*
     - Wired single-source WebSocket `broadcastTreeChanged(rev)` in `BridgeConfigStress.kt`, eliminating duplicate handler-level broadcasts in `BridgeServer.kt` and guaranteeing exactly one reactive wake-up per mutation (verified with test assertions).
     - Marshaled configuration, orientation, and night mode mutations to the Android Main Looper (`Handler(Looper.getMainLooper())`) guarded by an `AtomicBoolean` single-shot barrier and 2-second timeout, preventing double execution. Triggered recursive `requestLayout()` and `invalidate()` across the active `decorView` hierarchy so existing TextViews re-evaluate layout geometry against updated `scaledDensity`.
     - Restored explicit `baselineLayoutDirection` on configuration reset in `BridgeConfigStress.kt`.
     - Hardened `isTextClipped`: added subpixel float epsilon (`+0.5f`) for font kerning and height, checked `isLaidOut` to eliminate pre-layout false positives, handled zero-bound padding overflow as clipped when text exists, detected `maxLines` truncation, excluded `EditText` fields, and restricted `clipped` tree annotation strictly to non-empty text-bearing nodes.
     - Validated BCP-47 locale tags against standard format and non-empty language.
     - Aligned `FakeBridge`: verified non-empty payload requirement (400 on empty `{}`), validated BCP-47 regex on `locale` (400 on invalid), validated numeric `font_scale` (400 on non-numeric), validated boolean `dark_mode` (400 on non-boolean), atomically validated all parameters prior to mutating state, excluded `EditText` from `inject_clipped`, handled case-insensitive orientation, and aligned `"type": "tree_changed"` event format.
     - Added `@Volatile` to `BridgeService.activeActivity` for safe cross-thread memory visibility.


---

## 2026-11-24 (Wayfinder Map #20 / #135: MCP protocol & typed tool results alignment)

1. **Protocol Version Negotiation & Refusal (initialize).**
   - *What:* `texure-server` negotiates `protocolVersion` from client `initialize` params, supporting `["2024-11-05", "2025-06-18"]`. Supported requested versions are echoed back in `result.protocolVersion`. If omitted by the client, defaults to `"2024-11-05"` for backwards compatibility. If an unsupported or unparseable version is requested, the server refuses cleanly with JSON-RPC error `code: -32602`, `message: "Unsupported protocol version: <version>. Supported: 2024-11-05, 2025-06-18"`. `serverInfo.version` is dynamically derived from `env!("CARGO_PKG_VERSION")`.

2. **Additive Schema & Annotations Metadata in tools/list (Guardrail G7).**
   - *What:* The 6-tool MCP tool list remains strictly frozen (`device_tree`, `tap`, `type`, `keypress`, `screenshot`, `wait_for`). In `tools/list`, each tool advertises additive `outputSchema` and explicit boolean `annotations`:
     - Read tools (`device_tree`, `screenshot`, `wait_for`): `{ "readOnlyHint": true, "destructiveHint": false }`
     - Mutating tools (`tap`, `type`, `keypress`): `{ "readOnlyHint": false, "destructiveHint": true }`
   - *Source of Truth:* Output schemas are defined declaratively in `crates/texure-contract/src/tools.rs` using `serde_json::json!({ ... })` helpers, requiring zero new external dependencies.

3. **Typed Result Envelope & isError Separation (Guardrail G8).**
   - *What:* In `tools/call` responses:
     - Protocol and envelope failures (unknown method, invalid params schema, unknown tool name) return JSON-RPC error `-326xx`.
     - Tool and bridge execution failures (`NODE_OUTDATED`, `APP_NOT_FOREGROUND`, `SCREEN_OFF`, `DEVICE_LOCKED`, `OFFLINE`, `AUTH_FAILED`, `TIMEOUT`, `INJECT_FAILED`, `NODE_NOT_CLICKABLE`, `NODE_NOT_EDITABLE`, etc.) return `Ok(CallToolResult)` with `isError: true`. The text error format is preserved in `content` (`CODE: message\nhint: ...` per G8), and structured error representation is placed in `structuredContent` (`{ "error": { "code": "<CODE>", "message": "...", "hint": "..." }, "data": { "code": "<CODE>" } }`).
     - Tool successes return text in `content` plus typed object in `structuredContent` conforming to the advertised `outputSchema`.
     - The server process and connection remain alive on tool errors.
   - *Blackbox Test IDs:* New Group P scenarios (`BB-P1..BB-P4`) cover protocol negotiation, schema/annotations advertisement, structured result conforming to outputSchema, and `isError` tool failure handling.


---

## 2026-11-26 (Wayfinder Map 21, Issue #139)

**Eliminate off-main back-press fallback in BridgeWorker and route `Key.BACK` to main-only cancellable execution.**
- **Context:** `BridgeWorker.executeBack()` fell back to worker-thread `activity.onBackPressed()` after a 1 s main-thread timeout. On a slow main thread, this caused an off-main UI call on Android, risking crashes or delayed ghost execution. Additionally, `/keypress` with `Key.BACK` was bypassing `executeBack()` and calling off-main instrumentation.
- **Decision:**
  1. Eliminate off-main back-press fallback completely in `BridgeWorker.kt` and `DefaultInjectionAdapter` (`InjectionAdapter.kt`).
  2. Route `Key.BACK` in `BridgeWorker.executeKey(Key.BACK)` directly to `executeBack()`.
  3. Bound main-looper dispatch by a 1000 ms timeout. An atomic 4-state CAS handshake (`STATE_PENDING -> STATE_RUNNING -> STATE_COMPLETED / STATE_CANCELLED`) guarantees mutual exclusion between timeout cancellation and action dispatch: if timeout occurs while `PENDING`, state becomes `CANCELLED` and the queued action aborts without execution.
  4. Preserve rev guard: `treeExtractor.bumpRev()` is invoked on the main looper immediately upon successful dispatch. Timeouts and refusals preserve `rev`.
  5. Refuse slow-main execution with `INJECT_FAILED` (HTTP 400) and hint `"re-fetch tree, retry once; bundle evidence"`.
- **Alternatives rejected:**
  - Extended wait on main thread: Rejected because agents should not block indefinitely on unresponsive UI threads.
  - Off-main instrumentation fallback for BACK: Rejected because Android UI back press dispatch belongs strictly on the main thread and can crash off-main.
  - Bumping rev on timeout: Rejected because the UI did not mutate.

---

## 2026-11-27 (Wayfinder Map 22, Issue #143)

**Harden `RecordingController` hook install/uninstall with an atomic `(HookState, generation)` state machine and align key/overlay filtering.**
- **Context:** `RecordingController` tracked recording via `AtomicBoolean` + `AtomicReference<Session?>` and posted `installHooksOnMain()` / `uninstallHooksOnMain()` to the main looper without generation checks. A rapid `start() -> stop()` before `installHooksOnMain()` drained could leave a stale `RecordingWindowCallback` intercepting input after recording stopped, and `start() -> stop() -> start()` could let a queued uninstall tear down a newer session. Additionally, `onKeyObserved` omitted `SYNTHETIC_DEVICE_ID` exclusion and `isInsideBridgeOverlay` compared window-relative `event.x`/`event.y` against `getLocationOnScreen`.
- **Decision:**
  1. Replace the boolean/reference pair with an atomic `(HookState: IDLE | INSTALLING | ACTIVE | UNINSTALLING, currentGeneration: Long)` state machine guarded by a single leaf `lifecycleLock`, keeping `isRecording()` (`INSTALLING | ACTIVE -> true`, `IDLE | UNINSTALLING -> false`) and HTTP wire JSON (`schema_version: 1`) unchanged while exposing `hookState()` for unit diagnostics.
  2. Bind `generation` into both `Session` and `RecordingWindowCallback`, validate `(currentGeneration, hookState)` inside main-looper install/uninstall tasks, unwrap existing `proxyWindowCallback` via `originalWindowCallback` to prevent double-wrapping, roll back `window.callback` if superseded mid-install, revert `INSTALLING -> IDLE` on install failure (`activityProvider() == null`, `window.callback == null`, or attach exception), and store a `WeakReference<Window>` (`hookedWindow`) so `uninstallHooksOnMain` unwraps the exact window wrapped on `start()`.
  3. Filter `SYNTHETIC_DEVICE_ID || muted` in `onKeyObserved` (covering both synthetic `KeyEvent`s and in-process `Instrumentation.sendKeyDownUpSync` under `BridgeServer`'s mute window) and switch `isInsideBridgeOverlay` to `getLocationInWindow`.
- **Alternatives rejected:**
  - Blocking HTTP threads synchronously on `mainHandler` for every `start()`/`stop()`: Rejected to avoid blocking control-plane routes on slow UI threads.
  - Bare `AtomicBoolean` CAS without generation tokens: Rejected because queued main-looper tasks still race across `start -> stop -> start`.
  - Adding a second lock around `Session` and `lifecycleLock` together: Rejected to preserve strict non-nested lock ordering (`lifecycleLock` is never held across `synchronized(session)` or `Window` calls).

---

## 2026-11-29 (Wayfinder Map 23, Issue #147)

**Reconcile `ErrorCode` taxonomy to 26 frozen contract codes, fix bridge client HTTP status fallbacks, and enforce 100% fixture/scenario parity.**
- **Context:** Earlier additive features (Maps 15 and 18) introduced 9 bridge error codes (`DB_NOT_FOUND`, `SQL_ERROR`, `SNAPSHOT_NOT_FOUND`, `SNAPSHOT_ERROR`, `RESTORE_ERROR`, `COMMIT_FAILED`, `CROSS_PACKAGE_FORBIDDEN`, `ACTIVITY_NOT_FOUND`, `NOTIFICATIONS_DISABLED`) into `docs/bridge-contract.md` and Kotlin bridge handlers, plus `PORT_IN_USE`, while `crates/texure-contract/src/error.rs` still held 16 variants. `BridgeClient::map_http_error` lacked a `403 -> NOTIFICATIONS_DISABLED` fallback, and 20 contract error fixtures were absent or glued hints into `message`.
- **Decision:**
  1. Expand `ErrorCode` in `crates/texure-contract/src/error.rs` from 16 to the 26 frozen contract codes (`schema_version` remains `1`: additive enum alignment with existing `docs/bridge-contract.md` error table).
  2. Keep `PORT_IN_USE` device-only (no HTTP envelope / no `contract/fixtures/error_port_in_use.json`; 25 fixtures cover all HTTP/MCP-surfaceable codes).
  3. Keep `WAIT_TIMEOUT` as a non-error response (`{ "ok": false, "last_rev": N }`), never an `ErrorCode` variant.
  4. Document route-level `BAD_REQUEST` validation errors per-route outside the 26-code `ErrorCode` freeze (`docs/behavior-spec.md` §5.1, `docs/blackbox-plan.md` A3).
  5. Map non-envelope HTTP 403 in `BridgeClient::map_http_error` to `NOTIFICATIONS_DISABLED`, verify all 26 codes at their contract HTTP statuses plus `conn-reset -> BRIDGE_STOPPED`, and cover the previously unexercised error paths in Group E (`BB-E1..BB-E4`) against `FakeBridge`.
- **Alternatives rejected:**
  - Bumping `schema_version` to 2: Rejected because all 26 codes were already defined in `docs/bridge-contract.md` under `schema_version: 1` and additive error codes do not break wire compatibility.
  - Adding `BAD_REQUEST` or `WAIT_TIMEOUT` to `ErrorCode`: Rejected because `BAD_REQUEST` is route-level input validation and `WAIT_TIMEOUT` is a non-error `wait_for` payload (`ok: false`).

---

## 2026-12-01 (Wayfinder Map 24, Issue #148 / #151)

**Keep `docs/bridge-contract.md` as canonical route source, enforce bidirectional `route-parity/*` `FAIL` checks across contract, Kotlin, and fake bridge, and normalize `/ws`, `/logs`, and `DELETE /recording`.**
- **Context:** `docs/bridge-contract.md` defines 35 routes (34 HTTP + `GET /ws`), while `crates/texure-lint/src/docs_gate.rs` only checked 6 hardcoded route substrings against `docs/bridge-contract.md` and did not verify `BridgeServer.kt` or `fake_bridge.rs`. Three existing routes also used non-uniform dispatch (`openWebSocket` / `Upgrade: websocket` without `/ws` path enforcement, `if (uri == "/logs") { when (method) ... }`, and `isRecordingRoute` + `else -> handleRecordingDelete()`).
- **Decision:**
  1. **Canonical route source:** `docs/bridge-contract.md` (`###` / `#### <METHOD> /<path>` headings) remains the single canonical source of truth, preserving `AGENTS.md` doc-first hierarchy without introducing a separate route manifest or Cargo/Gradle codegen.
  2. **Scope & failure mode:** `texure-lint` performs bidirectional `FAIL` (`exit 1`) parity checks across the three files (`docs/bridge-contract.md`, `android/bridge/src/main/kotlin/com/texure/bridge/server/BridgeServer.kt`, `crates/texure-blackbox/src/fake_bridge.rs`), excluding `bridge_client.rs`. Rule IDs and message format (emitted `file` uses repo-relative paths):
     - `route-parity/missing-in-kotlin` at `android/bridge/src/main/kotlin/com/texure/bridge/server/BridgeServer.kt:<dispatch_line>`: `Route '<METHOD> <PATH>' (docs/bridge-contract.md:<doc_line>) missing in BridgeServer.kt — add handler in BridgeServer.kt or remove from docs/bridge-contract.md`
     - `route-parity/missing-in-fake-bridge` at `crates/texure-blackbox/src/fake_bridge.rs:<match_line>`: `Route '<METHOD> <PATH>' (docs/bridge-contract.md:<doc_line>) missing in fake_bridge.rs — add ("<METHOD>", "<PATH>") arm in fake_bridge.rs or remove from docs/bridge-contract.md`
     - `route-parity/undocumented-route` at `<repo_relative_file>:<line>`: `Route '<METHOD> <PATH>' in <repo_relative_file> is not in docs/bridge-contract.md — document it in docs/bridge-contract.md first or remove the route`
  3. **Migration of existing non-uniform routes (in #150):** Normalize `BridgeServer.kt` (`/logs` and `DELETE /recording` to explicit `method == Method.X && uri == "/..."` checks, plus bearer auth + `uri == "/ws"` check in `serve()` before WebSocket upgrade) and add explicit `401`-before-`404` + `("GET", "/ws")` path validation on WebSocket upgrade in `fake_bridge.rs` so all 35 routes use uniform, machine-parseable dispatch with zero special-case parser heuristics.
- **Alternatives rejected:**
  - Machine-readable `contract/routes.toml` + Cargo/Gradle codegen: Rejected to avoid maintaining a second contract source alongside `docs/bridge-contract.md` and adding cross-language build codegen.
  - Missing-only / `WARN`-level parity or keeping `crates/texure-lint`-only parser heuristics for `/ws`, `/logs`, and `DELETE /recording`: Rejected because `WARN` permits silent drift and leaving `/ws` path unchecked hides real upgrade mismatches.

---

## 2026-12-04 (Wayfinder Map 25, Issue #152 / #155: Reverse tunnel hardening threat model & policy)

**Harden reverse tunnel upgrade (`Origin` allowlist, constant-time auth, frame/accept caps), pre-token URL validation (preserving G11), and bounded per-message RPC task spawning.**
- **Context & Threat Model (HITL #152):**
  1. **Cross-Site WebSocket Hijacking (CSWSH) & timing/memory abuse on `/tunnel` (`crates/texure-server/src/tunnel_server.rs`):** Upgrade accepted connections without inspecting `Origin`, compared bearer tokens with non-constant-time `==`, used tungstenite's default 64 MiB limits, and spawned unbounded pre-auth accept tasks.
  2. **Bearer token leakage on unvalidated URLs (`crates/texure-server/src/bridge_client.rs`, `ws_supervisor.rs`, `companion/src-tauri/src/tunnel.rs`):** Both `BridgeClient` and `ReverseTunnel` attached `Authorization: Bearer <token>` blindly to any URL, and `reqwest` followed same-host/downgrade HTTP redirects by default—allowing an off-LAN/public or cleartext `http://`/`ws://` URL (or unguarded redirect) to expose the bearer token.
  3. **Task-spawn exhaustion (`companion/src-tauri/src/tunnel.rs`):** Every incoming tunnel text RPC called `tokio::spawn(...)` with no concurrency limit or teardown abort, allowing a message flood to exhaust memory/tasks or interfere with heartbeat responsiveness.
- **Decision (Guardrail G11 stays intact):**
  1. **G11 Boundary Preserved:** The in-app bridge remains strictly LAN-only (`http://` on port 8765); remote unattended devices connect outbound over the TLS-encrypted `wss://` reverse tunnel. `schema_version` remains `1` and the 6-tool MCP freeze (G7) is untouched.
  2. **Gateway WebSocket Upgrade Policy (`tunnel_server.rs`):**
     - **Origin allowlist:** Absent `Origin` header is allowed (native Rust `companion` / CLI `tokio_tungstenite` clients do not send `Origin`). Any request carrying an `Origin` header is rejected at upgrade with HTTP `403 Forbidden` unless it matches an explicit `allowed_origins` allowlist (empty by default).
     - **Constant-time token comparison:** Both HTTP `Authorization: Bearer <token>` and the `{"action":"register","token":...}` first TEXT frame compare tokens in constant time without short-circuiting on byte mismatches or length prefixes where avoidable.
     - **Resource caps:** Enforce `WebSocketConfig` limits (`max_message_size = 16 MiB`, `max_frame_size = 4 MiB`) plus a pre-auth concurrency cap of `16` (`connection_permits`) paired with an authenticated `Authorization: Bearer` overflow lane (`auth_bypass_permits`, 250ms upgrade timeout, released upon registration) so idle raw TCP sockets cannot lock out a legitimate companion. Both companion (`companion/tunnel.rs`) and gateway (`tunnel_server.rs`) fragment valid `(4 MiB, 16 MiB]` outbound text envelopes atomically across `<= 4 MiB` WebSocket continuation frames so large base64 `/screenshot` PNGs or large RPC payloads never hit the frame cap or interleave heartbeats; companion replies `> 16 MiB` return a correlated `CAPTURE_FAILED` error, and `TunnelHandle::request` rejects `> 16 MiB` inputs up front with `TunnelError::InvalidMessage`.
  3. **Pre-Token URL Validation & Redirect Policy:**
     - **Direct bridge (`BridgeClient::new` & `WsSupervisor`):** Validate `ResolvedDeviceConfig.url` *before* constructing the client or attaching `Authorization: Bearer`: allow `http://` (and `https://`) with no embedded `user:pass@` userinfo and host strictly within loopback (`localhost`, `127.0.0.0/8`, `::1`), RFC1918 private IPv4 (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`), link-local (`169.254.0.0/16`, `fe80::/10`), ULA IPv6 (`fc00::/7`), `.local` mDNS hostnames, or Tailscale (`100.64.0.0/10` / `.ts.net`). Disable HTTP redirects (`reqwest::redirect::Policy::none()`). Public IPs, external FQDNs, single-label non-`.local` hostnames, and non-HTTP schemes fail before token attachment with `ErrorCode::NoConfig` and a clear G11 hint. (Residual risk: host checks validate strings/IP literals prior to DNS resolution, so a `.local` or `.ts.net` hostname whose local/tailnet DNS resolves to a public IP is trusted under the LAN/tailnet threat model.)
     - **Reverse tunnel client (`ReverseTunnel` in `companion/tunnel.rs`):** Require `wss://` (valid host, no userinfo) before attaching `Authorization: Bearer` or sending `register`, with a narrow loopback-only exception allowing `ws://` for `127.0.0.1`, `::1`, and `localhost` (local dev/tests). Refuse `http://`, `https://`, and non-loopback `ws://` before token attachment.
  4. **Bounded Per-Message Task Spawning (`companion/tunnel.rs`):**
     - Cap concurrent RPC handler tasks at `MAX_IN_FLIGHT_RPC = 16` via `tokio::sync::Semaphore::try_acquire_owned()` (active tasks tracked and aborted on session teardown).
     - When saturated, do **not** spawn and do **not** block the WebSocket read loop (keeping `tunnel.ping`/`tunnel.pong` heartbeats and `stop_rx` shutdown responsive); immediately enqueue a correlated `BUSY` error envelope via `outbound_tx.try_send(...)`.
- **Drafted Group R Behavior-Spec Rows & Test IDs (wired into `docs/behavior-spec.md`, `texure-lint`, and `texure-blackbox` in #153):**
  - `BB-R14` (**Tunnel upgrade Origin, token & frame guard**): Upgrade with non-allowlisted `Origin` is refused (`403`); absent `Origin` with valid token succeeds; token comparison is constant-time (`subtle`, L1-verified) on upgrade header and `register` frame; frames > 4 MiB / assembled messages > 16 MiB (L1-verified) are rejected.
  - `BB-R15` (**Pre-token URL validation (G11 boundary)**): Direct bridge client refuses non-LAN/public URLs, userinfo, and non-HTTP schemes with `NO_CONFIG` before attaching bearer token and disables HTTP redirects (returning 3xx unfollowed as `INJECT_FAILED` with `http_status = 302`); tunnel client `validate_tunnel_url` refusal of `http://` and non-loopback `ws://` before attaching token (`wss://` required off-loopback) is L1-verified in `companion`.
  - `BB-R16` (**Bounded tunnel RPC tasks & flood backpressure**): Gateway flood blackbox (`tunnel_flood_bound.json`) enforces the `16`-connection cap and keeps heartbeats/RPCs responsive; companion per-message task cap `MAX_IN_FLIGHT_RPC = 16` + correlated `BUSY` backpressure is L1-verified in `companion`.
- **Alternatives rejected:**
  - Allowing loopback `Origin` (`http://localhost:*`) by default on `/tunnel`: Rejected because `/tunnel` has no browser client (Tauri UI uses IPC) and blocking all `Origin`-bearing upgrades by default eliminates local-tab CSWSH.
  - Allowing single-label non-`.local` DNS names in `BridgeClient` or returning `AUTH_FAILED` instead of `NO_CONFIG`: Rejected to prevent DNS search-suffix leakage and keep config/G11 errors distinct from server auth rejections.
  - Blocking `semaphore.acquire().await` in the WS read loop: Rejected because stalling `read.next()` starves `tunnel.ping`/`tunnel.pong` heartbeats during a flood.

---

## 2026-12-06 (Wayfinder Map 26, Issue #156 / #159: MIUI battery-killer warning & companion `device_state` RPC)

**Surface the non-blocking, guidance-only MIUI/HyperOS battery-killer checklist in Companion, publish additive `device_state` / `battery_warning` state from `ProxyRouter` and Tauri IPC, and keep `--lifecycle-probe` opt-in.**
- **Context:** MIUI/HyperOS kills background foreground services silently unless developers enable "No restrictions" battery saver and Autostart exemptions, yet Companion's dashboard only rendered a battery percentage gauge (`StatusDashboard.tsx`).
- **Decision (HITL #156, Guardrails G3/G4/G7/G11/G12 preserved):**
  1. **Placement & copy (`BB-R17`):** Surface the checklist solely as a non-blocking, guidance-only Companion dashboard banner (`MiuiBatteryWarningBanner.tsx`, plus a manual "Battery checklist" toggle in `StatusDashboard.tsx` and a link to `docs/runbook-device.md#a2-battery-hardening-miui-kills-non-exempt-background-services`). Leave `BridgeOverlay.kt` untouched; perform zero device-settings mutation and zero runtime ADB calls (G3/G4).
  2. **Trigger & additive `device_state` wire shape (`schema_version` stays `1`, MCP tool count stays `6`):**
     - `ProxyRouter::dispatch_tool_call` (`companion/src-tauri/src/proxy.rs`) now handles `device_state` (and `/device_state`) locally in Companion without forwarding to the Android bridge: returns `{"state": "ONLINE", "battery_warning": false}` when `check_target_status()` receives an HTTP reply, or `{"state": "STOPPED", "battery_warning": true, "battery_warning_reason": "fgs_stopped"}` on HTTP transport failure.
     - Tauri IPC (`get_device_state` in `companion/src-tauri/src/commands.rs`) returns camelCase `batteryWarning` / `batteryWarningReason` alongside `appStatus`, normalized in `CompanionContext.tsx`.
  3. **Deliberate `check_target_status()` semantics:** Treat any HTTP response from the local bridge (`Ok(_) => true`, including `400 DEVICE_LOCKED` and `401 AUTH_FAILED`) as alive/responsive, and map only HTTP transport failures (`Err(_) => false`) to `STOPPED` / `fgs_stopped`, preventing false MIUI warnings when the keyguard is locked.
  4. **Per-incident dismissal:** Dismissing the banner hides it for the current `STOPPED`/offline episode (persisting across dashboard tab switches) and automatically clears dismissal when `CompanionContext` observes a non-active state (`FOREGROUND`/`ONLINE` recovery) or fresh session reload.
  5. **Relationship to `#121` & `--lifecycle-probe`:** Companion now satisfies `#121`'s `device_state` prerequisite (`docs/bridge-contract.md` Group R §2). `texure-server --lifecycle-probe` remains opt-in because auto-triggering `shizuku_start_app` is outside Map #159's guidance-only scope.
- **Alternatives rejected:**
  - Duplicating the checklist in Android `BridgeOverlay.kt` or mutating MIUI settings / invoking ADB at runtime: Rejected to preserve G3/G4 and keep Companion as the non-blocking control plane.
  - Treating non-2xx/401 bridge responses (such as `400 DEVICE_LOCKED`) as `STOPPED`: Rejected because a locked keyguard does not mean MIUI killed the foreground service.
  - Timed snooze (`localStorage` TTL) or permanent dismiss: Rejected so a subsequent FGS death after recovery is never silently hidden.

---

## 2026-12-07 (Wayfinder Map 27, Issue #160 / #163: Android 16 Local Network Protection readiness)

**Declare debug-only `NEARBY_WIFI_DEVICES` (`neverForLocation`) + `ACCESS_LOCAL_NETWORK` without bumping `compileSdk`, auto-prompt once via `BridgeOverlay`, add `LAN_PERMISSION_DENIED` (HTTP `403`, 27th `ErrorCode`), and make `lan_direct <-> reverse_ws` failover symmetric with explicit mDNS/LNP diagnostics.**
- **Context (HITL #160, Guardrails G1/G2/G7/G8/G11 preserved):**
  - Android 13–16 uses `NEARBY_WIFI_DEVICES` (covering Wi-Fi/NSD permissions), while Android 17+ (API 37+) enforces mandatory Local Network Protection via `ACCESS_LOCAL_NETWORK` (Android 16 API 36 was an opt-in testing preview without `ACCESS_LOCAL_NETWORK`).
  - `android/bridge/build.gradle.kts` builds at `compileSdk = 34` (injected into host apps strictly as `debugImplementation` per G1), and `companion/src-tauri/gen/android/app/build.gradle.kts` builds at `compileSdk = 35`.
  - Today, `crates/texure-server/src/server.rs` falls back `ReverseWs -> Direct` on transport failure, but has no symmetric `Direct -> ReverseWs` failover, and `url="auto"` mDNS timeout in `config.rs` returns a bare `OFFLINE` whose diagnostic can be overwritten in `resolve_with` by a subsequent `"reverse_ws tunnel not connected"` error.
- **Decision (all 4 HITL options confirmed):**
  1. **Manifest permissions without `compileSdk` bump:**
     - Add `<uses-permission android:name="android.permission.NEARBY_WIFI_DEVICES" android:usesPermissionFlags="neverForLocation" />` and `<uses-permission android:name="android.permission.ACCESS_LOCAL_NETWORK" />` to `android/bridge/src/main/AndroidManifest.xml` (debug-injected into host apps via `debugImplementation`, zero release leak per G1) and `companion/src-tauri/gen/android/app/src/main/AndroidManifest.xml`.
     - Gate runtime checks by API level using string permission constants (`"android.permission.ACCESS_LOCAL_NETWORK"` on API 37+ and `"android.permission.NEARBY_WIFI_DEVICES"` on API 33–36) without bumping `compileSdk` in this map.
  2. **User-facing permission flow & SDK-differentiated `BridgeService` startup:**
     - On first attach (if ungranted and not already prompted), `BridgeOverlay` calls `activity.requestPermissions(...)` once for the SDK-appropriate LAN permission — requiring zero host-app code (G2). When denied, `BridgeOverlay` surfaces a recovery `"Grant LAN Perm"` button (re-requesting permission or opening App Info settings if permanently denied) alongside the error + hint.
     - At `BridgeService` startup:
       - **API 37+ (`ACCESS_LOCAL_NETWORK` denied):** skip mDNS (`NsdManager`), bind HTTP/WS strictly on loopback (`127.0.0.1`), refuse direct/plain HTTP requests with `403 LAN_PERMISSION_DENIED` + hint naming `ACCESS_LOCAL_NETWORK` (while allowing authenticated Companion loopback tunnel calls carrying `X-Texure-Transport: companion-tunnel`; Companion `device_state` omits that header on `GET /ui-tree` so it still surfaces the denial cleanly), and surface the error + hint in `BridgeOverlay` and the service notification.
       - **API 33–36 (`NEARBY_WIFI_DEVICES` denied):** attempt `NsdManager` registration non-fatally and surface a non-fatal warning naming `NEARBY_WIFI_DEVICES` in `BridgeOverlay` (and notification if registration fails) while keeping static-IP LAN and loopback bridge operation functional.
  3. **Wire contract (`LAN_PERMISSION_DENIED`, HTTP `403`, `schema_version` stays `1`, 6 MCP tools frozen per G7):**
     - Add `LAN_PERMISSION_DENIED` as the 27th `ErrorCode` variant in `docs/bridge-contract.md` and `crates/texure-contract/src/error.rs` (mirroring `NOTIFICATIONS_DISABLED` at HTTP `403`), with `contract/fixtures/error_lan_permission_denied.json`.
     - Refused JSON envelopes carry `code: "LAN_PERMISSION_DENIED"` and a message/hint explicitly naming `ACCESS_LOCAL_NETWORK` / `NEARBY_WIFI_DEVICES` and advising granting permission in Settings or failing over to the companion tunnel.
     - Companion `ProxyRouter::dispatch_tool_call` (`device_state`) and Tauri `get_device_state` / `StatusDashboard` surface `LAN_PERMISSION_DENIED` and its permission hint when the local bridge returns `403 LAN_PERMISSION_DENIED`.
  4. **Symmetric `lan_direct -> reverse_ws` failover & mDNS-unavailable diagnostics:**
     - **Discovery stage (`config.rs` / `transport.rs`):** When `url="auto"` mDNS discovery finds no bridge, attach an explicit diagnostic naming mDNS unavailability (Android 16 LNP / multicast blocked), manual URL entry (`TEXURE_URL=http://<phone-ip>:8765`), and the companion tunnel (`reverse_ws` / `--enable-tunnel`). If `reverse_ws` is next in `transport_order` and connected, `resolve_transport` fails over to it; if all transports fail, `resolve_with` preserves the `lan_direct` mDNS/LNP diagnostic instead of overwriting it with `"reverse_ws tunnel not connected"`.
     - **Call-time stage (`server.rs`):** When `SelectedTransport::Direct` (`lan_direct`) fails with `OFFLINE` or `LAN_PERMISSION_DENIED` (for reads or rev-guarded calls; preserving non-retry safety for `keypress`), fall back via `resolve_transport_excluding_any_with_kind` (accumulating excluded transports) to a connected `reverse_ws` tunnel (or `tailscale`). Other bridge errors (`NODE_OUTDATED`, `DEVICE_LOCKED`, etc.) never trigger fallback.
- **Drafted Group R Behavior-Spec Rows & Test IDs (wired into `docs/behavior-spec.md`, `docs/bridge-contract.md`, `texure-lint`, and `texure-blackbox` in #161 / #162):**
  - `BB-R18` (**LAN permission denied refusal & Companion surface**): Bridge returns HTTP `403` `LAN_PERMISSION_DENIED` with message/hint naming `ACCESS_LOCAL_NETWORK` / `NEARBY_WIFI_DEVICES` and Settings/tunnel guidance; Companion `device_state` and UI surface the denial and hint (`lan_permission_denied.json`, L2 `mcp-fake` + `mcp-real`; Companion surface itself is covered by the `proxy.rs` device-state unit tests and `StatusDashboard` lan-permission component tests, since the `mcp-tunnel` runner rejects `device_tree` actions and skips this scenario).
  - `BB-R19` (**mDNS unavailable diagnostic & `lan_direct -> reverse_ws` fallback**): With `url="auto"` and mDNS unavailable + no tunnel, server returns `OFFLINE` preserving the diagnostic naming mDNS unavailability, manual URL entry, and companion tunnel; when `reverse_ws` is connected, `url="auto"` discovery failure and call-time `OFFLINE` / `LAN_PERMISSION_DENIED` on `lan_direct` (reads / rev-guarded calls) fail over to `reverse_ws` (`mdns_unavailable_fallback.json`, L2 `mcp-tunnel` / `mcp-real`).
  - `BB-R20` (**Device LAN HTTP connectivity probe**): Device-tagged HTTP connectivity and `device_tree` reachability probe on hardware; cleanly skipped when no device is attached (permission-denial & `NsdManager` checks run in `LanPermissionCheckerTest` and L3 runbook) (`lnp_device_probe.json`, `device`).
- **Alternatives rejected:**
  - *Deferring `ACCESS_LOCAL_NETWORK` or bumping `compileSdk` to 36 now:* Rejected because deferring leaves Android 16 LNP unguarded at runtime, while bumping `compileSdk` expands scope into an AGP/SDK upgrade outside Map #163.
  - *Passive banner only (no first-attach OS prompt) or hard-refusing startup on `NEARBY_WIFI_DEVICES` denial:* Rejected because users benefit from a one-time OS prompt without host-app code, and Android 13–15 static-IP/loopback LAN still works when only mDNS is denied.
  - *Reusing `OFFLINE`/`BRIDGE_STOPPED` or stopping the service with no HTTP listener on API 36+ denial:* Rejected because callers and Companion need a distinct, programmatic `LAN_PERMISSION_DENIED` (`403`) envelope rather than a generic connection refusal.
  - *Discovery-only fallback or diagnostic-only `url="auto"` failure:* Rejected because `transport_order = ["lan_direct", "reverse_ws"]` must also fail over when Android 16 LNP blocks a static LAN IP at call time.

---

## 2026-12-12 (Wayfinder Map 28 / #167, Issue #164: Release pipeline matrix, naming, checksums, changelog, crates.io publish, and runbook outline)

**Ship 3 Rust server targets (`x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`, `x86_64-pc-windows-msvc`) under `texure-server-<tag>-<target>.*`, combined `SHA256SUMS.txt`, `--generate-notes` + rendered checksum release body, automated CI `cargo publish`, and `docs/release-runbook.md`.**
- **Context (HITL #164):**
  - `.github/workflows/ci.yml` lines 92–128 had a placeholder `release` job checking for a nonexistent `"texure"` crate (`-p texure`) and listing `aarch64-apple-darwin` instead of Linux ARM64, while `crates/texure-server/Cargo.toml` defines package and binary `texure-server` with a path-only dependency on `texure-contract`.
  - `docs/release-runbook.md` did not exist yet.
- **Decision (all 6 HITL decisions agreed with user):**
  1. **Target matrix (3 Rust server targets only):**
     - `x86_64-unknown-linux-gnu` (`ubuntu-22.04` for glibc 2.35 compatibility; initially `ubuntu-latest`)
     - `aarch64-unknown-linux-gnu` (`ubuntu-24.04-arm`)
     - `x86_64-pc-windows-msvc` (`windows-latest`)
     - Dropped `aarch64-apple-darwin` (macOS) from v1 release builds; Android bridge/gradle-plugin stays on `mavenLocal` + in-repo examples for v1, and `companion` stays out of this release pipeline.
  2. **Package, binary, and archive naming convention:**
     - Build `-p texure-server`; ship binary `texure-server` (Linux) / `texure-server.exe` (Windows).
     - Archive names are versioned per tag (`<tag>` = `vX.Y.Z`, e.g. `v0.1.0`):
       - `texure-server-<tag>-x86_64-unknown-linux-gnu.tar.gz`
       - `texure-server-<tag>-aarch64-unknown-linux-gnu.tar.gz`
       - `texure-server-<tag>-x86_64-pc-windows-msvc.zip`
  3. **Checksum format:**
     - Single combined `SHA256SUMS.txt` in standard GNU `sha256sum` format (`<hex>  <filename>`) covering all 3 archives, uploaded as a release asset and embedded in the release body.
  4. **Changelog source & release body:**
     - Rendered release body template containing release version, download/verify instructions, and embedded `SHA256SUMS.txt`, combined with GitHub's `--generate-notes` for changes since the previous tag. No mandatory `CHANGELOG.md` file.
  5. **`cargo publish` scope (automated in CI on tag):**
     - Automate `cargo publish` in the `release` pipeline (after GitHub Release asset upload succeeds) using `secrets.CARGO_REGISTRY_TOKEN`.
     - Requires adding explicit `version` alongside `path` for `texure-contract` in `crates/texure-server/Cargo.toml` and publishing in dependency order (`texure-contract` first, then `texure-server`).
  6. **Versioning & `docs/release-runbook.md` outline:**
     - Location: `docs/release-runbook.md`.
     - SemVer (`vX.Y.Z` tag synced with workspace `Cargo.toml`, `texure-contract` dep pin, and Android module versions; breaking MCP contract / `schema_version` change = major bump).
     - Approved 7-section outline:
       1. Overview & Release Matrix
       2. Versioning & Contract Freeze Policy
       3. Pre-flight Checklist (gates, `CARGO_REGISTRY_TOKEN`, crates.io name reservation)
       4. Cut a Release (version sync, commit, tag `vX.Y.Z`, push)
       5. Automated CI Pipeline (`release` + `cargo publish`)
       6. Post-Release Verification & Android `mavenLocal` Note
       7. Rollback & `cargo yank` Recovery
- **Alternatives rejected:**
  - *Keeping macOS (`aarch64-apple-darwin`) instead of Linux ARM64 (`aarch64-unknown-linux-gnu`), renaming `[[bin]]` to `texure`, or unversioned archive filenames:* Rejected per user decision to match `texure-server` crate naming, cover ARM64 Linux hosts, and avoid local filename collisions across versions.
  - *Per-asset `.sha256` sidecars or maintaining a mandatory `CHANGELOG.md`:* Rejected in favor of a single `SHA256SUMS.txt` and GitHub `--generate-notes`.
  - *Deferring `cargo publish` to manual-only:* Rejected per user decision to automate crates.io publishing in the tag pipeline right after binary verification/upload.

---

## 2026-12-16 (Wayfinder Map 42 / #223: ANR watchdog, exit-info harvester & flight recorder)

**What:** True-ANR capture in the Android bridge plus agent-facing crash surfacing in the Rust MCP server.

1. **ANR detection = in-process watchdog + post-mortem exit info.** A daemon ticker posts a ping to the main looper every 2s; a ping still queued after 4s means the looper is frozen. The watchdog then dumps the main-thread stack, the last UI tree, the last 50 logcat entries and the last 5 failed HTTP requests. On Android 11+, `TexureInitProvider` also reads `ActivityManager.getHistoricalProcessExitReasons` and the system `traceInputStream`, because a system ANR may kill the process before the in-process watchdog can write.
   - *Why:* an ANR is not a thrown exception, so `Thread.UncaughtExceptionHandler` never sees it.
   - *Alternatives rejected:* polling `ActivityManager` from a service only (misses in-process evidence and needs device permissions); relying on exit info alone (Android 11+ only, no UI tree or network context).
2. **One bundle file, discriminated by `kind`.** `exception`, `anr` and `exit_info` all write `last_crash.json`; `GET /last-crash` returns the newest. The map text mentioned a separate `anr_bundle.json`, but a second file would make "newest bundle wins" ambiguous.
3. **New server-origin error code `APP_CRASHED` (28th code).** After a dropped direct call, the server checks `GET /last-crash` on reconnect and returns `APP_CRASHED` once per bundle timestamp, before executing the next call (no side effects). `APP_CRASHED` has no HTTP status because it is synthesized by the MCP server, like `OFFLINE` and `NO_CONFIG`. The bridge's 27 wire codes are unchanged.
   - *Why:* agents can self-diagnose without a human reading logcat.
   - *Alternatives rejected:* folding the crash into `OFFLINE` (loses the bundle and the actionable hint); pushing an unsolicited MCP notification (MCP has no server-initiated tool result).
4. **`schema_version` stays 1.** All bundle fields are additive and optional (`kind`, `blocked_ms`, `exit_reason`, `recent_logcat`, `failed_requests`); `last_tree` becomes nullable because a frozen looper may not yield a tree.

---

## 2026-12-18 (Wayfinder Map 43 / #232, grilling #233: BridgeSession FSM, steering latch & owner identity)

**What:** Freeze how the Android bridge models execution state, so a human touch cannot be clobbered and single-flight ownership is distinct per client.

1. **`BridgeSession` = sealed reducer with a monotonic `steerEpoch`.** States: `Idle | Active(owner, epoch) | HumanSteering(epoch, since)`. Every state write is a compare-and-set on the epoch: a mutation that started at epoch `E` may write `Idle` at completion only while the epoch is still `E`. A human touch bumps the epoch and moves to `HumanSteering`, so late completions cannot overwrite it.
   - **In-flight caller keeps its real result** (`ok` or its own error), because the action already ran; the *next* mutation receives `409 HUMAN_STEERING`.
   - Epoch and state are in-memory and reset to `Idle` on bridge service restart (no persistence).
   - **Implementation note (council R1/R2):** `Active` also carries a unique per-mutation token and completion matches that token. This subsumes the epoch CAS: overlapping same-owner mutations cannot clobber each other, and a stale `Active` from an owner replaced by the single-flight timeout is replaceable.
   - *Why:* today `BridgeServer.kt` writes `IDLE` unconditionally after tap/type/keypress/back, which erases `HUMAN_STEERING` (guardrail 9: human always wins).
   - *Alternatives rejected:* returning `409` from the completed call (hides an action that actually ran); keeping unconditional `IDLE` (loses the latch); persisting the epoch across restarts (a stale latch after restart blocks agents for no reason).

2. **Only an explicit agent `device_tree` clears `HUMAN_STEERING`.** Background reads never clear it: `wait_for` polls, `X-Texure-Observer: inspect` reads and `X-Texure-Probe: 1` probes keep the latch. The existing silent `HUMAN_STEERING -> IDLE` in `GET /ui-tree` is removed for those callers.
   - *Why:* a background poll is not an agent re-plan; clearing on it defeats the human-wins signal.
   - *Alternatives rejected:* clearing on the next successful mutation (agent can never re-read safely); a new `acknowledge_steering` argument (changes the frozen tool shape); a TTL (silently loses a human's intent).
   - Passive inspector observation stays lock-free and read-only per the pre-locked decision (`DECISIONS.md` 2026-11-25, #6); it just no longer mutates state.

3. **Passive touch observer attaches for the whole active session.** While a client session is active (single-flight lock held), a non-consuming observer watches the app's own decor view, not only during recording or an in-flight mutation. It filters synthetic injections by marker `SYNTHETIC_DEVICE_ID = 0x7E01`; any real digitizer touch calls `setHumanSteering()`.
   - *Why:* a touch between two mutations is still a human takeover; `setHumanSteering()` currently has zero callers.
   - *Alternatives rejected:* mutation-only scope (misses between-mutation touches); recording-only scope (human-wins would not work in normal runs). Non-consuming is mandatory (BB-B13: zero interception).

4. **Client handle = `X-Texure-Client-Id`, then connection identity.** The header stays primary (the Rust MCP server already sends a random per-process id). When it is absent, the fallback is a per-connection identity (remote address + source port, or a per-connection counter), never bare `127.0.0.1`. The `409 BUSY` message names the owner label.
   - *Why:* every localhost client otherwise shares one owner and collides.
   - *Alternatives rejected:* requiring the header (breaks raw curl/HTTP); keeping the `127.0.0.1` fallback (does not fix the collision).

5. **`human_win.json` vs `steer_flow.json`: make intent explicit, keep both.** `human_win` = a real digitizer touch during a tap, asserts `HUMAN_STEERING` (device-only). `steer_flow` = tap, then an explicit agent `device_tree`, asserts `IDLE`. They test different laws (latch vs re-plan clear).
   - *Alternatives rejected:* aligning `human_win` to `IDLE` (near-duplicate scenarios); merging into one (loses the independent assertions).

**Constraints kept:** 6 MCP tools, 16 wire error codes, `schema_version: 1` unchanged. No new error codes.

---

## 2026-12-20 (Wayfinder Map 40 / #220, grilling #214: Unmapped follow-ups — `/health`, flow export, `serve`, Group F)

**What:** Freeze scope for NF-1..NF-4 before tests and implementation (user reply: `1a`, `accept oters`).

1. **Additive `GET /health` route (decision 1A).** Rather than removing the `/health` probe from `docs/runbook-device.md`, add `GET /health` to `docs/bridge-contract.md`, `BridgeServer.kt`, and `fake_bridge.rs`. Requires `Authorization: Bearer <token>`, bypasses the single-flight lock (control-plane), and returns `{ "ok": true, "rev": <n> }`. `schema_version` stays `1`; no new MCP tool (G7 6-tool freeze).
2. **Group F test IDs (`BB-F1`..`BB-F2`).** Register `BB-F1` (NF-2 versionable YAML/codemode export + replay) and `BB-F2` (NF-3 `texure-blackbox serve` over loopback/LAN TCP) in `docs/behavior-spec.md`, `docs_gate.rs`, and `texure-blackbox` (`write_first: true` in #215). NF-1 and NF-4 are enforced by `docs_gate.rs` assertions.
3. **NF-2 YAML export/replay with zero new Cargo dependencies.** Export/parse a flat Maestro-style YAML (`schema_version: 1`, `name`, `steps` with `$tree.rev` verify-at-execute) in `crates/texure-blackbox/src/recording.rs` alongside JSON scenario and TypeScript codemode outputs. Add `--yaml-out` on `record` and auto-detect `.yaml`/`.yml` on `replay`.
4. **NF-3 `texure-blackbox serve`.** Add `Commands::Serve` wrapping `FakeBridgeServer` with `--port` (default `8765`), `--scenario` (default `static_screen`), `--bind` (default `127.0.0.1`), `--token`, and `--root` (default `.`). Token precedence: `--token` -> `TEXURE_TOKEN` -> `~/.config/texure/config.toml` (fail fast if missing). Accept loopback and RFC1918 private LAN IPs only; refuse `0.0.0.0`, `::`, and public IPs (preserving G11).
5. **Phase 2 PR mode.** Single-PR mode on `wf/220-unmapped-followups` (atomic commits per ticket, self-review loop per code/test ticket, one PR to `main`, never merge from babysit).
6. **G11 accepted blast radius (NF-4, #219).** Explicitly accepted threat model: the LAN-only in-app debug bridge has **no TLS retrofit**. Compromise of the bearer token grants **arbitrary SQL execution** via `POST /state/db/exec` and **arbitrary outbound HTTP requests** via `POST /network/execute`. Remote unattended testing uses the outbound TLS-encrypted `wss://` companion tunnel; never expose port `8765` off-LAN or to untrusted networks.

---

## 2027-01-02 (Wayfinder Map 39 / #213, grilling #210: Truthful waits — `wait_for` validation & transient retry)

**What:** Freeze validation, timeout clamping, transient retry budget, and deadline error propagation for `wait_for` before tests (#211) and implementation (#212). All 5 decisions confirmed by the user (`1A`, `2A`, `3B`, `4A`, `5A`).

1. **Empty / whitespace `value` rejected (decision 1A).** Reject `value.trim().is_empty()` across all 4 `where` variants (`text`, `tag`, `visible`, `hidden`) in a shared `WaitForParams::validate()` helper called by `parse_tool_args` (and defensively before polling), returning JSON-RPC `-32602` (`invalid_params`): `"wait_for value must not be empty or whitespace; pass a non-empty substring or tag id"`. Keeps the 28 frozen `ErrorCode` values unchanged.
   - *Alternatives rejected:* allowing whitespace-only strings (`" "` matches multi-word labels); adding a new `ErrorCode` (breaks the 28-code freeze).
2. **`timeout` clamped to `[1, 30]` (decision 2A).** `self.timeout.unwrap_or(10).clamp(1, 30)` — `0` becomes `1s`, `> 30` stays `30s`, omitted stays `10s`. Guarantees a real wait and returns `{ ok: false, last_rev, hint, tree }` with `last_rev` present on expiry.
   - *Alternatives rejected:* rejecting `timeout < 1` with `-32602` (no `last_rev` on validation error); rejecting `timeout > 30` (breaks existing `test_wait_for_timeout_clamping`).
3. **Mid-poll transient error set (decision 3B).** Initial snapshot stays fail-fast so a dead or misconfigured bridge fails immediately. Mid-poll retries only `Offline` and `Busy` (plus tunnel `NotConnected`, `Disconnected`, and `Timeout` — narrowed from generic `RouteError::Transport` so `InvalidMessage`, `AuthFailed`, `Busy { owner }`, `Bind`, and `Handshake` abort immediately). `BridgeStopped` and all other `ErrorCode`s (`AuthFailed`, `NoConfig`, `LanPermissionDenied`, `NotificationsDisabled`, `ScreenOff`, `DeviceLocked`, `AppNotForeground`, `HumanSteering`, `CaptureFailed`, `AppCrashed`, etc.) abort immediately.
   - *Alternatives rejected:* retrying `BridgeStopped` (delays surfacing an explicit Stop); retrying `CaptureFailed` or initial snapshot (hides serialization bugs and delays offline reporting).
4. **Retry cadence & budget (decision 4A).** Fixed `500ms` delay between retries (capped by `remaining`), max `3` consecutive transient errors (reset to `0` on any successful fetch); the 4th consecutive transient error aborts immediately returning that error. Same rule across direct (WS + HTTP fallback) and tunnel paths.
   - *Alternatives rejected:* unbounded retries until deadline (stalls full 30s on real disconnects); exponential backoff (extra state beyond existing `500ms` poll cadence).
5. **Final deadline snapshot failure propagated (decision 5A).** At deadline expiry, propagate **any** error from the final tree fetch on both direct and tunnel paths rather than swallowing it into `ok: false`. On success, return the non-error `WAIT_TIMEOUT` payload `{ ok: false, last_rev, hint: "re-fetch device_tree and re-plan", tree }`.
   - *Alternatives rejected:* swallowing transient errors into last-known tree (returns stale `tree` at deadline); swallowing all errors (current direct bug, hides `AUTH_FAILED` / `BRIDGE_STOPPED`).

**Constraints kept:** `schema_version` stays `1`; 6 frozen MCP tools; 28 frozen `ErrorCode`s. New blackbox IDs: `BB-C5`..`BB-C8`. Phase 2 mode: single-PR on `wf/213-truthful-waits` (2 code-changing AFK tickets: #211, #212).

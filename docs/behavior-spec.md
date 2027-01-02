# Behavior spec

Defines observable behaviors of both components. This is the pre-implementation source of truth; every route/tool behavior below is decided, not proposed. Companion docs: contract (wire shapes), testing-architecture (how behaviors get verified).

Legend: [S] decided in LLD grilling round 3, 2026-10-30.

## 1. Android bridge (texure bridge SDK)

### 1.1 Lifecycle

| Behavior | Test ID | Spec [S unless noted] |
|---|---|---|
| Build variant | BB-A0, BB-B1 | Bridge code exists ONLY in debug builds. Gradle plugin fails release builds that leak it (future work in #2 line). |
| First boot | BB-B3, BB-B11 | Bridge generates auth token, stores it in app-private storage (app data of the debug applicationId). Token: stable across reboots and rebuilds. Rotation only via overlay "rotate" button [S]. |
| Boot with existing token | BB-B3 | Reuses stored token. Dev pairs ONCE per install. |
| Foreground service | BB-B2, BB-B5 | Starts with active client; keeps process alive while agent session may return. MIUI checklist (battery No restrictions + autostart) is surfaced in the Companion warning banner (non-blocking, guidance-only): bridge warns, does not refuse if unset. While at least one agent WebSocket session is open, `BridgeService` holds a `PARTIAL_WAKE_LOCK` and releases it when the last session closes or the service stops (map 222, #226) so HyperOS cannot freeze the background bridge. |
| Overlay | BB-B11 | Debug-only, small, shows URL + token + active state (@IDLE/@ACTIVE/@HUMAN). Includes a rotate-token button. Includes a "Show QR" toggle rendering a QR encoding URL + token (map #36, #33). |
| Shutdown | BB-B9 | Service stops when: overlay stop, or 10 min with zero clients. WS + HTTP ports close, screen overlay turns off. User stop mid-action = hard teardown: sockets close now, in-flight agent job aborted at the next step boundary with `BRIDGE_STOPPED` (conn-reset) [LLD A round 7]. Uninstall/force-stop = process death, zero code. |
| Bind conflict | BB-B1, BB-B2 | Fixed port occupied at start: service stops immediately; overlay + notification surface `PORT_IN_USE` + occupier hint. Agents see a connection failure; no fallback port (docs/lld-bridge.md §6) [LLD A round 7]. |

### 1.2 Screen state

| Behavior | Test ID | Spec |
|---|---|---|
| Keep screen on | BB-B6 | Debug-only `FLAG_KEEP_SCREEN_ON` overlay attaches while a client session is active (partial overlay, no wake lock) [S]. Detaches after 60s of zero clients, or when service stops. |
| Screen off while idle | BB-B6 | Overlay detached; agent's next action fails with `SCREEN_OFF` + hint to reopen app (v1 does not wake the device; v-next may add guarded wake). |
| Device locked while active | BB-B6 | Refuse all mutating actions with `DEVICE_LOCKED` + hint (unlock first). Read routes (`/ui-tree`) also refuse; secure screens are never read. |

### 1.3 Tree (`/ui-tree`)

| Behavior | Test ID | Spec |
|---|---|---|
| Extraction source [S] | BB-A1 | Own view hierarchy traversal from the root view (decorView). No accessibility service, ever. Compose = future framework adapter. VelaVoice (React Native) is covered since RN renders real native views. |
| Node filter [S] | BB-A1, BB-A6 | "Interesting" only nodes: `clickable`, `editable`, `scrollable`, non-empty `text`/`contentDescription`, containers capable of holding interesting descendants. Depth cap default 12 (bump-to param). Boring intermediates are dropped. |
| Node identity | BB-A1 | `test tag > view resource id > text > class+index` fallback chain. Weak RN ids expected; spike 1 verifies live whether they are usable (else RN adapter graduates early). Each `/ui-tree` node additionally carries `hash`: FNV-1a 64-bit hex over (ancestor path, stable tag/resource id, text snippet, class name), additive nullable under `schema_version` 1 (map #36, #29). Stable across rev bumps and non-structural updates (other-node text tweaks, identical re-extractions); changes on the node's own identity change (id/text/class/ancestry). |
| Rev | BB-A1, BB-A5 | Monotonic per tree mutation, backgrounding, OR human touch. Bumped rev = broadcast on `/ws` (`tree_changed {rev}`). |
| Dynamic tag (map #36, #31) | BB-A7 (intended; scenario owned by #35) | `POST /tag` attaches a custom tag to an own-window view (via `View.setTag`, so the tag survives in-session tree refreshes because the view object persists). The tag surfaces as the node's `/ui-tree` `id` (the existing `resolveNodeId` tag path), enabling targeting by tag text without an app rebuild — `wait_for` `tag` and `?subtree=<id>` find it. The tag IS the id, so the node's `hash` rotates on tagging (identity change per the #29 rule); a successful tag mutation bumps `rev` and broadcasts `tree_changed`. Targeting follows the `/tap` rev guard: stale `rev` or out-of-range `index` ⇒ `NODE_OUTDATED` + re-fetch hint; blank/oversized tag or missing field ⇒ HTTP 400 `BAD_REQUEST`. NOTE: tagging overwrites the view's existing `tag` slot (last writer wins); the bridge does not persist tags across process death. |

### 1.4 Mutating actions (`/tap`, `/type`, `/keypress`, `/back`)

| Behavior | Test ID | Spec |
|---|---|---|
| rev guard [S] | BB-A2, BB-B4 | Mutating call includes the `rev` it acts on. If it ≠ bridge `rev`: `NODE_OUTDATED` + hint to re-fetch. No auto-correct, no late resolve. **Verify-at-execute [E round 8]:** the worker re-traverses at dispatch and checks the identity chain at the referenced index; mismatch ⇒ `NODE_OUTDATED` too — an unobserved mid-press sub-tree refresh can't land a blind tap. **Hash targeting (map #36, #29):** `/tap`/`/type` accept optional `hash` (from the last `/ui-tree`); when present, verify prefers the given index on hash match, else resolves the `hash` across the fresh tree, else `NODE_OUTDATED`. The `rev` guard runs first and is unchanged. |
| App foregrounded [S] | BB-B5 | Rule: only foreground-app windows accept mutations. If in background: `APP_NOT_FOREGROUND` + hint. Bridge does not auto-launch its Activity (Android 10+ background-start rules + MIUI harden it). Agent must call launch/platform first. |
| Injection mechanism | BB-A2, BB-C1 | `Instrumentation.sendPointerSync` (own windows, non-main thread); `dispatchTouchEvent` replay is the documented fallback. On an OEM `SecurityException` (MIUI/HyperOS touch interception) the adapter logs and immediately replays the gesture via `activity.window.decorView.dispatchTouchEvent` (map 222, #225). See [spike doc](spike-injection.md). Bridge exposes which mechanism is compiled in at runtime via `device_tree` `verbose:true` metadata (parked for v1; discovery needed for test assertions). |
| Edge inset clamping (map 222, #225) | BB-A2, BB-C1 | Tap and swipe coordinates are clamped to a 16 dp safe inset from the decor view edges (`x ∈ [inset, width - inset]`, same for `y`) unless the caller explicitly requests edge coordinates (edge-swipe testing only). Xiaomi full-screen navigation gestures own the outer 15–20 dp, so an unclamped synthetic touch there can trigger a system back gesture instead of reaching the app. Clamping applies to both the `sendPointerSync` and `dispatchTouchEvent` paths. If the clamped point falls outside the node resolved for a `/tap`, the worker refuses with `INJECT_FAILED` instead of tapping a different location. |
| Keyboard | BB-A2, BB-C1, BB-C4 | `type` dispatches commit-able text into editable; `keypress` handles the enum `ENTER, BACK, DEL, TAB`. BACK is in-process (via `OnBackPressedDispatcher`/`Activity.dispatchKeyEvent`), not system-level. Main-thread execution only: if the main looper does not service BACK within 1 s, the action is aborted via a cancellation token without off-main fallback and refused with `INJECT_FAILED` (re-fetch tree, retry once). `rev` is not bumped on timeout or refusal. |
| Screen on/lock [S] | BB-B6 | `SCREEN_OFF`/`DEVICE_LOCKED` refusals as in 1.2. |
| Human wins [S] | BB-B7, BB-C3 | Synthetic injection events carry a marker deviceId injected at craft time. Any real digitizer touch observed during an active agent session: bumps rev, flips state to `HUMAN_STEERING`. State transitions are epoch CAS: a mutation that started before the touch cannot overwrite the latch at completion. A mutation arriving while steering: 409 `HUMAN_STEERING` + re-plan hint [E round 8]. Only an explicit agent `device_tree` clears the latch; background `wait_for`/inspector polls never do. The agent never auto-fights the human. |
| Node checks [E round 8] | BB-A2, BB-B4, BB-E1 | `tap` on a non-clickable node ⇒ `NODE_NOT_CLICKABLE`; `type` into a non-editable node ⇒ `NODE_NOT_EDITABLE`; unknown `?subtree=<id>` on `/ui-tree` ⇒ `NODE_NOT_FOUND`. Injection failure after both methods ⇒ `INJECT_FAILED`. |

### 1.5 Screenshot (`/screenshot`)

| Behavior | Test ID | Spec |
|---|---|---|
| Source | BB-A4 | Own window capture. No media projection UX. |
| Scale | BB-A4 | Query `scale`: `0.25|0.5|1.0`, default `0.5`. |
| Region (map #36, #30) | BB-A4 | Optional query `region=x,y,w,h`: crops the captured bitmap (full-resolution pixels) before compression, then applies `scale`. Rectangle is clamped to decorView bounds; malformed value or `w`/`h` ≤ 0 ⇒ HTTP 400 informative `BAD_REQUEST`. Additive query only; the `screenshot` MCP tool shape is unchanged (G7). |
| Failure | BB-A4, BB-B6, BB-E2 | `SCREEN_OFF`/`DEVICE_LOCKED`/`APP_NOT_FOREGROUND` refusals like mutations; own-window capture failure ⇒ `CAPTURE_FAILED` (reads keep working) [E round 8]. |

### 1.6 Transport

| Behavior | Test ID | Spec |
|---|---|---|
| Auth | BB-B3 | `Authorization: Bearer <token>` on every route. Mismatch: `AUTH_FAILED`. |
| WS | BB-A5 | `/ws` push: `tree_changed {rev}`. WS flap tolerated; HTTP routes are the snapshot authority. The server reconnects (bridge is passive listener plus pusher). |
| LAN only | BB-B2 | If phone and PC are on different LANs, connections simply fail; server-side hint tells the dev. Tailscale etc. = ROADMAP. |
| mDNS discovery (map #36, #32; map 27 #162) | BB-B2, BB-B1, BB-R19 | Additive LAN discovery. Bridge advertises `_texure._tcp.local.` port 8765 with TXT `version=0.1.0` + `appId=<debugApplicationId>` via platform `NsdManager`, unregistered on shutdown; on API 33–36 `NEARBY_WIFI_DEVICES` denial, `BridgeService` still attempts `NsdManager.registerService` and falls back to a non-fatal warning if registration returns null while keeping static-IP and loopback operation active (on API 37+ `ACCESS_LOCAL_NETWORK` denial, mDNS is skipped and bridge refuses direct/plain requests with `403 LAN_PERMISSION_DENIED` while keeping an authenticated Companion loopback tunnel path). Server with resolved `url="auto"` resolves it to `http://<discovered-host>:8765`; no answer in ~2 s fails over to `reverse_ws` if connected or preserves an explicit `OFFLINE` diagnostic naming mDNS unavailability, manual URL (`TEXURE_URL`), and companion tunnel. Omitted `url` stays `NO_CONFIG`. `schema_version` stays 1. |

### 1.7 Workflow recording (map #6, ticket #23)

| Behavior | Test ID | Spec |
|---|---|---|
| Session lifecycle | BB-B12 | `POST /recording/start` begins buffering and attaches the observer; `POST /recording/stop` ends it. Start is idempotent; stop while idle ⇒ `RECORDING_IDLE`. Auth required like every route (BB-B3). |
| Passive capture | BB-B13 | Observer attaches to the app's own decorView and never consumes or alters gestures: with recording OFF there is zero interception; with recording ON the touch stream behaves exactly as without the observer (human wins law, behavior-spec 1.4; agent-injected synthetic events are excluded by marker deviceId). |
| Event mapping | BB-B14 | Recorded actions: `tap` (down+up within threshold; node = smallest clickable/editable own-view containing the point, correlated via the tree extractor with index, id, text, cd, cls, rev), `type` (committed text on focused editable), `keypress` (BACK via dispatcher, ENTER via text commit), `pause` (gap ≥ 2s). All with `t` offsets from session start. |
| Export & clear | BB-B15 | `GET /recording/export` returns `{recording, count, actions}` per the contract; `DELETE /recording` clears the buffer, export then shows count 0. |
| Overlay control | BB-B12, BB-B13 | Debug overlay gains a Record/Stop toggle and a status indicator (recording state + recorded event count). Overlay button drives the same controller as the HTTP routes. |
| Hook lifecycle race guard (map #143) | BB-B16 | Hook install/uninstall uses an atomic `(IDLE \| INSTALLING \| ACTIVE \| UNINSTALLING, generation)` state machine; queued main-looper install/uninstall tasks verify their generation token and roll back failed installs to `IDLE` so a rapid `start -> stop -> start` cannot leave a stale `Window.Callback` installed or tear down a newer session. L2 (`mcp-fake`) verifies the HTTP `{recording, count, actions}` lifecycle and synthetic-tap exclusion boundary; L1 Robolectric (`RecordingMappingTest`) exercises the main-looper generation barrier. |
| Synthetic key & overlay window-coordinate exclusion (map #143) | BB-B17 | `onKeyObserved` excludes events with `SYNTHETIC_DEVICE_ID` (and muted agent mutations), and overlay touch exclusion compares `event.x`/`event.y` against `getLocationInWindow` (not `getLocationOnScreen`). L2 (`mcp-fake`) verifies the HTTP synthetic-key exclusion boundary; L1 Robolectric (`RecordingMappingTest`) exercises `KeyEvent` deviceId filtering and window-relative overlay hit-testing. |

## 2. MCP server (texure-server, Rust)

### 2.1 Config & startup [S]

| Behavior | Test ID | Spec |
|---|---|---|
| Config file | BB-B1 | TOML at standard config dir (`~/.config/texure/config.toml` on Linux/macOS, analogous on Windows). `TEXURE_URL`, `TEXURE_TOKEN` env vars override file values. |
| Startup | BB-B1, BB-B2 | Server process starts for the MCP host regardless of device health. It does NOT fail fast on missing device. First connection attempt is lazy on first tool call. |
| Missing config | BB-B1 | Any tool call responds with a `NO_CONFIG` error with exact fix hint (create file / set env). |
| Device unreachable | BB-B2 | Tool call responds with `OFFLINE` + hint (same LAN? app running? fg service alive?). Reconnect with 1s-5s-15s backoff on WS. |
| Config `url="auto"` discovery (map #36, #32; map 27 #162) | BB-B1, BB-B2, BB-R19 | Resolved `url` exactly `"auto"` triggers mDNS discovery (see §1.6 row); success rewrites the URL to the discovered bridge, timeout falls back to connected `reverse_ws` or preserves `OFFLINE` diagnostic naming mDNS unavailability, manual URL (`TEXURE_URL`), and companion tunnel. Omitted `url` is unchanged (`NO_CONFIG`). |

### 2.2 Tools (6, frozen)

| Tool | Test ID | Behavior |
|---|---|---|
| `device_tree` | BB-A0, BB-A1, BB-A6 | Fetches `/ui-tree`, returns JSON. Params: `max_depth` override. |
| `tap` / `type` / `keypress` | BB-A0, BB-A2, BB-A3 | Mutations with rev guard. Return `{ok:true}` or the error text. |
| `screenshot` | BB-A0, BB-A4 | Returns PNG image content. `scale` param. |
| `wait_for` | BB-A0, BB-C2, BB-C5, BB-C6, BB-C7, BB-C8 | Condition grammar: `{where: text\|tag\|visible\|hidden, value: string}, timeout`. Rejects empty/whitespace-only `value` across all 4 `where` variants with JSON-RPC `-32602` (`"wait_for value must not be empty or whitespace; pass a non-empty substring or tag id"`). `timeout` defaults to `10` and is clamped to `[1, 30]` (`0 -> 1s`, `> 30 -> 30s`). Initial snapshot is fail-fast; mid-poll retries transient `OFFLINE`/`BUSY` (and tunnel `NotConnected`/`Disconnected`/`Timeout`) every `500ms` (capped by `remaining`), max `3` consecutive transient errors (reset on success; 4th aborts returning the error), while `BRIDGE_STOPPED` and all other codes abort immediately. Listens on `/ws` for matching `tree_changed`; if WS down, falls back to HTTP polling every `500ms`. On timeout: fetches one final snapshot (propagating any fetch error on both direct and tunnel paths) and returns non-error `{ok:false, last_rev, tree}` + hint `"re-fetch device_tree and re-plan"`. |
| all tools | BB-A0, BB-A3, BB-B10 | Optional `verbose:true` param returns the full JSON error payload instead of the one-liner [S]. |

### 2.3 Error surface [S]

Every tool failure is a TEXT tool result:

```
NODE_OUTDATED: tree refreshed since reference; re-run device_tree
```

- One line: `CODE: human message`
- With `verbose:true`: full JSON error body (bridge code, HTTP status, ws state, device state).

| Behavior | Test ID | Spec |
|---|---|---|
| Crash surfacing (map #223, #231) | BB-B2 | A dropped direct call (`OFFLINE`/`BRIDGE_STOPPED`), a dropped live `/ws` socket, or a failed tunnel call marks a pending crash check. On the next call over a direct bridge transport the server queries `GET /last-crash` before executing anything; a bundle newer than the last surfaced one becomes a one-line `APP_CRASHED` tool error (verbose adds the full bundle: stack trace, last UI tree, recent logcat, failed requests). Each bundle surfaces once; a 404 or an older bundle clears the check, and only a network-failed check retries on a later call. The companion tunnel has no `/last-crash` RPC yet, so the check runs when a direct transport is selected. BB-B2 covers the `OFFLINE` transport surface; the drop → check → `APP_CRASHED` wiring is covered by L1 integration `test_call_tool_surfaces_app_crashed_after_socket_drop`. |

Server daemon NEVER dies from tool errors; it dies only if the harness kills it.

### 2.4 Concurrency [S]

| Behavior | Test ID | Spec |
|---|---|---|
| Single-flight lock | BB-B8, BB-B18 | First MCP client session that acquires becomes owner. Second concurrent session gets `BUSY` + owner identity (client id/connection handle). |
| Release | BB-B9 | Identified owners: 60s idle with no tool calls (the bridge has no disconnect hook). Headerless per-connection owners: released when their request ends. |
| Rationale | BB-B8 | Debug tool, one dev, one bridge. Two drivers drops finger precision; do not build races. |

## 3. Shared state machine (both sides agree)

```
   UNPAIRED  -> (overlay shows token; server config set) -> OFFLINE
   OFFLINE   -> (server dial succeeds)                   -> ONLINE(IDLE)
   ONLINE(IDLE) -> (mutation or screenshot or wait_for)   -> ONLINE(ACTIVE)
   ONLINE(ACTIVE) -> (human touch detected)               -> HUMAN_STEERING (rev++)
   ONLINE(ACTIVE) -> (mutation completes after a touch)   -> HUMAN_STEERING (epoch CAS: no clobber)
   HUMAN_STEERING -> (agent re-fetch)                     -> ONLINE(IDLE)
   HUMAN_STEERING -> (background wait_for/inspector poll) -> HUMAN_STEERING (unchanged)
   ANY        -> (screen off / locked)                    -> REFUSING (`SCREEN_OFF`/`DEVICE_LOCKED`)
   ANY        -> (app backgrounded)                       -> REFUSING_MUTATIONS (`APP_NOT_FOREGROUND`; reads still succeed but the refusal hint warns they may be stale)
   ANY        -> (60s no clients on bridge)               -> OFFLINE (service stops)
   ONLINE     -> (loser client arrives)                   -> REFUSING (`BUSY`, owner shown)
```

Rules:
- Bridge and server compute no state on their own; each derives state from connection + device facts. State is surfaced, not hidden.
- Every refusal carries a correction hint, keeping agents (the primary consumer) self-sufficient.

## 3R. Remote companion, gateway, Shizuku & pairing [R] (maps 10–13, write-first)

Rows below are the write-first contract established by map 9 (issue #41). The red blackbox
suite BB-R1..R13 is authored against them BEFORE any implementation exists; each row flips
red→green when its owning map (10–13) lands. Remote surfaces are protocol-only here: the
desktop server and companion app talk over a reverse WebSocket tunnel (primary transport,
config-driven fallback order); Shizuku is used only for remote lifecycle bootstrap.

| Behavior | Test ID | Spec |
|---|---|---|
| Reverse WS handshake | BB-R1 | Companion dials the desktop `wss://` tunnel endpoint with a valid bearer token; server accepts and the tunnel enters CONNECTED state. |
| Reverse WS auth rejection | BB-R2 | Mismatched bearer token → connection refused with `AUTH_FAILED` and no tunnel established. |
| Reverse WS reconnect | BB-R3 | Companion re-registers on the tunnel after a drop until CONNECTED again. Backoff scheduling is companion-supervisor behaviour (L3, `docs/runbook-device.md`); the L2 blackbox asserts only re-registration. |
| Gateway proxying (read) | BB-R4 | Desktop forwards `device_tree` RPC encapsulated in the tunnel envelope to the target bridge; result returned verbatim. |
| Gateway proxying (mutate) | BB-R5 | Desktop forwards `tap` with verify-at-execute revision check; stale payload is refused. |
| Gateway error propagation | BB-R6 | Bridge error `NODE_OUTDATED` is relayed through the tunnel unchanged (code, message, hint). |
| Shizuku wake & keyguard | BB-R7 | Remote `wake` + `keyguard_dismiss` executed via Shizuku shell when screen is off/locked. |
| Shizuku cold start | BB-R8 | If the target bridge is offline, `am start` cold-launches the target app before reconnect. |
| Shizuku permission grant | BB-R9 | `pm grant` auto-grants declared runtime permissions for the target app. |
| Shizuku fallback tap | BB-R10 | System-level `input tap` injection for OS permission popups outside the app's own windows (documented exception, Shizuku-gated). |
| Pairing QR payload | BB-R11 | QR payload carries `wss://` endpoint + bearer token; payload validates against the pairing schema. |
| Transport fallback | BB-R12 | When the reverse WS tunnel is absent, transport resolution fails over to the next configured transport (`lan_direct`). |
| Remote single-flight | BB-R13 | Second remote tunnel connection while one is active → `BUSY` refusal with owner identity. |
| Tunnel upgrade Origin, token & frame guard | BB-R14 | Upgrade with non-allowlisted `Origin` header is refused (`403`); absent `Origin` + valid token succeeds; token comparison is constant-time on HTTP header and `register` frame (`subtle`, L1-verified); frames > 4 MiB / assembled messages > 16 MiB (L1-verified) are rejected (Map 25, #152/#153/#154). |
| Pre-token URL validation (G11 boundary) | BB-R15 | Direct bridge client refuses non-LAN/public URLs, userinfo, and non-HTTP schemes with `NO_CONFIG` before attaching bearer token and disables HTTP redirects (`INJECT_FAILED`, `http_status = 302`); tunnel client `validate_tunnel_url` refusal of `http://` and non-loopback `ws://` before token attach is L1-verified in `companion` (Map 25, #152/#153/#154). |
| Bounded tunnel RPC tasks & flood backpressure | BB-R16 | Concurrent connection flood on the gateway enforces the `16`-connection cap and preserves heartbeats (`tunnel_flood_bound.json`); companion per-message task cap `MAX_IN_FLIGHT_RPC = 16` + correlated `BUSY` backpressure is L1-verified in `companion` (Map 25, #152/#153/#154). |
| MIUI battery-killer warning | BB-R17 | When target bridge/FGS reports STOPPED or offline, device_state surfaces battery_warning: true (plus battery_warning_reason, e.g. `fgs_stopped` / `bridge_offline`) and the Companion dashboard displays the non-blocking, guidance-only MIUI/HyperOS checklist ('No restrictions' + 'Autostart ON' + link to docs/runbook-device.md). Dismissible per offline incident; automatically resurfaces after bridge recovery and a subsequent stop. No device settings mutation and no runtime ADB. |
| LAN permission denied refusal | BB-R18 | On API 37+ when `ACCESS_LOCAL_NETWORK` is denied, `BridgeService` binds `127.0.0.1` only, skips mDNS, and refuses direct/plain requests with HTTP `403` `LAN_PERMISSION_DENIED` + hint naming `ACCESS_LOCAL_NETWORK` and recommending Settings grant or companion tunnel, while keeping an authenticated Companion loopback path (`X-Texure-Transport: companion-tunnel`) operational; `BridgeOverlay`, service notification, and Companion `device_state` surface the denial and hint. On API 33–36 when `NEARBY_WIFI_DEVICES` is denied, `BridgeService` still attempts mDNS registration and surfaces a non-fatal warning if unavailable while keeping static-IP and loopback operation functional (Map 27, #160/#161/#162). |
| mDNS unavailable & tunnel fallback | BB-R19 | When `url="auto"` mDNS discovery finds no bridge (multicast blocked / Android LNP), `resolve_transport` preserves an explicit `OFFLINE` diagnostic naming mDNS unavailability, manual URL entry (`TEXURE_URL`), and the companion tunnel (`reverse_ws`); manual URL remains reachable, and when `reverse_ws` is connected both `url="auto"` failure and call-time `OFFLINE`/`LAN_PERMISSION_DENIED` on `lan_direct` (reads / rev-guarded calls) fail over to `reverse_ws` (Map 27, #160/#161/#162). |
| Device LAN HTTP connectivity probe | BB-R20 | Device-tagged HTTP connectivity and `device_tree` reachability probe on hardware (cleanly skipped when no phone is attached; permission-denial & `NsdManager` checks run in `LanPermissionCheckerTest` and L3 runbook) (Map 27, #160/#161/#162). |

## 3N. In-app network interception & dynamic API mocking [N] (map 14, #69)

Rows below define the contract for in-app OkHttp network request interception, dynamic regex mock rule matching, synthetic response generation, and request payload history inspection.

| Behavior | Test ID | Spec |
|---|---|---|
| Dynamic mock response | BB-N1 | Register mock rule via `/network/mocks`, execute request, verify synthetic response is returned matching status, headers, and body. |
| Request history capture | BB-N2 | Capture in-flight HTTP requests into rolling ring buffer and query `/network/history` with optional URL filtering. |
| Runtime passthrough toggle | BB-N3 | Disable mocking via `/network/mode`; requests proceed via real network passthrough untouched. |

## 3S. Application state seeding, inspection & snapshot engine [S] (map #74)

Rows below define the contract for debug-only state inspection, direct seeding of SharedPreferences and SQLite/Room databases, Day-0 clean-slate resets, and named state snapshots.

| Behavior | Test ID | Spec |
|---|---|---|
| Clean-slate reset | BB-S1 | Trigger `POST /state/reset` with scope, verify target data directories/caches are purged to clean-slate and pairing token is preserved. |
| SharedPreferences seeding | BB-S2, BB-E3 | Mutate preferences via `POST /state/prefs`, verify updated key values via `GET /state/prefs` and tree revision bump. |
| State snapshot save & restore | BB-S3, BB-E3 | Save snapshot via `POST /state/snapshots/save`, mutate state, restore snapshot via `POST /state/snapshots/restore`, verify restored key-value and database state. |
| Logcat level filtering | BB-L1 | Query `GET /logs?level=ERROR`, verify response only contains logs matching minimum severity ERROR. |
| Logcat timestamp filtering | BB-L2 | Query `GET /logs?since=<timestamp>`, verify response only returns entries newer than timestamp. |
| Logcat buffer clear | BB-L3 | Trigger `DELETE /logs`, verify subsequent query is empty and buffer is cleared. |

## 3D. Deep-link & push notification simulator [D] (map 18, #87)

Rows below define the contract for package-scoped deep-link intent routing and native push notification simulation with auto-channel creation.

| Behavior | Test ID | Spec |
|---|---|---|
| Deep-link intent dispatch | BB-D1 | Dispatch deep-link intent via `POST /intent`, verify package scoping enforcement (`intent.setPackage(context.packageName)`), activity resolution, and tree revision bump. |
| Push notification simulation | BB-D2, BB-E4 | Simulate notification via `POST /notification/simulate`, verify automatic debug channel creation (`texure_debug_channel`), pending intent attachment, and notification dismissal via `DELETE /notification`. |
| Cross-package intent rejection | BB-D3 | Attempt cross-package intent dispatch, verify hard rejection with HTTP 400 error enforcing Guardrail G6 boundary. |

## 3X. Accessibility, locale & layout stress simulation [X] (map 19, #91)

Rows below define the contract for in-process configuration overrides (font scale, dark mode, RTL locales, orientation) and text-clipping/overflow detection in UI extraction.

| Behavior | Test ID | Spec |
|---|---|---|
| In-process font scale & clipping | BB-X1 | Apply `font_scale=1.5` via `POST /config/stress`, verify in-process configuration update, tree revision bump, and `clipped: true` flags on truncated text. |
| Dark mode & locale override | BB-X2 | Apply `dark_mode=true` and RTL locale via `POST /config/stress`, verify configuration update, night mode, and tree revision bump. |
| Configuration stress reset | BB-X3 | Reset configuration via `DELETE /config/stress`, verify return to baseline device configuration. |

## 3P. MCP protocol & typed tool results alignment [P] (map 20, #135)

Rows below define the contract for MCP spec 2025-06-18 alignment: protocolVersion negotiation, outputSchema and explicit readOnly/destructive annotations in tools/list, structuredContent in tool results, and isError error mapping.

| Behavior | Test ID | Spec |
|---|---|---|
| Protocol version negotiation | BB-P1 | `initialize` negotiates and echoes supported `protocolVersion` (`2024-11-05`, `2025-06-18`); unsupported versions cleanly return JSON-RPC error `-32602`. |
| Tool metadata advertisement | BB-P2 | `tools/list` returns exactly 6 frozen tools, each advertising contract-owned `outputSchema` and explicit boolean `annotations` (`readOnlyHint` / `destructiveHint`). |
| Typed tool results | BB-P3 | Successful tool execution returns typed payload in `structuredContent` conforming to `outputSchema` alongside text fallback in `content`. |
| Tool error separation & liveliness | BB-P4 | Tool-level execution failures return `isError: true` with error details in `structuredContent` and text fallback in `content`; server daemon stays alive. |

## 3F. Flow export & FakeBridge serve [F] (map 40, #220)

Rows below cover NF-2 (versionable YAML/codemode flow export + deterministic CI replay) and NF-3 (`texure-blackbox serve` running `FakeBridge` over an authenticated loopback/LAN TCP socket). No new MCP tools are added (6-tool freeze, G7) and `schema_version` stays `1`.

| Behavior | Test ID | Spec |
|---|---|---|
| Versionable flow export & replay | BB-F1 | Recorded bridge actions export to Maestro-style YAML (`schema_version: 1`) and a TypeScript codemode script calling the 6 frozen MCP tools; replaying the exported YAML through `--target mcp-fake` reproduces the same final tree deterministically. |
| FakeBridge TCP serve | BB-F2 | `texure-blackbox serve` binds a loopback or RFC1918 LAN TCP socket, refuses missing/wrong bearer tokens (`401 AUTH_FAILED`), refuses off-LAN/wildcard bind addresses (preserving G11), accepts the configured token, and serves contract HTTP routes (`/ui-tree`, `/health`, `/tap`, etc.) plus `/ws` with `rev` semantics so the real MCP server can drive it over `--target http`. |

## 4. Explicit non-behaviors (v1)

- No auto-wake of a powered-off screen by the in-app bridge (remote wake via Shizuku in §3R BB-R7 is an explicitly guarded remote bootstrap exception).
- No global/system UI interaction outside the app's own windows (keys, nav bar, notifications), except for the scoped Shizuku system permission popup fallback in BB-R10.
- No accessibility service, no LATIN access shortcuts, no MIUI special toggles beyond the battery checklist.
- No multi-device fanout, no release-build bridge, no token auto-rotation, no CI cloud relay.

## 5. Verification hooks (link to testing-architecture)

- Every behavior row above maps to a fixture or scenario to be authored in testing-architecture doc: FakeBridge scenarios `static_screen`, `stale_screen`, `slow_screen`, `auth_reject`, `human_win` (NEW: synthetic device id marker), `lock_screen`, `backgrounded`, `headerless_owner_release` (BB-B18: per-connection owner identity, released per request), Group R remote/gateway scenarios `reverse_ws_handshake`, `reverse_ws_auth_reject`, `reverse_ws_reconnect`, `gateway_proxy_tree`, `gateway_proxy_tap`, `gateway_error_propagation`, `shizuku_wake_keyguard`, `shizuku_cold_start`, `shizuku_pm_grant`, `shizuku_input_tap`, `pairing_qr`, `transport_fallback`, `tunnel_single_flight` (BB-R1..BB-R13), plus Map 25 tunnel hardening scenarios `tunnel_origin_auth_guard`, `tunnel_url_validation`, `tunnel_flood_bound` (BB-R14..BB-R16), plus MIUI battery-killer warning scenario `battery_warning` (BB-R17), plus Android 16 LNP permission-denied, mDNS-unavailable fallback, and device probe scenarios `lan_permission_denied`, `mdns_unavailable_fallback`, `lnp_device_probe` (BB-R18..BB-R20), plus Group N network scenarios `network_mock_response`, `network_history`, `network_mode_passthrough` (BB-N1..BB-N3), plus Group S state scenarios `state_reset`, `state_prefs`, `state_snapshots` (BB-S1..BB-S3), plus Group L log scenarios `logs_level_filter`, `logs_since_filter`, `logs_clear` (BB-L1..BB-L3), plus Group D deep-link and notification scenarios `deep_link_intent`, `notification_simulate`, `cross_package_intent` (BB-D1..BB-D3), plus Group X layout stress scenarios `font_scale_clipping`, `dark_mode_locale`, `config_stress_reset` (BB-X1..BB-X3), plus Group P MCP protocol scenarios `mcp_protocol_version`, `mcp_tools_metadata`, `mcp_structured_content`, `mcp_is_error` (BB-P1..BB-P4), plus Group E error taxonomy scenarios `node_checks`, `capture_failed`, `state_errors`, `notification_permissions` (BB-E1..BB-E4), plus Group F flow export and FakeBridge serve scenarios `flow_export_replay`, `fake_bridge_serve` (BB-F1..BB-F2), plus Map 39 truthful-waits scenarios `wait_for_empty_value`, `wait_for_timeout_clamp`, `wait_for_transient_retry`, `wait_for_ws_fallback_tree` (BB-C5..BB-C8).
- The spec as a whole is the input to the behavior-driven test matrix; breaking a row is a bug, not a choice.

### 5.1 Error code to test-ID & fixture matrix (Map 23, #144; Map 27, #162)

All 28 error codes (+ 1 non-error `WAIT_TIMEOUT` row) are defined in `docs/bridge-contract.md` and existing behavior rows above.

| Code | Surface | HTTP | Scenario / Test ID | Fixture (`contract/fixtures/`) |
|---|---|---|---|---|
| `NO_CONFIG` | mcp | — | `BB-B1`, `BB-B10` (`no_config.json`, `verbose_errors.json`) | `error_no_config.json` |
| `OFFLINE` | mcp | — | `BB-B2`, `BB-R12` (`device_offline.json`, `transport_fallback.json`) | `error_offline.json` |
| `AUTH_FAILED` | bridge | 401 | `BB-B3`, `BB-R2` (`auth_reject.json`, `reverse_ws_auth_reject.json`) | `error_auth_failed.json` |
| `BUSY` | bridge | 409 | `BB-B8`, `BB-R13` (`busy_second_client.json`, `tunnel_single_flight.json`) | `error_busy.json` |
| `NODE_OUTDATED` | bridge | 400 | `BB-A3`, `BB-A8`, `BB-B4`, `BB-R5`, `BB-R6` | `error_node_outdated.json` |
| `NODE_NOT_CLICKABLE` | bridge | 400 | `BB-E1` (`node_checks.json`, L2 `mcp-fake`) | `error_node_not_clickable.json` |
| `NODE_NOT_EDITABLE` | bridge | 400 | `BB-E1` (`node_checks.json`, L2 `mcp-fake`) | `error_node_not_editable.json` |
| `NODE_NOT_FOUND` | bridge | 400 | `BB-E1` (`node_checks.json`, L2 `mcp-fake`) | `error_node_not_found.json` |
| `INJECT_FAILED` | bridge | 400 | `BB-C4`, `BB-E1` (`slow_main_back.json`, `node_checks.json`, L2 `mcp-fake`) | `error_inject_failed.json` |
| `CAPTURE_FAILED` | bridge | 400 | `BB-E2` (`capture_failed.json`, L2 `mcp-fake`) | `error_capture_failed.json` |
| `APP_NOT_FOREGROUND` | bridge (`device` + L2 twin) | 400 | `BB-B5` (`backgrounded.json`, `device`), `BB-E2` (`capture_failed.json`, L2 twin) | `error_app_not_foreground.json` |
| `SCREEN_OFF` | bridge (`device` + L2 twin) | 400 | `BB-B6` (`lock_screen.json`, `device`), `BB-E2` (`capture_failed.json`, L2 twin) | `error_screen_off.json` |
| `DEVICE_LOCKED` | bridge (`device` + L2 twin) | 400 | `BB-B6` (`lock_screen.json`, `device`), `BB-E2` (`capture_failed.json`, L2 twin) | `error_device_locked.json` |
| `HUMAN_STEERING` | bridge (`device`) | 409 | `BB-B7` (`human_win.json`, `device`) | `error_human_steering.json` |
| `RECORDING_IDLE` | bridge | 400 | `BB-B12` (`recording_lifecycle.json`, `http`) | `error_recording_idle.json` |
| `BRIDGE_STOPPED` | bridge / server conn-reset | conn-reset | L1 unit (bridge_client.rs conn-reset) / BB-B9 | `error_bridge_stopped.json` |
| `PORT_IN_USE` | bridge (device-only, no HTTP) | — | none (device-side bind conflict; no HTTP/blackbox coverage) | — (no HTTP envelope) |
| `DB_NOT_FOUND` | bridge | 404 | `BB-E3` (`state_errors.json`, L2 `mcp-fake`) | `error_db_not_found.json` |
| `SQL_ERROR` | bridge | 400 | `BB-E3` (`state_errors.json`, L2 `mcp-fake`) | `error_sql_error.json` |
| `SNAPSHOT_NOT_FOUND` | bridge | 404 | `BB-E3` (`state_errors.json`, L2 `mcp-fake`) | `error_snapshot_not_found.json` |
| `SNAPSHOT_ERROR` | bridge | 400 | `BB-E3` (`state_errors.json`, L2 `mcp-fake`) | `error_snapshot_error.json` |
| `RESTORE_ERROR` | bridge | 400 | `BB-E3` (`state_errors.json`, L2 `mcp-fake`) | `error_restore_error.json` |
| `COMMIT_FAILED` | bridge | 500 | `BB-E3` (`state_errors.json`, L2 `mcp-fake`) | `error_commit_failed.json` |
| `CROSS_PACKAGE_FORBIDDEN` | bridge | 400 | `BB-D3` (`cross_package_intent.json`, L2 `mcp-fake`) | `error_cross_package_forbidden.json` |
| `ACTIVITY_NOT_FOUND` | bridge | 400 | `BB-D1` (`deep_link_intent.json`, L2 `mcp-fake`) | `error_activity_not_found.json` |
| `NOTIFICATIONS_DISABLED` | bridge | 403 | `BB-E4` (`notification_permissions.json`, L2 `mcp-fake`) | `error_notifications_disabled.json` |
| `LAN_PERMISSION_DENIED` | bridge | 403 | `BB-R18` (`lan_permission_denied.json`, L2 `mcp-fake` + `mcp-real`) | `error_lan_permission_denied.json` |
| `APP_CRASHED` | mcp | — | `BB-B2` (`OFFLINE` transport surface); wiring covered by L1 integration `test_call_tool_surfaces_app_crashed_after_socket_drop` | `error_app_crashed.json` |
| `WAIT_TIMEOUT` *(non-error)* | mcp | — | `BB-C2` (`slow_screen.json`, `mcp`) | — (`{ "ok": false, "last_rev": N }`) |

Route-level `BAD_REQUEST` input-validation errors are documented per-route outside the 28-code `ErrorCode` freeze.

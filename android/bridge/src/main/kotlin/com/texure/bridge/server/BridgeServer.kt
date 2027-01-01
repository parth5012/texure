package com.texure.bridge.server

import android.app.Activity
import android.app.KeyguardManager
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.view.Window
import com.texure.bridge.crash.BridgeCrashHandler
import com.texure.bridge.config.BridgeConfigStress
import com.texure.bridge.config.ConfigStressResult
import com.texure.bridge.intent.BridgeIntentDispatcher
import com.texure.bridge.intent.IntentDispatchResult
import com.texure.bridge.notification.BridgeNotificationSimulator
import com.texure.bridge.notification.NotificationSimulateResult
import com.texure.bridge.logcat.BridgeLogcatReader
import com.texure.bridge.model.BridgeError
import com.texure.bridge.model.BridgeState
import com.texure.bridge.model.Key
import com.texure.bridge.recording.RecordingController
import com.texure.bridge.service.LanPermissionChecker
import com.texure.bridge.storage.BridgeTokenManager
import com.texure.bridge.tree.BridgeTreeExtractor
import com.texure.bridge.worker.BridgeWorker
import com.texure.bridge.worker.WorkerResult
import fi.iki.elonen.NanoHTTPD
import fi.iki.elonen.NanoWSD
import okhttp3.MediaType.Companion.toMediaTypeOrNull
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.IOException
import com.texure.bridge.state.BridgeStateDb
import com.texure.bridge.state.BridgeStatePrefs
import com.texure.bridge.state.BridgeStateSnapshot
import java.util.concurrent.CopyOnWriteArraySet
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

class BridgeServer(
    private val context: Context,
    port: Int = 8765,
    private val tokenManager: BridgeTokenManager = BridgeTokenManager(context),
    private val activityProvider: () -> Activity?,
    private val crashHandler: BridgeCrashHandler? = null,
    private val treeExtractor: BridgeTreeExtractor = BridgeTreeExtractor(),
    private val worker: BridgeWorker = BridgeWorker(activityProvider, treeExtractor),
    val recordingController: RecordingController = RecordingController(activityProvider, treeExtractor),
    val statePrefs: BridgeStatePrefs = BridgeStatePrefs(context),
    val stateDb: BridgeStateDb = BridgeStateDb(context),
    val stateSnapshot: BridgeStateSnapshot = BridgeStateSnapshot(context),
    val logcatReader: BridgeLogcatReader = BridgeLogcatReader(),
    configStress: BridgeConfigStress? = null,
    hostname: String? = null,
    private val lanPermissionCheck: () -> LanPermissionChecker.LanPermissionStatus = {
        LanPermissionChecker.check(context)
    }
) : NanoWSD(hostname, port) {

    init {
        logcatReader.onErrorLogged = { entry ->
            broadcastLogError(entry)
        }
        // While the recording observer is installed it is the touch pipeline;
        // it forwards real gestures here so steering works without a second
        // wrapper (which would orphan the recording callback, BB-B16).
        recordingController.onHumanTouch = { downTime -> latchTouchIfNew(downTime) }
    }

    private val mainHandler = Handler(Looper.getMainLooper())
    private val activeWebSockets = CopyOnWriteArraySet<BridgeWebSocket>()
    internal var onWebSocketBroadcast: ((String) -> Unit)? = null
    // Map 222 (#226): BridgeService keeps a PARTIAL_WAKE_LOCK while any
    // agent WebSocket session is open so HyperOS cannot freeze the bridge.
    internal var onWebSocketSessionChange: ((Boolean) -> Unit)? = null
    // Serializes membership changes with the presence snapshot and callback
    // delivery: NanoHTTPD runs connections on separate threads, so a stale
    // last-close `false` could otherwise arrive after a newer `true`.
    private val wsSessionLock = Any()
    private val sessionReducer = BridgeSessionReducer()

    // Single-flight lock
    @Volatile private var activeOwner: String? = null
    @Volatile private var lastOwnerActivityTime: Long = 0L
    private val lockTimeoutMs = 60_000L

    // Per-connection identity for headerless clients (Map 43): a bare
    // 127.0.0.1 would make every localhost client share one owner.
    private val connectionSeq = java.util.concurrent.atomic.AtomicLong(0)
    // Keyed by the connection's input stream: it is the stable per-connection
    // object, independent of how NanoHTTPD allocates IHTTPSession objects.
    private val connectionIds = java.util.Collections.synchronizedMap(
        java.util.WeakHashMap<java.io.InputStream, String>()
    )

    // Passive, non-consuming touch observer (Map 43): attached once a client
    // session exists; latches HUMAN_STEERING on real digitizer touches only.
    @Volatile private var observedWindow: java.lang.ref.WeakReference<Window>? = null
    @Volatile private var installedCallback: java.lang.ref.WeakReference<SessionTouchCallback>? = null
    @Volatile private var lastLatchDownTime: Long = -1L
    private val headerlessInFlight = HashMap<String, Int>()
    @Volatile private var stopped = false
    // WS writes are synchronous; never run them on the main thread from a
    // touch dispatch (a slow client would ANR the app).
    private val touchBroadcastExecutor = java.util.concurrent.Executors.newSingleThreadExecutor { r ->
        Thread(r, "texure-touch-broadcast").apply { isDaemon = true }
    }

    val state: BridgeState get() = sessionReducer.current.state

    val intentDispatcher: BridgeIntentDispatcher = BridgeIntentDispatcher(context, treeExtractor) { rev ->
        broadcastTreeChanged(rev)
    }
    val notificationSimulator: BridgeNotificationSimulator = BridgeNotificationSimulator(context)
    val configStress: BridgeConfigStress = configStress ?: BridgeConfigStress(activityProvider, treeExtractor) { rev ->
        broadcastTreeChanged(rev)
    }

    fun setHumanSteering() {
        broadcastTreeChanged(latchHumanTouch())
    }

    /** Latches steering and bumps rev; returns the new rev. Cheap and safe on main. */
    private fun latchHumanTouch(): Long {
        sessionReducer.onHumanTouch()
        return treeExtractor.bumpRev()
    }

    /** One latch per gesture, from either touch route (observer or recording). */
    private fun latchTouchIfNew(downTime: Long) {
        if (downTime == lastLatchDownTime) return
        lastLatchDownTime = downTime
        val rev = latchHumanTouch()
        try {
            touchBroadcastExecutor.execute { broadcastTreeChanged(rev) }
        } catch (_: java.util.concurrent.RejectedExecutionException) {
            // Server stopped between the latch and the post.
        }
    }

    /** Starts a mutation; null means the human-wins latch refuses it (Map 43). */
    private fun beginMutation(): Long? = sessionReducer.beginMutation(activeOwner ?: "client")

    /** Epoch CAS: a completion cannot clobber a newer HUMAN_STEERING latch. */
    private fun completeMutation(token: Long) = sessionReducer.completeMutation(token)

    /** True while a client owns single-flight and has not idled out. */
    private fun hasLiveSession(): Boolean {
        val owner = activeOwner ?: return false
        return owner.isNotEmpty() &&
            (System.currentTimeMillis() - lastOwnerActivityTime) <= lockTimeoutMs
    }

    /**
     * Attaches the passive touch observer on the main thread. It wraps (never
     * replaces the behavior of) the current Window.Callback, so touches are
     * observed without being consumed (BB-B13: zero interception).
     *
     * Re-checked on every request: the active Activity (and therefore its
     * Window) can change, and a restarted server must not inherit a stopped
     * server's callback.
     */
    private fun ensureTouchObserver() {
        mainHandler.post {
            if (stopped) return@post
            // The recording observer owns the touch pipeline right now; it
            // forwards gestures to latchTouchIfNew. Wrapping on top would stop
            // it from ever uninstalling itself (BB-B16).
            if (recordingController.isRecording()) return@post
            val window = activityProvider()?.window ?: return@post
            val current = window.callback ?: return@post
            // Our callback may sit under another wrapper (e.g. the recording
            // observer). It still receives touches through delegation, so a
            // second wrapper would double-latch. Only rebind when it is gone.
            if (observedWindow?.get() === window && installedCallback?.get() != null) {
                return@post
            }
            // Activity navigation: never leave our wrapper on the old window.
            val previous = observedWindow?.get()
            if (previous != null && previous !== window) {
                val prevCallback = previous.callback
                if (prevCallback is SessionTouchCallback && prevCallback.isOwnedBy(this)) {
                    previous.callback = prevCallback.wrapped
                }
            }
            val base = if (current is SessionTouchCallback) current.wrapped else current
            val callback = SessionTouchCallback(base)
            window.callback = callback
            installedCallback = java.lang.ref.WeakReference(callback)
            observedWindow = java.lang.ref.WeakReference(window)
        }
    }

    /** Removes our wrapper from the window it was installed on, if still there. */
    private fun detachTouchObserver() {
        val window = observedWindow?.get() ?: return
        observedWindow = null
        val unwrap = {
            val current = window.callback
            if (current is SessionTouchCallback && current.isOwnedBy(this)) {
                window.callback = current.wrapped
            }
        }
        if (Looper.myLooper() == Looper.getMainLooper()) {
            unwrap()
        } else {
            mainHandler.post(unwrap)
        }
    }

    private inner class SessionTouchCallback(
        val wrapped: Window.Callback
    ) : Window.Callback by wrapped {
        fun isOwnedBy(server: BridgeServer): Boolean = this@BridgeServer === server

        override fun dispatchTouchEvent(event: android.view.MotionEvent?): Boolean {
            if (event != null &&
                !stopped &&
                event.actionMasked == android.view.MotionEvent.ACTION_DOWN &&
                event.deviceId != com.texure.bridge.injection.DefaultInjectionAdapter.SYNTHETIC_DEVICE_ID &&
                hasLiveSession()
            ) {
                latchTouchIfNew(event.downTime)
            }
            return wrapped.dispatchTouchEvent(event)
        }
    }

    // NanoWSD.openWebSocket() cannot return an HTTP 401/404 Response, so enforce auth + GET /ws before super.serve() upgrades.
    override fun serve(session: IHTTPSession): Response {
        val method = session.method
        val uri = session.uri
        if (isWebsocketRequested(session)) {
            if (!tokenManager.validateToken(session.headers["authorization"])) {
                return jsonResponse(Response.Status.UNAUTHORIZED, BridgeError.AUTH_FAILED.toJson()).apply {
                    closeConnection(true)
                }
            }
            if (lanPermissionCheck() is LanPermissionChecker.LanPermissionStatus.LanBlocked &&
                !isCompanionLoopbackBypass(session)
            ) {
                return jsonResponse(
                    Response.Status.FORBIDDEN,
                    BridgeError.LAN_PERMISSION_DENIED.toJson()
                ).apply {
                    closeConnection(true)
                }
            }
            return if (method == Method.GET && uri == "/ws") {
                super.serve(session)
            } else {
                jsonResponse(Response.Status.NOT_FOUND, JSONObject().apply {
                    put("error", JSONObject().apply {
                        put("code", "NOT_FOUND")
                        put("message", "Route not found: ${method.name} $uri")
                    })
                }).apply {
                    closeConnection(true)
                }
            }
        }
        return super.serve(session)
    }

    override fun openWebSocket(session: IHTTPSession): WebSocket {
        return BridgeWebSocket(session)
    }

    override fun serveHttp(session: IHTTPSession): Response {
        val uri = session.uri
        val method = session.method

        // 1. Validate auth token
        val authHeader = session.headers["authorization"]
        if (!tokenManager.validateToken(authHeader)) {
            return jsonResponse(Response.Status.UNAUTHORIZED, BridgeError.AUTH_FAILED.toJson())
        }

        // 1b. Local Network Protection refusal on loopback-bound bridge; preserve
        // authenticated loopback path for Companion tunnel forwarder while
        // keeping plain loopback (`device_state` probe) and direct calls refused.
        if (lanPermissionCheck() is LanPermissionChecker.LanPermissionStatus.LanBlocked &&
            !isCompanionLoopbackBypass(session)
        ) {
            return jsonResponse(Response.Status.FORBIDDEN, BridgeError.LAN_PERMISSION_DENIED.toJson())
        }

        // 1c. Companion responsiveness probes (`X-Texure-Probe: 1` on loopback `GET /ui-tree`)
        // verify liveness and LAN-permission refusal above without acquiring or extending
        // the single-flight lock or reading the UI tree.
        if (isCompanionStatusProbe(session)) {
            return jsonResponse(
                Response.Status.OK,
                JSONObject().apply {
                    put("ok", true)
                    put("probe", true)
                }
            )
        }

        // 1d. Control-plane liveness probe (Map 40 / #220, HITL #214 decision 1A):
        // authenticated, obeys LAN-permission refusal above, never acquires or
        // contends for the single-flight lock.
        if (method == Method.GET && uri == "/health") {
            return handleGetHealth()
        }

        // 2. Concurrency: single-flight lock. Workflow recording control routes are
        //    control-plane and exempt (BB-B12): the CLI `record` session drives the
        //    bridge while tool traffic stays locked by its own owner.
        //    Map 43: a headerless client falls back to its connection identity,
        //    never to bare 127.0.0.1 (two local clients must not share an owner).
        val headerClientId = session.headers["x-texure-client-id"]?.takeIf { it.isNotBlank() }
        val clientHandle = headerClientId ?: connectionIdentity(session)
        val isHeaderless = headerClientId == null
        if (isRecordingRoute(uri)) {
            return try {
                when {
                    method == Method.POST && uri == "/recording/start" -> handleRecordingStart(session)
                    method == Method.POST && uri == "/recording/stop" -> handleRecordingStop(session)
                    method == Method.GET && uri == "/recording/export" -> handleRecordingExport()
                    method == Method.DELETE && uri == "/recording" -> handleRecordingDelete()
                    else -> jsonResponse(Response.Status.NOT_FOUND, JSONObject().apply {
                        put("error", JSONObject().apply {
                            put("code", "NOT_FOUND")
                            put("message", "Route not found: ${method.name} $uri")
                        })
                    })
                }
            } catch (e: Exception) {
                jsonResponse(Response.Status.INTERNAL_ERROR, JSONObject().apply {
                    put("error", JSONObject().put("code", "INTERNAL_ERROR").put("message", e.message ?: "recording error"))
                })
            }
        }
        if (isNetworkRoute(uri)) {
            if (!isOkHttpAvailable()) {
                return jsonResponse(
                    Response.Status.NOT_IMPLEMENTED,
                    JSONObject().apply {
                        put("error", JSONObject().apply {
                            put("code", "OKHTTP_NOT_FOUND")
                            put("message", "OkHttp is not present on the app classpath")
                        })
                    }
                )
            }
            return try {
                when {
                    method == Method.POST && uri == "/network/mocks" -> handlePostNetworkMocks(session)
                    method == Method.DELETE && uri == "/network/mocks" -> handleDeleteNetworkMocks()
                    method == Method.GET && uri == "/network/history" -> handleGetNetworkHistory(session)
                    method == Method.DELETE && uri == "/network/history" -> handleDeleteNetworkHistory()
                    method == Method.POST && uri == "/network/mode" -> handlePostNetworkMode(session)
                    method == Method.POST && uri == "/network/execute" -> handlePostNetworkExecute(session)
                    else -> jsonResponse(Response.Status.NOT_FOUND, JSONObject().apply {
                        put("error", JSONObject().apply {
                            put("code", "NOT_FOUND")
                            put("message", "Route not found: ${method.name} $uri")
                        })
                    })
                }
            } catch (t: Throwable) {
                jsonResponse(Response.Status.INTERNAL_ERROR, JSONObject().apply {
                    put("error", JSONObject().apply {
                        put("code", "INTERNAL_ERROR")
                        put("message", t.message ?: "network endpoint error")
                    })
                })
            }
        }
        if (isStateRoute(uri)) {
            return try {
                when {
                    method == Method.GET && uri == "/state/prefs" -> handleGetStatePrefs(session)
                    method == Method.POST && uri == "/state/prefs" -> handlePostStatePrefs(session)
                    method == Method.GET && uri == "/state/db/tables" -> handleGetStateDbTables(session)
                    method == Method.POST && uri == "/state/db/query" -> handlePostStateDbQuery(session)
                    method == Method.POST && uri == "/state/db/exec" -> handlePostStateDbExec(session)
                    method == Method.POST && uri == "/state/reset" -> handlePostStateReset(session)
                    method == Method.POST && uri == "/state/snapshots/save" -> handlePostStateSnapshotSave(session)
                    method == Method.POST && uri == "/state/snapshots/restore" -> handlePostStateSnapshotRestore(session)
                    method == Method.GET && uri == "/state/snapshots" -> handleGetStateSnapshots()
                    else -> jsonResponse(Response.Status.NOT_FOUND, JSONObject().apply {
                        put("error", JSONObject().apply {
                            put("code", "NOT_FOUND")
                            put("message", "Route not found: ${method.name} $uri")
                        })
                    })
                }
            } catch (t: Throwable) {
                jsonResponse(Response.Status.INTERNAL_ERROR, JSONObject().apply {
                    put("error", JSONObject().apply {
                        put("code", "INTERNAL_ERROR")
                        put("message", t.message ?: "state endpoint error")
                    })
                })
            }
        }
        if (uri == "/logs") {
            return try {
                when {
                    method == Method.GET && uri == "/logs" -> handleGetLogs(session)
                    method == Method.DELETE && uri == "/logs" -> handleDeleteLogs()
                    else -> jsonResponse(Response.Status.NOT_FOUND, JSONObject().apply {
                        put("error", JSONObject().apply {
                            put("code", "NOT_FOUND")
                            put("message", "Route not found: ${method.name} $uri")
                        })
                    })
                }
            } catch (t: Throwable) {
                jsonResponse(Response.Status.INTERNAL_ERROR, JSONObject().apply {
                    put("error", JSONObject().apply {
                        put("code", "INTERNAL_ERROR")
                        put("message", t.message ?: "logs endpoint error")
                    })
                })
            }
        }
        // Map 43 (pre-locked, DECISIONS.md 2026-11-25 #6): passive Inspector
        // observation is lock-free so a human can watch during an agent run.
        // It never extends or acquires the single-flight lock.
        var lockedHandle: String? = null
        if (!isInspectorObserverRead(session)) {
            val lockResponse = checkSingleFlightLock(clientHandle)
            if (lockResponse != null) {
                return lockResponse
            }
            lockedHandle = clientHandle
            if (isHeaderless) {
                noteHeaderlessAcquired(clientHandle)
            }
            ensureTouchObserver()
        }

        crashHandler?.recordAction("${method.name} $uri")

        return try {
            when {
                method == Method.GET && uri == "/ui-tree" -> handleGetUiTree(session)
                method == Method.POST && uri == "/tap" -> handlePostTap(session)
                method == Method.POST && uri == "/type" -> handlePostType(session)
                method == Method.POST && uri == "/keypress" -> handlePostKeypress(session)
                method == Method.POST && uri == "/back" -> handlePostBack()
                method == Method.POST && uri == "/tag" -> handlePostTag(session)
                method == Method.POST && uri == "/intent" -> handlePostIntent(session)
                method == Method.POST && uri == "/notification/simulate" -> handlePostNotificationSimulate(session)
                method == Method.DELETE && uri == "/notification" -> handleDeleteNotification(session)
                method == Method.POST && uri == "/config/stress" -> handlePostConfigStress(session)
                method == Method.DELETE && uri == "/config/stress" -> handleDeleteConfigStress(session)
                method == Method.GET && uri == "/screenshot" -> handleGetScreenshot(session)
                method == Method.GET && uri == "/last-crash" -> handleGetLastCrash()
                else -> jsonResponse(Response.Status.NOT_FOUND, JSONObject().apply {
                    put("error", JSONObject().apply {
                        put("code", "NOT_FOUND")
                        put("message", "Route not found: ${method.name} $uri")
                    })
                })
            }
        } catch (e: Exception) {
            jsonResponse(Response.Status.INTERNAL_ERROR, JSONObject().apply {
                put("error", JSONObject().apply {
                    put("code", "INTERNAL_ERROR")
                    put("message", e.message ?: "Unknown server error")
                })
            })
        } finally {
            lockedHandle?.let { releaseHeaderlessOwner(it, isHeaderless) }
        }
    }

    private fun handleGetHealth(): Response {
        return jsonResponse(
            Response.Status.OK,
            JSONObject().apply {
                put("ok", true)
                put("rev", treeExtractor.getRev())
            }
        )
    }

    // --- Notification simulation routes (map #87, ticket #85) ---

    private fun handlePostNotificationSimulate(session: IHTTPSession): Response {
        val refusal = checkDeviceReadiness(mutating = true)
        if (refusal != null) return refusal

        val body = parseBodyAsJson(session) ?: return badRequest("Invalid JSON body")
        return when (val res = notificationSimulator.simulate(body)) {
            is NotificationSimulateResult.Success -> {
                jsonResponse(Response.Status.OK, JSONObject().apply {
                    put("ok", true)
                    put("id", res.id)
                    put("channel_id", res.channelId)
                })
            }
            is NotificationSimulateResult.Error -> {
                jsonResponse(
                    Response.Status.lookup(res.httpStatus) ?: Response.Status.BAD_REQUEST,
                    JSONObject().apply {
                        put("error", JSONObject().apply {
                            put("code", res.code)
                            put("message", res.message)
                        })
                    }
                )
            }
        }
    }

    private fun handleDeleteNotification(session: IHTTPSession): Response {
        val refusal = checkDeviceReadiness(mutating = true)
        if (refusal != null) return refusal

        drainBody(session)
        val idParam = session.parameters["id"]?.firstOrNull()?.toIntOrNull()
            ?: session.parms["id"]?.toIntOrNull()
        if (idParam == null) {
            return badRequest("Missing or invalid 'id' parameter")
        }
        val res = notificationSimulator.cancel(idParam)
        return jsonResponse(Response.Status.OK, JSONObject().apply {
            put("ok", true)
            put("id", res.id)
            put("cancelled", res.isCancelled)
        })
    }

    // --- Workflow recording control routes (contract: /recording/*, map #6 #23) ---

    private fun isRecordingRoute(uri: String): Boolean {
        return uri == "/recording" || uri.startsWith("/recording/")
    }

    /** NanoHTTPD keep-alive hygiene: POST bodies must be drained, content ignored. */
    private fun drainBody(session: IHTTPSession) {
        try {
            val map = HashMap<String, String>()
            session.parseBody(map)
        } catch (_: Exception) {}
    }

    private fun handleRecordingStart(session: IHTTPSession): Response {
        drainBody(session)
        recordingController.start()
        return jsonResponse(Response.Status.OK, JSONObject().apply {
            put("ok", true)
            put("recording", true)
        })
    }

    private fun handleRecordingStop(session: IHTTPSession): Response {
        drainBody(session)
        val count = recordingController.stop()
            ?: return jsonResponse(Response.Status.BAD_REQUEST, BridgeError.RECORDING_IDLE.toJson())
        return jsonResponse(Response.Status.OK, JSONObject().apply {
            put("ok", true)
            put("recording", false)
            put("count", count)
        })
    }

    private fun handleRecordingExport(): Response {
        return jsonResponse(Response.Status.OK, recordingController.export())
    }

    private fun handleRecordingDelete(): Response {
        recordingController.clear()
        return jsonResponse(Response.Status.OK, JSONObject().apply {
            put("ok", true)
            put("count", 0)
        })
    }

    // --- In-app network mocking & history routes (map #69) ---

    private fun isNetworkRoute(uri: String): Boolean =
        uri.startsWith("/network/")

    private fun isOkHttpAvailable(): Boolean {
        return try {
            Class.forName("okhttp3.OkHttpClient")
            true
        } catch (_: Throwable) {
            false
        }
    }

    private fun handlePostNetworkMocks(session: IHTTPSession): Response {
        val body = parseBodyAsJson(session) ?: return badRequest("Invalid JSON body")

        val urlPatternStr = body.optString("url_pattern").takeIf { it.isNotBlank() }
            ?: return badRequest("Missing url_pattern parameter")

        val regex = try {
            Regex(urlPatternStr)
        } catch (e: Exception) {
            return badRequest("Invalid regex pattern '$urlPatternStr': ${e.message}")
        }

        val method = body.optString("method", "*").trim().ifEmpty { "*" }
        val delayMs = if (body.has("delay_ms") && !body.isNull("delay_ms")) {
            val raw = body.get("delay_ms")
            if (raw !is Int && raw !is Long && !(raw is Number && raw.toDouble() == raw.toLong().toDouble())) {
                return badRequest("Parameter 'delay_ms' must be an integer number of milliseconds")
            }
            val d = (raw as Number).toLong()
            if (d < 0L) {
                return badRequest("Parameter 'delay_ms' cannot be negative")
            }
            if (d > 30_000L) {
                return badRequest("Parameter 'delay_ms' cannot exceed 30000ms (30s)")
            }
            d
        } else {
            0L
        }

        val times = if (body.has("times") && !body.isNull("times")) {
            val raw = body.get("times")
            if (raw !is Int && !(raw is Number && raw.toDouble() == raw.toInt().toDouble())) {
                return badRequest("Parameter 'times' must be an integer")
            }
            val t = (raw as Number).toInt()
            if (t <= 0) {
                return badRequest("Parameter 'times' must be greater than 0")
            }
            t
        } else {
            null
        }

        // Response can be nested under "response" or flattened at top level
        val responseObj = body.optJSONObject("response")
        val rawStatus = responseObj?.opt("status") ?: body.opt("status")
        val status = if (rawStatus != null && rawStatus != JSONObject.NULL) {
            if (rawStatus !is Int && !(rawStatus is Number && rawStatus.toDouble() == rawStatus.toInt().toDouble())) {
                return badRequest("Parameter 'status' must be an integer")
            }
            val s = (rawStatus as Number).toInt()
            if (s !in 200..599) {
                return badRequest("Invalid HTTP status code '$s' (must be between 200 and 599)")
            }
            s
        } else {
            200
        }

        val headers = mutableMapOf<String, String>()
        val headersObj = responseObj?.optJSONObject("headers") ?: body.optJSONObject("headers")
        headersObj?.let { obj ->
            val keys = obj.keys()
            while (keys.hasNext()) {
                val key = keys.next()
                headers[key] = obj.optString(key)
            }
        }

        val responseBody = when {
            responseObj != null -> if (responseObj.has("body")) responseObj.get("body").toString() else ""
            body.has("body") -> body.get("body").toString()
            else -> ""
        }

        val id = body.optString("id").takeIf { it.isNotBlank() }
            ?: "mock-${java.util.UUID.randomUUID().toString().take(8)}"

        val rule = com.texure.bridge.network.MockRule(
            id = id,
            method = method,
            urlPattern = regex,
            status = status,
            headers = headers,
            body = responseBody,
            delayMs = delayMs,
            times = times,
        )

        com.texure.bridge.network.TexureNetworkInterceptor.addMock(rule)

        val resultJson = JSONObject().apply {
            put("ok", true)
            put("id", id)
            put("rule", JSONObject().apply {
                put("id", id)
                put("method", method)
                put("url_pattern", urlPatternStr)
                put("status", status)
                put("headers", JSONObject(headers as Map<*, *>))
                put("body", responseBody)
                times?.let { put("times", it) }
                put("delay_ms", delayMs)
            })
        }
        return jsonResponse(Response.Status.OK, resultJson)
    }

    private fun handleDeleteNetworkMocks(): Response {
        com.texure.bridge.network.TexureNetworkInterceptor.clearMocks()
        return jsonResponse(Response.Status.OK, JSONObject().apply {
            put("ok", true)
            put("cleared", true)
        })
    }

    private fun handleGetNetworkHistory(session: IHTTPSession): Response {
        val urlContains = session.parms["url_contains"]?.takeIf { it.isNotBlank() }
        val captured = com.texure.bridge.network.TexureNetworkInterceptor.getHistory(urlContains)

        val historyArray = JSONArray()
        for (item in captured) {
            historyArray.put(JSONObject().apply {
                put("url", item.url)
                put("method", item.method)
                put("status", item.status)
                if (item.requestBody != null) {
                    put("request_body", item.requestBody)
                } else {
                    put("request_body", JSONObject.NULL)
                }
                put("latency_ms", item.latencyMs)
                put("timestamp", item.timestamp)
            })
        }

        val json = JSONObject().apply {
            put("history", historyArray)
            put("count", historyArray.length())
        }
        return jsonResponse(Response.Status.OK, json)
    }

    private fun handlePostNetworkMode(session: IHTTPSession): Response {
        val body = parseBodyAsJson(session) ?: return badRequest("Invalid JSON body")
        if (!body.has("enabled")) {
            return badRequest("Missing 'enabled' parameter")
        }
        val enabled = when (val raw = body.opt("enabled")) {
            is Boolean -> raw
            else -> return badRequest("Parameter 'enabled' must be a boolean")
        }
        com.texure.bridge.network.TexureNetworkInterceptor.setMockingEnabled(enabled)
        return jsonResponse(Response.Status.OK, JSONObject().apply {
            put("ok", true)
            put("enabled", enabled)
        })
    }

    private fun handleDeleteNetworkHistory(): Response {
        com.texure.bridge.network.TexureNetworkInterceptor.clearHistory()
        return jsonResponse(Response.Status.OK, JSONObject().apply {
            put("ok", true)
            put("cleared", true)
        })
    }

    private fun handlePostNetworkExecute(session: IHTTPSession): Response {
        val body = parseBodyAsJson(session) ?: return badRequest("Invalid JSON body")
        val url = body.optString("url")
        if (url.isBlank()) {
            return badRequest("Missing or blank 'url'")
        }
        val method = body.optString("method", "GET").uppercase()
        val requestBodyStr = if (body.has("body") && !body.isNull("body")) body.get("body").toString() else null

        return try {
            val clientBuilder = okhttp3.OkHttpClient.Builder()
            if (!clientBuilder.interceptors().contains(com.texure.bridge.network.TexureNetworkInterceptor)) {
                clientBuilder.addInterceptor(com.texure.bridge.network.TexureNetworkInterceptor)
            }
            val client = clientBuilder.build()

            val reqBody = if (requestBodyStr != null) {
                requestBodyStr.toRequestBody("application/json; charset=utf-8".toMediaTypeOrNull())
            } else if (method == "POST" || method == "PUT" || method == "PATCH") {
                ByteArray(0).toRequestBody(null)
            } else {
                null
            }

            val request = okhttp3.Request.Builder()
                .url(url)
                .method(method, reqBody)
                .build()

            val resp = client.newCall(request).execute()
            val respBody = resp.body?.string() ?: ""
            val respHeaders = JSONObject().apply {
                resp.headers.names().forEach { name ->
                    put(name, resp.header(name))
                }
            }
            val isMocked = resp.header("X-Mock-Source") != null

            jsonResponse(Response.Status.OK, JSONObject().apply {
                put("status", resp.code)
                put("headers", respHeaders)
                put("body", respBody)
                put("passthrough", !isMocked)
            })
        } catch (e: Exception) {
            jsonResponse(Response.Status.OK, JSONObject().apply {
                put("status", 0)
                put("headers", JSONObject())
                put("body", e.message ?: "Execution error")
                put("passthrough", true)
            })
        }
    }

    // --- State inspection, seeding, reset & snapshot routes (contract: /state/*, map #74) ---

    private fun isStateRoute(uri: String): Boolean = uri.startsWith("/state/")

    private fun handleGetStatePrefs(session: IHTTPSession): Response {
        val name = session.parms["name"] ?: session.parms["file"]
        val result = statePrefs.inspect(name)
        return jsonResponse(Response.Status.OK, result)
    }

    private fun handlePostStatePrefs(session: IHTTPSession): Response {
        val body = parseBodyAsJson(session) ?: return badRequest("Invalid JSON body")
        val result = statePrefs.mutate(body) {
            treeExtractor.bumpRev()
            broadcastTreeChanged(treeExtractor.getRev())
        }
        if (result.has("error")) {
            return jsonResponse(Response.Status.INTERNAL_ERROR, result)
        }
        return jsonResponse(Response.Status.OK, result)
    }

    private fun handleGetStateDbTables(session: IHTTPSession): Response {
        val dbName = session.parms["db"]
        val result = stateDb.getTables(dbName)
        if (result.has("error")) {
            val code = result.getJSONObject("error").optString("code")
            val status = if (code == "DB_NOT_FOUND") Response.Status.NOT_FOUND else Response.Status.BAD_REQUEST
            return jsonResponse(status, result)
        }
        return jsonResponse(Response.Status.OK, result)
    }

    private fun handlePostStateDbQuery(session: IHTTPSession): Response {
        val body = parseBodyAsJson(session) ?: return badRequest("Invalid JSON body")
        val result = stateDb.query(body)
        if (result.has("error")) {
            val code = result.getJSONObject("error").optString("code")
            val status = if (code == "DB_NOT_FOUND") Response.Status.NOT_FOUND else Response.Status.BAD_REQUEST
            return jsonResponse(status, result)
        }
        return jsonResponse(Response.Status.OK, result)
    }

    private fun handlePostStateDbExec(session: IHTTPSession): Response {
        val body = parseBodyAsJson(session) ?: return badRequest("Invalid JSON body")
        val result = stateDb.exec(body) {
            treeExtractor.bumpRev()
            broadcastTreeChanged(treeExtractor.getRev())
        }
        if (result.has("error")) {
            val code = result.getJSONObject("error").optString("code")
            val status = if (code == "DB_NOT_FOUND") Response.Status.NOT_FOUND else Response.Status.BAD_REQUEST
            return jsonResponse(status, result)
        }
        return jsonResponse(Response.Status.OK, result)
    }

    private fun handlePostStateReset(session: IHTTPSession): Response {
        val map = HashMap<String, String>()
        session.parseBody(map)
        val postData = map["postData"]
        val body = if (postData.isNullOrBlank()) {
            JSONObject()
        } else {
            try {
                JSONObject(postData)
            } catch (_: Exception) {
                return badRequest("Invalid JSON body")
            }
        }
        val scope = body.optString("scope", "all")
        val validScopes = setOf("all", "prefs", "db", "cache")
        if (scope.lowercase(java.util.Locale.ROOT) !in validScopes) {
            return badRequest("Invalid scope '$scope'. Valid scopes: all, prefs, db, cache")
        }
        val result = stateSnapshot.reset(scope) {
            treeExtractor.bumpRev()
            broadcastTreeChanged(treeExtractor.getRev())
        }
        if (result.has("error")) {
            return jsonResponse(Response.Status.BAD_REQUEST, result)
        }
        return jsonResponse(Response.Status.OK, result)
    }

    private fun handlePostStateSnapshotSave(session: IHTTPSession): Response {
        val body = parseBodyAsJson(session) ?: return badRequest("Invalid JSON body")
        val name = body.optString("name")
        val result = stateSnapshot.saveSnapshot(name)
        if (result.has("error")) {
            return jsonResponse(Response.Status.BAD_REQUEST, result)
        }
        return jsonResponse(Response.Status.OK, result)
    }

    private fun handlePostStateSnapshotRestore(session: IHTTPSession): Response {
        val body = parseBodyAsJson(session) ?: return badRequest("Invalid JSON body")
        val name = body.optString("name")
        val result = stateSnapshot.restoreSnapshot(name) {
            treeExtractor.bumpRev()
            broadcastTreeChanged(treeExtractor.getRev())
        }
        if (result.has("error")) {
            val code = result.getJSONObject("error").optString("code")
            val status = if (code == "SNAPSHOT_NOT_FOUND") Response.Status.NOT_FOUND else Response.Status.BAD_REQUEST
            return jsonResponse(status, result)
        }
        return jsonResponse(Response.Status.OK, result)
    }

    private fun handleGetStateSnapshots(): Response {
        val result = stateSnapshot.listSnapshots()
        return jsonResponse(Response.Status.OK, result)
    }

    private fun handleGetUiTree(session: IHTTPSession): Response {
        val params = session.parms
        val subtreeId = params["subtree"]
        val maxDepth = params["max_depth"]?.toIntOrNull() ?: BridgeTreeExtractor.DEFAULT_MAX_DEPTH

        val readEpoch = sessionReducer.current.epoch
        val extracted = worker.extractTreeOnMain(subtreeId, maxDepth)
        if (extracted.subtreeNotFound) {
            return jsonResponse(Response.Status.BAD_REQUEST, BridgeError.NODE_NOT_FOUND.toJson())
        }

        val json = JSONObject().apply {
            put("rev", extracted.rev)
            put("window", extracted.window)
            val nodesArray = JSONArray()
            extracted.nodes.forEach { nodesArray.put(it.toJson()) }
            put("nodes", nodesArray)
        }

        if (isExplicitAgentRead(session)) {
            // Map 43: only an explicit agent re-fetch clears the human-wins
            // latch. Background wait_for / inspector polls keep it. The clear
            // is epoch-scoped: a touch that landed during extraction survives.
            sessionReducer.clearSteering(readEpoch)
        }

        return jsonResponse(Response.Status.OK, json)
    }

    private fun handlePostTap(session: IHTTPSession): Response {
        val refusal = checkDeviceReadiness(mutating = true)
        if (refusal != null) return refusal

        val body = parseBodyAsJson(session) ?: return badRequest("Invalid JSON body")
        val rev = body.optLong("rev", -1L)
        if (rev < 0) return badRequest("Missing rev parameter")

        // Semantic hash (map #36, #29): index optional when hash present.
        val hash = body.optString("hash").takeIf { it.isNotEmpty() }
        val targetIndex = if (body.has("index")) {
            body.getInt("index")
        } else if (body.has("node")) {
            body.getInt("node")
        } else if (hash != null) {
            -1
        } else {
            return badRequest("Missing node index parameter")
        }

        val mutationToken = beginMutation()
            ?: return jsonResponse(Response.Status.CONFLICT, BridgeError.HUMAN_STEERING.toJson())
        recordingController.beginAgentMutation()
        return try {
            when (val result = worker.executeTap(targetIndex, rev, hash)) {
                is WorkerResult.Success -> {
                    completeMutation(mutationToken)
                    broadcastTreeChanged(treeExtractor.getRev())
                    jsonResponse(Response.Status.OK, JSONObject().put("ok", true))
                }
                is WorkerResult.Error -> {
                    completeMutation(mutationToken)
                    jsonResponse(Response.Status.lookup(result.bridgeError.httpStatus) ?: Response.Status.BAD_REQUEST, result.bridgeError.toJson())
                }
            }
        } finally {
            // Also on a thrown exception: never leave the session ACTIVE.
            completeMutation(mutationToken)
            recordingController.endAgentMutation()
        }
    }

    private fun handlePostType(session: IHTTPSession): Response {
        val refusal = checkDeviceReadiness(mutating = true)
        if (refusal != null) return refusal

        val body = parseBodyAsJson(session) ?: return badRequest("Invalid JSON body")
        val rev = body.optLong("rev", -1L)
        if (rev < 0) return badRequest("Missing rev parameter")

        val text = body.optString("text")
        // Semantic hash (map #36, #29): index/node optional when hash present.
        val hash = body.optString("hash").takeIf { it.isNotEmpty() }
        val targetIndex = when {
            body.has("node") -> body.optInt("node", -1)
            body.has("index") -> body.optInt("index", -1)
            hash != null -> -1
            else -> return badRequest("Missing or invalid node parameter")
        }
        if (targetIndex < 0 && hash == null) return badRequest("Missing or invalid node parameter")

        val mutationToken = beginMutation()
            ?: return jsonResponse(Response.Status.CONFLICT, BridgeError.HUMAN_STEERING.toJson())
        recordingController.beginAgentMutation()
        return try {
            when (val result = worker.executeType(targetIndex, text, rev, hash)) {
                is WorkerResult.Success -> {
                    completeMutation(mutationToken)
                    broadcastTreeChanged(treeExtractor.getRev())
                    jsonResponse(Response.Status.OK, JSONObject().put("ok", true))
                }
                is WorkerResult.Error -> {
                    completeMutation(mutationToken)
                    val errJson = result.bridgeError.toJson()
                    if (result.detail != null) {
                        errJson.getJSONObject("error").put("detail", result.detail)
                    }
                    jsonResponse(Response.Status.lookup(result.bridgeError.httpStatus) ?: Response.Status.BAD_REQUEST, errJson)
                }
            }
        } finally {
            // Also on a thrown exception: never leave the session ACTIVE.
            completeMutation(mutationToken)
            recordingController.endAgentMutation()
        }
    }

    private fun handlePostKeypress(session: IHTTPSession): Response {
        val refusal = checkDeviceReadiness(mutating = true)
        if (refusal != null) return refusal

        val body = parseBodyAsJson(session) ?: return badRequest("Invalid JSON body")
        val keyName = body.optString("key")
        val key = try {
            Key.valueOf(keyName.uppercase())
        } catch (_: Exception) {
            return badRequest("Invalid key enum: $keyName")
        }

        val mutationToken = beginMutation()
            ?: return jsonResponse(Response.Status.CONFLICT, BridgeError.HUMAN_STEERING.toJson())
        recordingController.beginAgentMutation()
        return try {
            when (val result = worker.executeKey(key)) {
                is WorkerResult.Success -> {
                    completeMutation(mutationToken)
                    broadcastTreeChanged(treeExtractor.getRev())
                    jsonResponse(Response.Status.OK, JSONObject().put("ok", true))
                }
                is WorkerResult.Error -> {
                    completeMutation(mutationToken)
                    jsonResponse(Response.Status.lookup(result.bridgeError.httpStatus) ?: Response.Status.BAD_REQUEST, result.bridgeError.toJson())
                }
            }
        } finally {
            // Also on a thrown exception: never leave the session ACTIVE.
            completeMutation(mutationToken)
            recordingController.endAgentMutation()
        }
    }

    private fun handlePostBack(): Response {
        val refusal = checkDeviceReadiness(mutating = true)
        if (refusal != null) return refusal

        val mutationToken = beginMutation()
            ?: return jsonResponse(Response.Status.CONFLICT, BridgeError.HUMAN_STEERING.toJson())
        recordingController.beginAgentMutation()
        return try {
            when (val result = worker.executeBack()) {
                is WorkerResult.Success -> {
                    completeMutation(mutationToken)
                    broadcastTreeChanged(treeExtractor.getRev())
                    jsonResponse(Response.Status.OK, JSONObject().put("ok", true))
                }
                is WorkerResult.Error -> {
                    completeMutation(mutationToken)
                    jsonResponse(Response.Status.lookup(result.bridgeError.httpStatus) ?: Response.Status.BAD_REQUEST, result.bridgeError.toJson())
                }
            }
        } finally {
            // Also on a thrown exception: never leave the session ACTIVE.
            completeMutation(mutationToken)
            recordingController.endAgentMutation()
        }
    }

    /** Dynamic view tagging (map #36, #31): POST /tag {target:{index,rev}, tag}. */
    private fun handlePostTag(session: IHTTPSession): Response {
        val refusal = checkDeviceReadiness(mutating = true)
        if (refusal != null) return refusal

        val body = parseBodyAsJson(session) ?: return badRequest("Invalid JSON body")
        val target = if (body.has("target") && body.opt("target") is JSONObject) {
            body.getJSONObject("target")
        } else {
            return badRequest("Missing target parameter")
        }
        if (!target.has("index")) return badRequest("Missing target index parameter")
        if (!target.has("rev")) return badRequest("Missing rev parameter")
        val rev = target.optLong("rev", -1L)
        if (rev < 0) return badRequest("Missing rev parameter")
        val targetIndex = target.optInt("index", -1)
        // Note: negative indices fall through to the worker, which refuses
        // them NODE_OUTDATED like /tap (out-of-range), not BAD_REQUEST.

        val tag = body.optString("tag", "")
        if (tag.isBlank()) return badRequest("Invalid tag: must not be blank")
        if (tag.length > 256) return badRequest("Invalid tag: must be at most 256 characters")

        val mutationToken = beginMutation()
            ?: return jsonResponse(Response.Status.CONFLICT, BridgeError.HUMAN_STEERING.toJson())
        return try {
            when (val result = worker.executeTag(targetIndex, tag, rev)) {
                is WorkerResult.Success -> {
                    completeMutation(mutationToken)
                    broadcastTreeChanged(treeExtractor.getRev())
                    jsonResponse(Response.Status.OK, JSONObject().put("ok", true))
                }
                is WorkerResult.Error -> {
                    completeMutation(mutationToken)
                    jsonResponse(Response.Status.lookup(result.bridgeError.httpStatus) ?: Response.Status.BAD_REQUEST, result.bridgeError.toJson())
                }
            }
        } catch (_: Exception) {
            completeMutation(mutationToken)
            badRequest("Invalid tag request")
        }
    }

    private fun handlePostIntent(session: IHTTPSession): Response {
        val refusal = checkDeviceReadiness(mutating = true)
        if (refusal != null) return refusal

        val body = parseBodyAsJson(session) ?: return badRequest("Invalid JSON body")
        return when (val res = intentDispatcher.dispatch(body)) {
            is IntentDispatchResult.Success -> {
                jsonResponse(Response.Status.OK, JSONObject().apply {
                    put("ok", true)
                    put("action", res.action)
                    put("uri", res.uri ?: JSONObject.NULL)
                    put("package", res.pkg)
                    put("rev", res.rev)
                })
            }
            is IntentDispatchResult.Error -> {
                jsonResponse(
                    Response.Status.lookup(res.httpStatus) ?: Response.Status.BAD_REQUEST,
                    JSONObject().apply {
                        put("error", JSONObject().apply {
                            put("code", res.code)
                            put("message", res.message)
                        })
                    }
                )
            }
        }
    }

    private fun handlePostConfigStress(session: IHTTPSession): Response {
        val refusal = checkDeviceReadiness(mutating = true)
        if (refusal != null) return refusal

        val body = parseBodyAsJson(session) ?: return badRequest("Invalid JSON body")
        return when (val res = configStress.applyStress(body)) {
            is ConfigStressResult.Success -> {
                jsonResponse(Response.Status.OK, JSONObject().apply {
                    put("ok", true)
                    res.fontScale?.let { put("font_scale", it) }
                    res.darkMode?.let { put("dark_mode", it) }
                    res.locale?.let { put("locale", it) }
                    res.orientation?.let { put("orientation", it) }
                    put("rev", res.rev)
                })
            }
            is ConfigStressResult.ResetSuccess -> {
                jsonResponse(Response.Status.OK, JSONObject().apply {
                    put("ok", true)
                    put("reset", true)
                    put("rev", res.rev)
                })
            }
            is ConfigStressResult.Error -> {
                jsonResponse(
                    Response.Status.lookup(res.httpStatus) ?: Response.Status.BAD_REQUEST,
                    JSONObject().apply {
                        put("error", JSONObject().apply {
                            put("code", res.code)
                            put("message", res.message)
                        })
                    }
                )
            }
        }
    }

    private fun handleDeleteConfigStress(session: IHTTPSession): Response {
        val refusal = checkDeviceReadiness(mutating = true)
        if (refusal != null) return refusal

        drainBody(session)
        return when (val res = configStress.resetStress()) {
            is ConfigStressResult.ResetSuccess -> {
                jsonResponse(Response.Status.OK, JSONObject().apply {
                    put("ok", true)
                    put("reset", true)
                    put("rev", res.rev)
                })
            }
            is ConfigStressResult.Error -> {
                jsonResponse(
                    Response.Status.lookup(res.httpStatus) ?: Response.Status.BAD_REQUEST,
                    JSONObject().apply {
                        put("error", JSONObject().apply {
                            put("code", res.code)
                            put("message", res.message)
                        })
                    }
                )
            }
            is ConfigStressResult.Success -> {
                jsonResponse(Response.Status.OK, JSONObject().apply {
                    put("ok", true)
                    put("rev", res.rev)
                })
            }
        }
    }

    private fun handleGetScreenshot(session: IHTTPSession): Response {
        val refusal = checkDeviceReadiness(mutating = false)
        if (refusal != null) return refusal

        val scaleParam = session.parms["scale"]?.toFloatOrNull() ?: 0.5f
        val scale = when {
            scaleParam <= 0.35f -> 0.25f
            scaleParam <= 0.75f -> 0.5f
            else -> 1.0f
        }

        // Optional crop region (map #36, #30): region=x,y,w,h in full-res pixels.
        // Clamped to decorView bounds below; malformed or w/h <= 0 is a 400.
        val regionParam = session.parms["region"]
        val region: IntArray? = if (regionParam != null) {
            val parts = regionParam.split(",").map { it.toIntOrNull() }
            if (parts.size != 4 || parts.any { it == null }) {
                return badRequest("Malformed region: expected x,y,w,h")
            }
            val r = IntArray(4) { parts[it]!! }
            if (r[2] <= 0 || r[3] <= 0) {
                return badRequest("Invalid region: w and h must be > 0")
            }
            r
        } else {
            null
        }

        val activity = activityProvider() ?: return jsonResponse(Response.Status.BAD_REQUEST, BridgeError.CAPTURE_FAILED.toJson())
        val latch = CountDownLatch(1)
        var bitmapBytes: ByteArray? = null

        mainHandler.post {
            try {
                val decor = activity.window.decorView
                val width = decor.width.coerceAtLeast(1)
                val height = decor.height.coerceAtLeast(1)

                val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
                try {
                    val canvas = Canvas(bitmap)
                    decor.draw(canvas)

                    val source = if (region != null) {
                        val cx = region[0].coerceIn(0, width - 1)
                        val cy = region[1].coerceIn(0, height - 1)
                        val cw = region[2].coerceAtMost(width - cx).coerceAtLeast(1)
                        val ch = region[3].coerceAtMost(height - cy).coerceAtLeast(1)
                        Bitmap.createBitmap(bitmap, cx, cy, cw, ch)
                    } else {
                        bitmap
                    }
                    try {
                        val scaled = if (scale != 1.0f) {
                            val sw = (source.width * scale).toInt().coerceAtLeast(1)
                            val sh = (source.height * scale).toInt().coerceAtLeast(1)
                            Bitmap.createScaledBitmap(source, sw, sh, true)
                        } else {
                            source
                        }
                        try {
                            val baos = ByteArrayOutputStream()
                            scaled.compress(Bitmap.CompressFormat.PNG, 100, baos)
                            bitmapBytes = baos.toByteArray()
                        } finally {
                            if (scaled != source) {
                                scaled.recycle()
                            }
                        }
                    } finally {
                        if (source != bitmap) {
                            source.recycle()
                        }
                    }
                } finally {
                    bitmap.recycle()
                }
            } catch (_: Exception) {
                bitmapBytes = null
            } finally {
                latch.countDown()
            }
        }

        latch.await(1500, TimeUnit.MILLISECONDS)
        val bytes = bitmapBytes ?: return jsonResponse(Response.Status.BAD_REQUEST, BridgeError.CAPTURE_FAILED.toJson())

        return newFixedLengthResponse(
            Response.Status.OK,
            "image/png",
            ByteArrayInputStream(bytes),
            bytes.size.toLong()
        )
    }

    private fun handleGetLastCrash(): Response {
        val lastCrash = crashHandler?.getLastCrash()
        return if (lastCrash != null) {
            jsonResponse(Response.Status.OK, lastCrash)
        } else {
            jsonResponse(Response.Status.NOT_FOUND, JSONObject().apply {
                put("error", JSONObject().apply {
                    put("code", "NOT_FOUND")
                    put("message", "no crash bundle available")
                })
            })
        }
    }

    private fun checkDeviceReadiness(mutating: Boolean): Response? {
        val activity = activityProvider()
        if (activity == null) {
            return jsonResponse(Response.Status.BAD_REQUEST, BridgeError.APP_NOT_FOREGROUND.toJson())
        }

        try {
            val pm = context.getSystemService(Context.POWER_SERVICE) as? PowerManager
            if (pm != null && !pm.isInteractive) {
                return jsonResponse(Response.Status.BAD_REQUEST, BridgeError.SCREEN_OFF.toJson())
            }

            val km = context.getSystemService(Context.KEYGUARD_SERVICE) as? KeyguardManager
            if (km != null && km.isKeyguardLocked) {
                return jsonResponse(Response.Status.BAD_REQUEST, BridgeError.DEVICE_LOCKED.toJson())
            }
        } catch (_: Exception) {}

        if (mutating && sessionReducer.current is BridgeSession.HumanSteering) {
            return jsonResponse(Response.Status.CONFLICT, BridgeError.HUMAN_STEERING.toJson())
        }

        return null
    }

    private fun isLoopbackRequest(session: IHTTPSession): Boolean {
        val remote = session.remoteIpAddress?.trim()
        return remote == "127.0.0.1" || remote == "::1" || remote == "0:0:0:0:0:0:0:1"
    }

    /** Headerless clients get a stable identity per TCP connection (Map 43). */
    private fun connectionIdentity(session: IHTTPSession): String {
        val ip = session.remoteIpAddress?.trim()?.takeIf { it.isNotEmpty() } ?: "client"
        val connectionKey = session.inputStream ?: return ip
        synchronized(connectionIds) {
            connectionIds[connectionKey]?.let { return it }
            val id = "$ip#${connectionSeq.incrementAndGet()}"
            connectionIds[connectionKey] = id
            return id
        }
    }

    /** Passive Inspector observation: lock-free, read-only (DECISIONS.md 2026-11-25 #6). */
    private fun isInspectorObserverRead(session: IHTTPSession): Boolean {
        return session.method == Method.GET &&
            (session.uri == "/ui-tree" || session.uri == "/screenshot") &&
            session.headers["x-texure-observer"]?.equals("inspect", ignoreCase = true) == true
    }

    /** A real agent call, as opposed to an observer/probe read (Map 43). */
    private fun isExplicitAgentRead(session: IHTTPSession): Boolean {
        return session.headers["x-texure-observer"].isNullOrBlank()
    }

    private fun isCompanionLoopbackBypass(session: IHTTPSession): Boolean {
        return isLoopbackRequest(session) && session.headers["x-texure-transport"] == "companion-tunnel"
    }

    private fun isCompanionStatusProbe(session: IHTTPSession): Boolean {
        return isLoopbackRequest(session) &&
            session.method == Method.GET &&
            session.uri == "/ui-tree" &&
            session.headers["x-texure-probe"] == "1"
    }

    @Synchronized
    private fun noteHeaderlessAcquired(handle: String) {
        headerlessInFlight[handle] = (headerlessInFlight[handle] ?: 0) + 1
    }

    /**
     * Headerless owners are identified per connection and cannot outlive their
     * request: otherwise a one-shot HTTP client (curl) would 409 against itself
     * on the next call for 60s. Identified clients keep the session lock.
     * [isHeaderless] comes from the absence of the header, never from the
     * handle text (an identified client may legitimately contain '#').
     */
    @Synchronized
    private fun releaseHeaderlessOwner(handle: String, isHeaderless: Boolean) {
        if (!isHeaderless) return
        val remaining = (headerlessInFlight[handle] ?: 1) - 1
        if (remaining <= 0) {
            headerlessInFlight.remove(handle)
            if (activeOwner == handle) {
                activeOwner = null
            }
        } else {
            headerlessInFlight[handle] = remaining
        }
    }

    @Synchronized
    private fun checkSingleFlightLock(clientHandle: String): Response? {
        val now = System.currentTimeMillis()
        val currentOwner = activeOwner
        if (currentOwner == null || (now - lastOwnerActivityTime) > lockTimeoutMs) {
            activeOwner = clientHandle
            lastOwnerActivityTime = now
            return null
        }

        if (currentOwner != clientHandle) {
            return jsonResponse(Response.Status.CONFLICT, JSONObject().apply {
                put("error", JSONObject().apply {
                    put("code", BridgeError.BUSY.name)
                    put("message", "Single-flight lock held by $currentOwner")
                    put("hint", BridgeError.BUSY.hint)
                })
            })
        }

        lastOwnerActivityTime = now
        return null
    }

    private fun parseBodyAsJson(session: IHTTPSession): JSONObject? {
        val map = HashMap<String, String>()
        session.parseBody(map)
        val postData = map["postData"] ?: return null
        return try {
            JSONObject(postData)
        } catch (_: Exception) {
            null
        }
    }

    private fun badRequest(message: String): Response {
        return jsonResponse(Response.Status.BAD_REQUEST, JSONObject().apply {
            put("error", JSONObject().apply {
                put("code", "BAD_REQUEST")
                put("message", message)
            })
        })
    }

    private fun jsonResponse(status: Response.IStatus, json: JSONObject): Response {
        val bytes = json.toString().toByteArray(Charsets.UTF_8)
        return newFixedLengthResponse(
            status,
            "application/json",
            ByteArrayInputStream(bytes),
            bytes.size.toLong()
        )
    }

    private fun broadcastTreeChanged(rev: Long) {
        val message = JSONObject().apply {
            put("type", "tree_changed")
            put("rev", rev)
        }.toString()

        for (ws in activeWebSockets) {
            try {
                if (ws.isOpen) {
                    ws.send(message)
                }
            } catch (_: Exception) {}
        }
    }

    internal fun broadcastLogError(entry: com.texure.bridge.logcat.LogEntry) {
        val message = JSONObject().apply {
            put("event", "log_error")
            put("type", "log_error")
            put("entry", entry.toJson())
        }.toString()

        try {
            onWebSocketBroadcast?.invoke(message)
        } catch (_: Exception) {}

        for (ws in activeWebSockets) {
            try {
                if (ws.isOpen) {
                    ws.send(message)
                }
            } catch (_: Exception) {}
        }
    }

    private fun handleGetLogs(session: IHTTPSession): Response {
        val levelStr = session.parms["level"]
        val level = if (levelStr != null) {
            val parsed = com.texure.bridge.logcat.LogLevel.fromString(levelStr)
                ?: return badRequest("Invalid level parameter: $levelStr. Allowed: V, D, I, W, E")
            parsed
        } else {
            null
        }

        val tag = session.parms["tag"]?.takeIf { it.isNotBlank() }

        val sinceStr = session.parms["since"]
        val since = if (sinceStr != null) {
            sinceStr.toLongOrNull() ?: return badRequest("Invalid 'since' timestamp: $sinceStr")
        } else {
            null
        }

        val limitStr = session.parms["limit"]
        val limit = if (limitStr != null) {
            limitStr.toIntOrNull() ?: return badRequest("Invalid 'limit' parameter: $limitStr")
        } else {
            100
        }

        val entries = logcatReader.ringBuffer.query(
            level = level,
            tag = tag,
            since = since,
            limit = limit
        )

        val logsArray = JSONArray()
        for (entry in entries) {
            logsArray.put(entry.toJson())
        }

        val response = JSONObject().apply {
            put("logs", logsArray)
            put("count", logsArray.length())
        }
        return jsonResponse(Response.Status.OK, response)
    }

    private fun handleDeleteLogs(): Response {
        logcatReader.ringBuffer.clear()
        return jsonResponse(Response.Status.OK, JSONObject().apply {
            put("ok", true)
            put("cleared", true)
            put("count", 0)
        })
    }

    override fun stop() {
        stop(preserveRecording = false)
    }

    fun stop(preserveRecording: Boolean) {
        stopped = true
        // A preserved recording stays installed; it must not feed a stopped
        // server's latch (or its shut-down broadcast executor).
        recordingController.onHumanTouch = null
        detachTouchObserver()
        touchBroadcastExecutor.shutdownNow()
        try { logcatReader.stop() } catch (_: Exception) {}
        if (!preserveRecording) {
            try { recordingController.stop() } catch (_: Exception) {}
        }
        try { com.texure.bridge.network.TexureNetworkInterceptor.reset() } catch (_: Throwable) {}
        worker.shutdown()
        for (ws in activeWebSockets) {
            try {
                ws.close(NanoWSD.WebSocketFrame.CloseCode.NormalClosure, "server stopped", false)
            } catch (_: Exception) {}
        }
        synchronized(wsSessionLock) {
            activeWebSockets.clear()
            notifyWebSocketSessionChangeLocked()
        }
        super.stop()
    }

    private fun notifyWebSocketSessionChangeLocked() {
        try {
            onWebSocketSessionChange?.invoke(activeWebSockets.isNotEmpty())
        } catch (_: Exception) {}
    }

    private fun addWebSocket(ws: BridgeWebSocket) {
        synchronized(wsSessionLock) {
            activeWebSockets.add(ws)
            notifyWebSocketSessionChangeLocked()
        }
    }

    private fun removeWebSocket(ws: BridgeWebSocket) {
        synchronized(wsSessionLock) {
            activeWebSockets.remove(ws)
            notifyWebSocketSessionChangeLocked()
        }
    }

    inner class BridgeWebSocket(session: IHTTPSession) : WebSocket(session) {
        override fun onOpen() {
            addWebSocket(this)
        }

        override fun onClose(code: NanoWSD.WebSocketFrame.CloseCode?, reason: String?, initiatedByRemote: Boolean) {
            removeWebSocket(this)
        }

        override fun onMessage(message: NanoWSD.WebSocketFrame?) {}

        override fun onPong(pong: NanoWSD.WebSocketFrame?) {}

        override fun onException(exception: IOException?) {
            removeWebSocket(this)
        }
    }
}

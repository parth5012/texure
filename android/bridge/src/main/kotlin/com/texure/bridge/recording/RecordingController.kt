package com.texure.bridge.recording

import android.app.Activity
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.text.Editable
import android.text.TextWatcher
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.Window
import android.widget.EditText
import com.texure.bridge.injection.DefaultInjectionAdapter
import com.texure.bridge.model.TreeNode
import com.texure.bridge.tree.BridgeTreeExtractor
import com.texure.bridge.tree.ExtractedTree
import java.lang.ref.WeakReference
import java.util.concurrent.atomic.AtomicInteger
import org.json.JSONObject

/**
 * Records human-originated workflow actions on the bridge's own windows and buffers a
 * timestamped trace (behavior-spec 1.7: BB-B12..BB-B15).
 *
 * Capture strategy: while recording, the activity's Window.Callback is wrapped. The
 * wrapper observes [Window.Callback.dispatchTouchEvent] / [KeyEvent.Callback.onKeyDown],
 * records without ever consuming, then delegates to the original callback so the touch
 * stream and back handling are untouched (no gesture hijack, BB-B13; own window only,
 * guardrails G5/G6). Agent-injected mutations are excluded two ways: bridge server
 * mutations raise the mute window around worker execution, and synthetic events carry
 * the marker deviceId (behavior-spec 1.4, human-wins law).
 *
 * Control surface: POST /recording/start|stop, GET /recording/export, DELETE /recording
 * and the debug overlay Record toggle. Guardrail G7: no new MCP tools.
 */
class RecordingController(
    private val activityProvider: () -> Activity?,
    val treeExtractor: BridgeTreeExtractor,
    private val timeSource: () -> Long = { SystemClock.uptimeMillis() }
) {

    enum class HookState {
        IDLE,
        INSTALLING,
        ACTIVE,
        UNINSTALLING
    }

    private class Session(val generation: Long) {
        var sessionStart: Long = 0L
        val events = mutableListOf<RecordedAction>()
        var seq: Int = 0
        var lastActionTime: Long? = null
        var watchedEditable: EditText? = null
        var watcherIndex: Int = -1
        var watcherNode: TreeNode? = null
        var textWatcher: TextWatcher? = null
        var baseText: String = ""
        var pendingDelta: String = ""
        var downTime: Long? = null
        var downX: Float = 0f
        var downY: Float = 0f
    }

    private val mainHandler = Handler(Looper.getMainLooper())
    private val lifecycleLock = Any()
    private val muteCount = AtomicInteger(0)

    /**
     * Notified (outside session locks) after the buffered trace changes
     * (event appended or cleared), so observers like the overlay can refresh
     * derived counts. Invoked on the appending thread; observers must hop
     * threads themselves if needed.
     */
    @Volatile
    var onEventsChanged: (() -> Unit)? = null

    private var hookState: HookState = HookState.IDLE
    private var currentGeneration: Long = 0L
    private var activeSession: Session? = null

    // Installed only while a session is active
    private var originalWindowCallback: Window.Callback? = null
    private var proxyWindowCallback: RecordingWindowCallback? = null
    private var hookedWindow: WeakReference<Window>? = null

    fun hookState(): HookState = synchronized(lifecycleLock) { hookState }

    /** Called on the main thread for each real (non-synthetic) gesture start. */
    @Volatile
    var onHumanTouch: ((downTime: Long) -> Unit)? = null

    fun isRecording(): Boolean = synchronized(lifecycleLock) {
        hookState == HookState.INSTALLING || hookState == HookState.ACTIVE
    }

    fun count(): Int {
        val session = synchronized(lifecycleLock) { activeSession } ?: return 0
        return synchronized(session) { session.events.size }
    }

    /** Begins a fresh recording session (fresh trace). Idempotent while active or installing. */
    fun start() {
        val installGen = synchronized(lifecycleLock) {
            if (hookState == HookState.INSTALLING || hookState == HookState.ACTIVE) {
                return // already recording: contract keeps the buffer untouched
            }
            val nextGen = ++currentGeneration
            val session = Session(nextGen).apply { sessionStart = now() }
            activeSession = session
            hookState = HookState.INSTALLING
            nextGen
        }
        installHooks(installGen)
    }

    /**
     * Ends the active session. Returns the recorded action count,
     * or null when idle or already uninstalling (maps to `RECORDING_IDLE`).
     */
    fun stop(): Int? {
        val (uninstallGen, stoppedSession) = synchronized(lifecycleLock) {
            if (hookState == HookState.IDLE || hookState == HookState.UNINSTALLING) {
                return null
            }
            val session = activeSession ?: return null
            val nextGen = ++currentGeneration
            activeSession = null
            hookState = HookState.UNINSTALLING
            nextGen to session
        }
        uninstallHooks(uninstallGen, stoppedSession)
        return synchronized(stoppedSession) { stoppedSession.events.size }
    }

    /** Clears the buffered trace (works idle or while recording). */
    fun clear() {
        val session = synchronized(lifecycleLock) { activeSession } ?: return
        synchronized(session) { session.events.clear() }
        onEventsChanged?.invoke()
    }

    fun export(): JSONObject {
        val (recordingActive, session) = synchronized(lifecycleLock) {
            val active = hookState == HookState.INSTALLING || hookState == HookState.ACTIVE
            active to activeSession
        }
        return JSONObject().apply {
            put("recording", recordingActive)
            if (session == null) {
                put("count", 0)
                put("actions", RecordedAction.actionsJson(emptyList()))
            } else {
                val snapshot = synchronized(session) { session.events.toList() }
                put("count", snapshot.size)
                put("actions", RecordedAction.actionsJson(snapshot))
            }
        }
    }

    /** Excludes agent-injected mutations routed through the bridge server from the trace. */
    fun beginAgentMutation() {
        muteCount.incrementAndGet()
    }

    fun endAgentMutation() {
        muteCount.updateAndGet { current -> maxOf(0, current - 1) }
    }

    private val muted: Boolean get() = muteCount.get() > 0

    private fun now(): Long = timeSource()

    // ---------------------------------------------------------------------------
    // Trace assembly (single seq authority: appendEvent)
    // ---------------------------------------------------------------------------

    private fun appendEvent(
        session: Session,
        t: Long,
        action: String,
        node: RecordedNodeRef? = null,
        value: String? = null,
        key: String? = null,
        ms: Long? = null
    ) {
        synchronized(session) {
            // pause: >= PAUSE_THRESHOLD_MS of inactivity since the previous recorded action
            val last = session.lastActionTime
            if (last != null) {
                val gap = t - last
                if (gap >= PAUSE_THRESHOLD_MS) {
                    session.events.add(RecordedAction(session.seq++, last, "pause", null, null, null, gap))
                }
            }
            session.lastActionTime = t
            session.events.add(RecordedAction(session.seq++, t, action, node, value, key, ms))
        }
        onEventsChanged?.invoke()
    }

    /** Commits pending typed text when the user moves on to another target. */
    private fun commitPendingType(session: Session) {
        val watched = session.watchedEditable ?: return
        val delta = session.pendingDelta
        if (delta.isEmpty()) return
        val tree = extractCurrentTree()
        val ref = correlateNode(tree, watched) ?: return
        val t = (now() - session.sessionStart).coerceAtLeast(0)
        appendEvent(session, t, "type", ref, value = delta)
        session.baseText = watched.text?.toString() ?: ""
        session.pendingDelta = ""
    }

    // ---------------------------------------------------------------------------
    // Hook install / uninstall (main thread only, generation-token guarded)
    // ---------------------------------------------------------------------------

    private fun activeSessionFor(generation: Long): Session? = synchronized(lifecycleLock) {
        val session = activeSession ?: return null
        if ((hookState == HookState.INSTALLING || hookState == HookState.ACTIVE) &&
            currentGeneration == generation &&
            session.generation == generation
        ) {
            session
        } else {
            null
        }
    }

    private fun abortInstallIfCurrent(gen: Long) {
        val (proxy, original, window) = synchronized(lifecycleLock) {
            if (currentGeneration != gen || hookState != HookState.INSTALLING) {
                return
            }
            activeSession = null
            hookState = HookState.IDLE
            val trackedProxy = proxyWindowCallback
            val trackedOriginal = originalWindowCallback
            val trackedWindow = hookedWindow?.get()
            proxyWindowCallback = null
            originalWindowCallback = null
            hookedWindow = null
            Triple(trackedProxy, trackedOriginal, trackedWindow)
        }
        if (proxy != null && window != null) {
            try {
                if (window.callback === proxy) {
                    window.callback = original
                }
            } catch (_: Exception) {}
        }
    }

    private fun installHooks(gen: Long) {
        if (Looper.myLooper() == Looper.getMainLooper()) {
            installHooksOnMain(gen)
            return
        }
        mainHandler.post { installHooksOnMain(gen) }
    }

    private fun installHooksOnMain(gen: Long) {
        val (existingProxy, existingOriginal, existingWindow) = synchronized(lifecycleLock) {
            if (currentGeneration != gen || hookState != HookState.INSTALLING) {
                return
            }
            Triple(proxyWindowCallback, originalWindowCallback, hookedWindow?.get())
        }
        val activity = activityProvider() ?: run {
            abortInstallIfCurrent(gen)
            return
        }
        val window = activity.window
        val currentCallback = window.callback ?: run {
            abortInstallIfCurrent(gen)
            return
        }
        if (existingProxy != null && existingWindow != null && existingWindow !== window) {
            try {
                if (existingWindow.callback === existingProxy) {
                    existingWindow.callback = existingOriginal
                }
            } catch (_: Exception) {}
        }
        val baseCallback = if (
            existingProxy != null &&
            currentCallback === existingProxy &&
            existingOriginal != null
        ) {
            existingOriginal
        } else {
            currentCallback
        }
        val proxy = try {
            val newProxy = RecordingWindowCallback(this@RecordingController, baseCallback, gen)
            window.callback = newProxy
            newProxy
        } catch (_: Exception) {
            abortInstallIfCurrent(gen)
            return
        }
        val committed = synchronized(lifecycleLock) {
            if (currentGeneration == gen && hookState == HookState.INSTALLING) {
                originalWindowCallback = baseCallback
                proxyWindowCallback = proxy
                hookedWindow = WeakReference(window)
                hookState = HookState.ACTIVE
                true
            } else {
                false
            }
        }
        if (!committed) {
            try {
                if (window.callback === proxy) {
                    window.callback = baseCallback
                }
            } catch (_: Exception) {}
        }
    }

    private fun uninstallHooks(gen: Long, stoppedSession: Session) {
        if (Looper.myLooper() == Looper.getMainLooper()) {
            uninstallHooksOnMain(gen, stoppedSession)
            return
        }
        mainHandler.post { uninstallHooksOnMain(gen, stoppedSession) }
    }

    private fun uninstallHooksOnMain(gen: Long, stoppedSession: Session) {
        unwatch(stoppedSession)
        stoppedSession.downTime = null

        val (proxy, original, window) = synchronized(lifecycleLock) {
            if (currentGeneration != gen || hookState != HookState.UNINSTALLING) {
                return
            }
            val currentProxy = proxyWindowCallback
            val currentOriginal = originalWindowCallback
            val currentWindow = hookedWindow?.get()
            proxyWindowCallback = null
            originalWindowCallback = null
            hookedWindow = null
            hookState = HookState.IDLE
            Triple(currentProxy, currentOriginal, currentWindow)
        }

        if (proxy != null) {
            val targetWindow = window ?: activityProvider()?.window
            try {
                if (targetWindow?.callback === proxy) {
                    targetWindow.callback = original
                }
            } catch (_: Exception) {}
        }
    }

    private class RecordingWindowCallback(
        private val controller: RecordingController,
        private val delegate: Window.Callback,
        private val generation: Long
    ) : Window.Callback by delegate, KeyEvent.Callback {

        override fun dispatchKeyEvent(event: KeyEvent?): Boolean {
            event?.let { controller.onKeyObserved(generation, it) }
            return delegate.dispatchKeyEvent(event)
        }

        override fun dispatchTouchEvent(event: MotionEvent?): Boolean {
            event?.let { controller.onTouchObserved(generation, it) }
            return delegate.dispatchTouchEvent(event)
        }

        override fun onKeyDown(keyCode: Int, event: KeyEvent?): Boolean {
            return (delegate as? KeyEvent.Callback)?.onKeyDown(keyCode, event) ?: false
        }

        override fun onKeyLongPress(keyCode: Int, event: KeyEvent?): Boolean {
            return (delegate as? KeyEvent.Callback)?.onKeyLongPress(keyCode, event) ?: false
        }

        override fun onKeyUp(keyCode: Int, event: KeyEvent?): Boolean {
            return (delegate as? KeyEvent.Callback)?.onKeyUp(keyCode, event) ?: false
        }

        override fun onKeyMultiple(keyCode: Int, repeatCount: Int, event: KeyEvent?): Boolean {
            return (delegate as? KeyEvent.Callback)?.onKeyMultiple(keyCode, repeatCount, event) ?: false
        }
    }

    // ---------------------------------------------------------------------------
    // Observation (called on the main thread by the callback wrapper)
    // ---------------------------------------------------------------------------

    private fun onTouchObserved(generation: Long, event: MotionEvent) {
        if (event.deviceId == DefaultInjectionAdapter.SYNTHETIC_DEVICE_ID) return
        // Map 43: real touches also feed the HUMAN_STEERING latch. Shared with
        // BridgeServer's own observer, de-duplicated by downTime, so the two
        // never latch one gesture twice.
        if (event.actionMasked == MotionEvent.ACTION_DOWN) {
            onHumanTouch?.invoke(event.downTime)
        }
        val session = activeSessionFor(generation) ?: return
        val activity = activityProvider() ?: return

        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                session.downTime = event.eventTime
                session.downX = event.x
                session.downY = event.y
                if (session.watchedEditable != null) commitPendingType(session)
            }
            MotionEvent.ACTION_UP -> {
                val down = session.downTime
                val gestureDuration = if (down != null) event.eventTime - down else -1L
                val dx = event.x - session.downX
                val dy = event.y - session.downY
                val travel = dx * dx + dy * dy
                session.downTime = null
                if (down != null && gestureDuration in 0..TAP_THRESHOLD_MS &&
                    travel <= TAP_TRAVEL_SLOP * TAP_TRAVEL_SLOP
                ) {
                    recordTap(session, activity, event)
                }
            }
            MotionEvent.ACTION_CANCEL -> {
                session.downTime = null
            }
        }
    }

    /**
     * BACK / hardware ENTER arrive via the window callback dispatch route
     * (ViewRootImpl -> DecorView -> window callback). The Activity-level fallback
     * dispatches to the Activity object directly and bypasses the proxy — by design:
     * agent /back mutations run muted through the server instead.
     */
    private fun onKeyObserved(generation: Long, event: KeyEvent) {
        // Also honor mute window so in-process Instrumentation.sendKeyDownUpSync (which lacks SYNTHETIC_DEVICE_ID) is excluded.
        if (event.deviceId == DefaultInjectionAdapter.SYNTHETIC_DEVICE_ID || muted) return
        val session = activeSessionFor(generation) ?: return
        if (event.action == KeyEvent.ACTION_DOWN && event.repeatCount == 0) {
            val keyName = when (event.keyCode) {
                KeyEvent.KEYCODE_BACK -> "BACK"
                KeyEvent.KEYCODE_ENTER -> "ENTER"
                else -> null
            }
            if (keyName != null) {
                val t = (now() - session.sessionStart).coerceAtLeast(0)
                appendEvent(session, t, "keypress", key = keyName)
            }
        }
    }

    // --- tap + node correlation -------------------------------------------------

    private fun recordTap(session: Session, activity: Activity, event: MotionEvent) {
        if (isInsideBridgeOverlay(activity, event)) return
        val tree = extractCurrentTree()
        val match = correlateNodeByPoint(tree, event.x, event.y)
        val t = (now() - session.sessionStart).coerceAtLeast(0)
        val nodeRef = match?.let { (index, node, _) ->
            RecordedNodeRef(index, node.id, node.text, node.cd, node.cls, treeExtractor.getRev())
        }
        appendEvent(session, t, "tap", nodeRef)
        val hitView = match?.third
        if (hitView is EditText) {
            watch(session, hitView, tree)
        }
    }

    private fun isInsideBridgeOverlay(activity: Activity, event: MotionEvent): Boolean {
        // Exclude touches landing on the bridge's own debug overlay controls
        val decor = activity.window.decorView as? android.view.ViewGroup ?: return false
        for (i in 0 until decor.childCount) {
            val child = decor.getChildAt(i)
            if (child.tag == BRIDGE_OVERLAY_TAG) {
                val loc = IntArray(2)
                child.getLocationInWindow(loc)
                return event.x >= loc[0] && event.x <= loc[0] + child.width &&
                    event.y >= loc[1] && event.y <= loc[1] + child.height
            }
        }
        return false
    }

    private fun extractCurrentTree(): ExtractedTree {
        return treeExtractor.extractTree(activityProvider())
    }

    /** Smallest own-view containing the touched point (behavior-spec 1.7 event mapping). */
    private fun correlateNodeByPoint(tree: ExtractedTree, x: Float, y: Float): Triple<Int, TreeNode, android.view.View>? {
        var bestIndex = -1
        var bestArea = Int.MAX_VALUE
        var bestNode: TreeNode? = null
        var bestView: android.view.View? = null
        for (i in tree.nodes.indices) {
            val view = tree.resolvedViews.getOrNull(i) ?: continue
            val loc = IntArray(2)
            view.getLocationInWindow(loc)
            if (x >= loc[0] && x <= loc[0] + view.width && y >= loc[1] && y <= loc[1] + view.height) {
                val area = view.width * view.height
                if (area < bestArea) {
                    bestArea = area
                    bestIndex = i
                    bestNode = tree.nodes[i]
                    bestView = view
                }
            }
        }
        val node = bestNode ?: return null
        val view = bestView ?: return null
        return Triple(bestIndex, node, view)
    }

    private fun correlateNode(tree: ExtractedTree, view: android.view.View): RecordedNodeRef? {
        val index = tree.resolvedViews.indexOf(view)
        val node = tree.nodes.getOrNull(index) ?: return null
        return RecordedNodeRef(index, node.id, node.text, node.cd, node.cls, treeExtractor.getRev())
    }

    // --- typing capture -------------------------------------------------------

    private fun watch(session: Session, editable: EditText, tree: ExtractedTree) {
        if (session.watchedEditable === editable) return
        unwatch(session)
        val index = tree.resolvedViews.indexOf(editable)
        val node = tree.nodes.getOrNull(index) ?: return
        val watcher = object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
            override fun afterTextChanged(s: Editable?) {
                onWatchTextChanged(session, index, node, s?.toString() ?: "")
            }
        }
        editable.addTextChangedListener(watcher)
        session.watchedEditable = editable
        session.textWatcher = watcher
        session.baseText = editable.text?.toString() ?: ""
        session.pendingDelta = ""
    }

    private fun onWatchTextChanged(session: Session, index: Int, node: TreeNode, current: String) {
        if (session.watchedEditable == null) return // watcher already detached
        if (activeSessionFor(session.generation) !== session || muted) {
            session.baseText = current
            session.pendingDelta = ""
            return
        }
        session.pendingDelta = if (
            current.length > session.baseText.length &&
            current.startsWith(session.baseText)
        ) {
            current.substring(session.baseText.length)
        } else {
            session.baseText = ""
            current
        }

        if (session.pendingDelta.contains('\n')) {
            val committed = session.pendingDelta.substringBefore('\n')
            session.baseText = current
            session.pendingDelta = ""
            if (committed.isNotEmpty()) {
                val t = (now() - session.sessionStart).coerceAtLeast(0)
                val nodeRef = RecordedNodeRef(index, node.id, node.text, node.cd, node.cls, treeExtractor.getRev())
                appendEvent(session, t, "keypress", key = "ENTER")
                appendEvent(session, t, "type", nodeRef, value = committed)
            }
        }
    }

    private fun unwatch(session: Session) {
        session.watchedEditable?.let { editable ->
            try { editable.removeTextChangedListener(session.textWatcher) } catch (_: Exception) {}
        }
        session.watchedEditable = null
        session.textWatcher = null
        session.watcherIndex = -1
        session.watcherNode = null
        session.pendingDelta = ""
    }

    companion object {
        const val PAUSE_THRESHOLD_MS = 2_000L
        const val TAP_THRESHOLD_MS = 500L
        const val TAP_TRAVEL_SLOP = 40f
        const val BRIDGE_OVERLAY_TAG = "texure-bridge-overlay"
    }
}

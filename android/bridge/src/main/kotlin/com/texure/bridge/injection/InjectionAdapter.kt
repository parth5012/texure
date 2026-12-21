package com.texure.bridge.injection

import android.app.Activity
import android.app.Instrumentation
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.widget.EditText
import com.texure.bridge.model.Key
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

sealed class InjectionResult {
    object Success : InjectionResult()
    data class Failed(val reason: String) : InjectionResult()
}

interface InjectionAdapter {
    fun tap(x: Float, y: Float): InjectionResult
    fun swipe(startX: Float, startY: Float, endX: Float, endY: Float, durationMs: Long): InjectionResult
    fun text(view: View, text: String): InjectionResult
    fun key(key: Key): InjectionResult

    /** Safe-inset clamp; identity for adapters that do not clamp. */
    fun clampToSafeInset(x: Float, y: Float): Pair<Float, Float> = x to y
}

class DefaultInjectionAdapter(
    private val activityProvider: () -> Activity?,
    // Test seams: real implementations use Instrumentation. Never set in production.
    private val pointerSync: ((MotionEvent) -> Unit)? = null,
    private val keySync: ((Int) -> Unit)? = null
) : InjectionAdapter {

    constructor(activity: Activity) : this({ activity })

    private val mainHandler = Handler(Looper.getMainLooper())
    private val instrumentation: Instrumentation by lazy { Instrumentation() }

    private fun sendPointerSync(event: MotionEvent) {
        pointerSync?.invoke(event) ?: instrumentation.sendPointerSync(event)
    }

    private fun sendKeyDownUpSync(keyCode: Int) {
        keySync?.invoke(keyCode) ?: instrumentation.sendKeyDownUpSync(keyCode)
    }

    override fun tap(x: Float, y: Float): InjectionResult = tap(x, y, allowEdge = false)

    /**
     * @param allowEdge bypass the safe-inset clamp; edge-swipe testing only.
     */
    fun tap(x: Float, y: Float, allowEdge: Boolean): InjectionResult {
        val (cx, cy) = if (allowEdge) x to y else clampToSafeInset(x, y)

        // If already on main thread, run direct dispatch
        if (Looper.myLooper() == Looper.getMainLooper()) {
            return dispatchTouchEventTap(cx, cy)
        }

        // Try sendPointerSync primary (must run on background thread)
        val instrumentationSuccess = trySendPointerSyncTap(cx, cy)
        if (instrumentationSuccess) {
            return InjectionResult.Success
        }

        // Fallback: dispatchTouchEvent replay on decorView
        return dispatchTouchEventTap(cx, cy)
    }

    override fun swipe(
        startX: Float,
        startY: Float,
        endX: Float,
        endY: Float,
        durationMs: Long
    ): InjectionResult = swipe(startX, startY, endX, endY, durationMs, allowEdge = false)

    /**
     * @param allowEdge bypass the safe-inset clamp; edge-swipe testing only.
     */
    fun swipe(
        startX: Float,
        startY: Float,
        endX: Float,
        endY: Float,
        durationMs: Long,
        allowEdge: Boolean
    ): InjectionResult {
        val (sx, sy) = if (allowEdge) startX to startY else clampToSafeInset(startX, startY)
        val (ex, ey) = if (allowEdge) endX to endY else clampToSafeInset(endX, endY)
        return swipeClamped(sx, sy, ex, ey, durationMs)
    }

    private fun swipeClamped(
        startX: Float,
        startY: Float,
        endX: Float,
        endY: Float,
        durationMs: Long
    ): InjectionResult {
        val steps = (durationMs / 16).toInt().coerceAtLeast(5)
        val downTime = SystemClock.uptimeMillis()

        if (Looper.myLooper() != Looper.getMainLooper()) {
            // Primary: sendPointerSync on background thread
            try {
                val down = obtainMotionEvent(downTime, downTime, MotionEvent.ACTION_DOWN, startX, startY)
                try {
                    sendPointerSync(down)
                } finally {
                    try { down.recycle() } catch (_: Exception) {}
                }

                for (i in 1..steps) {
                    val t = i.toFloat() / steps
                    val currentX = startX + (endX - startX) * t
                    val currentY = startY + (endY - startY) * t
                    val eventTime = downTime + (durationMs * t).toLong()
                    val move = obtainMotionEvent(downTime, eventTime, MotionEvent.ACTION_MOVE, currentX, currentY)
                    try {
                        sendPointerSync(move)
                    } finally {
                        try { move.recycle() } catch (_: Exception) {}
                    }
                    Thread.sleep(16)
                }

                val upTime = downTime + durationMs
                val up = obtainMotionEvent(downTime, upTime, MotionEvent.ACTION_UP, endX, endY)
                try {
                    sendPointerSync(up)
                } finally {
                    try { up.recycle() } catch (_: Exception) {}
                }
                return InjectionResult.Success
            } catch (e: SecurityException) {
                Log.w(TAG, "sendPointerSync swipe rejected by OEM touch interception; replaying via dispatchTouchEvent", e)
            } catch (_: Exception) {}
        }

        // Fallback: dispatchTouchEvent
        val activity = activityProvider() ?: return InjectionResult.Failed("No active Activity")
        val decor = activity.window.decorView

        val action = {
            val down = obtainMotionEvent(downTime, downTime, MotionEvent.ACTION_DOWN, startX, startY)
            try {
                decor.dispatchTouchEvent(down)
            } finally {
                try { down.recycle() } catch (_: Exception) {}
            }

            for (i in 1..steps) {
                val t = i.toFloat() / steps
                val currentX = startX + (endX - startX) * t
                val currentY = startY + (endY - startY) * t
                val move = obtainMotionEvent(downTime, downTime + i * 16, MotionEvent.ACTION_MOVE, currentX, currentY)
                try {
                    decor.dispatchTouchEvent(move)
                } finally {
                    try { move.recycle() } catch (_: Exception) {}
                }
            }

            val up = obtainMotionEvent(downTime, downTime + durationMs, MotionEvent.ACTION_UP, endX, endY)
            try {
                decor.dispatchTouchEvent(up)
            } finally {
                try { up.recycle() } catch (_: Exception) {}
            }
        }

        if (Looper.myLooper() == Looper.getMainLooper()) {
            return try {
                action()
                InjectionResult.Success
            } catch (e: Exception) {
                InjectionResult.Failed("Swipe failed: ${e.message}")
            }
        }

        val latch = CountDownLatch(1)
        var success = false
        mainHandler.post {
            try {
                action()
                success = true
            } catch (_: Exception) {
                success = false
            } finally {
                latch.countDown()
            }
        }

        val completed = latch.await(1000 + durationMs, TimeUnit.MILLISECONDS)
        if (!completed || !success) {
            return InjectionResult.Failed("Swipe injection timed out or failed on main thread")
        }
        return InjectionResult.Success
    }

    override fun text(view: View, text: String): InjectionResult {
        val action = {
            if (view is EditText) {
                view.requestFocus()
                view.append(text)
            } else {
                view.requestFocus()
                for (char in text) {
                    val keyCode = charToKeyCode(char)
                    if (keyCode != KeyEvent.KEYCODE_UNKNOWN) {
                        view.dispatchKeyEvent(syntheticKeyEvent(KeyEvent.ACTION_DOWN, keyCode))
                        view.dispatchKeyEvent(syntheticKeyEvent(KeyEvent.ACTION_UP, keyCode))
                    }
                }
            }
        }

        if (Looper.myLooper() == Looper.getMainLooper()) {
            return try {
                action()
                InjectionResult.Success
            } catch (e: Exception) {
                InjectionResult.Failed("Text injection failed: ${e.message}")
            }
        }

        val latch = CountDownLatch(1)
        var success = false
        mainHandler.post {
            try {
                action()
                success = true
            } catch (_: Exception) {
                success = false
            } finally {
                latch.countDown()
            }
        }

        val completed = latch.await(1000, TimeUnit.MILLISECONDS)
        if (!completed || !success) {
            return InjectionResult.Failed("Text injection timed out or failed on main thread")
        }
        return InjectionResult.Success
    }

    override fun key(key: Key): InjectionResult {
        val keyCode = when (key) {
            Key.ENTER -> KeyEvent.KEYCODE_ENTER
            Key.BACK -> KeyEvent.KEYCODE_BACK
            Key.DEL -> KeyEvent.KEYCODE_DEL
            Key.TAB -> KeyEvent.KEYCODE_TAB
        }

        if (key != Key.BACK && Looper.myLooper() != Looper.getMainLooper()) {
            try {
                sendKeyDownUpSync(keyCode)
                return InjectionResult.Success
            } catch (_: Exception) {}
        }

        val activity = activityProvider() ?: return InjectionResult.Failed("No active Activity")
        val action = {
            val target = activity.currentFocus ?: activity.window.decorView
            target.dispatchKeyEvent(syntheticKeyEvent(KeyEvent.ACTION_DOWN, keyCode))
            target.dispatchKeyEvent(syntheticKeyEvent(KeyEvent.ACTION_UP, keyCode))
        }

        if (Looper.myLooper() == Looper.getMainLooper()) {
            return try {
                action()
                InjectionResult.Success
            } catch (e: Exception) {
                InjectionResult.Failed("Key injection failed: ${e.message}")
            }
        }

        val latch = CountDownLatch(1)
        var success = false
        mainHandler.post {
            try {
                action()
                success = true
            } catch (_: Exception) {
                success = false
            } finally {
                latch.countDown()
            }
        }

        val completed = latch.await(1000, TimeUnit.MILLISECONDS)
        if (!completed || !success) {
            return InjectionResult.Failed("Key injection timed out or failed on main thread")
        }
        return InjectionResult.Success
    }

    private fun trySendPointerSyncTap(x: Float, y: Float): Boolean {
        var down: MotionEvent? = null
        var up: MotionEvent? = null
        return try {
            val downTime = SystemClock.uptimeMillis()
            down = obtainMotionEvent(downTime, downTime, MotionEvent.ACTION_DOWN, x, y)
            up = obtainMotionEvent(downTime, downTime + 50, MotionEvent.ACTION_UP, x, y)

            sendPointerSync(down)
            sendPointerSync(up)
            true
        } catch (e: SecurityException) {
            Log.w(TAG, "sendPointerSync rejected by OEM touch interception; falling back to dispatchTouchEvent", e)
            false
        } catch (_: Exception) {
            false
        } finally {
            try { down?.recycle() } catch (_: Exception) {}
            try { up?.recycle() } catch (_: Exception) {}
        }
    }

    private fun dispatchTouchEventTap(x: Float, y: Float): InjectionResult {
        val activity = activityProvider() ?: return InjectionResult.Failed("No active Activity")
        val decor = activity.window.decorView
        val downTime = SystemClock.uptimeMillis()

        val action = {
            val down = obtainMotionEvent(downTime, downTime, MotionEvent.ACTION_DOWN, x, y)
            val up = obtainMotionEvent(downTime, downTime + 50, MotionEvent.ACTION_UP, x, y)
            try {
                decor.dispatchTouchEvent(down)
                decor.dispatchTouchEvent(up)
            } finally {
                try { down.recycle() } catch (_: Exception) {}
                try { up.recycle() } catch (_: Exception) {}
            }
        }

        if (Looper.myLooper() == Looper.getMainLooper()) {
            return try {
                action()
                InjectionResult.Success
            } catch (e: Exception) {
                InjectionResult.Failed("dispatchTouchEvent tap failed: ${e.message}")
            }
        }

        val latch = CountDownLatch(1)
        var success = false
        mainHandler.post {
            try {
                action()
                success = true
            } catch (_: Exception) {
                success = false
            } finally {
                latch.countDown()
            }
        }

        val completed = latch.await(1000, TimeUnit.MILLISECONDS)
        if (!completed || !success) {
            return InjectionResult.Failed("dispatchTouchEvent tap timed out or failed on main thread")
        }
        return InjectionResult.Success
    }

    /**
     * Clamps a point to the safe inset from the decor view edges. Xiaomi
     * full-screen navigation gestures own the outer 15-20 dp, so an
     * unclamped synthetic touch there can trigger a system back gesture
     * instead of reaching the app (map 222, #225).
     */
    override fun clampToSafeInset(x: Float, y: Float): Pair<Float, Float> {
        val activity = activityProvider() ?: return x to y
        val decor = activity.window?.decorView ?: return x to y
        val width = decor.width
        val height = decor.height
        if (width <= 0 || height <= 0) return x to y
        val requestedInset = SAFE_EDGE_INSET_DP * activity.resources.displayMetrics.density
        // Never push a coordinate outside a tiny decor view: cap each
        // dimension's inset at half its size (a no-op for normal screens).
        val insetX = requestedInset.coerceAtMost(width / 2f)
        val insetY = requestedInset.coerceAtMost(height / 2f)
        val maxX = (width - insetX).coerceAtLeast(insetX)
        val maxY = (height - insetY).coerceAtLeast(insetY)
        return x.coerceIn(insetX, maxX) to y.coerceIn(insetY, maxY)
    }

    private fun obtainMotionEvent(
        downTime: Long,
        eventTime: Long,
        action: Int,
        x: Float,
        y: Float
    ): MotionEvent {
        // Synthetic injections carry the marker deviceId (behavior-spec 1.4, human-wins
        // law): the recording observer (BB-B13) keys on it to exclude agent events.
        return MotionEvent.obtain(
            downTime,
            eventTime,
            action,
            x,
            y,
            1.0f, // pressure
            1.0f, // size
            0,    // metaState
            0f,   // xPrecision
            0f,   // yPrecision
            SYNTHETIC_DEVICE_ID,
            0     // edgeFlags
        ).apply {
            try {
                source = android.view.InputDevice.SOURCE_TOUCHSCREEN
            } catch (_: Exception) {}
        }
    }

    private fun syntheticKeyEvent(action: Int, keyCode: Int): KeyEvent {
        // Marker deviceId: synthetic injections identify themselves (behavior-spec 1.4)
        val now = SystemClock.uptimeMillis()
        return KeyEvent(
            now, now, action, keyCode, 0,
            0, SYNTHETIC_DEVICE_ID, 0,
            KeyEvent.FLAG_SOFT_KEYBOARD or KeyEvent.FLAG_KEEP_TOUCH_MODE,
            android.view.InputDevice.SOURCE_KEYBOARD
        )
    }

    private fun charToKeyCode(char: Char): Int {
        return when (char) {
            in 'a'..'z', in 'A'..'Z' -> KeyEvent.KEYCODE_A + (char.lowercaseChar() - 'a')
            in '0'..'9' -> KeyEvent.KEYCODE_0 + (char - '0')
            ' ' -> KeyEvent.KEYCODE_SPACE
            '\n' -> KeyEvent.KEYCODE_ENTER
            '\t' -> KeyEvent.KEYCODE_TAB
            else -> KeyEvent.KEYCODE_UNKNOWN
        }
    }

    companion object {
        const val SYNTHETIC_DEVICE_ID = 0x7E01

        /** Safe inset from screen edges; Xiaomi gesture zones span 15-20 dp. */
        const val SAFE_EDGE_INSET_DP = 16f

        private const val TAG = "TexureInjection"
    }
}

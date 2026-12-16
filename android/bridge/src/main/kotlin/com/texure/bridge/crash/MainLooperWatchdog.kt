package com.texure.bridge.crash

import android.os.Handler
import android.os.Looper

/**
 * Detects a frozen main looper (a true ANR) by posting pings to it and
 * checking that each ping runs before [timeoutMs] elapses.
 *
 * Write-first stub for ticket #228: the API is frozen by the tests, the
 * detection loop lands with #229.
 */
class MainLooperWatchdog(
    private val tickMs: Long = TICK_MS,
    private val timeoutMs: Long = TIMEOUT_MS,
    private val onAnr: (AnrSnapshot) -> Unit,
    private val postPing: (Runnable) -> Boolean = { Handler(Looper.getMainLooper()).post(it) },
    private val mainThreadProvider: () -> Thread = { Looper.getMainLooper().thread }
) {
    /** Evidence captured when the main looper stops responding. */
    data class AnrSnapshot(
        val stackTrace: List<StackTraceElement>,
        val blockedMs: Long
    )

    val isRunning: Boolean get() = running

    @Volatile
    private var running = false
    private var thread: Thread? = null

    fun start() {
        // TODO(#229): spawn the ticker thread that pings the main looper.
    }

    fun stop() {
        running = false
    }

    companion object {
        const val TICK_MS = 2_000L
        const val TIMEOUT_MS = 4_000L
    }
}

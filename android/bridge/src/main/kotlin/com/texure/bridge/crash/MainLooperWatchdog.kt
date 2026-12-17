package com.texure.bridge.crash

import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong

/**
 * Detects a frozen main looper (a true ANR) by posting pings to it and
 * checking that each ping runs before [timeoutMs] elapses.
 *
 * An ANR is not a thrown exception: the main looper simply stops draining its
 * queue. Every [tickMs] the watchdog posts a ping; if the previous ping is
 * still queued after [timeoutMs], the main thread is frozen, so the watchdog
 * captures its stack trace and reports once through [onAnr].
 */
class MainLooperWatchdog(
    private val tickMs: Long = TICK_MS,
    private val timeoutMs: Long = TIMEOUT_MS,
    private val onAnr: (AnrSnapshot) -> Unit,
    private val postPing: (Runnable) -> Boolean = { Handler(Looper.getMainLooper()).post(it) },
    private val mainThreadProvider: () -> Thread = { Looper.getMainLooper().thread },
    // Monotonic: a wall-clock change must not delay detection or fake an ANR.
    private val clock: () -> Long = { SystemClock.elapsedRealtime() }
) {
    /** Evidence captured when the main looper stops responding. */
    data class AnrSnapshot(
        val stackTrace: List<StackTraceElement>,
        val blockedMs: Long
    )

    val isRunning: Boolean get() = running.get()

    private val running = AtomicBoolean(false)
    private var thread: Thread? = null

    fun start() {
        if (!running.compareAndSet(false, true)) return
        thread = Thread({ loop() }, "TexureAnrWatchdog").apply {
            isDaemon = true
            start()
        }
    }

    fun stop() {
        running.set(false)
        thread?.interrupt()
        thread = null
    }

    private fun loop() {
        val lastRunSeq = AtomicLong(0)
        var pendingSeq = 0L
        var pendingAt = 0L

        try {
            while (running.get()) {
                val now = clock()
                if (pendingSeq > lastRunSeq.get() && now - pendingAt >= timeoutMs) {
                    val blockedMs = now - pendingAt
                    // Release the flag before the callback: the ANR consumer
                    // may restart the watchdog from inside onAnr.
                    running.set(false)
                    val stack = try {
                        mainThreadProvider().stackTrace.toList()
                    } catch (_: Throwable) {
                        emptyList()
                    }
                    try {
                        onAnr(AnrSnapshot(stackTrace = stack, blockedMs = blockedMs))
                    } catch (_: Throwable) {
                        // A crash handler must never crash.
                    }
                    return
                }

                if (pendingSeq == lastRunSeq.get()) {
                    pendingSeq += 1
                    pendingAt = now
                    val seq = pendingSeq
                    val posted = try {
                        postPing(Runnable { lastRunSeq.set(seq) })
                    } catch (_: Throwable) {
                        false
                    }
                    // A refused post means the looper cannot accept work at all:
                    // treat the ping as never pending instead of a false ANR.
                    if (!posted) lastRunSeq.set(seq)
                }

                try {
                    Thread.sleep(tickMs)
                } catch (_: InterruptedException) {
                    return
                }
            }
        } finally {
            // A fired (or interrupted) watchdog is no longer running; a stale
            // true would make isRunning lie and block every later start().
            running.set(false)
        }
    }

    companion object {
        const val TICK_MS = 2_000L
        const val TIMEOUT_MS = 4_000L
    }
}

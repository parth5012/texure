package com.texure.bridge.crash

import android.os.Looper
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference

/**
 * Write-first tests for ticket #228: a frozen main looper must produce an ANR
 * snapshot after the 4s budget, and a responsive looper must never do so.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class MainLooperWatchdogTest {

    private val tickMs = 50L
    private val timeoutMs = 200L

    // Robolectric freezes SystemClock.elapsedRealtime; tests need real time.
    private val realClock: () -> Long = { System.nanoTime() / 1_000_000L }

    @Test
    fun testFrozenMainLooperTriggersAnrAfterTimeout() {
        val latch = CountDownLatch(1)
        val captured = AtomicReference<MainLooperWatchdog.AnrSnapshot?>()
        val watchdog = MainLooperWatchdog(
            tickMs = tickMs,
            timeoutMs = timeoutMs,
            clock = realClock,
            onAnr = {
                captured.set(it)
                latch.countDown()
            }
        )

        watchdog.start()
        try {
            // Awaiting on the main thread keeps the looper blocked, like a
            // real ANR; the bounded await is the only synchronization.
            assertTrue(
                "watchdog must fire on a frozen looper",
                latch.await(2, TimeUnit.SECONDS)
            )
        } finally {
            watchdog.stop()
        }

        val snapshot = captured.get()
        assertNotNull(snapshot)
        assertTrue("ANR must carry the main thread stack", snapshot!!.stackTrace.isNotEmpty())
        assertTrue("blocked time must exceed the timeout", snapshot.blockedMs >= timeoutMs)
    }

    @Test
    fun testResponsiveMainLooperDoesNotTriggerAnr() {
        val latch = CountDownLatch(1)
        val watchdog = MainLooperWatchdog(
            tickMs = tickMs,
            timeoutMs = timeoutMs,
            clock = realClock,
            onAnr = { latch.countDown() }
        )

        watchdog.start()
        try {
            val deadline = System.currentTimeMillis() + timeoutMs * 4
            while (System.currentTimeMillis() < deadline) {
                shadowOf(Looper.getMainLooper()).idle()
                Thread.sleep(10)
            }
        } finally {
            watchdog.stop()
        }

        assertEquals("a responsive looper must not be flagged", 1, latch.count)
    }

    @Test
    fun testWatchdogRestartsAfterFiring() {
        val count = java.util.concurrent.atomic.AtomicInteger(0)
        val first = CountDownLatch(1)
        val second = CountDownLatch(1)
        val watchdog = MainLooperWatchdog(
            tickMs = tickMs,
            timeoutMs = timeoutMs,
            clock = realClock,
            onAnr = {
                if (count.incrementAndGet() == 1) first.countDown() else second.countDown()
            }
        )

        watchdog.start()
        try {
            assertTrue("first ANR must fire", first.await(2, TimeUnit.SECONDS))

            watchdog.start()
            assertTrue("watchdog must detect a second ANR", second.await(2, TimeUnit.SECONDS))
        } finally {
            watchdog.stop()
        }
    }

    @Test
    fun testStopHaltsDetection() {
        val latch = CountDownLatch(1)
        val watchdog = MainLooperWatchdog(
            tickMs = tickMs,
            timeoutMs = timeoutMs,
            clock = realClock,
            onAnr = { latch.countDown() }
        )
        watchdog.start()
        watchdog.stop()

        Thread.sleep(timeoutMs * 3)
        assertFalse(watchdog.isRunning)
        assertEquals("stopped watchdog must not fire", 1, latch.count)
    }
}

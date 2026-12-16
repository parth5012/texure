package com.texure.bridge.logcat

import org.junit.Assert.assertEquals
import org.junit.Test

class LogRingBufferTest {

    private fun entry(i: Int): LogEntry = LogEntry(
        timestamp = i.toLong(),
        pid = 1,
        tid = 1,
        level = LogLevel.INFO,
        tag = "T",
        message = "msg-$i"
    )

    @Test
    fun testSnapshotLastReturnsNewestEntriesInOrder() {
        val buffer = LogRingBuffer(10)
        for (i in 1..6) buffer.add(entry(i))

        val last = buffer.snapshotLast(3)
        assertEquals(listOf("msg-4", "msg-5", "msg-6"), last.map { it.message })
    }

    @Test
    fun testSnapshotLastClampsToAvailableEntries() {
        val buffer = LogRingBuffer(10)
        buffer.add(entry(1))

        assertEquals(1, buffer.snapshotLast(50).size)
        assertEquals(0, buffer.snapshotLast(0).size)
    }
}

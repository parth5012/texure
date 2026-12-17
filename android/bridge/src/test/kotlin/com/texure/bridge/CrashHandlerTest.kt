package com.texure.bridge

import android.app.Activity
import android.app.ApplicationExitInfo
import com.texure.bridge.crash.BridgeCrashHandler
import com.texure.bridge.crash.MainLooperWatchdog
import com.texure.bridge.logcat.LogEntry
import com.texure.bridge.logcat.LogLevel
import com.texure.bridge.network.CapturedRequest
import com.texure.bridge.server.BridgeServer
import com.texure.bridge.storage.BridgeTokenManager
import fi.iki.elonen.NanoHTTPD
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.*
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.net.HttpURLConnection
import java.net.URL

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class CrashHandlerTest {

    private lateinit var activity: Activity
    private lateinit var crashHandler: BridgeCrashHandler
    private lateinit var server: BridgeServer
    private val testPort = 8766
    private val testToken = "crash-test-token"

    @Before
    fun setUp() {
        activity = Robolectric.buildActivity(Activity::class.java).setup().get()
        val tokenManager = BridgeTokenManager(activity)
        tokenManager.saveToken(testToken)

        crashHandler = BridgeCrashHandler(
            activity,
            treeProvider = {
                JSONObject().apply {
                    put("rev", 7)
                    put("window", "TestWindow")
                }
            },
            logcatProvider = {
                listOf(
                    LogEntry(
                        timestamp = 10L,
                        pid = 1,
                        tid = 2,
                        level = LogLevel.ERROR,
                        tag = "CrashTag",
                        message = "boom before crash"
                    )
                )
            },
            networkFailuresProvider = {
                listOf(
                    CapturedRequest(
                        url = "https://api.example.com/fail",
                        method = "POST",
                        status = 503,
                        requestBody = "{}",
                        latencyMs = 12,
                        timestamp = 11L
                    )
                )
            }
        )
        crashHandler.clearCrash()

        server = BridgeServer(
            context = activity,
            port = testPort,
            tokenManager = tokenManager,
            activityProvider = { activity },
            crashHandler = crashHandler
        )
        server.start(NanoHTTPD.SOCKET_READ_TIMEOUT, false)
    }

    @After
    fun tearDown() {
        if (::server.isInitialized) {
            server.stop()
        }
    }

    private fun sendRequest(
        method: String,
        path: String,
        body: String? = null,
        token: String? = testToken
    ): Pair<Int, String> {
        val url = URL("http://127.0.0.1:$testPort$path")
        val conn = url.openConnection() as HttpURLConnection
        conn.requestMethod = method
        if (token != null) {
            conn.setRequestProperty("Authorization", "Bearer $token")
        }
        if (body != null) {
            conn.doOutput = true
            conn.setRequestProperty("Content-Type", "application/json")
            conn.outputStream.use { it.write(body.toByteArray(Charsets.UTF_8)) }
        }

        val code = conn.responseCode
        val stream = if (code in 200..299) conn.inputStream else conn.errorStream
        val responseBody = stream?.bufferedReader()?.use { it.readText() } ?: ""
        return Pair(code, responseBody)
    }

    @Test
    fun testGetLastCrashReturns404WhenNoCrash() {
        val (code, body) = sendRequest("GET", "/last-crash")
        assertEquals(404, code)
        val json = JSONObject(body)
        assertEquals("NOT_FOUND", json.getJSONObject("error").getString("code"))
    }

    @Test
    fun testUncaughtExceptionWritesBundleAndExposedViaRoute() {
        val exception = RuntimeException("Test simulated crash for ticket #4")
        crashHandler.recordCrash(
            thread = Thread.currentThread(),
            throwable = exception,
            lastTree = JSONObject().apply {
                put("rev", 10)
                put("window", "TestWindow")
            },
            recentActions = listOf("tap node 0", "type node 1")
        )

        val (code, body) = sendRequest("GET", "/last-crash")
        assertEquals(200, code)
        val json = JSONObject(body)
        assertTrue(json.has("timestamp"))
        assertTrue(json.has("stack_trace"))
        assertTrue(json.getString("stack_trace").contains("Test simulated crash"))
        assertTrue(json.has("last_tree"))
        assertTrue(json.has("last_actions"))
        assertTrue(json.has("build_info"))
    }

    @Test
    fun testRecordAnrWritesBundleWithMainThreadStackAndTree() {
        val stack = RuntimeException("main looper frozen").stackTrace.toList()
        crashHandler.recordAnr(
            MainLooperWatchdog.AnrSnapshot(stackTrace = stack, blockedMs = 4_120)
        )

        val (code, body) = sendRequest("GET", "/last-crash")
        assertEquals(200, code)
        val json = JSONObject(body)
        assertEquals("anr", json.getString("kind"))
        assertEquals(4_120, json.getLong("blocked_ms"))
        assertTrue(json.getString("stack_trace").contains("CrashHandlerTest"))
        assertFalse(json.isNull("last_tree"))
        assertEquals(7, json.getJSONObject("last_tree").getInt("rev"))
        assertTrue(json.has("timestamp"))
        assertTrue(json.has("build_info"))
        assertEquals(1, json.getJSONArray("recent_logcat").length())
        assertEquals("CrashTag", json.getJSONArray("recent_logcat").getJSONObject(0).getString("tag"))
        assertEquals(1, json.getJSONArray("failed_requests").length())
        assertEquals(503, json.getJSONArray("failed_requests").getJSONObject(0).getInt("status"))
    }

    @Test
    fun testReadTraceBoundsHugeSystemTrace() {
        val huge = "x".repeat(BridgeCrashHandler.MAX_TRACE_CHARS + 10)
        val text = BridgeCrashHandler.readTrace(huge.byteInputStream())
        assertTrue(text.endsWith("[trace truncated]"))
        assertTrue(text.length <= BridgeCrashHandler.MAX_TRACE_CHARS + 32)
    }

    @Test
    fun testReadTraceStopsAtBoundOnEndlessStream() {
        val consumed = java.util.concurrent.atomic.AtomicLong(0)
        val endless = object : java.io.InputStream() {
            override fun read(): Int {
                consumed.incrementAndGet()
                return 'x'.code
            }
        }

        val text = BridgeCrashHandler.readTrace(endless)
        assertTrue(text.endsWith("[trace truncated]"))
        assertTrue(
            "must not drain an endless stream (consumed=${consumed.get()})",
            consumed.get() <= BridgeCrashHandler.MAX_TRACE_CHARS + 16 * 1024
        )
    }

    @Test
    fun testExitInfoMergePolicy() {
        // Same event: in-process bundle is older than the OS exit record.
        assertTrue(BridgeCrashHandler.shouldMergeExitInfo("anr", 1_000, 2_000))
        assertTrue(
            BridgeCrashHandler.shouldMergeExitInfo(
                "exception",
                1_000,
                1_000 + BridgeCrashHandler.SAME_EVENT_WINDOW_MS
            )
        )
        // A stale bundle is replaced, a previous exit_info is replaced.
        assertFalse(
            BridgeCrashHandler.shouldMergeExitInfo(
                "anr",
                1_000,
                1_000 + BridgeCrashHandler.SAME_EVENT_WINDOW_MS + 1
            )
        )
        assertFalse(BridgeCrashHandler.shouldMergeExitInfo("exit_info", 1_000, 2_000))
        assertFalse(BridgeCrashHandler.shouldMergeExitInfo(null, 0, 2_000))
    }

    @Test
    fun testExitReasonMapping() {
        assertEquals("anr", BridgeCrashHandler.exitKindForReason(ApplicationExitInfo.REASON_ANR))
        assertEquals("crash", BridgeCrashHandler.exitKindForReason(ApplicationExitInfo.REASON_CRASH))
        assertEquals(
            "crash",
            BridgeCrashHandler.exitKindForReason(ApplicationExitInfo.REASON_CRASH_NATIVE)
        )
        assertNull(BridgeCrashHandler.exitKindForReason(ApplicationExitInfo.REASON_USER_REQUESTED))
        assertNull(BridgeCrashHandler.exitKindForReason(ApplicationExitInfo.REASON_EXIT_SELF))
    }
}

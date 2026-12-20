package com.texure.bridge

import android.app.Activity
import android.os.SystemClock
import android.view.MotionEvent
import android.widget.Button
import android.widget.LinearLayout
import com.texure.bridge.injection.InjectionAdapter
import com.texure.bridge.injection.InjectionResult
import com.texure.bridge.model.BridgeError
import com.texure.bridge.model.BridgeState
import com.texure.bridge.server.BridgeServer
import com.texure.bridge.storage.BridgeTokenManager
import com.texure.bridge.tree.BridgeTreeExtractor
import com.texure.bridge.worker.BridgeWorker
import fi.iki.elonen.NanoHTTPD
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.net.HttpURLConnection
import java.net.URL

/**
 * Map 43 (#232/#234) write-first tests: HUMAN_STEERING latch, epoch CAS
 * non-clobber, poll clear rules and single-flight owner isolation.
 *
 * Contract: docs/behavior-spec.md §1.4/§3, docs/guardrails.md G7/G8/G9,
 * DECISIONS.md 2026-12-18 (Wayfinder Map 43).
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class HumanWinsOwnershipTest {

    private lateinit var activity: Activity
    private lateinit var server: BridgeServer
    private val testPort = 8790
    private val testToken = "test-token-map43"

    @Before
    fun setUp() {
        activity = Robolectric.buildActivity(Activity::class.java).setup().get()
        val layout = LinearLayout(activity)
        layout.addView(Button(activity).apply {
            id = 201
            text = "Click Me"
        })
        activity.setContentView(layout)
        layout.measure(
            android.view.View.MeasureSpec.makeMeasureSpec(1080, android.view.View.MeasureSpec.EXACTLY),
            android.view.View.MeasureSpec.makeMeasureSpec(1920, android.view.View.MeasureSpec.EXACTLY)
        )
        layout.layout(0, 0, 1080, 1920)

        val tokenManager = BridgeTokenManager(activity)
        tokenManager.saveToken(testToken)
        server = BridgeServer(
            context = activity,
            port = testPort,
            tokenManager = tokenManager,
            activityProvider = { activity }
        )
        server.start(NanoHTTPD.SOCKET_READ_TIMEOUT, false)
    }

    @After
    fun tearDown() {
        if (::server.isInitialized) {
            server.stop()
        }
    }

    // --- (a) real touch during an active session latches HUMAN_STEERING ---

    @Test
    fun realTouchDuringActiveSessionFlipsToHumanSteeringAndBumpsRev() {
        val (code, body) = sendRequest("GET", "/ui-tree")
        assertEquals(200, code)
        val revBefore = JSONObject(body).getLong("rev")

        dispatchTouch(deviceId = 0)

        assertEquals(BridgeState.HUMAN_STEERING, server.state)
        val (_, afterBody) = sendRequest(
            "GET", "/ui-tree", headers = mapOf("X-Texure-Observer" to "inspect")
        )
        assertTrue("human touch must bump rev", JSONObject(afterBody).getLong("rev") > revBefore)
    }

    @Test
    fun syntheticInjectionTouchDoesNotFlipToHumanSteering() {
        val (code, _) = sendRequest("GET", "/ui-tree")
        assertEquals(200, code)

        dispatchTouch(deviceId = SYNTHETIC_DEVICE_ID)

        assertEquals(BridgeState.IDLE, server.state)
    }

    // --- (b) a completed mutation must not clobber HUMAN_STEERING ---

    @Test
    fun completedMutationCannotOverwriteHumanSteering() {
        val extractor = BridgeTreeExtractor()
        lateinit var serverWithRace: BridgeServer
        serverWithRace = BridgeServer(
            context = activity,
            port = testPort + 1,
            tokenManager = BridgeTokenManager(activity).apply { saveToken(testToken) },
            activityProvider = { activity },
            treeExtractor = extractor,
            worker = BridgeWorker({ activity }, extractor, object : InjectionAdapter {
                override fun tap(x: Float, y: Float): InjectionResult {
                    // A human touch lands while the agent mutation is in flight.
                    serverWithRace.setHumanSteering()
                    return InjectionResult.Success
                }
                override fun swipe(startX: Float, startY: Float, endX: Float, endY: Float, durationMs: Long) =
                    InjectionResult.Success
                override fun text(view: android.view.View, text: String) = InjectionResult.Success
                override fun key(key: com.texure.bridge.model.Key) = InjectionResult.Success
            })
        )
        serverWithRace.start(NanoHTTPD.SOCKET_READ_TIMEOUT, false)
        try {
            val (treeCode, treeBody) = sendRequest("GET", "/ui-tree", port = testPort + 1)
            assertEquals(200, treeCode)
            val rev = JSONObject(treeBody).getLong("rev")
            val payload = JSONObject().apply {
                put("node", 0)
                put("rev", rev)
            }.toString()

            val (tapCode, _) = sendRequest("POST", "/tap", body = payload, port = testPort + 1)

            assertEquals(200, tapCode)
            assertEquals(
                "in-flight completion must not overwrite HUMAN_STEERING",
                BridgeState.HUMAN_STEERING,
                serverWithRace.state
            )
        } finally {
            serverWithRace.stop()
        }
    }

    // --- (c) background reads preserve the latch, explicit agent tree clears it ---

    @Test
    fun inspectorPollDoesNotClearHumanSteering() {
        server.setHumanSteering()
        val (code, _) = sendRequest("GET", "/ui-tree", headers = mapOf("X-Texure-Observer" to "inspect"))
        assertEquals(200, code)
        assertEquals(BridgeState.HUMAN_STEERING, server.state)
    }

    @Test
    fun waitForPollDoesNotClearHumanSteering() {
        server.setHumanSteering()
        val (code, _) = sendRequest("GET", "/ui-tree", headers = mapOf("X-Texure-Observer" to "wait_for"))
        assertEquals(200, code)
        assertEquals(BridgeState.HUMAN_STEERING, server.state)
    }

    @Test
    fun probeDoesNotClearHumanSteering() {
        server.setHumanSteering()
        val (code, _) = sendRequest("GET", "/ui-tree", headers = mapOf("X-Texure-Probe" to "1"))
        assertEquals(200, code)
        assertEquals(BridgeState.HUMAN_STEERING, server.state)
    }

    @Test
    fun explicitAgentTreeClearsHumanSteering() {
        server.setHumanSteering()
        val (code, _) = sendRequest("GET", "/ui-tree")
        assertEquals(200, code)
        assertEquals(BridgeState.IDLE, server.state)
    }

    @Test
    fun mutationWhileSteeringIsRefusedAndKeepsLatch() {
        server.setHumanSteering()
        val payload = JSONObject().apply {
            put("node", 0)
            put("rev", 1)
        }.toString()
        val (code, body) = sendRequest("POST", "/tap", body = payload)
        assertEquals(409, code)
        assertEquals(
            BridgeError.HUMAN_STEERING.name,
            JSONObject(body).getJSONObject("error").getString("code")
        )
        assertEquals(BridgeState.HUMAN_STEERING, server.state)
    }

    // --- (d) distinct local clients must not share one owner ---

    @Test
    fun sequentialHeaderlessConnectionsDoNotBusyThemselves() {
        // A headerless client is identified per connection, but its ownership is
        // released when the request ends: a one-shot HTTP client (curl) must not
        // 409 against itself on the next call.
        val (firstCode, _) = sendRequest("GET", "/ui-tree", closeConnection = true, clientId = null)
        assertEquals(200, firstCode)

        val (secondCode, _) = sendRequest("GET", "/ui-tree", closeConnection = true, clientId = null)
        assertEquals(200, secondCode)
    }

    @Test
    fun recordingStartedBeforeObserverDoesNotOrphanTheRecordingCallback() {
        sendRequest("GET", "/ui-tree")
        val (recCode, _) = sendRequest("POST", "/recording/start")
        assertEquals(200, recCode)
        // An agent request while recording must not wrap on top of the proxy.
        sendRequest("GET", "/ui-tree")

        val observer = mapOf("X-Texure-Observer" to "inspect")
        val (_, beforeBody) = sendRequest("GET", "/ui-tree", headers = observer)
        val revBefore = JSONObject(beforeBody).getLong("rev")

        // Steering still works through the recording observer's hook.
        dispatchTouch(deviceId = 0)
        val (_, afterBody) = sendRequest("GET", "/ui-tree", headers = observer)
        assertEquals(revBefore + 1, JSONObject(afterBody).getLong("rev"))

        sendRequest("POST", "/recording/stop")
        val top = activity.window.callback
        assertTrue(
            "touch observer expected on top, was ${top.javaClass.name}",
            top.javaClass.name.contains("SessionTouchCallback")
        )
        val wrapped = top.javaClass.getDeclaredMethod("getWrapped")
            .apply { isAccessible = true }
            .invoke(top) as android.view.Window.Callback
        assertFalse(
            "recording proxy orphaned under the touch observer: ${wrapped.javaClass.name}",
            wrapped.javaClass.name.contains("Recording")
        )
    }

    @Test
    fun concurrentHeaderlessClientIsRefusedWhileOwnerInFlight() {
        val extractor = BridgeTreeExtractor()
        val entered = java.util.concurrent.CountDownLatch(1)
        val release = java.util.concurrent.CountDownLatch(1)
        lateinit var guarded: BridgeServer
        guarded = BridgeServer(
            context = activity,
            port = testPort + 2,
            tokenManager = BridgeTokenManager(activity).apply { saveToken(testToken) },
            activityProvider = { activity },
            treeExtractor = extractor,
            worker = BridgeWorker({ activity }, extractor, object : InjectionAdapter {
                override fun tap(x: Float, y: Float): InjectionResult {
                    entered.countDown()
                    release.await(5, java.util.concurrent.TimeUnit.SECONDS)
                    return InjectionResult.Success
                }
                override fun swipe(startX: Float, startY: Float, endX: Float, endY: Float, durationMs: Long) =
                    InjectionResult.Success
                override fun text(view: android.view.View, text: String) = InjectionResult.Success
                override fun key(key: com.texure.bridge.model.Key) = InjectionResult.Success
            })
        )
        guarded.start(NanoHTTPD.SOCKET_READ_TIMEOUT, false)
        val executor = java.util.concurrent.Executors.newSingleThreadExecutor()
        try {
            // Headerless, so its owner is released when the request ends.
            val (treeCode, treeBody) = sendRequest(
                "GET", "/ui-tree", clientId = null, port = testPort + 2
            )
            assertEquals(200, treeCode)
            val rev = JSONObject(treeBody).getLong("rev")
            val payload = JSONObject().apply {
                put("node", 0)
                put("rev", rev)
            }.toString()

            // A: headerless tap blocks inside injection, so it owns the lock.
            val tapFuture = executor.submit<Pair<Int, String>> {
                sendRequest(
                    "POST", "/tap", body = payload, clientId = null,
                    port = testPort + 2, idleLooper = false
                )
            }
            while (entered.count > 0L) {
                org.robolectric.shadows.ShadowLooper.idleMainLooper()
                Thread.sleep(5)
            }

            // B: a different headerless connection is a different owner, and A
            // is still in flight, so B is refused.
            val (busyCode, busyBody) = sendRequest(
                "GET", "/ui-tree", closeConnection = true, clientId = null, port = testPort + 2
            )
            assertEquals(409, busyCode)
            assertEquals(
                BridgeError.BUSY.name,
                JSONObject(busyBody).getJSONObject("error").getString("code")
            )

            release.countDown()
            val (tapCode, _) = tapFuture.get(10, java.util.concurrent.TimeUnit.SECONDS)
            assertEquals(200, tapCode)

            // A released the owner at request end: the next headerless call runs.
            val (afterCode, _) = sendRequest(
                "GET", "/ui-tree", closeConnection = true, clientId = null, port = testPort + 2
            )
            assertEquals(200, afterCode)
        } finally {
            release.countDown()
            executor.shutdownNow()
            guarded.stop()
        }
    }

    @Test
    fun touchWhileRecordingActiveBumpsRevExactlyOnce() {
        // The recording observer wraps our touch callback; a second touch
        // wrapper would latch steering twice and bump rev twice per gesture.
        sendRequest("GET", "/ui-tree")
        val (recCode, _) = sendRequest("POST", "/recording/start")
        assertEquals(200, recCode)
        // A request while the recording wrapper is on top must not nest a
        // second touch wrapper.
        sendRequest("GET", "/ui-tree")

        val observer = mapOf("X-Texure-Observer" to "inspect")
        val (_, beforeBody) = sendRequest("GET", "/ui-tree", headers = observer)
        val revBefore = JSONObject(beforeBody).getLong("rev")

        dispatchTouch(deviceId = 0)

        val (_, afterBody) = sendRequest("GET", "/ui-tree", headers = observer)
        assertEquals(
            "one physical gesture must bump rev once",
            revBefore + 1,
            JSONObject(afterBody).getLong("rev")
        )
    }

    @Test
    fun distinctClientIdsGetBusyAndOwnerIsNamed() {
        val (firstCode, _) = sendRequest(
            "GET", "/ui-tree", headers = mapOf("X-Texure-Client-Id" to "client-aaa")
        )
        assertEquals(200, firstCode)

        val (secondCode, secondBody) = sendRequest(
            "GET", "/ui-tree", headers = mapOf("X-Texure-Client-Id" to "client-bbb")
        )
        assertEquals(409, secondCode)
        assertTrue(JSONObject(secondBody).toString().contains("client-aaa"))
    }

    @Test
    fun sameClientIdIsNotBusy() {
        val headers = mapOf("X-Texure-Client-Id" to "client-same")
        val (firstCode, _) = sendRequest("GET", "/ui-tree", headers = headers)
        val (secondCode, _) = sendRequest("GET", "/ui-tree", headers = headers)
        assertEquals(200, firstCode)
        assertEquals(200, secondCode)
    }

    @Test
    fun sameHeaderlessConnectionKeepsOneOwnerAcrossSequentialRequests() {
        // One TCP connection, two sequential requests: the same headerless
        // client must not 409 against itself (identity keys on the connection
        // stream, not on per-request objects).
        java.net.Socket("127.0.0.1", testPort).use { socket ->
            socket.soTimeout = 5000
            val out = socket.getOutputStream()
            val reader = socket.getInputStream().bufferedReader()
            repeat(2) { i ->
                out.write(
                    ("GET /ui-tree HTTP/1.1\r\nHost: 127.0.0.1:$testPort\r\n" +
                        "Authorization: Bearer $testToken\r\n\r\n").toByteArray()
                )
                out.flush()
                val (code, _) = readHttpResponse(reader)
                assertEquals("request ${i + 1} on the same connection", 200, code)
            }
        }
    }

    private fun readHttpResponse(reader: java.io.BufferedReader): Pair<Int, String> {
        val statusLine = reader.readLine() ?: error("connection closed before status line")
        val code = statusLine.split(" ")[1].toInt()
        var length = 0
        while (true) {
            val line = reader.readLine() ?: error("connection closed in headers")
            if (line.isEmpty()) break
            if (line.lowercase().startsWith("content-length:")) {
                length = line.substringAfter(":").trim().toInt()
            }
        }
        val buf = CharArray(length)
        var read = 0
        while (read < length) {
            val n = reader.read(buf, read, length - read)
            if (n < 0) break
            read += n
        }
        return code to String(buf, 0, read)
    }

    // --- helpers ---

    private fun dispatchTouch(deviceId: Int) {
        val decor = activity.window.decorView
        val now = SystemClock.uptimeMillis()
        decor.dispatchTouchEvent(touchEvent(now, now, MotionEvent.ACTION_DOWN, deviceId))
        decor.dispatchTouchEvent(touchEvent(now, now + 40, MotionEvent.ACTION_UP, deviceId))
        org.robolectric.shadows.ShadowLooper.idleMainLooper()
    }

    private fun touchEvent(downTime: Long, eventTime: Long, action: Int, deviceId: Int): MotionEvent {
        return MotionEvent.obtain(
            downTime,
            eventTime,
            action,
            540f,
            200f,
            1.0f,
            1.0f,
            0,
            0f,
            0f,
            deviceId,
            0
        ).apply {
            try {
                source = android.view.InputDevice.SOURCE_TOUCHSCREEN
            } catch (_: Exception) {
            }
        }
    }

    private fun sendRequest(
        method: String,
        path: String,
        body: String? = null,
        headers: Map<String, String> = emptyMap(),
        closeConnection: Boolean = false,
        clientId: String? = "robolectric-test-client",
        port: Int = testPort,
        idleLooper: Boolean = true
    ): Pair<Int, String> {
        val executor = java.util.concurrent.Executors.newSingleThreadExecutor()
        val future = executor.submit<Pair<Int, String>> {
            val url = URL("http://127.0.0.1:$port$path")
            val conn = url.openConnection() as HttpURLConnection
            conn.requestMethod = method
            conn.setRequestProperty("Authorization", "Bearer $testToken")
            if (clientId != null && headers.keys.none { it.equals("X-Texure-Client-Id", true) }) {
                conn.setRequestProperty("X-Texure-Client-Id", clientId)
            }
            if (closeConnection) {
                conn.setRequestProperty("Connection", "close")
            }
            headers.forEach { (k, v) -> conn.setRequestProperty(k, v) }
            if (body != null) {
                conn.doOutput = true
                conn.setRequestProperty("Content-Type", "application/json")
                conn.outputStream.use { it.write(body.toByteArray(Charsets.UTF_8)) }
            }
            val code = conn.responseCode
            val stream = if (code in 200..299) conn.inputStream else conn.errorStream
            val responseBody = stream?.bufferedReader()?.use { it.readText() } ?: ""
            Pair(code, responseBody)
        }
        while (!future.isDone) {
            if (idleLooper) {
                org.robolectric.shadows.ShadowLooper.idleMainLooper()
            }
            Thread.sleep(10)
        }
        val result = future.get()
        executor.shutdown()
        return result
    }

    private companion object {
        const val SYNTHETIC_DEVICE_ID = 0x7E01
    }
}

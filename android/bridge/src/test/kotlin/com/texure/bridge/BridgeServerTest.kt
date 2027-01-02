package com.texure.bridge

import android.app.Activity
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import com.texure.bridge.model.BridgeError
import com.texure.bridge.server.BridgeServer
import com.texure.bridge.service.BridgeService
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
class BridgeServerTest {

    private lateinit var activity: Activity
    private lateinit var testButton: Button
    private lateinit var testInput: EditText
    private lateinit var server: BridgeServer
    private val testPort = 8765
    private val testToken = "test-token-12345"

    @Before
    fun setUp() {
        activity = Robolectric.buildActivity(Activity::class.java).setup().get()
        val layout = LinearLayout(activity)

        testButton = Button(activity).apply {
            id = 101
            text = "Click Me"
            contentDescription = "Test button"
        }
        testInput = EditText(activity).apply {
            id = 102
            hint = "Type here"
        }

        layout.addView(testButton)
        layout.addView(testInput)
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

    private fun sendRequest(
        method: String,
        path: String,
        body: String? = null,
        token: String? = testToken,
        headers: Map<String, String> = emptyMap()
    ): Pair<Int, String> {
        val executor = java.util.concurrent.Executors.newSingleThreadExecutor()
        val future = executor.submit<Pair<Int, String>> {
            val url = URL("http://127.0.0.1:$testPort$path")
            val conn = url.openConnection() as HttpURLConnection
            conn.requestMethod = method
            if (token != null) {
                conn.setRequestProperty("Authorization", "Bearer $token")
            }
            for ((k, v) in headers) {
                conn.setRequestProperty(k, v)
            }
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
            org.robolectric.shadows.ShadowLooper.idleMainLooper()
            Thread.sleep(10)
        }
        val result = future.get()
        executor.shutdown()
        return result
    }

    @Test
    fun testAuthHeaderMissingFails() {
        val (code, body) = sendRequest("GET", "/ui-tree", token = null)
        assertEquals(401, code)
        val json = JSONObject(body)
        assertEquals(BridgeError.AUTH_FAILED.name, json.getJSONObject("error").getString("code"))
    }

    @Test
    fun testAuthHeaderMismatchFails() {
        val (code, body) = sendRequest("GET", "/ui-tree", token = "wrong-token")
        assertEquals(401, code)
        val json = JSONObject(body)
        assertEquals(BridgeError.AUTH_FAILED.name, json.getJSONObject("error").getString("code"))
    }

    @Test
    fun testGetHealthRequiresAuthAndReturnsOkAndRev() {
        val (unauthCode, unauthBody) = sendRequest("GET", "/health", token = null)
        assertEquals(401, unauthCode)
        assertEquals(
            BridgeError.AUTH_FAILED.name,
            JSONObject(unauthBody).getJSONObject("error").getString("code")
        )

        val (code, body) = sendRequest("GET", "/health")
        assertEquals(200, code)
        val json = JSONObject(body)
        assertTrue(json.getBoolean("ok"))
        assertTrue(json.has("rev"))
    }

    @Test
    fun testGetHealthSucceedsWhileAnotherClientHoldsLock() {
        val (lockCode, _) = sendRequest(
            "GET",
            "/ui-tree",
            headers = mapOf("X-Texure-Client-Id" to "owner-a")
        )
        assertEquals(200, lockCode)

        val (healthCode, healthBody) = sendRequest(
            "GET",
            "/health",
            headers = mapOf("X-Texure-Client-Id" to "probe-b")
        )
        assertEquals(200, healthCode)
        assertTrue(JSONObject(healthBody).getBoolean("ok"))

        val (busyCode, _) = sendRequest(
            "GET",
            "/ui-tree",
            headers = mapOf("X-Texure-Client-Id" to "contender-c")
        )
        assertEquals(409, busyCode)
    }

    @Test
    fun testGetUiTreeReturnsNodesAndRev() {
        val (code, body) = sendRequest("GET", "/ui-tree")
        assertEquals(200, code)
        val json = JSONObject(body)
        assertTrue(json.has("rev"))
        assertTrue(json.has("window"))
        val nodes = json.getJSONArray("nodes")
        assertTrue("Expected non-empty nodes", nodes.length() > 0)
    }

    @Test
    fun testTapWithValidRevAndClickableNodeSucceeds() {
        val (treeCode, treeBody) = sendRequest("GET", "/ui-tree")
        assertEquals(200, treeCode)
        val treeJson = JSONObject(treeBody)
        val currentRev = treeJson.getLong("rev")

        val tapPayload = JSONObject().apply {
            put("node", 0)
            put("rev", currentRev)
        }.toString()

        val (tapCode, tapBody) = sendRequest("POST", "/tap", body = tapPayload)
        assertEquals(200, tapCode)
        val tapJson = JSONObject(tapBody)
        assertTrue(tapJson.optBoolean("ok"))
    }

    @Test
    fun testTapWithStaleRevReturnsNodeOutdated() {
        val staleRev = 999999L
        val tapPayload = JSONObject().apply {
            put("node", 0)
            put("rev", staleRev)
        }.toString()

        val (tapCode, tapBody) = sendRequest("POST", "/tap", body = tapPayload)
        assertEquals(400, tapCode)
        val errorJson = JSONObject(tapBody)
        assertEquals(BridgeError.NODE_OUTDATED.name, errorJson.getJSONObject("error").getString("code"))
    }

    @Test
    fun testTypeIntoEditableSucceeds() {
        val (_, treeBody) = sendRequest("GET", "/ui-tree")
        val currentRev = JSONObject(treeBody).getLong("rev")

        val typePayload = JSONObject().apply {
            put("node", 1)
            put("text", "hello world")
            put("rev", currentRev)
        }.toString()

        val (typeCode, typeBody) = sendRequest("POST", "/type", body = typePayload)
        assertEquals("Failed with body: $typeBody", 200, typeCode)
        assertTrue(JSONObject(typeBody).optBoolean("ok"))
    }

    @Test
    fun testKeypressEnterSucceeds() {
        val keyPayload = JSONObject().apply {
            put("key", "ENTER")
        }.toString()

        val (keyCode, keyBody) = sendRequest("POST", "/keypress", body = keyPayload)
        assertEquals(200, keyCode)
        assertTrue(JSONObject(keyBody).optBoolean("ok"))
    }

    @Test
    fun testBackSucceeds() {
        val (backCode, backBody) = sendRequest("POST", "/back")
        assertEquals(200, backCode)
        assertTrue(JSONObject(backBody).optBoolean("ok"))
    }

    private fun sendRequestBytes(method: String, path: String): Pair<Int, ByteArray> {
        val executor = java.util.concurrent.Executors.newSingleThreadExecutor()
        val future = executor.submit<Pair<Int, ByteArray>> {
            val url = URL("http://127.0.0.1:$testPort$path")
            val conn = url.openConnection() as HttpURLConnection
            conn.requestMethod = method
            conn.setRequestProperty("Authorization", "Bearer $testToken")
            val code = conn.responseCode
            val stream = if (code in 200..299) conn.inputStream else conn.errorStream
            val bytes = stream?.readBytes() ?: ByteArray(0)
            Pair(code, bytes)
        }
        while (!future.isDone) {
            org.robolectric.shadows.ShadowLooper.idleMainLooper()
            Thread.sleep(10)
        }
        val result = future.get()
        executor.shutdown()
        return result
    }

    private fun assertPngHeader(bytes: ByteArray) {
        assertTrue("PNG too short: ${bytes.size}", bytes.size > 24)
        assertEquals(0x89.toByte(), bytes[0])
        assertEquals(0x50.toByte(), bytes[1]) // P
        assertEquals(0x4E.toByte(), bytes[2]) // N
        assertEquals(0x47.toByte(), bytes[3]) // G
    }

    private fun pngWidth(bytes: ByteArray): Int =
        ((bytes[16].toInt() and 0xFF) shl 24) or ((bytes[17].toInt() and 0xFF) shl 16) or
            ((bytes[18].toInt() and 0xFF) shl 8) or (bytes[19].toInt() and 0xFF)

    private fun pngHeight(bytes: ByteArray): Int =
        ((bytes[20].toInt() and 0xFF) shl 24) or ((bytes[21].toInt() and 0xFF) shl 16) or
            ((bytes[22].toInt() and 0xFF) shl 8) or (bytes[23].toInt() and 0xFF)

    @Test
    fun testScreenshotWithRegionAndScaleReturnsCroppedPng() {
        val (code, bytes) = sendRequestBytes("GET", "/screenshot?region=0,0,100,100&scale=1.0")
        assertEquals(200, code)
        assertPngHeader(bytes)
        assertEquals(100, pngWidth(bytes))
        assertEquals(100, pngHeight(bytes))
    }

    @Test
    fun testScreenshotScaledPngIsSmallerThanFullSize() {
        val (fullCode, full) = sendRequestBytes("GET", "/screenshot?scale=1.0")
        val (smallCode, small) = sendRequestBytes("GET", "/screenshot?region=0,0,200,200&scale=0.25")
        assertEquals(200, fullCode)
        assertEquals(200, smallCode)
        assertPngHeader(small)
        assertTrue("cropped+scaled must be smaller than full", small.size < full.size)
        assertEquals(50, pngWidth(small))
        assertEquals(50, pngHeight(small))
    }

    @Test
    fun testScreenshotWithMalformedRegionReturns400() {
        val (code, body) = sendRequest("GET", "/screenshot?region=foo")
        assertEquals(400, code)
        assertEquals("BAD_REQUEST", JSONObject(body).getJSONObject("error").getString("code"))
    }

    @Test
    fun testScreenshotWithZeroWidthRegionReturns400() {
        val (code, body) = sendRequest("GET", "/screenshot?region=0,0,0,100")
        assertEquals(400, code)
        assertEquals("BAD_REQUEST", JSONObject(body).getJSONObject("error").getString("code"))
    }

    @Test
    fun testScreenshotWithOutOfBoundsRegionClamps() {
        val (code, bytes) = sendRequestBytes("GET", "/screenshot?region=900,1800,500,500&scale=1.0")
        assertEquals(200, code)
        assertPngHeader(bytes)
        assertTrue(pngWidth(bytes) in 1..500)
        assertTrue(pngHeight(bytes) in 1..500)
    }

    @Test
    fun testNetworkMocksPostAndClear() {
        com.texure.bridge.network.TexureNetworkInterceptor.reset()

        val mockPayload = JSONObject().apply {
            put("method", "GET")
            put("url_pattern", "^https://api\\.example\\.com/items/.*$")
            put("response", JSONObject().apply {
                put("status", 200)
                put("headers", JSONObject().put("X-Custom", "val"))
                put("body", "{\"items\": []}")
            })
            put("times", 2)
            put("delay_ms", 10)
        }.toString()

        val (postCode, postBody) = sendRequest("POST", "/network/mocks", mockPayload)
        assertEquals(200, postCode)
        val postJson = JSONObject(postBody)
        assertTrue(postJson.optBoolean("ok"))
        assertEquals(1, com.texure.bridge.network.TexureNetworkInterceptor.getMocks().size)

        // DELETE /network/mocks
        val (delCode, delBody) = sendRequest("DELETE", "/network/mocks")
        assertEquals(200, delCode)
        assertTrue(JSONObject(delBody).optBoolean("ok"))
        assertEquals(0, com.texure.bridge.network.TexureNetworkInterceptor.getMocks().size)
    }

    @Test
    fun testNetworkMocksInvalidRegexReturns400() {
        val invalidRegexPayload = JSONObject().apply {
            put("url_pattern", "[a-z(unclosed")
            put("response", JSONObject().put("status", 200))
        }.toString()

        val (code, body) = sendRequest("POST", "/network/mocks", invalidRegexPayload)
        assertEquals(400, code)
        val json = JSONObject(body)
        assertEquals("BAD_REQUEST", json.getJSONObject("error").getString("code"))
        assertTrue(json.getJSONObject("error").getString("message").contains("regex", ignoreCase = true))
    }

    @Test
    fun testNetworkMocksMalformedPayloadReturns400() {
        val missingUrlPattern = JSONObject().apply {
            put("method", "POST")
        }.toString()

        val (code, body) = sendRequest("POST", "/network/mocks", missingUrlPattern)
        assertEquals(400, code)
        assertEquals("BAD_REQUEST", JSONObject(body).getJSONObject("error").getString("code"))
    }

    @Test
    fun testNetworkHistoryGetWithFilter() {
        com.texure.bridge.network.TexureNetworkInterceptor.reset()
        val interceptor = com.texure.bridge.network.TexureNetworkInterceptor

        // Mock 2 captured requests directly via reflection/interceptor for test
        interceptor.intercept(
            object : okhttp3.Interceptor.Chain {
                override fun request(): okhttp3.Request = okhttp3.Request.Builder().url("https://api.example.com/users").build()
                override fun proceed(request: okhttp3.Request): okhttp3.Response =
                    okhttp3.Response.Builder()
                        .request(request)
                        .protocol(okhttp3.Protocol.HTTP_1_1)
                        .code(200)
                        .message("OK")
                        .body(okhttp3.ResponseBody.Companion.create(null, "ok"))
                        .build()
                override fun connection(): okhttp3.Connection? = null
                override fun call(): okhttp3.Call = throw UnsupportedOperationException()
                override fun connectTimeoutMillis(): Int = 1000
                override fun withConnectTimeout(timeout: Int, unit: java.util.concurrent.TimeUnit): okhttp3.Interceptor.Chain = this
                override fun readTimeoutMillis(): Int = 1000
                override fun withReadTimeout(timeout: Int, unit: java.util.concurrent.TimeUnit): okhttp3.Interceptor.Chain = this
                override fun writeTimeoutMillis(): Int = 1000
                override fun withWriteTimeout(timeout: Int, unit: java.util.concurrent.TimeUnit): okhttp3.Interceptor.Chain = this
            }
        )
        interceptor.intercept(
            object : okhttp3.Interceptor.Chain {
                override fun request(): okhttp3.Request = okhttp3.Request.Builder().url("https://api.example.com/orders").build()
                override fun proceed(request: okhttp3.Request): okhttp3.Response =
                    okhttp3.Response.Builder()
                        .request(request)
                        .protocol(okhttp3.Protocol.HTTP_1_1)
                        .code(201)
                        .message("Created")
                        .body(okhttp3.ResponseBody.Companion.create(null, "ok"))
                        .build()
                override fun connection(): okhttp3.Connection? = null
                override fun call(): okhttp3.Call = throw UnsupportedOperationException()
                override fun connectTimeoutMillis(): Int = 1000
                override fun withConnectTimeout(timeout: Int, unit: java.util.concurrent.TimeUnit): okhttp3.Interceptor.Chain = this
                override fun readTimeoutMillis(): Int = 1000
                override fun withReadTimeout(timeout: Int, unit: java.util.concurrent.TimeUnit): okhttp3.Interceptor.Chain = this
                override fun writeTimeoutMillis(): Int = 1000
                override fun withWriteTimeout(timeout: Int, unit: java.util.concurrent.TimeUnit): okhttp3.Interceptor.Chain = this
            }
        )

        // GET all history
        val (codeAll, bodyAll) = sendRequest("GET", "/network/history")
        assertEquals(200, codeAll)
        val jsonAll = JSONObject(bodyAll)
        assertEquals(2, jsonAll.getJSONArray("history").length())

        // GET filtered history
        val (codeFiltered, bodyFiltered) = sendRequest("GET", "/network/history?url_contains=orders")
        assertEquals(200, codeFiltered)
        val jsonFiltered = JSONObject(bodyFiltered)
        assertEquals(1, jsonFiltered.getJSONArray("history").length())
        assertEquals("https://api.example.com/orders", jsonFiltered.getJSONArray("history").getJSONObject(0).getString("url"))
    }

    @Test
    fun testNetworkModeToggle() {
        com.texure.bridge.network.TexureNetworkInterceptor.reset()

        val disablePayload = JSONObject().put("enabled", false).toString()
        val (code1, body1) = sendRequest("POST", "/network/mode", disablePayload)
        assertEquals(200, code1)
        assertFalse(JSONObject(body1).getBoolean("enabled"))
        assertFalse(com.texure.bridge.network.TexureNetworkInterceptor.isMockingEnabled())

        val enablePayload = JSONObject().put("enabled", true).toString()
        val (code2, body2) = sendRequest("POST", "/network/mode", enablePayload)
        assertEquals(200, code2)
        assertTrue(JSONObject(body2).getBoolean("enabled"))
        assertTrue(com.texure.bridge.network.TexureNetworkInterceptor.isMockingEnabled())
    }

    @Test
    fun testNetworkEndpointsRequireAuth() {
        val (code, _) = sendRequest("GET", "/network/history", token = null)
        assertEquals(401, code)

        val (codeBadToken, _) = sendRequest("GET", "/network/history", token = "invalid-token")
        assertEquals(401, codeBadToken)
    }

    @Test
    fun testDeleteNetworkHistory() {
        com.texure.bridge.network.TexureNetworkInterceptor.reset()
        val mockRule = JSONObject()
            .put("method", "GET")
            .put("url_pattern", ".*")
            .put("response", JSONObject().put("status", 200).put("body", "ok"))
            .toString()
        sendRequest("POST", "/network/mocks", mockRule)

        // Execute via /network/execute
        val execPayload = JSONObject()
            .put("url", "https://api.example.com/test")
            .put("method", "GET")
            .toString()
        val (execCode, execBody) = sendRequest("POST", "/network/execute", execPayload)
        assertEquals(200, execCode)
        val execJson = JSONObject(execBody)
        assertEquals(200, execJson.getInt("status"))
        assertEquals("ok", execJson.getString("body"))
        assertFalse(execJson.getBoolean("passthrough"))

        // History now has 1 entry
        val (_, histBodyBefore) = sendRequest("GET", "/network/history")
        assertEquals(1, JSONObject(histBodyBefore).getJSONArray("history").length())

        // DELETE /network/history
        val (delCode, delBody) = sendRequest("DELETE", "/network/history")
        assertEquals(200, delCode)
        assertTrue(JSONObject(delBody).getBoolean("cleared"))

        // History now empty
        val (_, histBodyAfter) = sendRequest("GET", "/network/history")
        assertEquals(0, JSONObject(histBodyAfter).getJSONArray("history").length())
    }

    private fun sendRawWsUpgrade(
        method: String,
        path: String,
        token: String? = testToken
    ): Pair<String, String> {
        val executor = java.util.concurrent.Executors.newSingleThreadExecutor()
        try {
            val future = executor.submit<Pair<String, String>> {
                java.net.Socket("127.0.0.1", testPort).use { socket ->
                    val req = buildString {
                        append("$method $path HTTP/1.1\r\n")
                        append("Host: 127.0.0.1:$testPort\r\n")
                        append("Connection: Upgrade\r\n")
                        append("Upgrade: websocket\r\n")
                        append("Sec-WebSocket-Version: 13\r\n")
                        append("Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n")
                        if (token != null) {
                            append("Authorization: Bearer $token\r\n")
                        }
                        append("\r\n")
                    }
                    socket.getOutputStream().write(req.toByteArray(Charsets.UTF_8))
                    socket.getOutputStream().flush()
                    socket.soTimeout = 2000
                    val raw = socket.getInputStream().bufferedReader().readText()
                    val splitIdx = raw.indexOf("\r\n\r\n")
                    if (splitIdx >= 0) {
                        val headerPart = raw.substring(0, splitIdx)
                        val bodyPart = raw.substring(splitIdx + 4)
                        val statusLine = headerPart.lineSequence().firstOrNull() ?: ""
                        Pair(statusLine, bodyPart)
                    } else {
                        Pair(raw.lineSequence().firstOrNull() ?: "", "")
                    }
                }
            }
            while (!future.isDone) {
                org.robolectric.shadows.ShadowLooper.idleMainLooper()
                Thread.sleep(10)
            }
            return future.get()
        } finally {
            executor.shutdown()
        }
    }

    @Test
    fun testWebSocketUpgradeRejectsNonWsPathAndRequiresAuth() {
        val (unauthWsStatus, unauthWsBody) = sendRawWsUpgrade("GET", "/ws", token = null)
        assertTrue("Expected 401 on unauthenticated /ws upgrade, got: $unauthWsStatus", unauthWsStatus.contains("401"))
        assertEquals(BridgeError.AUTH_FAILED.name, JSONObject(unauthWsBody).getJSONObject("error").getString("code"))

        val (unauthBadPathStatus, unauthBadPathBody) = sendRawWsUpgrade("GET", "/not-ws", token = "wrong")
        assertTrue("Expected 401 before 404 on unauthenticated /not-ws upgrade, got: $unauthBadPathStatus", unauthBadPathStatus.contains("401"))
        assertEquals(BridgeError.AUTH_FAILED.name, JSONObject(unauthBadPathBody).getJSONObject("error").getString("code"))

        val (notWsStatus, notWsBody) = sendRawWsUpgrade("GET", "/not-ws")
        assertTrue("Expected 404 on /not-ws upgrade, got: $notWsStatus", notWsStatus.contains("404"))
        assertEquals("NOT_FOUND", JSONObject(notWsBody).getJSONObject("error").getString("code"))

        val (postWsStatus, postWsBody) = sendRawWsUpgrade("POST", "/ws")
        assertTrue("Expected 404 on POST /ws upgrade, got: $postWsStatus", postWsStatus.contains("404"))
        assertEquals("NOT_FOUND", JSONObject(postWsBody).getJSONObject("error").getString("code"))
    }

    @Test
    fun testNormalizedRecordingAndLogsMethodMismatchesReturn404() {
        val (recCode, recBody) = sendRequest("GET", "/recording")
        assertEquals(404, recCode)
        assertEquals("NOT_FOUND", JSONObject(recBody).getJSONObject("error").getString("code"))

        val (logsCode, logsBody) = sendRequest("POST", "/logs", "{}")
        assertEquals(404, logsCode)
        assertEquals("NOT_FOUND", JSONObject(logsBody).getJSONObject("error").getString("code"))
    }
}

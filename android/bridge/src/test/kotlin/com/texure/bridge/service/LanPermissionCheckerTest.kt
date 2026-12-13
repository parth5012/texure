package com.texure.bridge.service

import android.app.Activity
import android.app.Application
import android.os.Looper
import android.os.SystemClock
import android.view.MotionEvent
import android.view.View
import android.widget.Button
import android.widget.TextView
import com.texure.bridge.model.BridgeError
import com.texure.bridge.overlay.BridgeOverlay
import com.texure.bridge.server.BridgeServer
import com.texure.bridge.storage.BridgeTokenManager
import fi.iki.elonen.NanoHTTPD
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows
import org.robolectric.annotation.Config
import java.net.HttpURLConnection
import java.net.URL

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class LanPermissionCheckerTest {

    private lateinit var app: Application
    private var server: BridgeServer? = null
    private var bridgeService: BridgeService? = null

    @Before
    fun setUp() {
        app = RuntimeEnvironment.getApplication()
    }

    @After
    fun tearDown() {
        server?.stop()
        server = null
        bridgeService?.stopBridge()
        bridgeService = null
        BridgeService.activeActivity = null
    }

    @Test
    fun requiredPermissionForSdk_gatesByApiLevel() {
        assertNull(LanPermissionChecker.requiredPermissionForSdk(32))
        assertEquals(
            LanPermissionChecker.PERMISSION_NEARBY_WIFI_DEVICES,
            LanPermissionChecker.requiredPermissionForSdk(33)
        )
        assertEquals(
            LanPermissionChecker.PERMISSION_NEARBY_WIFI_DEVICES,
            LanPermissionChecker.requiredPermissionForSdk(36)
        )
        assertEquals(
            LanPermissionChecker.PERMISSION_ACCESS_LOCAL_NETWORK,
            LanPermissionChecker.requiredPermissionForSdk(37)
        )
    }

    @Test
    fun check_returnsSdkDifferentiatedStatusWhenDeniedAndGrantedWhenPermitted() {
        val shadowApp = Shadows.shadowOf(app)
        shadowApp.denyPermissions(
            LanPermissionChecker.PERMISSION_NEARBY_WIFI_DEVICES,
            LanPermissionChecker.PERMISSION_ACCESS_LOCAL_NETWORK
        )

        val api36Denied = LanPermissionChecker.check(app, 36)
        assertEquals(
            LanPermissionChecker.LanPermissionStatus.MdnsDenied(
                LanPermissionChecker.PERMISSION_NEARBY_WIFI_DEVICES
            ),
            api36Denied
        )

        val api37Denied = LanPermissionChecker.check(app, 37)
        assertEquals(
            LanPermissionChecker.LanPermissionStatus.LanBlocked(
                LanPermissionChecker.PERMISSION_ACCESS_LOCAL_NETWORK
            ),
            api37Denied
        )

        shadowApp.grantPermissions(LanPermissionChecker.PERMISSION_ACCESS_LOCAL_NETWORK)
        assertEquals(
            LanPermissionChecker.LanPermissionStatus.Granted,
            LanPermissionChecker.check(app, 37)
        )
    }

    @Test
    fun bridgeServer_returns403LanPermissionDenied_andPreservesCompanionLoopbackAndClientIdLock() {
        val activity = Robolectric.buildActivity(Activity::class.java).setup().get()
        val tokenManager = BridgeTokenManager(activity)
        tokenManager.saveToken("test-token-lnp")

        val blockedServer = BridgeServer(
            context = activity,
            port = 18765,
            tokenManager = tokenManager,
            activityProvider = { activity },
            hostname = "127.0.0.1",
            lanPermissionCheck = {
                LanPermissionChecker.LanPermissionStatus.LanBlocked(
                    LanPermissionChecker.PERMISSION_ACCESS_LOCAL_NETWORK
                )
            }
        )
        server = blockedServer
        blockedServer.start(NanoHTTPD.SOCKET_READ_TIMEOUT, false)

        // Unauthenticated still gets 401 AUTH_FAILED even with companion-tunnel header.
        val unauthConn = (URL("http://127.0.0.1:18765/ui-tree").openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            setRequestProperty("X-Texure-Transport", "companion-tunnel")
        }
        assertEquals(401, unauthConn.responseCode)

        // Plain authenticated loopback (e.g. Companion device_state probe or direct client) gets 403 LAN_PERMISSION_DENIED.
        val conn = (URL("http://127.0.0.1:18765/ui-tree").openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            setRequestProperty("Authorization", "Bearer test-token-lnp")
            setRequestProperty("X-Texure-Client-Id", "mcp-client-1")
        }
        assertEquals(403, conn.responseCode)
        val body = conn.errorStream.bufferedReader().readText()
        val err = JSONObject(body).getJSONObject("error")
        assertEquals(BridgeError.LAN_PERMISSION_DENIED.name, err.getString("code"))
        assertTrue(err.getString("hint").contains("ACCESS_LOCAL_NETWORK"))

        // Authenticated Companion loopback call succeeds and keeps single-flight ownership by X-Texure-Client-Id.
        val companionConn = (URL("http://127.0.0.1:18765/ui-tree").openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            setRequestProperty("Authorization", "Bearer test-token-lnp")
            setRequestProperty("X-Texure-Transport", "companion-tunnel")
            setRequestProperty("X-Texure-Client-Id", "mcp-client-1")
        }
        assertEquals(200, companionConn.responseCode)

        // Second independent client id is still rejected with 409 BUSY.
        val contenderConn = (URL("http://127.0.0.1:18765/ui-tree").openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            setRequestProperty("Authorization", "Bearer test-token-lnp")
            setRequestProperty("X-Texure-Transport", "companion-tunnel")
            setRequestProperty("X-Texure-Client-Id", "mcp-client-2")
        }
        assertEquals(409, contenderConn.responseCode)
    }

    @Test
    fun bridgeService_restartForPermissionChange_keepsStoppedStoppedAndPreservesRecording() {
        val shadowApp = Shadows.shadowOf(app)
        shadowApp.denyPermissions(LanPermissionChecker.PERMISSION_NEARBY_WIFI_DEVICES)

        val controller = Robolectric.buildService(BridgeService::class.java).create().get()
        bridgeService = controller
        val activity = Robolectric.buildActivity(Activity::class.java).setup().get()

        controller.startBridgeServer(activity)
        assertTrue(controller.isRunning())
        val rcBefore = controller.getRecordingController()
        assertNotNull(rcBefore)
        rcBefore!!.start()
        assertTrue(rcBefore.isRecording())

        // Capture one real action before any restart so preservation checks
        // below prove that captured action (not just a live session) survives.
        val tapButton = Button(activity).apply { text = "RecordMarker" }
        activity.setContentView(tapButton)
        tapButton.measure(
            View.MeasureSpec.makeMeasureSpec(1080, View.MeasureSpec.EXACTLY),
            View.MeasureSpec.makeMeasureSpec(400, View.MeasureSpec.EXACTLY)
        )
        tapButton.layout(0, 0, 1080, 400)
        Shadows.shadowOf(Looper.getMainLooper()).idle()
        val decor = activity.window.decorView
        val tapDownAt = SystemClock.uptimeMillis()
        decor.dispatchTouchEvent(
            MotionEvent.obtain(tapDownAt, tapDownAt, MotionEvent.ACTION_DOWN, 540f, 200f, 0)
        )
        decor.dispatchTouchEvent(
            MotionEvent.obtain(tapDownAt, tapDownAt + 40, MotionEvent.ACTION_UP, 540f, 200f, 0)
        )
        Shadows.shadowOf(Looper.getMainLooper()).idle()
        assertEquals("Expected one captured tap before restart", 1, rcBefore.count())

        // Grant permission while running -> restarts server cleanly while preserving RecordingController.
        shadowApp.grantPermissions(LanPermissionChecker.PERMISSION_NEARBY_WIFI_DEVICES)
        controller.restartForPermissionChange(activity)
        assertTrue(controller.isRunning())
        val rcAfter = controller.getRecordingController()
        assertSame(rcBefore, rcAfter)
        assertTrue(rcAfter!!.isRecording())

        // Failed restart (port conflict during permission restart) also preserves active recording,
        // keeps getRecordingController() non-null while recording, and stopBridge() stops it cleanly.
        controller.stopBridge(preserveRecording = true)
        val occupied = java.net.ServerSocket(8765)
        try {
            controller.startBridgeServer(activity, preserveRecordingOnFailure = true)
            assertFalse(controller.isRunning())
            assertTrue(controller.isPortConflict())
            assertTrue("Expected active recording to survive failed restart", rcAfter.isRecording())
            assertSame(rcAfter, controller.getRecordingController())
            assertFalse(
                "Failed preserve-restart must not stopSelf() an active recording into destruction",
                Shadows.shadowOf(controller).isStoppedBySelf
            )
            // Manual retry (onStartCommand path, preserveRecordingOnFailure=false)
            // must also preserve the active recording on bind failure.
            controller.startBridgeServer(activity)
            assertFalse(controller.isRunning())
            assertTrue("Expected recording to survive failed manual retry", rcAfter.isRecording())
            assertFalse(Shadows.shadowOf(controller).isStoppedBySelf)
        } finally {
            occupied.close()
        }
        // Port now free: a later successful start reuses the same controller
        // and the preserved session remains exportable.
        controller.startBridgeServer(activity)
        assertTrue(controller.isRunning())
        assertSame(rcAfter, controller.getRecordingController())
        assertTrue(rcAfter.isRecording())
        val exported = rcAfter.export()
        assertEquals(1, exported.getInt("count"))
        val exportedActions = exported.getJSONArray("actions")
        assertEquals(1, exportedActions.length())
        assertEquals("tap", exportedActions.getJSONObject(0).getString("action"))
        controller.stopBridge(preserveRecording = true)
        // Re-arm preserve-on-destroy via one more failed restart so the
        // onDestroy assertions below still cover that path.
        val occupied2 = java.net.ServerSocket(8765)
        try {
            controller.startBridgeServer(activity, preserveRecordingOnFailure = true)
            assertFalse(controller.isRunning())
        } finally {
            occupied2.close()
        }
        // onDestroy must not clear the preserved recording either (flag
        // carried through destruction; stopSelf() is skipped while recording).
        controller.onDestroy()
        assertTrue("Expected recording to survive onDestroy after failed restart", rcAfter.isRecording())
        assertSame(rcAfter, controller.getRecordingController())
        controller.stopBridge()
        assertFalse("Expected stopBridge() to stop preserved recording even when server == null", rcAfter.isRecording())
        assertNull(controller.getRecordingController())

        // Explicit Stop Service -> permission refresh must NOT auto-start a stopped bridge.
        controller.stopBridge()
        assertFalse(controller.isRunning())
        shadowApp.denyPermissions(LanPermissionChecker.PERMISSION_NEARBY_WIFI_DEVICES)
        controller.restartForPermissionChange(activity)
        assertFalse(controller.isRunning())
    }

    @Test
    fun bridgeOverlay_surfacesWarningAndGrantButtonWhenPermissionDenied() {
        val shadowApp = Shadows.shadowOf(app)
        shadowApp.denyPermissions(LanPermissionChecker.PERMISSION_NEARBY_WIFI_DEVICES)

        val activity = Robolectric.buildActivity(Activity::class.java).setup().get()
        val overlay = BridgeOverlay.install(activity)
        overlay.updateDisplay()

        val root = activity.window.decorView.findViewWithTag<android.view.ViewGroup>("texure-bridge-overlay")
        assertNotNull(root)

        var foundGrantButton = false
        var foundWarningText = false
        fun walk(view: View) {
            if (view is Button && view.text.toString() == "Grant LAN Perm" && view.visibility == View.VISIBLE) {
                foundGrantButton = true
            }
            if (view is TextView && view.visibility == View.VISIBLE &&
                view.text.toString().contains("NEARBY_WIFI_DEVICES")
            ) {
                foundWarningText = true
            }
            if (view is android.view.ViewGroup) {
                for (i in 0 until view.childCount) {
                    walk(view.getChildAt(i))
                }
            }
        }
        walk(root)
        assertTrue("Expected visible Grant LAN Perm button", foundGrantButton)
        assertTrue("Expected visible NEARBY_WIFI_DEVICES warning text", foundWarningText)
        overlay.detach()
    }

    @Test
    fun bridgeServer_companionProbeDoesNotStealSingleFlightLock_whileBlockedStillReturns403() {
        val activity = Robolectric.buildActivity(Activity::class.java).setup().get()
        val tokenManager = BridgeTokenManager(activity)
        tokenManager.saveToken("test-token-probe")

        var blocked = false
        val probeServer = BridgeServer(
            context = activity,
            port = 18766,
            tokenManager = tokenManager,
            activityProvider = { activity },
            hostname = "127.0.0.1",
            lanPermissionCheck = {
                if (blocked) {
                    LanPermissionChecker.LanPermissionStatus.LanBlocked(
                        LanPermissionChecker.PERMISSION_ACCESS_LOCAL_NETWORK
                    )
                } else {
                    LanPermissionChecker.LanPermissionStatus.Granted
                }
            }
        )
        server = probeServer
        probeServer.start(NanoHTTPD.SOCKET_READ_TIMEOUT, false)

        // 1. Granted: probe on loopback returns 200 {"ok":true,"probe":true} without taking lock.
        val probe1 = (URL("http://127.0.0.1:18766/ui-tree").openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            setRequestProperty("Authorization", "Bearer test-token-probe")
            setRequestProperty("X-Texure-Probe", "1")
        }
        assertEquals(200, probe1.responseCode)
        val probeJson = JSONObject(probe1.inputStream.bufferedReader().readText())
        assertTrue(probeJson.optBoolean("ok", false))
        assertTrue(probeJson.optBoolean("probe", false))

        // 2. Real MCP client with X-Texure-Client-Id acquires lock cleanly (NOT 409 BUSY).
        val mcp1 = (URL("http://127.0.0.1:18766/ui-tree").openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            setRequestProperty("Authorization", "Bearer test-token-probe")
            setRequestProperty("X-Texure-Transport", "companion-tunnel")
            setRequestProperty("X-Texure-Client-Id", "mcp-client-1")
        }
        assertEquals(200, mcp1.responseCode)

        // 3. Second MCP client still receives 409 BUSY (BB-B8 single-flight preserved).
        val mcp2 = (URL("http://127.0.0.1:18766/ui-tree").openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            setRequestProperty("Authorization", "Bearer test-token-probe")
            setRequestProperty("X-Texure-Client-Id", "mcp-client-2")
        }
        assertEquals(409, mcp2.responseCode)

        // 4. Subsequent Companion poll probe succeeds without disturbing mcp-client-1 ownership.
        val probe2 = (URL("http://127.0.0.1:18766/ui-tree").openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            setRequestProperty("Authorization", "Bearer test-token-probe")
            setRequestProperty("X-Texure-Probe", "1")
        }
        assertEquals(200, probe2.responseCode)

        val mcp1Again = (URL("http://127.0.0.1:18766/ui-tree").openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            setRequestProperty("Authorization", "Bearer test-token-probe")
            setRequestProperty("X-Texure-Transport", "companion-tunnel")
            setRequestProperty("X-Texure-Client-Id", "mcp-client-1")
        }
        assertEquals(200, mcp1Again.responseCode)

        // 5. LanBlocked: probe (without companion-tunnel) still surfaces 403 LAN_PERMISSION_DENIED.
        blocked = true
        val blockedProbe = (URL("http://127.0.0.1:18766/ui-tree").openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            setRequestProperty("Authorization", "Bearer test-token-probe")
            setRequestProperty("X-Texure-Probe", "1")
        }
        assertEquals(403, blockedProbe.responseCode)
        val blockedErr = JSONObject(blockedProbe.errorStream.bufferedReader().readText()).getJSONObject("error")
        assertEquals(BridgeError.LAN_PERMISSION_DENIED.name, blockedErr.getString("code"))
    }

    @Test
    fun bridgeService_handlesSyncAsyncAndStaleMdnsFailuresAcrossGrantedAndDenied() {
        val shadowApp = Shadows.shadowOf(app)
        val notifMgr = Shadows.shadowOf(
            app.getSystemService(android.content.Context.NOTIFICATION_SERVICE) as android.app.NotificationManager
        )
        val activity = Robolectric.buildActivity(Activity::class.java).setup().get()

        fun notifText(): String {
            val n = notifMgr.getNotification(BridgeService.NOTIFICATION_ID)
            return n?.extras?.getCharSequence(android.app.Notification.EXTRA_TEXT)?.toString() ?: ""
        }

        // 1. MdnsDenied + synchronous failure inside register(): warning must NOT be clobbered by @IDLE.
        shadowApp.denyPermissions(LanPermissionChecker.PERMISSION_NEARBY_WIFI_DEVICES)
        val controller = Robolectric.buildService(BridgeService::class.java).create().get()
        bridgeService = controller
        controller.mdnsRegisterFn = { _, appId, port, onFailure ->
            onFailure?.invoke(-1)
            MdnsAdvertiser.Registration(
                MdnsAdvertiser.buildServiceInfo(appId, port),
                MdnsAdvertiser.buildRegistrationListener(onFailure)
            )
        }
        controller.startBridgeServer(activity)
        assertTrue(notifText().contains("mDNS disabled"))
        controller.stopBridge()

        // 2. Granted + async failure, and stale listener L1 firing after restart L2 must NOT clobber L2.
        shadowApp.grantPermissions(LanPermissionChecker.PERMISSION_NEARBY_WIFI_DEVICES)
        val capturedCallbacks = mutableListOf<(Int) -> Unit>()
        controller.mdnsRegisterFn = { _, appId, port, onFailure ->
            if (onFailure != null) capturedCallbacks.add(onFailure)
            MdnsAdvertiser.Registration(
                MdnsAdvertiser.buildServiceInfo(appId, port),
                MdnsAdvertiser.buildRegistrationListener(onFailure)
            )
        }
        controller.startBridgeServer(activity)
        assertTrue(notifText().contains("@IDLE"))
        assertEquals(1, capturedCallbacks.size)

        // Restart under MdnsDenied -> L2 is active; late L1 callback must be ignored!
        controller.stopBridge()
        shadowApp.denyPermissions(LanPermissionChecker.PERMISSION_NEARBY_WIFI_DEVICES)
        controller.startBridgeServer(activity)
        assertTrue(notifText().contains("@IDLE"))
        assertEquals(2, capturedCallbacks.size)
        capturedCallbacks[0].invoke(-4) // stale L1 failure
        assertTrue("Stale L1 failure must not overwrite active L2 notification", notifText().contains("@IDLE"))

        // Active L2 callback transitions notification to mDNS disabled warning.
        capturedCallbacks[1].invoke(-4)
        assertTrue(notifText().contains("mDNS disabled"))

        // Async failure in Granted also updates notification away from @IDLE.
        controller.stopBridge()
        shadowApp.grantPermissions(LanPermissionChecker.PERMISSION_NEARBY_WIFI_DEVICES)
        controller.startBridgeServer(activity)
        assertTrue(notifText().contains("@IDLE"))
        assertEquals(3, capturedCallbacks.size)
        capturedCallbacks[2].invoke(-2)
        assertTrue(notifText().contains("mDNS unavailable"))
    }
}

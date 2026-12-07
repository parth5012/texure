package com.texure.bridge.service

import android.app.Activity
import android.app.Application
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
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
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

    @Before
    fun setUp() {
        app = RuntimeEnvironment.getApplication()
    }

    @After
    fun tearDown() {
        server?.stop()
        server = null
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
            LanPermissionChecker.requiredPermissionForSdk(35)
        )
        assertEquals(
            LanPermissionChecker.PERMISSION_ACCESS_LOCAL_NETWORK,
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

        val api34Denied = LanPermissionChecker.check(app, 34)
        assertEquals(
            LanPermissionChecker.LanPermissionStatus.MdnsDenied(
                LanPermissionChecker.PERMISSION_NEARBY_WIFI_DEVICES
            ),
            api34Denied
        )

        val api36Denied = LanPermissionChecker.check(app, 36)
        assertEquals(
            LanPermissionChecker.LanPermissionStatus.LanBlocked(
                LanPermissionChecker.PERMISSION_ACCESS_LOCAL_NETWORK
            ),
            api36Denied
        )

        shadowApp.grantPermissions(LanPermissionChecker.PERMISSION_ACCESS_LOCAL_NETWORK)
        assertEquals(
            LanPermissionChecker.LanPermissionStatus.Granted,
            LanPermissionChecker.check(app, 36)
        )
    }

    @Test
    fun bridgeServer_returns403LanPermissionDeniedWhenLanBlocked() {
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

        // Unauthenticated still gets 401 AUTH_FAILED before 403 LAN_PERMISSION_DENIED.
        val unauthConn = (URL("http://127.0.0.1:18765/ui-tree").openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
        }
        assertEquals(401, unauthConn.responseCode)

        // Authenticated gets 403 LAN_PERMISSION_DENIED naming ACCESS_LOCAL_NETWORK.
        val conn = (URL("http://127.0.0.1:18765/ui-tree").openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            setRequestProperty("Authorization", "Bearer test-token-lnp")
        }
        assertEquals(403, conn.responseCode)
        val body = conn.errorStream.bufferedReader().readText()
        val err = JSONObject(body).getJSONObject("error")
        assertEquals(BridgeError.LAN_PERMISSION_DENIED.name, err.getString("code"))
        assertTrue(err.getString("hint").contains("ACCESS_LOCAL_NETWORK"))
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
}

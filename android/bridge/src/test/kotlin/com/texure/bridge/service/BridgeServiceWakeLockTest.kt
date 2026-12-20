package com.texure.bridge.service

import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowPowerManager

/**
 * Map 222 (#226): BridgeService holds a PARTIAL_WAKE_LOCK while an agent
 * WebSocket session is open so MIUI/HyperOS cannot freeze the bridge.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class BridgeServiceWakeLockTest {

    @Test
    fun testAgentSessionAcquiresAndReleasesPartialWakeLock() {
        val service = Robolectric.buildService(BridgeService::class.java).create().get()

        service.onWebSocketSessionChanged(true)
        val wakeLock = ShadowPowerManager.getLatestWakeLock()
        assertNotNull(wakeLock)
        assertTrue("PARTIAL_WAKE_LOCK must be held during an agent session", wakeLock.isHeld)

        service.onWebSocketSessionChanged(true)
        service.onWebSocketSessionChanged(false)
        assertFalse("Wake lock must be released when the last session closes", wakeLock.isHeld)
    }

    @Test
    fun testStopBridgeReleasesWakeLock() {
        val service = Robolectric.buildService(BridgeService::class.java).create().get()

        service.onWebSocketSessionChanged(true)
        assertTrue(ShadowPowerManager.getLatestWakeLock().isHeld)

        service.stopBridge()
        assertFalse("Stopping the bridge must release the wake lock", ShadowPowerManager.getLatestWakeLock().isHeld)
    }
}

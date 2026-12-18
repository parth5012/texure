package com.texure.bridge.server

import com.texure.bridge.model.BridgeState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

/** Map 43 epoch/token rules (DECISIONS.md 2026-12-18). */
class BridgeSessionReducerTest {

    @Test
    fun humanTouchBumpsEpochAndLatches() {
        val reducer = BridgeSessionReducer()
        val before = reducer.current.epoch
        reducer.onHumanTouch(now = 42L)
        assertEquals(BridgeState.HUMAN_STEERING, reducer.current.state)
        assertEquals(before + 1, reducer.current.epoch)
        assertNull("steering refuses a mutation", reducer.beginMutation("agent"))
    }

    @Test
    fun completionCannotClobberNewerSteering() {
        val reducer = BridgeSessionReducer()
        val token = reducer.beginMutation("agent")!!
        reducer.onHumanTouch()
        reducer.completeMutation(token)
        assertEquals(BridgeState.HUMAN_STEERING, reducer.current.state)
    }

    @Test
    fun overlappingMutationsUseDistinctTokensSoTheOlderCannotClobber() {
        val reducer = BridgeSessionReducer()
        val first = reducer.beginMutation("agent")!!
        val second = reducer.beginMutation("agent")!!
        assertNotEquals(first, second)

        // The older mutation completes late: the newer one still owns the state.
        reducer.completeMutation(first)
        assertEquals(BridgeState.ACTIVE, reducer.current.state)

        // The newest completes: back to idle.
        reducer.completeMutation(second)
        assertEquals(BridgeState.IDLE, reducer.current.state)
    }

    @Test
    fun staleActiveFromAnotherOwnerDoesNotBlockTheNewOwner() {
        val reducer = BridgeSessionReducer()
        val old = reducer.beginMutation("old-owner")!!
        // The single-flight lock timed out and a new owner took over; the lock
        // is the authority, so begin must not map to HUMAN_STEERING.
        assertNotNull(reducer.beginMutation("new-owner"))
        // The stale completion is refused.
        reducer.completeMutation(old)
        assertEquals(BridgeState.ACTIVE, reducer.current.state)
    }
}

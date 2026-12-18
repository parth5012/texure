package com.texure.bridge.server

import com.texure.bridge.model.BridgeState
import java.util.concurrent.atomic.AtomicReference

/**
 * Execution state of the bridge as one immutable value (Map 43 / #232).
 *
 * Every transition is a compare-and-set on a monotonic [epoch]. A human touch
 * bumps the epoch and latches [HumanSteering]; a mutation that started at an
 * older epoch can no longer write [Idle] when it completes. This is the
 * "human wins" law made non-clobberable (docs/guardrails.md G9,
 * docs/behavior-spec.md §1.4).
 */
sealed class BridgeSession {
    abstract val epoch: Long

    data class Idle(override val epoch: Long = 0L) : BridgeSession()

    data class Active(override val epoch: Long, val owner: String) : BridgeSession()

    data class HumanSteering(override val epoch: Long, val since: Long = 0L) : BridgeSession()

    val state: BridgeState
        get() = when (this) {
            is Idle -> BridgeState.IDLE
            is Active -> BridgeState.ACTIVE
            is HumanSteering -> BridgeState.HUMAN_STEERING
        }
}

/**
 * Thread-safe reducer over [BridgeSession]. Pure state logic, no Android
 * dependencies, so the epoch rules are unit-testable in isolation.
 */
class BridgeSessionReducer(initial: BridgeSession = BridgeSession.Idle()) {
    private val ref = AtomicReference(initial)

    val current: BridgeSession get() = ref.get()

    /**
     * Starts an agent mutation and returns its epoch token, or null when the
     * mutation must be refused (steering latched, or another owner active).
     */
    fun beginMutation(owner: String): Long? {
        while (true) {
            when (val cur = ref.get()) {
                is BridgeSession.HumanSteering -> return null
                is BridgeSession.Active -> return if (cur.owner == owner) cur.epoch else null
                is BridgeSession.Idle -> {
                    if (ref.compareAndSet(cur, BridgeSession.Active(cur.epoch, owner))) {
                        return cur.epoch
                    }
                }
            }
        }
    }

    /**
     * Completes a mutation started at [token]. The write to [BridgeSession.Idle]
     * only happens when the epoch is unchanged: a human touch during the
     * mutation wins and the latch is preserved.
     */
    fun completeMutation(token: Long) {
        while (true) {
            val cur = ref.get()
            if (cur.epoch != token || cur !is BridgeSession.Active) return
            if (ref.compareAndSet(cur, BridgeSession.Idle(token))) return
        }
    }

    /** A real human touch: bumps the epoch and latches steering. */
    fun onHumanTouch(now: Long = System.currentTimeMillis()): BridgeSession {
        while (true) {
            val cur = ref.get()
            val next = BridgeSession.HumanSteering(cur.epoch + 1, now)
            if (ref.compareAndSet(cur, next)) return next
        }
    }

    /**
     * An explicit agent re-fetch clears the latch. It keeps the epoch, so an
     * older in-flight completion is still refused (it can never resurrect).
     * When [expectedEpoch] is given, a latch created after that epoch (a touch
     * that landed while the tree was being read) is preserved.
     */
    fun clearSteering(expectedEpoch: Long? = null) {
        while (true) {
            val cur = ref.get()
            if (cur !is BridgeSession.HumanSteering) return
            if (expectedEpoch != null && cur.epoch != expectedEpoch) return
            if (ref.compareAndSet(cur, BridgeSession.Idle(cur.epoch))) return
        }
    }
}

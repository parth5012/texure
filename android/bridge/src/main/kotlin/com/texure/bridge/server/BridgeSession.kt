package com.texure.bridge.server

import com.texure.bridge.model.BridgeState
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicReference

/**
 * Execution state of the bridge as one immutable value (Map 43 / #232).
 *
 * Every transition is a compare-and-set: completions are matched by a unique
 * per-mutation [BridgeSession.Active.token], and a human touch bumps the
 * monotonic [epoch] and latches [HumanSteering]. A mutation that started
 * earlier can therefore never write [Idle] over a newer state. This is the
 * "human wins" law made non-clobberable (docs/guardrails.md G9,
 * docs/behavior-spec.md §1.4).
 */
sealed class BridgeSession {
    abstract val epoch: Long

    data class Idle(override val epoch: Long = 0L) : BridgeSession()

    data class Active(
        override val epoch: Long,
        val owner: String,
        val token: Long
    ) : BridgeSession()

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
 * dependencies, so the epoch/token rules are unit-testable in isolation.
 */
class BridgeSessionReducer(initial: BridgeSession = BridgeSession.Idle()) {
    private val ref = AtomicReference(initial)
    private val mutationSeq = AtomicLong(0)

    val current: BridgeSession get() = ref.get()

    /**
     * Starts an agent mutation and returns its unique token, or null when the
     * human-wins latch refuses it. A stale [BridgeSession.Active] (e.g. after
     * the single-flight lock timed out and a new owner took over) is replaced:
     * the lock, not the reducer, is the single-flight authority.
     */
    fun beginMutation(owner: String): Long? {
        while (true) {
            val cur = ref.get()
            if (cur is BridgeSession.HumanSteering) return null
            val next = BridgeSession.Active(cur.epoch, owner, mutationSeq.incrementAndGet())
            if (ref.compareAndSet(cur, next)) return next.token
        }
    }

    /**
     * Completes the mutation that owns [token]. The write to
     * [BridgeSession.Idle] only happens when that exact mutation is still the
     * current one: a human touch (or a newer mutation) wins and is preserved.
     */
    fun completeMutation(token: Long) {
        while (true) {
            val cur = ref.get()
            if (cur !is BridgeSession.Active || cur.token != token) return
            if (ref.compareAndSet(cur, BridgeSession.Idle(cur.epoch))) return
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

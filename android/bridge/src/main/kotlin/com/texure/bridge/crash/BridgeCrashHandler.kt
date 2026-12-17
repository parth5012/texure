package com.texure.bridge.crash

import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.content.Context
import android.os.Build
import android.os.Looper
import android.util.Log
import com.texure.bridge.logcat.LogEntry
import com.texure.bridge.network.CapturedRequest
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.InputStream
import java.io.PrintWriter
import java.io.StringWriter
import java.util.concurrent.ConcurrentLinkedQueue

class BridgeCrashHandler(
    private val context: Context,
    treeProvider: () -> JSONObject? = { null },
    logcatProvider: () -> List<LogEntry> = { emptyList() },
    networkFailuresProvider: () -> List<CapturedRequest> = { emptyList() }
) : Thread.UncaughtExceptionHandler {

    @Volatile
    private var treeProvider: () -> JSONObject? = treeProvider

    @Volatile
    private var logcatProvider: () -> List<LogEntry> = logcatProvider

    @Volatile
    private var networkFailuresProvider: () -> List<CapturedRequest> = networkFailuresProvider

    private val previousHandler: Thread.UncaughtExceptionHandler? =
        Thread.getDefaultUncaughtExceptionHandler()

    private val recentActions = ConcurrentLinkedQueue<String>()
    private val maxActions = 20

    private val watchdog = MainLooperWatchdog(onAnr = { snapshot ->
        recordAnr(snapshot)
    })

    /**
     * Replace the flight-recorder sources. The service owns the live logcat
     * buffer and network history; the provider-created handler does not.
     */
    fun updateProviders(
        treeProvider: () -> JSONObject?,
        logcatProvider: () -> List<LogEntry>,
        networkFailuresProvider: () -> List<CapturedRequest>
    ) {
        this.treeProvider = treeProvider
        this.logcatProvider = logcatProvider
        this.networkFailuresProvider = networkFailuresProvider
    }

    fun install() {
        Thread.setDefaultUncaughtExceptionHandler(this)
        watchdog.start()
    }

    fun uninstall() {
        stopWatchdog()
        if (Thread.getDefaultUncaughtExceptionHandler() == this) {
            Thread.setDefaultUncaughtExceptionHandler(previousHandler)
        }
    }

    /** Stop only the ANR watchdog; the exception handler stays installed. */
    fun stopWatchdog() {
        watchdog.stop()
    }

    fun recordAction(action: String) {
        recentActions.add(action)
        while (recentActions.size > maxActions) {
            recentActions.poll()
        }
    }

    override fun uncaughtException(thread: Thread, throwable: Throwable) {
        try {
            recordCrash(
                thread = thread,
                throwable = throwable,
                lastTree = treeProvider(),
                recentActions = recentActions.toList()
            )
        } catch (_: Throwable) {
            // Failsafe: never crash inside the crash handler
        } finally {
            previousHandler?.uncaughtException(thread, throwable)
        }
    }

    fun recordCrash(
        thread: Thread,
        throwable: Throwable,
        lastTree: JSONObject?,
        recentActions: List<String>
    ) {
        val sw = StringWriter()
        throwable.printStackTrace(PrintWriter(sw))

        val bundle = baseBundle(kind = "exception").apply {
            put("thread_name", thread.name)
            put("stack_trace", sw.toString())
            put("last_tree", lastTree ?: JSONObject.NULL)
            put("last_actions", actionsJson(recentActions))
            putFlightRecorderContext()
        }
        writeBundle(bundle)
    }

    /**
     * Persist a true-ANR bundle captured by [MainLooperWatchdog]: the frozen
     * main thread's stack, how long it was blocked, and the last UI tree.
     */
    fun recordAnr(snapshot: MainLooperWatchdog.AnrSnapshot) {
        val stackTrace = snapshot.stackTrace.joinToString("\n") { "\tat $it" }
        val bundle = baseBundle(kind = "anr").apply {
            put("thread_name", "main")
            put("blocked_ms", snapshot.blockedMs)
            put("stack_trace", stackTrace.ifEmpty { "main looper unresponsive (no stack captured)" })
            put("last_tree", safeTree() ?: JSONObject.NULL)
            put("last_actions", actionsJson(recentActions.toList()))
            putFlightRecorderContext()
        }
        writeBundle(bundle)
    }

    /**
     * Post-mortem harvest of the previous process death (Android 11+). On a
     * system ANR the OS trace is the only evidence left after the process is
     * gone, so read it back into the same bundle file.
     *
     * Returns true when a bundle was written.
     */
    fun harvestExitInfo(): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return false
        return try {
            val am = context.getSystemService(ActivityManager::class.java) ?: return false
            val info = am.getHistoricalProcessExitReasons(context.packageName, 0, 1)
                .firstOrNull() ?: return false
            val kind = exitKindForReason(info.reason) ?: return false
            // Only the newest evidence wins: never overwrite a fresh bundle
            // with an older exit record on every app start.
            val existing = getLastCrash()?.optLong("timestamp", 0L) ?: 0L
            if (info.timestamp <= existing) return false

            val trace = try {
                info.traceInputStream?.use { readTrace(it) }.orEmpty()
            } catch (_: Exception) {
                ""
            }
            val bundle = baseBundle(kind = "exit_info").apply {
                put("timestamp", info.timestamp)
                put("thread_name", "main")
                put("exit_reason", info.reason)
                put("exit_kind", kind)
                put(
                    "stack_trace",
                    trace.ifEmpty { "process exited with reason ${info.reason} (no system trace available)" }
                )
                put("last_tree", safeTree() ?: JSONObject.NULL)
                put("last_actions", actionsJson(recentActions.toList()))
                putFlightRecorderContext()
            }
            writeBundle(bundle)
            true
        } catch (_: Throwable) {
            false
        }
    }

    private fun baseBundle(kind: String): JSONObject {
        val buildInfo = JSONObject().apply {
            put("application_id", context.packageName)
            try {
                val pInfo = context.packageManager.getPackageInfo(context.packageName, 0)
                put("version_name", pInfo.versionName ?: "unknown")
            } catch (_: Exception) {
                put("version_name", "1.0")
            }
            put("bridge_rev", "0.1.0")
        }
        return JSONObject().apply {
            put("timestamp", System.currentTimeMillis())
            put("kind", kind)
            put("build_info", buildInfo)
        }
    }

    private fun actionsJson(actions: List<String>): JSONArray = JSONArray().apply {
        actions.forEach { put(it) }
    }

    /**
     * Flight-recorder context: the last 50 logcat entries and the last 5
     * failed HTTP requests, so an agent sees what led to the crash without a
     * human pulling logcat. Provider failures must never break the bundle.
     */
    private fun JSONObject.putFlightRecorderContext() {
        put("recent_logcat", JSONArray().apply {
            try {
                logcatProvider().forEach { put(it.toJson()) }
            } catch (_: Throwable) {
            }
        })
        put("failed_requests", JSONArray().apply {
            try {
                networkFailuresProvider().forEach { put(it.toJson()) }
            } catch (_: Throwable) {
            }
        })
    }

    private fun safeTree(): JSONObject? = try {
        treeProvider()
    } catch (_: Throwable) {
        null
    }

    private fun writeBundle(bundle: JSONObject) {
        val crashDir = File(context.filesDir, CRASH_DIR_NAME).apply { mkdirs() }
        val crashFile = File(crashDir, CRASH_FILE_NAME)
        // Unique temp file per writer: two handlers (exception + watchdog)
        // must never rename a file the other is still filling.
        val tempFile = try {
            File.createTempFile("$CRASH_FILE_NAME.", ".tmp", crashDir)
        } catch (_: Exception) {
            return
        }
        try {
            tempFile.writeText(bundle.toString(2))
            if (!tempFile.renameTo(crashFile)) {
                // Never publish partial content over a complete bundle:
                // keep the previous one and drop this write.
                Log.w("TexureBridge", "Crash bundle rename failed; keeping the previous bundle")
                tempFile.delete()
            }
        } catch (_: Exception) {
            tempFile.delete()
        }
    }

    fun getLastCrash(): JSONObject? {
        val crashFile = File(File(context.filesDir, CRASH_DIR_NAME), CRASH_FILE_NAME)
        if (!crashFile.exists()) return null
        return try {
            JSONObject(crashFile.readText())
        } catch (_: Exception) {
            null
        }
    }

    fun clearCrash() {
        val crashFile = File(File(context.filesDir, CRASH_DIR_NAME), CRASH_FILE_NAME)
        if (crashFile.exists()) {
            crashFile.delete()
        }
    }

    companion object {
        const val CRASH_DIR_NAME = "texure_crash"
        const val CRASH_FILE_NAME = "last_crash.json"

        @Volatile
        private var sharedInstance: BridgeCrashHandler? = null

        /**
         * One process-level handler. The init provider installs it first with
         * empty providers; the bridge service then attaches the live tree,
         * logcat and network sources through [updateProviders]. Installing
         * two handlers would chain them and the second would overwrite the
         * first's context-rich bundle with an empty one.
         */
        fun shared(context: Context): BridgeCrashHandler =
            sharedInstance ?: synchronized(this) {
                sharedInstance ?: BridgeCrashHandler(context.applicationContext)
                    .also { sharedInstance = it }
            }

        /** Upper bound for a system ANR trace kept in the bundle. */
        const val MAX_TRACE_CHARS = 256 * 1024

        /**
         * Maps an `ApplicationExitInfo` reason to a bundle kind, or null when
         * the process ended normally (user request, self exit, low memory kill
         * without a crash).
         */
        fun exitKindForReason(reason: Int): String? = when (reason) {
            ApplicationExitInfo.REASON_ANR -> "anr"
            ApplicationExitInfo.REASON_CRASH,
            ApplicationExitInfo.REASON_CRASH_NATIVE,
            ApplicationExitInfo.REASON_INITIALIZATION_FAILURE -> "crash"
            else -> null
        }

        /** Read a system trace stream, bounded by [MAX_TRACE_CHARS]. */
        fun readTrace(stream: InputStream): String {
            val text = stream.bufferedReader(Charsets.UTF_8).use { it.readText() }
            return if (text.length > MAX_TRACE_CHARS) {
                text.substring(0, MAX_TRACE_CHARS) + "\n... [trace truncated]"
            } else {
                text
            }
        }
    }
}

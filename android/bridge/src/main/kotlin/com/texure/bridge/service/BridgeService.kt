package com.texure.bridge.service

import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Context
import android.content.Intent
import android.os.Binder
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import androidx.core.app.NotificationCompat
import com.texure.bridge.crash.BridgeCrashHandler
import com.texure.bridge.logcat.BridgeLogcatReader
import com.texure.bridge.model.BridgeError
import com.texure.bridge.model.BridgeState
import com.texure.bridge.network.TexureNetworkInterceptor
import com.texure.bridge.recording.RecordingController
import com.texure.bridge.server.BridgeServer
import com.texure.bridge.storage.BridgeTokenManager
import com.texure.bridge.tree.BridgeTreeExtractor
import com.texure.bridge.worker.BridgeWorker
import fi.iki.elonen.NanoHTTPD
import org.json.JSONArray
import org.json.JSONObject
import java.io.IOException
import java.net.InetAddress
import java.net.NetworkInterface

class BridgeService : Service() {

    private val binder = LocalBinder()
    @Volatile
    private var server: BridgeServer? = null
    private var tokenManager: BridgeTokenManager? = null
    private var crashHandler: BridgeCrashHandler? = null
    private var logcatReader: BridgeLogcatReader? = null

    // Map 222 (#226): held while an agent WebSocket session is open so
    // HyperOS/MIUI cannot freeze the background bridge.
    private var sessionWakeLock: PowerManager.WakeLock? = null

    private var currentPort = DEFAULT_PORT
    private var isPortInUse = false

    // Set when a failed restart (e.g. port conflict) preserved an active
    // recording: stopSelf() then reaches onDestroy(), which must not clear
    // the preserved session via a default non-preserving stopBridge().
    @Volatile
    private var preserveRecordingOnDestroy = false
    private val mdnsLock = Any()
    @Volatile
    private var mdnsRegistration: MdnsAdvertiser.Registration? = null
    @Volatile
    internal var mdnsRegisterFn: (Context, String, Int, ((Int) -> Unit)?) -> MdnsAdvertiser.Registration? =
        MdnsAdvertiser::register
    private val treeExtractor = BridgeTreeExtractor()
    private val recordingController = RecordingController({ activeActivity }, treeExtractor)
    @Volatile
    private var lanPermissionStatus: LanPermissionChecker.LanPermissionStatus =
        LanPermissionChecker.LanPermissionStatus.Granted

    inner class LocalBinder : Binder() {
        fun getService(): BridgeService = this@BridgeService
    }

    override fun onBind(intent: Intent?): IBinder = binder

    override fun onCreate() {
        super.onCreate()
        createNotificationChannel()
        tokenManager = BridgeTokenManager(this)
        crashHandler = BridgeCrashHandler.shared(this).apply {
            updateProviders(
                treeProvider = { captureTreeSnapshot() },
                logcatProvider = { logcatReader?.ringBuffer?.snapshotLast(50) ?: emptyList() },
                networkFailuresProvider = { TexureNetworkInterceptor.recentFailures(5) }
            )
            install()
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val action = intent?.action
        if (action == ACTION_STOP) {
            stopBridge()
            stopSelf()
            return START_NOT_STICKY
        }

        startForeground(NOTIFICATION_ID, buildNotification("Starting bridge..."))
        startBridgeServer()
        return START_STICKY
    }

    fun startBridgeServer(
        activity: Activity? = null,
        preserveRecordingOnFailure: Boolean = false
    ) {
        if (server != null) return

        val tm = tokenManager ?: BridgeTokenManager(this).also { tokenManager = it }
        val ch = crashHandler ?: BridgeCrashHandler.shared(this).also { crashHandler = it }
        val lr = logcatReader ?: BridgeLogcatReader().also { logcatReader = it }
        lr.start()

        activeActivity = activity ?: activeActivity
        val permStatus = LanPermissionChecker.check(this)
        lanPermissionStatus = permStatus
        val bindHost = if (permStatus is LanPermissionChecker.LanPermissionStatus.LanBlocked) {
            "127.0.0.1"
        } else {
            null
        }

        val newServer = BridgeServer(
            context = this,
            port = currentPort,
            tokenManager = tm,
            activityProvider = { activeActivity },
            crashHandler = ch,
            treeExtractor = treeExtractor,
            worker = BridgeWorker({ activeActivity }, treeExtractor),
            recordingController = recordingController,
            logcatReader = lr,
            hostname = bindHost
        )
        newServer.onWebSocketSessionChange = { active -> onWebSocketSessionChanged(active) }

        try {
            newServer.start(NanoHTTPD.SOCKET_READ_TIMEOUT, false)
            server = newServer
            preserveRecordingOnDestroy = false
            isPortInUse = false
            when (permStatus) {
                is LanPermissionChecker.LanPermissionStatus.LanBlocked -> {
                    android.util.Log.w(
                        "TexureBridge",
                        "${BridgeError.LAN_PERMISSION_DENIED.name}: ${permStatus.permission} denied; bound loopback 127.0.0.1 only and skipped mDNS"
                    )
                    updateNotification(
                        "Error: ${BridgeError.LAN_PERMISSION_DENIED.name} — grant ${permStatus.permission}"
                    )
                }
                is LanPermissionChecker.LanPermissionStatus.MdnsDenied -> {
                    val mdnsWarnMsg = "Bridge on port $currentPort (mDNS disabled: grant ${permStatus.permission})"
                    updateNotification("Bridge running on port $currentPort (@IDLE)")
                    registerMdns(warnOnNull = true) {
                        android.util.Log.w(
                            "TexureBridge",
                            "${permStatus.permission} denied and mDNS registration unavailable (static IP LAN remains active)"
                        )
                        updateNotification(mdnsWarnMsg)
                    }
                }
                is LanPermissionChecker.LanPermissionStatus.Granted -> {
                    updateNotification("Bridge running on port $currentPort (@IDLE)")
                    registerMdns(warnOnNull = false) {
                        updateNotification(
                            "Bridge running on port $currentPort (mDNS unavailable — static IP still active)"
                        )
                    }
                }
            }
            android.util.Log.i("TexureBridge", "Pairing token: ${tm.getToken()} (port $currentPort)")
        } catch (e: IOException) {
            // Bind conflict -> stop immediately and surface PORT_IN_USE.
            // A bind failure must never destroy an active recording, even on
            // a manual retry (preserveRecordingOnFailure=false from
            // onStartCommand): preserve whenever a session is active.
            isPortInUse = true
            val preserveOnFailure =
                preserveRecordingOnFailure || recordingController.isRecording()
            if (preserveOnFailure && recordingController.isRecording()) {
                preserveRecordingOnDestroy = true
            }
            try { newServer.stop(preserveOnFailure) } catch (_: Exception) {}
            stopBridge(preserveOnFailure)
            updateNotification("Error: ${BridgeError.PORT_IN_USE.name} on port $currentPort")
            // A preserved active recording must not be stranded by service
            // destruction: stay foreground (error notification above) so the
            // same instance/controller survives until an explicit stop.
            // Cross-instance persistence after an explicit stop/destroy
            // remains out of scope (RecordingController is in-memory).
            val preserveActiveRecording =
                preserveOnFailure && recordingController.isRecording()
            if (!preserveActiveRecording) {
                stopSelf()
            }
        }
    }

    /**
     * Best-effort UI snapshot for crash/ANR bundles. Runs on the watchdog
     * thread while the main looper may be frozen, so it traverses the view
     * hierarchy directly and never posts to the main thread.
     */
    private fun captureTreeSnapshot(): JSONObject? {
        val activity = activeActivity ?: return null
        return try {
            val extracted = treeExtractor.extractTree(activity)
            JSONObject().apply {
                put("rev", extracted.rev)
                put("window", extracted.window)
                put("nodes", JSONArray().apply {
                    extracted.nodes.forEach { put(it.toJson()) }
                })
            }
        } catch (_: Throwable) {
            null
        }
    }

    /**
     * Map 222 (#226): an open agent WebSocket session keeps the CPU awake;
     * the last close (or a server stop) releases the lock.
     */
    internal fun onWebSocketSessionChanged(active: Boolean) {
        if (active) acquireSessionWakeLock() else releaseSessionWakeLock()
    }

    @Synchronized
    internal fun acquireSessionWakeLock() {
        if (sessionWakeLock?.isHeld == true) return
        val powerManager = getSystemService(Context.POWER_SERVICE) as PowerManager
        sessionWakeLock = powerManager.newWakeLock(
            PowerManager.PARTIAL_WAKE_LOCK,
            "texure:agent-session"
        ).apply {
            setReferenceCounted(false)
            acquire()
        }
    }

    @Synchronized
    internal fun releaseSessionWakeLock() {
        sessionWakeLock?.let {
            try {
                if (it.isHeld) it.release()
            } catch (_: RuntimeException) {
                // Already released by the system (e.g. process teardown).
            }
        }
        sessionWakeLock = null
    }

    fun stopBridge(preserveRecording: Boolean = false) {
        val stoppingServer = server
        // A retired server's delayed close must not release the wake lock of
        // a replacement server started by restartForPermissionChange().
        stoppingServer?.onWebSocketSessionChange = null
        unregisterMdns()
        logcatReader?.stop()
        logcatReader = null
        try {
            stoppingServer?.stop(preserveRecording)
        } finally {
            // stop() synchronizes with in-flight session callbacks through
            // the server's wsSessionLock, so this release cannot race a
            // callback that captured the listener and acquires afterwards.
            releaseSessionWakeLock()
        }
        server = null
        if (!preserveRecording && recordingController.isRecording()) {
            recordingController.stop()
        }
    }

    fun restartForPermissionChange(activity: Activity? = null) {
        val currentStatus = LanPermissionChecker.check(this)
        if (server != null && currentStatus != lanPermissionStatus) {
            stopBridge(preserveRecording = true)
            startBridgeServer(activity ?: activeActivity, preserveRecordingOnFailure = true)
        }
    }

    fun getLanPermissionStatus(): LanPermissionChecker.LanPermissionStatus = lanPermissionStatus

    // mDNS LAN discovery (map #36, #32): advertise _texure._tcp.local. after
    // the HTTP server is up; cleanly unregister on shutdown. Guarded so a
    // missing NsdManager (Robolectric, some OEMs) never stops the bridge.
    private fun registerMdns(
        warnOnNull: Boolean = false,
        onRegistrationFailure: (() -> Unit)? = null
    ) {
        var notifyNullOrEarly = false
        var notifySyncFailure = false
        synchronized(mdnsLock) {
            if (mdnsRegistration != null) return
            val regRef = arrayOfNulls<MdnsAdvertiser.Registration>(1)
            var completed = false
            var failedEarly = false
            val registered = runCatching {
                mdnsRegisterFn(this, packageName, currentPort) { _ ->
                    var shouldNotify = false
                    var deferred = false
                    synchronized(mdnsLock) {
                        if (!completed) {
                            // Fired synchronously inside register(), i.e. while
                            // this thread still holds mdnsLock (reentrant):
                            // defer the notification (binder call) until the
                            // outer synchronized block exits.
                            failedEarly = true
                            deferred = server != null
                        } else if (server != null && regRef[0] != null && mdnsRegistration === regRef[0]) {
                            mdnsRegistration = null
                            shouldNotify = true
                        }
                    }
                    if (deferred) {
                        notifySyncFailure = true
                    } else if (shouldNotify) {
                        onRegistrationFailure?.invoke()
                    }
                }
            }.onFailure {
                android.util.Log.w("TexureBridge", "mDNS registration error: ${it.message}")
            }.getOrNull()
            regRef[0] = registered
            completed = true
            mdnsRegistration = if (failedEarly) null else registered
            if (warnOnNull && mdnsRegistration == null && !failedEarly) {
                notifyNullOrEarly = true
            }
        }
        if (notifyNullOrEarly || notifySyncFailure) {
            onRegistrationFailure?.invoke()
        }
    }

    private fun unregisterMdns() {
        val reg = synchronized(mdnsLock) {
            val current = mdnsRegistration
            mdnsRegistration = null
            current
        }
        runCatching {
            MdnsAdvertiser.unregister(this, reg)
        }
    }

    fun rotateToken(): String {
        val tm = tokenManager ?: BridgeTokenManager(this).also { tokenManager = it }
        val newToken = tm.rotateToken()
        android.util.Log.i("TexureBridge", "Pairing token rotated: $newToken (port $currentPort)")
        updateNotification("Bridge running on port $currentPort (@IDLE)")
        return newToken
    }

    fun getToken(): String {
        return tokenManager?.getToken() ?: ""
    }

    fun getLocalIpAddress(): String {
        try {
            val interfaces = NetworkInterface.getNetworkInterfaces()
            while (interfaces.hasMoreElements()) {
                val iface = interfaces.nextElement()
                val addresses = iface.inetAddresses
                while (addresses.hasMoreElements()) {
                    val addr = addresses.nextElement()
                    if (!addr.isLoopbackAddress && addr is java.net.Inet4Address) {
                        return addr.hostAddress ?: "127.0.0.1"
                    }
                }
            }
        } catch (_: Exception) {}
        return "127.0.0.1"
    }

    fun getServerState(): BridgeState {
        return server?.state ?: BridgeState.IDLE
    }

    fun isRunning(): Boolean = server != null

    fun getRecordingController(): RecordingController? {
        return server?.recordingController ?: if (recordingController.isRecording()) recordingController else null
    }

    fun isPortConflict(): Boolean = isPortInUse

    private fun createNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val channel = NotificationChannel(
                CHANNEL_ID,
                "Texure Bridge Service",
                NotificationManager.IMPORTANCE_LOW
            ).apply {
                description = "Developer bridge for agent testing"
            }
            val manager = getSystemService(NotificationManager::class.java)
            manager.createNotificationChannel(channel)
        }
    }

    private fun buildNotification(statusText: String): Notification {
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle("Texure Bridge")
            .setContentText(statusText)
            .setSmallIcon(android.R.drawable.stat_notify_sync)
            .setOngoing(true)
            .build()
    }

    private fun updateNotification(statusText: String) {
        val manager = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        manager.notify(NOTIFICATION_ID, buildNotification(statusText))
    }

    override fun onDestroy() {
        stopBridge(preserveRecording = preserveRecordingOnDestroy)
        crashHandler?.stopWatchdog()
        crashHandler?.clearProviders()
        super.onDestroy()
    }

    companion object {
        const val DEFAULT_PORT = 8765
        const val CHANNEL_ID = "texure-bridge"
        const val NOTIFICATION_ID = 87650
        const val ACTION_STOP = "com.texure.bridge.STOP"

        @Volatile
        var activeActivity: Activity? = null
    }
}

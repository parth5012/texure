package com.texure.bridge.overlay

import android.app.Activity
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.graphics.Color
import android.graphics.Typeface
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.IBinder
import android.provider.Settings
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.widget.Button
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import android.graphics.Bitmap
import com.texure.bridge.crash.BridgeCrashHandler
import com.texure.bridge.model.BridgeError
import com.texure.bridge.qr.QrCode
import com.texure.bridge.service.BridgeService
import com.texure.bridge.service.LanPermissionChecker
import com.texure.bridge.storage.BridgeTokenManager
import java.lang.ref.WeakReference

class BridgeOverlay(
    activity: Activity
) {
    private val activityRef = WeakReference(activity)
    private val activity: Activity? get() = activityRef.get()

    private var overlayContainer: LinearLayout? = null
    private var infoText: TextView? = null
    private var permissionText: TextView? = null
    private var crashText: TextView? = null
    private var qrImageView: ImageView? = null
    private var startStopBtn: Button? = null
    private var recordBtn: Button? = null
    private var grantPermBtn: Button? = null
    private var showQr = false
    private val mainHandler = Handler(Looper.getMainLooper())
    private var bridgeService: BridgeService? = null
    private var isBound = false

    private val tokenManager = BridgeTokenManager(activity.applicationContext)
    private val crashHandler = BridgeCrashHandler(activity.applicationContext)

    private val serviceConnection = object : ServiceConnection {
        override fun onServiceConnected(name: ComponentName?, service: IBinder?) {
            val binder = service as? BridgeService.LocalBinder
            bridgeService = binder?.getService()
            isBound = true
            refreshPermissionState()
        }

        override fun onServiceDisconnected(name: ComponentName?) {
            bridgeService?.getRecordingController()?.onEventsChanged = null
            bridgeService = null
            isBound = false
            updateDisplay()
        }
    }

    /**
     * Attaches the debug overlay to the current active activity decor view.
     * Starts and binds [BridgeService] if not already running.
     */
    fun attach() {
        if (overlayContainer != null) return
        val act = activity ?: return
        val decorView = act.window.decorView as? ViewGroup ?: return
        if (decorView.findViewWithTag<View>("texure-bridge-overlay") != null) return

        BridgeService.activeActivity = act

        // Attach keep screen on for active debug sessions
        act.window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)

        val container = LinearLayout(act).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(Color.parseColor("#E6202028"))
            setPadding(16, 16, 16, 16)
            elevation = 100f
            tag = "texure-bridge-overlay"   // used by RecordingController noise exclusion
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.WRAP_CONTENT
            ).apply {
                gravity = Gravity.BOTTOM
            }
        }

        val title = TextView(act).apply {
            text = "Texure Bridge (Debug Overlay)"
            setTextColor(Color.parseColor("#00E676"))
            textSize = 14f
            setTypeface(null, Typeface.BOLD)
        }
        container.addView(title)

        infoText = TextView(act).apply {
            setTextColor(Color.WHITE)
            textSize = 12f
            setPadding(0, 8, 0, 8)
        }
        container.addView(infoText)

        permissionText = TextView(act).apply {
            setTextColor(Color.parseColor("#FFB74D"))
            textSize = 11f
            setPadding(0, 0, 0, 6)
            visibility = View.GONE
        }
        container.addView(permissionText)

        crashText = TextView(act).apply {
            setTextColor(Color.parseColor("#FF5252"))
            textSize = 11f
            visibility = View.GONE
        }
        container.addView(crashText)

        val buttonBar = LinearLayout(act).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, 8, 0, 0)
        }

        val startBtn = Button(act).apply {
            text = "Start Service"
            textSize = 11f
            setOnClickListener {
                if (bridgeService?.isRunning() == true) {
                    bridgeService?.stopBridge()
                    updateDisplay()
                } else {
                    startForegroundService()
                    text = "Stop Service"
                    // Re-sync after async onStartCommand starts the bridge on an already-bound service.
                    postDelayed({ updateDisplay() }, 250)
                    postDelayed({ updateDisplay() }, 600)
                }
            }
        }
        startStopBtn = startBtn
        buttonBar.addView(startBtn)

        val rotateBtn = Button(act).apply {
            text = "Rotate Token"
            textSize = 11f
            setOnClickListener {
                if (bridgeService != null) {
                    bridgeService?.rotateToken()
                } else {
                    tokenManager.rotateToken()
                }
                updateDisplay()
            }
        }
        buttonBar.addView(rotateBtn)

        val recBtn = Button(act).apply {
            text = "Record"
            textSize = 11f
            setOnClickListener {
                val controller = bridgeService?.getRecordingController()
                if (controller != null) {
                    if (controller.isRecording()) {
                        controller.stop()
                    } else {
                        controller.start()
                    }
                }
                updateDisplay()
            }
        }
        recordBtn = recBtn
        buttonBar.addView(recBtn)

        val permBtn = Button(act).apply {
            text = "Grant LAN Perm"
            textSize = 11f
            visibility = View.GONE
            setOnClickListener {
                handleGrantLanPermission(act)
            }
        }
        grantPermBtn = permBtn
        buttonBar.addView(permBtn)

        val qrBtn = Button(act).apply {
            text = "Show QR"
            textSize = 11f
            setOnClickListener {
                showQr = !showQr
                if (showQr) {
                    text = "Hide QR"
                    qrImageView?.visibility = View.VISIBLE
                    updateQr()
                } else {
                    text = "Show QR"
                    qrImageView?.visibility = View.GONE
                }
            }
        }
        buttonBar.addView(qrBtn)

        container.addView(buttonBar)

        qrImageView = ImageView(act).apply {
            visibility = View.GONE
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                512
            )
        }
        container.addView(qrImageView)

        decorView.addView(container)
        overlayContainer = container

        maybePromptLanPermissionOnce(act)
        startForegroundService()
        updateDisplay()
    }

    private fun maybePromptLanPermissionOnce(act: Activity) {
        val perm = LanPermissionChecker.requiredPermissionForSdk() ?: return
        if (LanPermissionChecker.check(act) is LanPermissionChecker.LanPermissionStatus.Granted) {
            return
        }
        val prefs = act.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
        val key = "$PREF_PROMPTED_PREFIX$perm"
        if (!prefs.getBoolean(key, false)) {
            prefs.edit().putBoolean(key, true).apply()
            runCatching {
                act.requestPermissions(arrayOf(perm), REQUEST_CODE_LAN_PERMISSION)
            }
        }
    }

    private fun handleGrantLanPermission(act: Activity) {
        val perm = LanPermissionChecker.requiredPermissionForSdk() ?: return
        val prefs = act.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
        val key = "$PREF_PROMPTED_PREFIX$perm"
        val shouldShowRationale = Build.VERSION.SDK_INT >= Build.VERSION_CODES.M &&
            act.shouldShowRequestPermissionRationale(perm)
        val alreadyPrompted = prefs.getBoolean(key, false)

        if (!alreadyPrompted || shouldShowRationale) {
            prefs.edit().putBoolean(key, true).apply()
            runCatching {
                act.requestPermissions(arrayOf(perm), REQUEST_CODE_LAN_PERMISSION)
            }
        } else {
            runCatching {
                val intent = Intent(
                    Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                    Uri.fromParts("package", act.packageName, null)
                )
                act.startActivity(intent)
            }
        }
        refreshPermissionState()
    }

    fun refreshPermissionState() {
        val act = activity ?: return
        val currentStatus = LanPermissionChecker.check(act)
        if (bridgeService != null && bridgeService?.getLanPermissionStatus() != currentStatus) {
            bridgeService?.restartForPermissionChange(act)
        }
        updateDisplay()
    }

    private fun startForegroundService() {
        val act = activity ?: return
        val intent = Intent(act, BridgeService::class.java)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            act.startForegroundService(intent)
        } else {
            act.startService(intent)
        }
        bindBridgeService()
    }

    private fun bindBridgeService() {
        val act = activity ?: return
        if (!isBound) {
            val intent = Intent(act, BridgeService::class.java)
            act.bindService(intent, serviceConnection, Context.BIND_AUTO_CREATE)
        }
    }

    /**
     * Refreshes the overlay text with current bridge IP, token, state, and recent crash info.
     */
    fun updateDisplay() {
        val token = tokenManager.getToken()
        val ip = bridgeService?.getLocalIpAddress() ?: "127.0.0.1"
        val state = bridgeService?.getServerState()?.name ?: "IDLE"
        val running = bridgeService?.isRunning() == true
        val portConflict = bridgeService?.isPortConflict() == true
        val recordingController = bridgeService?.getRecordingController()
        // Keep the displayed event count live: refresh on every appended
        // event (both PORT_IN_USE and running branches share recordingStatus).
        recordingController?.onEventsChanged = {
            mainHandler.post { if (overlayContainer != null) updateDisplay() }
        }
        val isRecording = recordingController?.isRecording() == true

        startStopBtn?.text = if (running) "Stop Service" else "Start Service"
        recordBtn?.text = if (isRecording) "Stop Recording" else "Record"

        val recordingStatus = if (isRecording) {
            " ● REC (${recordingController?.count() ?: 0} events)"
        } else ""

        val permStatus = currentLanPermissionStatus()
        when (permStatus) {
            is LanPermissionChecker.LanPermissionStatus.LanBlocked -> {
                permissionText?.visibility = View.VISIBLE
                permissionText?.setTextColor(Color.parseColor("#FF5252"))
                permissionText?.text =
                    "${BridgeError.LAN_PERMISSION_DENIED.name}: ${BridgeError.LAN_PERMISSION_DENIED.message}\nHint: ${BridgeError.LAN_PERMISSION_DENIED.hint}"
                grantPermBtn?.visibility = View.VISIBLE
            }
            is LanPermissionChecker.LanPermissionStatus.MdnsDenied -> {
                permissionText?.visibility = View.VISIBLE
                permissionText?.setTextColor(Color.parseColor("#FFB74D"))
                permissionText?.text =
                    "Warning: ${permStatus.permission} denied — mDNS discovery may be unavailable (static IP & loopback still active)"
                grantPermBtn?.visibility = View.VISIBLE
            }
            is LanPermissionChecker.LanPermissionStatus.Granted -> {
                permissionText?.visibility = View.GONE
                grantPermBtn?.visibility = View.GONE
            }
        }

        val statusText = if (portConflict) {
            "Status: PORT_IN_USE (8765 occupied)$recordingStatus\nToken: $token"
        } else if (permStatus is LanPermissionChecker.LanPermissionStatus.LanBlocked && running) {
            "URL: http://127.0.0.1:8765 (Loopback only — ${BridgeError.LAN_PERMISSION_DENIED.name})\nToken: $token\nState: @$state$recordingStatus"
        } else if (running) {
            "URL: http://$ip:8765\nToken: $token\nState: @$state$recordingStatus"
        } else {
            "URL: http://$ip:8765 (Stopped)\nToken: $token\nState: @OFFLINE"
        }
        infoText?.text = statusText

        // Refresh QR if currently shown (IP/token may have changed)
        if (showQr) updateQr()

        // Check for latest crash (Ticket #4)
        val lastCrash = crashHandler.getLastCrash()
        if (lastCrash != null) {
            val ts = lastCrash.optLong("timestamp", 0L)
            crashText?.visibility = View.VISIBLE
            crashText?.text = "Last Crash: ${lastCrash.optString("thread_name")} at $ts\nSee GET /last-crash"
        } else {
            crashText?.visibility = View.GONE
        }
    }

    private fun currentLanPermissionStatus(): LanPermissionChecker.LanPermissionStatus {
        return activity?.let { LanPermissionChecker.check(it) }
            ?: bridgeService?.getLanPermissionStatus()
            ?: LanPermissionChecker.LanPermissionStatus.Granted
    }

    private fun updateQr() {
        val ip = if (currentLanPermissionStatus() is LanPermissionChecker.LanPermissionStatus.LanBlocked) {
            "127.0.0.1"
        } else {
            bridgeService?.getLocalIpAddress() ?: "127.0.0.1"
        }
        val token = tokenManager.getToken()
        val payload = org.json.JSONObject().apply {
            put("url", "http://$ip:8765")
            put("token", token)
        }.toString()
        val matrix = QrCode.encode(payload) ?: return
        val bmp = QrCode.createBitmap(matrix, 512)
        qrImageView?.setImageBitmap(bmp)
    }

    /**
     * Detaches the overlay view from the window hierarchy, unbinds from [BridgeService],
     * and clears the keep-screen-on window flag.
     */
    fun detach() {
        bridgeService?.getRecordingController()?.onEventsChanged = null
        val act = activity
        val ownedOverlay = overlayContainer != null
        if (ownedOverlay && BridgeService.activeActivity == act) {
            BridgeService.activeActivity = null
        }
        if (isBound && act != null) {
            try {
                act.unbindService(serviceConnection)
            } catch (_: Exception) {}
            isBound = false
        }
        overlayContainer?.let {
            val parent = it.parent as? ViewGroup
            parent?.removeView(it)
        }
        overlayContainer = null
        if (ownedOverlay) {
            act?.window?.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }
    }

    companion object {
        const val REQUEST_CODE_LAN_PERMISSION = 8765
        private const val PREFS_NAME = "texure_bridge_prefs"
        private const val PREF_PROMPTED_PREFIX = "lan_perm_prompted_"

        /**
         * Instantiates and attaches a [BridgeOverlay] to the specified [activity].
         */
        fun install(activity: Activity): BridgeOverlay {
            val overlay = BridgeOverlay(activity)
            overlay.attach()
            return overlay
        }
    }
}

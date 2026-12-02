package com.texure.bridge.overlay

import android.app.Activity
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.graphics.Color
import android.graphics.Typeface
import android.os.Build
import android.os.IBinder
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
import com.texure.bridge.qr.QrCode
import com.texure.bridge.service.BridgeService
import com.texure.bridge.storage.BridgeTokenManager
import java.lang.ref.WeakReference

class BridgeOverlay(
    activity: Activity
) {
    private val activityRef = WeakReference(activity)
    private val activity: Activity? get() = activityRef.get()

    private var overlayContainer: LinearLayout? = null
    private var infoText: TextView? = null
    private var crashText: TextView? = null
    private var qrImageView: ImageView? = null
    private var startStopBtn: Button? = null
    private var recordBtn: Button? = null
    private var showQr = false
    private var bridgeService: BridgeService? = null
    private var isBound = false

    private val tokenManager = BridgeTokenManager(activity.applicationContext)
    private val crashHandler = BridgeCrashHandler(activity.applicationContext)

    private val serviceConnection = object : ServiceConnection {
        override fun onServiceConnected(name: ComponentName?, service: IBinder?) {
            val binder = service as? BridgeService.LocalBinder
            bridgeService = binder?.getService()
            isBound = true
            updateDisplay()
        }

        override fun onServiceDisconnected(name: ComponentName?) {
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

        startForegroundService()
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
        val isRecording = recordingController?.isRecording() == true

        startStopBtn?.text = if (running) "Stop Service" else "Start Service"
        recordBtn?.text = if (isRecording) "Stop Recording" else "Record"

        val recordingStatus = if (isRecording) {
            " ● REC (${recordingController?.count() ?: 0} events)"
        } else ""

        val statusText = if (portConflict) {
            "Status: PORT_IN_USE (8765 occupied)\nToken: $token"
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

    private fun updateQr() {
        val ip = bridgeService?.getLocalIpAddress() ?: "127.0.0.1"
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

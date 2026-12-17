package com.texure.sample

import android.os.Bundle
import android.widget.Button
import android.widget.TextView
import androidx.appcompat.app.AppCompatActivity
import okhttp3.OkHttpClient
import okhttp3.Request

class MainActivity : AppCompatActivity() {

    private var clickCount = 0
    private val httpClient by lazy { OkHttpClient() }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (BuildConfig.DEBUG && intent?.data?.path == "/crash") {
            throw RuntimeException("Texure sample debug crash")
        }
        if (BuildConfig.DEBUG && intent?.data?.path == "/anr") {
            // Freeze the main looper long enough for the ANR watchdog (4s
            // budget) to capture a true-ANR bundle, then recover.
            Thread.sleep(10_000)
        }
        setContentView(R.layout.activity_main)

        val btnTest = findViewById<Button>(R.id.btn_test)
        val btnNetwork = findViewById<Button>(R.id.btn_network)
        val tvStatus = findViewById<TextView>(R.id.tv_status)

        btnTest.setOnClickListener {
            clickCount++
            tvStatus.text = "Clicks: $clickCount"
        }

        btnNetwork.setOnClickListener {
            tvStatus.text = "Net: loading"
            Thread {
                val label = try {
                    val req = Request.Builder().url("https://api.example.com/ping").build()
                    httpClient.newCall(req).execute().use { resp ->
                        val source = resp.header("X-Mock-Source") ?: "live"
                        "Net: ${resp.code} ($source)"
                    }
                } catch (e: Exception) {
                    "Net error: ${e.javaClass.simpleName}"
                }
                runOnUiThread { tvStatus.text = label }
            }.start()
        }

        // BridgeOverlay and BridgeCrashHandler attach automatically via TexureInitProvider (Guardrail G2).
        if (BuildConfig.DEBUG) {
            if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.TIRAMISU) {
                if (checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS) != android.content.pm.PackageManager.PERMISSION_GRANTED) {
                    requestPermissions(arrayOf(android.Manifest.permission.POST_NOTIFICATIONS), 101)
                }
            }
        }
    }
}

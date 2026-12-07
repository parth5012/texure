package com.texure.bridge.service

import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.content.ContextCompat

/**
 * SDK-differentiated Android LAN permission evaluator for Android 13–15
 * (`NEARBY_WIFI_DEVICES`) and Android 16+ Local Network Protection
 * (`ACCESS_LOCAL_NETWORK`).
 *
 * Uses string permission constants so `compileSdk` stays at 34/35.
 */
object LanPermissionChecker {
    const val PERMISSION_NEARBY_WIFI_DEVICES = "android.permission.NEARBY_WIFI_DEVICES"
    const val PERMISSION_ACCESS_LOCAL_NETWORK = "android.permission.ACCESS_LOCAL_NETWORK"
    const val API_NEARBY_WIFI_DEVICES = 33
    const val API_LOCAL_NETWORK_PROTECTION = 36

    sealed class LanPermissionStatus {
        object Granted : LanPermissionStatus()
        data class MdnsDenied(val permission: String) : LanPermissionStatus()
        data class LanBlocked(val permission: String) : LanPermissionStatus()
    }

    fun requiredPermissionForSdk(sdkInt: Int = Build.VERSION.SDK_INT): String? {
        return when {
            sdkInt >= API_LOCAL_NETWORK_PROTECTION -> PERMISSION_ACCESS_LOCAL_NETWORK
            sdkInt >= API_NEARBY_WIFI_DEVICES -> PERMISSION_NEARBY_WIFI_DEVICES
            else -> null
        }
    }

    fun check(context: Context, sdkInt: Int = Build.VERSION.SDK_INT): LanPermissionStatus {
        val perm = requiredPermissionForSdk(sdkInt) ?: return LanPermissionStatus.Granted
        val granted = ContextCompat.checkSelfPermission(context, perm) ==
            PackageManager.PERMISSION_GRANTED
        if (granted) return LanPermissionStatus.Granted

        return if (sdkInt >= API_LOCAL_NETWORK_PROTECTION) {
            LanPermissionStatus.LanBlocked(perm)
        } else {
            LanPermissionStatus.MdnsDenied(perm)
        }
    }
}

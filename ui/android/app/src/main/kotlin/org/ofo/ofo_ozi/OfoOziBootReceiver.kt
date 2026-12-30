package org.ofo.ofo_ozi

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Build

/**
 * Restarts [OfoNodeForegroundService] after device reboot when the user previously
 * had background mode enabled.
 */
class OfoOziBootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != Intent.ACTION_BOOT_COMPLETED) return
        val prefs = context.getSharedPreferences("ofo_fgs_prefs", Context.MODE_PRIVATE)
        val shouldStart = prefs.getBoolean("enabled", false)
        if (!shouldStart) return

        val discoverable = prefs.getBoolean("discoverable", false)
        val serviceIntent = Intent(context, OfoNodeForegroundService::class.java).apply {
            action = OfoNodeForegroundService.ACTION_START
            putExtra(OfoNodeForegroundService.EXTRA_DISCOVERABLE, discoverable)
        }
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                context.startForegroundService(serviceIntent)
            } else {
                context.startService(serviceIntent)
            }
        } catch (_: Throwable) {
            // Android 12+ may restrict background FGS launch on some OEM configurations.
        }
    }
}

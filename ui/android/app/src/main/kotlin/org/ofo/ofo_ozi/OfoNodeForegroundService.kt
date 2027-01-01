package org.ofo.ofo_ozi

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.wifi.WifiManager
import android.os.Build
import android.os.IBinder
import android.util.Log

/**
 * User-initiated Android foreground service for local LAN Ofo control and mDNS discovery.
 *
 * Holds a non-reference-counted `WifiManager.MulticastLock` ("ofo:mdns") strictly while
 * discoverable, displays a persistent Active-Control notification with a one-tap
 * "Stop Remote Control" (`ACTION_TIER9_HALT`) action, and releases the lock unconditionally
 * in `onDestroy()`.
 */
class OfoNodeForegroundService : Service() {

    companion object {
        const val ACTION_START = "org.ofo.ofo_ozi.action.START"
        const val ACTION_STOP = "org.ofo.ofo_ozi.action.STOP"
        const val ACTION_SET_DISCOVERABLE = "org.ofo.ofo_ozi.action.SET_DISCOVERABLE"
        const val ACTION_TIER9_HALT = "org.ofo.ofo_ozi.action.TIER9_HALT"
        const val EXTRA_DISCOVERABLE = "discoverable"
        const val BROADCAST_TIER9_HALT = "org.ofo.ofo_ozi.event.TIER9_HALT"

        private const val TAG = "OfoNodeFGS"
        private const val CHANNEL_ID = "ofo_node_active_control"
        private const val NOTIFICATION_ID = 15615
        private const val MULTICAST_LOCK_TAG = "ofo:mdns"

        @Volatile
        var isRunning: Boolean = false
            private set

        @Volatile
        var isDiscoverableState: Boolean = false
            private set

        @JvmStatic
        external fun nativeTriggerLocalHalt()

        @JvmStatic
        external fun nativeInitAndroidContext(context: Context)

        fun initAndroidContext(context: Context) {
            try {
                nativeInitAndroidContext(context.applicationContext)
            } catch (_: Throwable) {
                // Fail-safe if libofo_ffi.so has not been loaded yet.
            }
        }

        init {
            try {
                System.loadLibrary("ofo_ffi")
            } catch (_: Throwable) {
                // Loaded by the Flutter engine when available; JNI halt remains fail-safe.
            }
        }
    }

    private var multicastLock: WifiManager.MulticastLock? = null
    private var discoverable: Boolean = false

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        initAndroidContext(this)
        ensureNotificationChannel()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_STOP -> {
                getSharedPreferences("ofo_fgs_prefs", MODE_PRIVATE)
                    .edit()
                    .putBoolean("enabled", false)
                    .apply()
                stopDiscoveryAndService()
                return START_NOT_STICKY
            }
            ACTION_TIER9_HALT -> {
                getSharedPreferences("ofo_fgs_prefs", MODE_PRIVATE)
                    .edit()
                    .putBoolean("enabled", false)
                    .putBoolean("discoverable", false)
                    .apply()
                discoverable = false
                isDiscoverableState = false
                releaseMulticastLock()
                // Direct JNI Halt: engages the Rust Tier 9 latch even when Flutter is detached.
                try {
                    nativeTriggerLocalHalt()
                } catch (_: Throwable) {
                    // Best effort; the broadcast still informs any attached UI.
                }
                sendBroadcast(
                    Intent(BROADCAST_TIER9_HALT).apply {
                        setPackage(packageName)
                    }
                )
                stopDiscoveryAndService()
                return START_NOT_STICKY
            }
            ACTION_SET_DISCOVERABLE -> {
                val nextDiscoverable = intent.getBooleanExtra(EXTRA_DISCOVERABLE, false)
                getSharedPreferences("ofo_fgs_prefs", MODE_PRIVATE)
                    .edit()
                    .putBoolean("enabled", true)
                    .putBoolean("discoverable", nextDiscoverable)
                    .apply()
                applyDiscoverable(nextDiscoverable)
                if (!isRunning) {
                    isRunning = true
                    promoteToForeground(buildActiveControlNotification())
                } else {
                    updateNotification()
                }
                return START_STICKY
            }
            ACTION_START, null -> {
                val prefs = getSharedPreferences("ofo_fgs_prefs", MODE_PRIVATE)
                if (intent == null && !prefs.getBoolean("enabled", false)) {
                    Log.i(TAG, "Ignoring null-intent restart because background mode is disabled.")
                    stopSelf()
                    return START_NOT_STICKY
                }
                val nextDiscoverable = intent?.getBooleanExtra(
                    EXTRA_DISCOVERABLE,
                    prefs.getBoolean("discoverable", false),
                ) ?: prefs.getBoolean("discoverable", false)
                prefs.edit()
                    .putBoolean("enabled", true)
                    .putBoolean("discoverable", nextDiscoverable)
                    .apply()
                isRunning = true
                applyDiscoverable(nextDiscoverable)
                promoteToForeground(buildActiveControlNotification())
                return START_STICKY
            }
            else -> return START_NOT_STICKY
        }
    }

    override fun onTimeout(startId: Int, fgsType: Int) {
        Log.e(TAG, "Foreground service timeout reached (startId=$startId, fgsType=$fgsType); stopping cleanly.")
        stopDiscoveryAndService()
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        val prefs = getSharedPreferences("ofo_fgs_prefs", MODE_PRIVATE)
        Log.i(TAG, "Task removed; background enabled=${prefs.getBoolean("enabled", false)}, running=$isRunning")
        super.onTaskRemoved(rootIntent)
    }

    override fun onDestroy() {
        Log.i(TAG, "onDestroy() called (wasRunning=$isRunning)")
        releaseMulticastLock()
        isDiscoverableState = false
        isRunning = false
        super.onDestroy()
    }

    private fun stopDiscoveryAndService() {
        discoverable = false
        isDiscoverableState = false
        releaseMulticastLock()
        isRunning = false
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
            stopForeground(STOP_FOREGROUND_REMOVE)
        } else {
            @Suppress("DEPRECATION")
            stopForeground(true)
        }
        stopSelf()
    }

    private fun applyDiscoverable(enabled: Boolean) {
        discoverable = enabled
        isDiscoverableState = enabled
        if (enabled) {
            acquireMulticastLock()
        } else {
            releaseMulticastLock()
        }
    }

    /**
     * Acquires a non-reference-counted Wi-Fi `MulticastLock` strictly while discoverable so
     * in-process `libofo_node` (`mdns-sd`) receives `_ofo._tcp.local.` multicast UDP/5353 packets
     * across Android Wi-Fi chipsets (including pre-Android-13-Ext-7 devices without NsdManager offload).
     */
    private fun acquireMulticastLock() {
        val lock = multicastLock ?: run {
            val wifiManager = applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
            wifiManager?.createMulticastLock(MULTICAST_LOCK_TAG)?.apply {
                setReferenceCounted(false)
            }?.also {
                multicastLock = it
            }
        }
        if (lock != null && !lock.isHeld) {
            try {
                lock.acquire()
            } catch (_: Throwable) {
                // Fail soft if the OS denies multicast lock acquisition.
            }
        }
    }

    private fun releaseMulticastLock() {
        val lock = multicastLock
        if (lock != null && lock.isHeld) {
            try {
                lock.release()
            } catch (_: Throwable) {
            }
        }
        multicastLock = null
    }

    private fun promoteToForeground(notification: Notification) {
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                // On Android 14+, `FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE` throws
                // SecurityException unless runtime permissions like BLUETOOTH_SCAN /
                // BLUETOOTH_ADVERTISE are already granted. Use `SPECIAL_USE` (declared with
                // PROPERTY_SPECIAL_USE_FGS_SUBTYPE), and add `MICROPHONE` when RECORD_AUDIO is
                // granted so background KWS can reopen the microphone after handling a command.
                val hasMic = checkSelfPermission(android.Manifest.permission.RECORD_AUDIO) ==
                    android.content.pm.PackageManager.PERMISSION_GRANTED
                val fgsType = if (hasMic) {
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE or
                        ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
                } else {
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE
                }
                try {
                    startForeground(NOTIFICATION_ID, notification, fgsType)
                } catch (_: SecurityException) {
                    startForeground(
                        NOTIFICATION_ID,
                        notification,
                        ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE
                    )
                }
            } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                try {
                    startForeground(
                        NOTIFICATION_ID,
                        notification,
                        ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE
                    )
                } catch (_: SecurityException) {
                    startForeground(NOTIFICATION_ID, notification)
                }
            } else {
                startForeground(NOTIFICATION_ID, notification)
            }
        } catch (t: Throwable) {
            Log.e(TAG, "startForeground failed; stopping service.", t)
            isRunning = false
            isDiscoverableState = false
            releaseMulticastLock()
            stopSelf()
        }
    }

    private fun updateNotification() {
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager
        nm?.notify(NOTIFICATION_ID, buildActiveControlNotification())
    }

    private fun ensureNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val nm = getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager ?: return
            if (nm.getNotificationChannel(CHANNEL_ID) != null) {
                return
            }
            val channel = NotificationChannel(
                CHANNEL_ID,
                "Active device control",
                NotificationManager.IMPORTANCE_LOW
            ).apply {
                description = "Shown while Ọfọ listens for local network control or discovery."
                setShowBadge(false)
            }
            nm.createNotificationChannel(channel)
        }
    }

    private fun buildActiveControlNotification(): Notification {
        val pendingFlags = PendingIntent.FLAG_UPDATE_CURRENT or
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) PendingIntent.FLAG_IMMUTABLE else 0

        val openAppIntent = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
        }
        val openAppPending = PendingIntent.getActivity(this, 0, openAppIntent, pendingFlags)

        val haltIntent = Intent(this, OfoNodeForegroundService::class.java).apply {
            action = ACTION_TIER9_HALT
        }
        val haltPending = PendingIntent.getService(this, 1, haltIntent, pendingFlags)

        val contentText = if (discoverable) {
            "Discoverable on your local network. Sensitive actions require your approval."
        } else {
            "Active on your local network (hidden from discovery)."
        }

        val builder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            Notification.Builder(this, CHANNEL_ID)
        } else {
            @Suppress("DEPRECATION")
            Notification.Builder(this)
        }

        val haltAction = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            Notification.Action.Builder(null, "Stop Remote Control", haltPending).build()
        } else {
            @Suppress("DEPRECATION")
            Notification.Action.Builder(0, "Stop Remote Control", haltPending).build()
        }

        return builder
            .setContentTitle("Ọfọ local control active")
            .setContentText(contentText)
            .setSmallIcon(R.drawable.ic_stat_ofo)
            .setContentIntent(openAppPending)
            .setOngoing(true)
            .addAction(haltAction)
            .build()
    }
}

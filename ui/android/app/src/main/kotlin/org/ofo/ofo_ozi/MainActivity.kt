package org.ofo.ofo_ozi

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.Uri
import android.os.Build
import android.provider.Settings
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

class MainActivity : FlutterActivity() {
    companion object {
        private const val FGS_CHANNEL = "org.ofo.ofo_ozi/fgs"
        private const val LOCAL_AUTH_CHANNEL = "org.ofo.ofo_ozi/local_auth"
        private const val SYSTEM_CHANNEL = "org.ofo.ofo_ozi/system"
        private const val BLE_CHANNEL = "org.ofo.ofo_ozi/ble"
        private const val KEYSTORE_CHANNEL = "org.ofo.ofo_ozi/keystore"
        private const val OVERLAY_CHANNEL = "org.ofo.ofo_ozi/overlay"
        private const val PICK_VOICE_PACK_REQUEST = 2002
        private const val MIC_PERMISSION_REQUEST = 2003
    }

    private var fgsChannel: MethodChannel? = null
    private var bleChannel: MethodChannel? = null
    private var overlayChannel: MethodChannel? = null
    private var bleDiscovery: OfoOziBleDiscovery? = null
    private var pendingVoicePackResult: MethodChannel.Result? = null
    private var pendingBlePermissionResult: MethodChannel.Result? = null
    private var pendingMicPermissionResult: MethodChannel.Result? = null
    private var pendingVoiceAction: String? = null
    private var haltReceiverRegistered = false

    private val tier9HaltReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            if (intent?.action == OfoNodeForegroundService.BROADCAST_TIER9_HALT) {
                fgsChannel?.invokeMethod("onTier9Halt", null)
            }
        }
    }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        OfoNodeForegroundService.initAndroidContext(this)
        OfoOziKeystoreEnvelope.initNative()
        OfoDeviceRinger.initNative(this)
        OfoAudioMedia.initNative(this)

        val channel = MethodChannel(flutterEngine.dartExecutor.binaryMessenger, FGS_CHANNEL)
        fgsChannel = channel

        val ble = MethodChannel(flutterEngine.dartExecutor.binaryMessenger, BLE_CHANNEL)
        bleChannel = ble
        val discovery = OfoOziBleDiscovery(this) { addr, label, pairingOpen ->
            runOnUiThread {
                bleChannel?.invokeMethod(
                    "onEndpointDiscovered",
                    mapOf("addr" to addr, "label" to label, "pairingOpen" to pairingOpen),
                )
            }
        }
        bleDiscovery = discovery
        ble.setMethodCallHandler { call, result ->
            when (call.method) {
                "isSupported" -> result.success(discovery.isSupported())
                "hasScanPermission" -> result.success(discovery.hasScanPermission())
                "hasAdvertisePermission" -> result.success(discovery.hasAdvertisePermission())
                "requiresLocationForScan" -> result.success(Build.VERSION.SDK_INT < Build.VERSION_CODES.S)
                "requestPermissions" -> {
                    val needed = discovery.requiredRuntimePermissions().filter {
                        checkSelfPermission(it) != android.content.pm.PackageManager.PERMISSION_GRANTED
                    }
                    if (needed.isEmpty()) {
                        result.success(true)
                    } else if (pendingBlePermissionResult != null) {
                        result.success(false)
                    } else {
                        pendingBlePermissionResult = result
                        requestPermissions(needed.toTypedArray(), 2001)
                    }
                }
                "startScan" -> result.success(discovery.startScan())
                "stopScan" -> {
                    discovery.stopScan()
                    result.success(true)
                }
                "startAdvertising" -> {
                    val addr = call.argument<String>("addr") ?: ""
                    val label = call.argument<String>("label") ?: ""
                    val pairingOpen = call.argument<Boolean>("pairingOpen") ?: false
                    result.success(discovery.startAdvertising(addr, label, pairingOpen))
                }
                "stopAdvertising" -> {
                    discovery.stopAdvertising()
                    result.success(true)
                }
                else -> result.notImplemented()
            }
        }

        val keystoreChannel = MethodChannel(
            flutterEngine.dartExecutor.binaryMessenger,
            KEYSTORE_CHANNEL
        )
        keystoreChannel.setMethodCallHandler { call, result ->
            when (call.method) {
                "wrap" -> {
                    val plaintext = call.argument<ByteArray>("plaintext")
                    if (plaintext == null) {
                        result.error("invalid_args", "Missing plaintext bytes.", null)
                        return@setMethodCallHandler
                    }
                    try {
                        result.success(OfoOziKeystoreEnvelope.wrap(plaintext))
                    } catch (err: Throwable) {
                        result.error("keystore_error", err.message, null)
                    } finally {
                        plaintext.fill(0)
                    }
                }
                "unwrap" -> {
                    val envelope = call.argument<ByteArray>("envelope")
                    if (envelope == null) {
                        result.error("invalid_args", "Missing envelope bytes.", null)
                        return@setMethodCallHandler
                    }
                    try {
                        result.success(OfoOziKeystoreEnvelope.unwrap(envelope))
                    } catch (err: Throwable) {
                        result.error("keystore_error", err.message, null)
                    }
                }
                "deleteKey" -> {
                    try {
                        result.success(OfoOziKeystoreEnvelope.deleteKey())
                    } catch (err: Throwable) {
                        result.error("keystore_error", err.message, null)
                    }
                }
                else -> result.notImplemented()
            }
        }

        val systemChannel = MethodChannel(
            flutterEngine.dartExecutor.binaryMessenger,
            SYSTEM_CHANNEL
        )
        val overlayChannel = MethodChannel(
            flutterEngine.dartExecutor.binaryMessenger,
            OVERLAY_CHANNEL
        )
        this.overlayChannel = overlayChannel
        pendingVoiceAction = voiceActionFromIntent(intent)
        overlayChannel.setMethodCallHandler { call, result ->
            when (call.method) {
                "consumePendingVoiceAction" -> {
                    val action = pendingVoiceAction
                    pendingVoiceAction = null
                    result.success(action)
                }
                "canDrawOverlays" -> {
                    val allowed = Build.VERSION.SDK_INT < Build.VERSION_CODES.M ||
                        Settings.canDrawOverlays(this)
                    result.success(allowed)
                }
                "requestPermission" -> {
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M && !Settings.canDrawOverlays(this)) {
                        try {
                            val intent = Intent(
                                Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
                                Uri.parse("package:$packageName")
                            )
                            startActivity(intent)
                            result.success(true)
                        } catch (_: Throwable) {
                            result.success(false)
                        }
                    } else {
                        result.success(true)
                    }
                }
                "show" -> {
                    val label = call.argument<String>("label") ?: "Ọfọ ready"
                    val listening = call.argument<Boolean>("listening") ?: false
                    val paused = call.argument<Boolean>("paused") ?: false
                    val pauseAvailable = call.argument<Boolean>("pauseAvailable") ?: false
                    val intent = Intent(this, OfoOziLiveOverlayService::class.java).apply {
                        action = OfoOziLiveOverlayService.ACTION_SHOW
                        putExtra(OfoOziLiveOverlayService.EXTRA_LABEL, label)
                        putExtra(OfoOziLiveOverlayService.EXTRA_LISTENING, listening)
                        putExtra(OfoOziLiveOverlayService.EXTRA_PAUSED, paused)
                        putExtra(OfoOziLiveOverlayService.EXTRA_PAUSE_AVAILABLE, pauseAvailable)
                    }
                    startService(intent)
                    result.success(true)
                }
                "update" -> {
                    val label = call.argument<String>("label") ?: "Ọfọ ready"
                    val listening = call.argument<Boolean>("listening") ?: false
                    val paused = call.argument<Boolean>("paused") ?: false
                    val pauseAvailable = call.argument<Boolean>("pauseAvailable") ?: false
                    val intent = Intent(this, OfoOziLiveOverlayService::class.java).apply {
                        action = OfoOziLiveOverlayService.ACTION_SET_STATE
                        putExtra(OfoOziLiveOverlayService.EXTRA_LABEL, label)
                        putExtra(OfoOziLiveOverlayService.EXTRA_LISTENING, listening)
                        putExtra(OfoOziLiveOverlayService.EXTRA_PAUSED, paused)
                        putExtra(OfoOziLiveOverlayService.EXTRA_PAUSE_AVAILABLE, pauseAvailable)
                    }
                    startService(intent)
                    result.success(true)
                }
                "hide" -> {
                    val intent = Intent(this, OfoOziLiveOverlayService::class.java).apply {
                        action = OfoOziLiveOverlayService.ACTION_HIDE
                    }
                    startService(intent)
                    result.success(true)
                }
                else -> result.notImplemented()
            }
        }
        systemChannel.setMethodCallHandler { call, result ->
            when (call.method) {
                "openAppSettings" -> {
                    try {
                        val intent = Intent(
                            Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                            Uri.fromParts("package", packageName, null)
                        ).apply {
                            addCategory(Intent.CATEGORY_DEFAULT)
                        }
                        startActivity(intent)
                        result.success(true)
                    } catch (_: Throwable) {
                        result.success(false)
                    }
                }
                "openBatteryOptimizationSettings" -> {
                    try {
                        val intent = Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS)
                        startActivity(intent)
                        result.success(true)
                    } catch (_: Throwable) {
                        try {
                            val fallback = Intent(
                                Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                                Uri.fromParts("package", packageName, null)
                            ).apply {
                                addCategory(Intent.CATEGORY_DEFAULT)
                            }
                            startActivity(fallback)
                            result.success(true)
                        } catch (_: Throwable) {
                            result.success(false)
                        }
                    }
                }
                "openSecuritySettings" -> {
                    try {
                        startActivity(Intent(Settings.ACTION_SECURITY_SETTINGS))
                        result.success(true)
                    } catch (_: Throwable) {
                        try {
                            val fallback = Intent(
                                Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                                Uri.fromParts("package", packageName, null)
                            ).apply {
                                addCategory(Intent.CATEGORY_DEFAULT)
                            }
                            startActivity(fallback)
                            result.success(true)
                        } catch (_: Throwable) {
                            result.success(false)
                        }
                    }
                }
                "updateWidget" -> {
                    val nodeName = call.argument<String>("nodeName") ?: "Ọfọ Ozi"
                    val targetName = call.argument<String>("targetName")
                    val kwsEnabled = call.argument<Boolean>("kwsEnabled")
                    val listening = call.argument<Boolean>("listening")
                    val paused = call.argument<Boolean>("paused")
                    val pauseAvailable = call.argument<Boolean>("pauseAvailable")
                    OfoOziControlWidgetProvider.updateState(
                        this,
                        nodeName,
                        targetName,
                        kwsEnabled,
                        listening,
                        paused,
                        pauseAvailable,
                    )
                    result.success(true)
                }
                "hasMicPermission" -> {
                    val granted = checkSelfPermission(android.Manifest.permission.RECORD_AUDIO) ==
                        android.content.pm.PackageManager.PERMISSION_GRANTED
                    result.success(granted)
                }
                "requestMicPermission" -> {
                    val granted = checkSelfPermission(android.Manifest.permission.RECORD_AUDIO) ==
                        android.content.pm.PackageManager.PERMISSION_GRANTED
                    if (granted) {
                        result.success(true)
                    } else if (pendingMicPermissionResult != null) {
                        result.success(false)
                    } else {
                        pendingMicPermissionResult = result
                        requestPermissions(
                            arrayOf(android.Manifest.permission.RECORD_AUDIO),
                            MIC_PERMISSION_REQUEST,
                        )
                    }
                }
                "pickVoicePack" -> {
                    if (pendingVoicePackResult != null) {
                        result.error("picker_busy", "A file picker is already open.", null)
                        return@setMethodCallHandler
                    }
                    pendingVoicePackResult = result
                    try {
                        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                            addCategory(Intent.CATEGORY_OPENABLE)
                            type = "*/*"
                            putExtra(
                                Intent.EXTRA_MIME_TYPES,
                                arrayOf(
                                    "application/zip",
                                    "application/x-zip-compressed",
                                    "application/octet-stream",
                                ),
                            )
                        }
                        @Suppress("DEPRECATION")
                        startActivityForResult(intent, PICK_VOICE_PACK_REQUEST)
                    } catch (err: Throwable) {
                        pendingVoicePackResult = null
                        result.error("picker_failed", err.message, null)
                    }
                }
                else -> result.notImplemented()
            }
        }

        val authChannel = MethodChannel(
            flutterEngine.dartExecutor.binaryMessenger,
            LOCAL_AUTH_CHANNEL
        )
        authChannel.setMethodCallHandler { call, result ->
            when (call.method) {
                "prepare" -> {
                    val challenge = call.argument<String>("challenge") ?: ""
                    result.success(OfoLocalAuth.prepareChallenge(this, challenge))
                }
                "unlock" -> {
                    OfoLocalAuth.unlock(this) { ok ->
                        runOnUiThread { result.success(ok) }
                    }
                }
                else -> result.notImplemented()
            }
        }

        channel.setMethodCallHandler { call, result ->
            when (call.method) {
                "start" -> {
                    val discoverable = call.argument<Boolean>("discoverable") ?: false
                    val intent = Intent(this, OfoNodeForegroundService::class.java).apply {
                        action = OfoNodeForegroundService.ACTION_START
                        putExtra(OfoNodeForegroundService.EXTRA_DISCOVERABLE, discoverable)
                    }
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                        startForegroundService(intent)
                    } else {
                        startService(intent)
                    }
                    result.success(true)
                }
                "stop" -> {
                    val intent = Intent(this, OfoNodeForegroundService::class.java).apply {
                        action = OfoNodeForegroundService.ACTION_STOP
                    }
                    startService(intent)
                    result.success(true)
                }
                "setDiscoverable" -> {
                    val discoverable = call.argument<Boolean>("discoverable") ?: false
                    val intent = Intent(this, OfoNodeForegroundService::class.java).apply {
                        action = OfoNodeForegroundService.ACTION_SET_DISCOVERABLE
                        putExtra(OfoNodeForegroundService.EXTRA_DISCOVERABLE, discoverable)
                    }
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && !OfoNodeForegroundService.isRunning) {
                        startForegroundService(intent)
                    } else {
                        startService(intent)
                    }
                    result.success(true)
                }
                "isRunning" -> result.success(OfoNodeForegroundService.isRunning)
                "isDiscoverable" -> result.success(OfoNodeForegroundService.isDiscoverableState)
                else -> result.notImplemented()
            }
        }

        registerHaltReceiver()
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        grantResults: IntArray,
    ) {
        if (requestCode == MIC_PERMISSION_REQUEST) {
            val pending = pendingMicPermissionResult
            pendingMicPermissionResult = null
            if (pending != null) {
                val granted = checkSelfPermission(android.Manifest.permission.RECORD_AUDIO) ==
                    android.content.pm.PackageManager.PERMISSION_GRANTED
                pending.success(granted)
            }
            return
        }
        if (requestCode == 2001) {
            val pending = pendingBlePermissionResult
            pendingBlePermissionResult = null
            if (pending != null) {
                val granted = bleDiscovery?.hasScanPermission() ?: false
                pending.success(granted)
            }
            return
        }
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        if (requestCode == PICK_VOICE_PACK_REQUEST) {
            val pending = pendingVoicePackResult
            pendingVoicePackResult = null
            if (pending == null) return
            val uri = if (resultCode == RESULT_OK) data?.data else null
            if (uri == null) {
                pending.success(null)
                return
            }
            val resolver = contentResolver
            val outFile = java.io.File(cacheDir, "picked-voice-pack.zip")
            Thread {
                try {
                    val stream = resolver.openInputStream(uri)
                    if (stream == null) {
                        runOnUiThread { pending.success(null) }
                        return@Thread
                    }
                    stream.use { input ->
                        outFile.outputStream().use { output -> input.copyTo(output) }
                    }
                    runOnUiThread { pending.success(outFile.absolutePath) }
                } catch (err: Throwable) {
                    outFile.delete()
                    runOnUiThread { pending.error("picker_copy_failed", err.message, null) }
                }
            }.start()
            return
        }
        @Suppress("DEPRECATION")
        super.onActivityResult(requestCode, resultCode, data)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        forwardVoiceAction(intent)
    }

    private fun voiceActionFromIntent(intent: Intent?): String? = when (intent?.action) {
        OfoOziControlWidgetProvider.ACTION_WIDGET_SPEAK -> "speak"
        OfoOziControlWidgetProvider.ACTION_WIDGET_TYPE -> "type"
        OfoOziControlWidgetProvider.ACTION_WIDGET_TOGGLE_PAUSE -> "toggle_pause"
        OfoOziControlWidgetProvider.ACTION_WIDGET_CANCEL -> "cancel"
        else -> null
    }

    private fun forwardVoiceAction(intent: Intent?) {
        val actionName = voiceActionFromIntent(intent) ?: return
        val channel = overlayChannel
        if (channel != null) {
            channel.invokeMethod("onVoiceAction", actionName)
        } else {
            pendingVoiceAction = actionName
        }
    }

    override fun cleanUpFlutterEngine(flutterEngine: FlutterEngine) {
        unregisterHaltReceiver()
        bleDiscovery?.stopScan()
        bleDiscovery?.stopAdvertising()
        bleDiscovery = null
        bleChannel?.setMethodCallHandler(null)
        bleChannel = null
        overlayChannel?.setMethodCallHandler(null)
        overlayChannel = null
        fgsChannel?.setMethodCallHandler(null)
        fgsChannel = null
        super.cleanUpFlutterEngine(flutterEngine)
    }

    private fun registerHaltReceiver() {
        if (haltReceiverRegistered) return
        val filter = IntentFilter(OfoNodeForegroundService.BROADCAST_TIER9_HALT)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            registerReceiver(tier9HaltReceiver, filter, Context.RECEIVER_NOT_EXPORTED)
        } else {
            @Suppress("DEPRECATION")
            registerReceiver(tier9HaltReceiver, filter)
        }
        haltReceiverRegistered = true
    }

    private fun unregisterHaltReceiver() {
        if (!haltReceiverRegistered) return
        unregisterReceiver(tier9HaltReceiver)
        haltReceiverRegistered = false
    }
}

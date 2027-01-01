package org.ofo.ofo_ozi

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaPlayer
import android.media.RingtoneManager
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.util.Log
import androidx.core.app.NotificationCompat
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Native Android `device.ring` player using `AudioAttributes.USAGE_ALARM` so find-my-device
 * rings even in silent/vibrate mode and while the Flutter UI is backgrounded.
 */
object OfoDeviceRinger {
    private const val TAG = "OfoDeviceRinger"
    private const val CHANNEL_ID = "ofo_ozi_device_ring"
    private const val CHANNEL_NAME = "Find this device"
    private const val NOTIFICATION_ID = 9004
    private const val START_TIMEOUT_SECS = 3L
    private const val RING_FINISH_SENTINEL = 0
    private const val MIN_DURATION_SECS = 1
    private const val MAX_DURATION_SECS = 60
    const val ACTION_STOP_RING = "org.ofo.ofo_ozi.ACTION_STOP_RING"

    private val mainHandler = Handler(Looper.getMainLooper())
    private val alarmAttributes: AudioAttributes = AudioAttributes.Builder()
        .setUsage(AudioAttributes.USAGE_ALARM)
        .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
        .build()

    private var appContext: Context? = null
    private var activePlayer: MediaPlayer? = null
    private var activeFocusRequest: AudioFocusRequest? = null
    private var hasLegacyFocus = false
    private var autoStopRunnable: Runnable? = null

    private external fun nativeRegisterRinger(): Boolean

    /** Loads `libofo_ffi.so` and registers this ringer with Rust before `startNode`. */
    @Synchronized
    fun initNative(context: Context): Boolean {
        appContext = context.applicationContext
        return try {
            System.loadLibrary("ofo_ffi")
            nativeRegisterRinger()
        } catch (err: Throwable) {
            Log.e(TAG, "Failed to register native device ringer", err)
            false
        }
    }

    fun start(durationSecs: Int): Boolean {
        val ctx = synchronized(this) { appContext } ?: return false
        val playOnce = durationSecs == RING_FINISH_SENTINEL
        val clampedSecs = if (playOnce) {
            MAX_DURATION_SECS
        } else {
            durationSecs.coerceIn(MIN_DURATION_SECS, MAX_DURATION_SECS)
        }

        val audioManager = ctx.getSystemService(Context.AUDIO_SERVICE) as? AudioManager
        if (audioManager == null) {
            Log.w(TAG, "AudioManager unavailable; failing closed.")
            return false
        }
        val alarmVolume = audioManager.getStreamVolume(AudioManager.STREAM_ALARM)
        val alarmMax = audioManager.getStreamMaxVolume(AudioManager.STREAM_ALARM)
        val alarmMuted = Build.VERSION.SDK_INT >= Build.VERSION_CODES.M &&
            audioManager.isStreamMute(AudioManager.STREAM_ALARM)
        if (alarmVolume <= 0 || alarmMuted) {
            Log.w(
                TAG,
                "STREAM_ALARM unusable (volume=$alarmVolume/$alarmMax, muted=$alarmMuted); failing closed.",
            )
            return false
        }
        Log.d(TAG, "STREAM_ALARM volume=$alarmVolume/$alarmMax, muted=$alarmMuted")

        val uris = listOfNotNull(
            RingtoneManager.getDefaultUri(RingtoneManager.TYPE_ALARM),
            RingtoneManager.getDefaultUri(RingtoneManager.TYPE_RINGTONE),
            RingtoneManager.getDefaultUri(RingtoneManager.TYPE_NOTIFICATION),
        ).distinct()
        if (uris.isEmpty()) {
            Log.w(TAG, "No default alarm, ringtone, or notification URI available.")
            return false
        }

        if (Looper.myLooper() == Looper.getMainLooper()) {
            Log.w(TAG, "start() must be called off the main thread to avoid blocking.")
            return false
        }

        val started = AtomicBoolean(false)
        val done = CountDownLatch(1)
        mainHandler.post {
            stopOnMain(ctx)
            tryStartCandidate(ctx, audioManager, uris, 0, clampedSecs, playOnce, started, done)
        }

        val completed = try {
            done.await(START_TIMEOUT_SECS, TimeUnit.SECONDS)
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
            false
        }
        if (!completed || !started.get()) {
            if (!completed) {
                Log.w(TAG, "Timed out waiting for MediaPlayer to start.")
                mainHandler.post { stopOnMain(ctx) }
            }
            return false
        }
        return true
    }

    fun stop() {
        val ctx = synchronized(this) { appContext } ?: return
        if (Looper.myLooper() == Looper.getMainLooper()) {
            stopOnMain(ctx)
        } else {
            mainHandler.post { stopOnMain(ctx) }
        }
    }

    private fun tryStartCandidate(
        ctx: Context,
        audioManager: AudioManager,
        uris: List<Uri>,
        index: Int,
        durationSecs: Int,
        playOnce: Boolean,
        started: AtomicBoolean,
        done: CountDownLatch,
    ) {
        if (done.count == 0L) return
        if (index >= uris.size) {
            Log.e(TAG, "All ${uris.size} candidate ringtone URIs failed to start.")
            stopOnMain(ctx)
            done.countDown()
            return
        }

        val uri = uris[index]
        var player: MediaPlayer? = null
        try {
            val mp = MediaPlayer()
            player = mp
            val settled = AtomicBoolean(false)
            mp.setAudioAttributes(alarmAttributes)
            mp.setDataSource(ctx, uri)
            mp.isLooping = !playOnce
            if (playOnce) {
                mp.setOnCompletionListener {
                    Log.d(TAG, "Ringtone finished naturally; stopping.")
                    stopOnMain(ctx)
                }
            }
            mp.setOnPreparedListener { ready ->
                if (!settled.compareAndSet(false, true)) return@setOnPreparedListener
                if (done.count == 0L) {
                    releasePlayer(ready)
                    return@setOnPreparedListener
                }
                try {
                    requestAlarmAudioFocus(audioManager)
                    ready.start()
                    activePlayer = ready
                    val stopAfterMs = if (playOnce && ready.duration > 0) {
                        minOf(ready.duration.toLong(), durationSecs * 1000L)
                    } else {
                        durationSecs * 1000L
                    }
                    val runnable = Runnable {
                        Log.d(TAG, "Auto-stop timer fired after ${stopAfterMs}ms.")
                        stopOnMain(ctx)
                    }
                    autoStopRunnable = runnable
                    mainHandler.postDelayed(runnable, stopAfterMs)
                    showRingingNotification(ctx, durationSecs, playOnce)
                    started.set(true)
                    done.countDown()
                } catch (err: Throwable) {
                    Log.e(TAG, "MediaPlayer start failed for $uri", err)
                    releasePlayer(ready)
                    abandonAlarmAudioFocus(audioManager)
                    tryStartCandidate(ctx, audioManager, uris, index + 1, durationSecs, playOnce, started, done)
                }
            }
            mp.setOnErrorListener { failed, what, extra ->
                Log.e(TAG, "MediaPlayer error for $uri (what=$what, extra=$extra)")
                if (settled.compareAndSet(false, true)) {
                    releasePlayer(failed)
                    tryStartCandidate(ctx, audioManager, uris, index + 1, durationSecs, playOnce, started, done)
                } else {
                    stopOnMain(ctx)
                }
                true
            }
            mp.prepareAsync()
        } catch (err: Throwable) {
            Log.w(TAG, "Failed to prepare URI $uri", err)
            releasePlayer(player)
            tryStartCandidate(ctx, audioManager, uris, index + 1, durationSecs, playOnce, started, done)
        }
    }

    private fun requestAlarmAudioFocus(audioManager: AudioManager) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val req = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT)
                .setAudioAttributes(alarmAttributes)
                .setOnAudioFocusChangeListener {}
                .build()
            activeFocusRequest = req
            val res = audioManager.requestAudioFocus(req)
            if (res != AudioManager.AUDIOFOCUS_REQUEST_GRANTED) {
                Log.w(TAG, "AudioFocus request returned $res")
            }
        } else {
            @Suppress("DEPRECATION")
            val res = audioManager.requestAudioFocus(
                null,
                AudioManager.STREAM_ALARM,
                AudioManager.AUDIOFOCUS_GAIN_TRANSIENT,
            )
            hasLegacyFocus = res == AudioManager.AUDIOFOCUS_REQUEST_GRANTED
        }
    }

    private fun abandonAlarmAudioFocus(audioManager: AudioManager) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            activeFocusRequest?.let { req ->
                try {
                    audioManager.abandonAudioFocusRequest(req)
                } catch (_: Throwable) {
                }
            }
            activeFocusRequest = null
        } else if (hasLegacyFocus) {
            @Suppress("DEPRECATION")
            try {
                audioManager.abandonAudioFocus(null)
            } catch (_: Throwable) {
            }
            hasLegacyFocus = false
        }
    }

    private fun releasePlayer(player: MediaPlayer?) {
        if (player == null) return
        try {
            player.stop()
        } catch (_: Throwable) {
        }
        try {
            player.release()
        } catch (_: Throwable) {
        }
    }

    private fun stopOnMain(ctx: Context) {
        autoStopRunnable?.let { mainHandler.removeCallbacks(it) }
        autoStopRunnable = null
        val player = activePlayer
        activePlayer = null
        releasePlayer(player)
        val audioManager = ctx.getSystemService(Context.AUDIO_SERVICE) as? AudioManager
        if (audioManager != null) {
            abandonAlarmAudioFocus(audioManager)
        }
        val nm = ctx.getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager
        nm?.cancel(NOTIFICATION_ID)
    }

    private fun showRingingNotification(ctx: Context, durationSecs: Int, playOnce: Boolean) {
        val nm = ctx.getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager ?: return
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val channel = NotificationChannel(
                CHANNEL_ID,
                CHANNEL_NAME,
                NotificationManager.IMPORTANCE_HIGH
            ).apply {
                description = "Alerts shown while ringing this device."
                setSound(null, null)
            }
            nm.createNotificationChannel(channel)
        }
        val stopIntent = Intent(ctx, OfoDeviceRingStopReceiver::class.java).apply {
            action = ACTION_STOP_RING
        }
        val flags = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        } else {
            PendingIntent.FLAG_UPDATE_CURRENT
        }
        val stopPending = PendingIntent.getBroadcast(ctx, 108, stopIntent, flags)
        val contentText = if (playOnce) {
            "Playing alarm until finished (up to $durationSecs s)."
        } else {
            "Playing alarm for up to $durationSecs s."
        }
        val notification = NotificationCompat.Builder(ctx, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_ofo)
            .setContentTitle("Ringing this device")
            .setContentText(contentText)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setCategory(NotificationCompat.CATEGORY_ALARM)
            .setOngoing(true)
            .addAction(0, "Stop", stopPending)
            .build()
        nm.notify(NOTIFICATION_ID, notification)
    }
}

class OfoDeviceRingStopReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action == OfoDeviceRinger.ACTION_STOP_RING) {
            OfoDeviceRinger.stop()
        }
    }
}

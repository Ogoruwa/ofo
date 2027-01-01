package org.ofo.ofo_ozi

import android.content.Context
import android.media.AudioManager
import android.os.Build
import android.util.Log
import android.view.KeyEvent
import kotlin.math.roundToInt

/**
 * Native Android volume/mute and global media transport bridge powered by `AudioManager`.
 *
 * Works directly from Rust via JNI even while the Flutter UI is backgrounded.
 */
object OfoAudioMedia {
    private const val TAG = "OfoAudioMedia"
    private var appContext: Context? = null

    private external fun nativeRegisterAudioMedia(): Boolean

    /** Loads `libofo_ffi.so` and registers this audio/media controller with Rust before `startNode`. */
    @Synchronized
    fun initNative(context: Context): Boolean {
        appContext = context.applicationContext
        return try {
            System.loadLibrary("ofo_ffi")
            nativeRegisterAudioMedia()
        } catch (err: Throwable) {
            Log.e(TAG, "Failed to register native audio/media bridge", err)
            false
        }
    }

    private fun audioManager(): AudioManager? =
        appContext?.getSystemService(Context.AUDIO_SERVICE) as? AudioManager

    fun setMuted(muted: Boolean): Boolean {
        val am = audioManager() ?: return false
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.LOLLIPOP && am.isVolumeFixed) {
            Log.w(TAG, "Device has fixed volume; cannot mute/unmute STREAM_MUSIC.")
            return false
        }
        return try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                val direction = if (muted) AudioManager.ADJUST_MUTE else AudioManager.ADJUST_UNMUTE
                am.adjustStreamVolume(AudioManager.STREAM_MUSIC, direction, 0)
                val isMuted = am.isStreamMute(AudioManager.STREAM_MUSIC)
                if (isMuted != muted) {
                    Log.w(TAG, "STREAM_MUSIC mute change did not take effect (requested=$muted, actual=$isMuted).")
                    return false
                }
            } else {
                @Suppress("DEPRECATION")
                am.setStreamMute(AudioManager.STREAM_MUSIC, muted)
            }
            true
        } catch (err: Throwable) {
            Log.e(TAG, "setMuted($muted) failed", err)
            false
        }
    }

    fun setVolumePercent(percent: Int): Boolean {
        val am = audioManager() ?: return false
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.LOLLIPOP && am.isVolumeFixed) {
            Log.w(TAG, "Device has fixed volume; cannot set STREAM_MUSIC volume.")
            return false
        }
        return try {
            val max = am.getStreamMaxVolume(AudioManager.STREAM_MUSIC)
            if (max <= 0) return false
            val target = ((percent.coerceIn(0, 100) / 100.0) * max).roundToInt().coerceIn(0, max)
            val before = am.getStreamVolume(AudioManager.STREAM_MUSIC)
            am.setStreamVolume(AudioManager.STREAM_MUSIC, target, 0)
            val after = am.getStreamVolume(AudioManager.STREAM_MUSIC)
            if (after != target) {
                Log.w(TAG, "setVolumePercent($percent) did not take effect (before=$before, target=$target, after=$after/$max).")
                return false
            }
            true
        } catch (err: Throwable) {
            Log.e(TAG, "setVolumePercent($percent) failed", err)
            false
        }
    }

    fun stepVolumePercent(delta: Int): Boolean {
        val am = audioManager() ?: return false
        if (delta == 0) return true
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.LOLLIPOP && am.isVolumeFixed) {
            Log.w(TAG, "Device has fixed volume; cannot step STREAM_MUSIC volume.")
            return false
        }
        return try {
            val max = am.getStreamMaxVolume(AudioManager.STREAM_MUSIC)
            if (max <= 0) return false
            val current = am.getStreamVolume(AudioManager.STREAM_MUSIC)
            val rawStep = ((delta.coerceIn(-100, 100) / 100.0) * max).roundToInt()
            // Ensure small deltas (e.g. +5% on a 15-step device) still move by at least one step.
            val step = if (rawStep != 0) rawStep else if (delta > 0) 1 else -1
            val next = (current + step).coerceIn(0, max)
            am.setStreamVolume(AudioManager.STREAM_MUSIC, next, 0)
            val after = am.getStreamVolume(AudioManager.STREAM_MUSIC)
            if (after != next) {
                Log.w(TAG, "stepVolumePercent($delta) did not take effect (before=$current, target=$next, after=$after/$max).")
                return false
            }
            true
        } catch (err: Throwable) {
            Log.e(TAG, "stepVolumePercent($delta) failed", err)
            false
        }
    }

    fun mediaAction(action: String): Boolean {
        val am = audioManager() ?: return false
        val keyCode = when (action) {
            "play" -> KeyEvent.KEYCODE_MEDIA_PLAY
            "pause" -> KeyEvent.KEYCODE_MEDIA_PAUSE
            "next" -> KeyEvent.KEYCODE_MEDIA_NEXT
            "previous" -> KeyEvent.KEYCODE_MEDIA_PREVIOUS
            else -> return false
        }
        return try {
            am.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, keyCode))
            am.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_UP, keyCode))
            true
        } catch (_: Throwable) {
            false
        }
    }
}

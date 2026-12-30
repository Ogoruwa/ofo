package org.ofo.ofo_ozi

import android.app.Service
import android.content.Intent
import android.graphics.Color
import android.graphics.PixelFormat
import android.graphics.drawable.GradientDrawable
import android.os.Build
import android.os.IBinder
import android.provider.Settings
import android.util.TypedValue
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.WindowManager
import android.widget.LinearLayout
import android.widget.TextView

/**
 * Lightweight, draggable floating pill overlay shown when opt-in wake-word (KWS)
 * listening is enabled on Android (Gemini Live–style indicator).
 *
 * Strictly display/shortcut-only: never uses `AccessibilityService` and never reads
 * screen contents. Requires explicit `SYSTEM_ALERT_WINDOW` user consent.
 */
class OfoOziLiveOverlayService : Service() {

    companion object {
        const val ACTION_SHOW = "org.ofo.ofo_ozi.overlay.SHOW"
        const val ACTION_HIDE = "org.ofo.ofo_ozi.overlay.HIDE"
        const val ACTION_SET_STATE = "org.ofo.ofo_ozi.overlay.SET_STATE"
        const val EXTRA_LABEL = "label"
        const val EXTRA_LISTENING = "listening"
        const val EXTRA_PAUSED = "paused"
        const val EXTRA_PAUSE_AVAILABLE = "pause_available"

        @Volatile
        var isShowing: Boolean = false
            private set
    }

    private var windowManager: WindowManager? = null
    private var overlayView: LinearLayout? = null
    private var dotView: View? = null
    private var labelView: TextView? = null
    private var pauseButton: TextView? = null
    private var cancelButton: TextView? = null
    private var params: WindowManager.LayoutParams? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_HIDE -> {
                removeOverlay()
                stopSelf()
                return START_NOT_STICKY
            }
            ACTION_SET_STATE -> {
                val label = intent.getStringExtra(EXTRA_LABEL) ?: "Listening"
                val listening = intent.getBooleanExtra(EXTRA_LISTENING, false)
                val paused = intent.getBooleanExtra(EXTRA_PAUSED, false)
                val pauseAvailable = intent.getBooleanExtra(EXTRA_PAUSE_AVAILABLE, false)
                updateOverlayState(label, listening, paused, pauseAvailable)
                return START_STICKY
            }
            ACTION_SHOW, null -> {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M && !Settings.canDrawOverlays(this)) {
                    stopSelf()
                    return START_NOT_STICKY
                }
                val label = intent?.getStringExtra(EXTRA_LABEL) ?: "Ọfọ ready"
                val listening = intent?.getBooleanExtra(EXTRA_LISTENING, false) ?: false
                val paused = intent?.getBooleanExtra(EXTRA_PAUSED, false) ?: false
                val pauseAvailable = intent?.getBooleanExtra(EXTRA_PAUSE_AVAILABLE, false) ?: false
                ensureOverlay()
                updateOverlayState(label, listening, paused, pauseAvailable)
                return START_STICKY
            }
            else -> return START_NOT_STICKY
        }
    }

    override fun onDestroy() {
        removeOverlay()
        super.onDestroy()
    }

    private fun dp(value: Int): Int {
        return TypedValue.applyDimension(
            TypedValue.COMPLEX_UNIT_DIP,
            value.toFloat(),
            resources.displayMetrics
        ).toInt()
    }

    private fun ensureOverlay() {
        if (overlayView != null) return
        val wm = getSystemService(WINDOW_SERVICE) as? WindowManager ?: return
        windowManager = wm

        val pillBg = GradientDrawable().apply {
            shape = GradientDrawable.RECTANGLE
            cornerRadius = dp(24).toFloat()
            setColor(Color.parseColor("#E61C1C1B"))
            setStroke(dp(1), Color.parseColor("#E5A93C"))
        }

        val pauseBtn = TextView(this).apply {
            text = "⏸"
            setTextColor(Color.parseColor("#F1EEE8"))
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
            setPadding(dp(2), 0, dp(8), 0)
            contentDescription = "Pause or resume listening"
            visibility = View.GONE
            setOnClickListener {
                dispatchVoiceAction(OfoOziControlWidgetProvider.ACTION_WIDGET_TOGGLE_PAUSE)
            }
        }
        pauseButton = pauseBtn

        val dot = View(this).apply {
            layoutParams = LinearLayout.LayoutParams(dp(10), dp(10)).apply {
                marginEnd = dp(8)
            }
            background = GradientDrawable().apply {
                shape = GradientDrawable.OVAL
                setColor(Color.parseColor("#E5A93C"))
            }
        }
        dotView = dot

        val label = TextView(this).apply {
            text = "Ọfọ ready"
            setTextColor(Color.parseColor("#F1EEE8"))
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            ).apply {
                marginEnd = dp(10)
            }
        }
        labelView = label

        val cancelBtn = TextView(this).apply {
            text = "Cancel"
            setTextColor(Color.parseColor("#E5A93C"))
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
            setPadding(dp(4), 0, dp(8), 0)
            contentDescription = "Cancel active listening"
            visibility = View.GONE
            setOnClickListener {
                dispatchVoiceAction(OfoOziControlWidgetProvider.ACTION_WIDGET_CANCEL)
            }
        }
        cancelButton = cancelBtn

        val closeBtn = TextView(this).apply {
            text = "✕"
            setTextColor(Color.parseColor("#A8A29A"))
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
            setPadding(dp(4), 0, dp(2), 0)
            contentDescription = "Hide overlay"
            setOnClickListener {
                removeOverlay()
                stopSelf()
            }
        }

        val container = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            background = pillBg
            setPadding(dp(14), dp(9), dp(12), dp(9))
            elevation = dp(8).toFloat()
            addView(pauseBtn)
            addView(dot)
            addView(label)
            addView(cancelBtn)
            addView(closeBtn)
        }

        val overlayType = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY
        } else {
            @Suppress("DEPRECATION")
            WindowManager.LayoutParams.TYPE_PHONE
        }

        val lp = WindowManager.LayoutParams(
            WindowManager.LayoutParams.WRAP_CONTENT,
            WindowManager.LayoutParams.WRAP_CONTENT,
            overlayType,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
            PixelFormat.TRANSLUCENT
        ).apply {
            gravity = Gravity.TOP or Gravity.CENTER_HORIZONTAL
            y = dp(48)
        }
        params = lp

        var startX = 0
        var startY = 0
        var touchX = 0f
        var touchY = 0f
        var moved = false

        container.setOnTouchListener { _, event ->
            when (event.action) {
                MotionEvent.ACTION_DOWN -> {
                    startX = lp.x
                    startY = lp.y
                    touchX = event.rawX
                    touchY = event.rawY
                    moved = false
                    true
                }
                MotionEvent.ACTION_MOVE -> {
                    val dx = (event.rawX - touchX).toInt()
                    val dy = (event.rawY - touchY).toInt()
                    if (kotlin.math.abs(dx) > 6 || kotlin.math.abs(dy) > 6) {
                        moved = true
                        lp.x = startX + dx
                        lp.y = startY + dy
                        wm.updateViewLayout(container, lp)
                    }
                    true
                }
                MotionEvent.ACTION_UP -> {
                    if (!moved) {
                        val openIntent = Intent(this, MainActivity::class.java).apply {
                            flags = Intent.FLAG_ACTIVITY_NEW_TASK or
                                Intent.FLAG_ACTIVITY_SINGLE_TOP or
                                Intent.FLAG_ACTIVITY_CLEAR_TOP
                        }
                        startActivity(openIntent)
                    }
                    true
                }
                else -> false
            }
        }

        try {
            wm.addView(container, lp)
            overlayView = container
            isShowing = true
        } catch (_: Throwable) {
            overlayView = null
            isShowing = false
            stopSelf()
        }
    }

    private fun dispatchVoiceAction(action: String) {
        val intent = Intent(this, MainActivity::class.java).apply {
            this.action = action
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or
                Intent.FLAG_ACTIVITY_SINGLE_TOP or
                Intent.FLAG_ACTIVITY_CLEAR_TOP
        }
        startActivity(intent)
    }

    private fun updateOverlayState(
        label: String,
        listening: Boolean,
        paused: Boolean = false,
        pauseAvailable: Boolean = false,
    ) {
        labelView?.text = label
        val color = if (listening) Color.parseColor("#E5A93C") else Color.parseColor("#A8A29A")
        (dotView?.background as? GradientDrawable)?.setColor(color)
        (overlayView?.background as? GradientDrawable)?.setStroke(
            dp(1),
            if (listening) Color.parseColor("#E5A93C") else Color.parseColor("#3D3B37")
        )
        pauseButton?.apply {
            text = if (paused) "▶" else "⏸"
            contentDescription = if (paused) "Resume listening" else "Pause listening"
            visibility = if (pauseAvailable) View.VISIBLE else View.GONE
        }
        cancelButton?.visibility = if (listening) View.VISIBLE else View.GONE
    }

    private fun removeOverlay() {
        val view = overlayView ?: return
        try {
            windowManager?.removeView(view)
        } catch (_: Throwable) {
        }
        overlayView = null
        dotView = null
        labelView = null
        pauseButton = null
        cancelButton = null
        params = null
        isShowing = false
    }
}

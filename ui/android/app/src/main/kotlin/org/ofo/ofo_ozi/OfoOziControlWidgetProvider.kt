package org.ofo.ofo_ozi

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.os.Build
import android.view.View
import android.widget.RemoteViews

/**
 * Ọfọ Ozi Android home-screen widget providing:
 * - Current node name and active target display (synced via [updateState]).
 * - One-tap **Speak** (`ACTION_WIDGET_SPEAK`) and **Type** (`ACTION_WIDGET_TYPE`) shortcuts.
 * - One-tap Tier 9 **Halt** routed directly to [OfoNodeForegroundService.ACTION_TIER9_HALT]
 *   (engages `nativeTriggerLocalHalt()` without waking the Flutter/Dart UI engine).
 */
class OfoOziControlWidgetProvider : AppWidgetProvider() {

    override fun onUpdate(
        context: Context,
        appWidgetManager: AppWidgetManager,
        appWidgetIds: IntArray
    ) {
        for (appWidgetId in appWidgetIds) {
            updateWidget(context, appWidgetManager, appWidgetId)
        }
    }

    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action == ACTION_WIDGET_TOGGLE_KWS) {
            val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            val nextEnabled = !prefs.getBoolean(KEY_KWS_ENABLED, false)
            prefs.edit().putBoolean(KEY_KWS_ENABLED, nextEnabled).apply()

            if (nextEnabled) {
                if (Build.VERSION.SDK_INT < Build.VERSION_CODES.M || android.provider.Settings.canDrawOverlays(context)) {
                    val overlayIntent = Intent(context, OfoOziLiveOverlayService::class.java).apply {
                        action = OfoOziLiveOverlayService.ACTION_SHOW
                        putExtra(OfoOziLiveOverlayService.EXTRA_LABEL, "Ọfọ ready")
                    }
                    context.startService(overlayIntent)
                }
            } else {
                val overlayIntent = Intent(context, OfoOziLiveOverlayService::class.java).apply {
                    action = OfoOziLiveOverlayService.ACTION_HIDE
                }
                context.startService(overlayIntent)
            }

            val manager = AppWidgetManager.getInstance(context)
            val component = ComponentName(context, OfoOziControlWidgetProvider::class.java)
            for (id in manager.getAppWidgetIds(component)) {
                updateWidget(context, manager, id)
            }
            return
        }
        super.onReceive(context, intent)
    }

    companion object {
        const val ACTION_WIDGET_SPEAK = "org.ofo.ofo_ozi.action.WIDGET_SPEAK"
        const val ACTION_WIDGET_TYPE = "org.ofo.ofo_ozi.action.WIDGET_TYPE"
        const val ACTION_WIDGET_TOGGLE_KWS = "org.ofo.ofo_ozi.action.WIDGET_TOGGLE_KWS"
        const val ACTION_WIDGET_TOGGLE_PAUSE = "org.ofo.ofo_ozi.action.WIDGET_TOGGLE_PAUSE"
        const val ACTION_WIDGET_CANCEL = "org.ofo.ofo_ozi.action.WIDGET_CANCEL"

        private const val PREFS_NAME = "ofo_widget_prefs"
        private const val KEY_NODE_NAME = "node_name"
        private const val KEY_TARGET_NAME = "target_name"
        private const val KEY_KWS_ENABLED = "kws_enabled"
        private const val KEY_LISTENING = "listening"
        private const val KEY_PAUSED = "paused"
        private const val KEY_PAUSE_AVAILABLE = "pause_available"

        fun updateState(
            context: Context,
            nodeName: String,
            targetName: String?,
            kwsEnabled: Boolean? = null,
            listening: Boolean? = null,
            paused: Boolean? = null,
            pauseAvailable: Boolean? = null,
        ) {
            val editor = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .edit()
                .putString(KEY_NODE_NAME, nodeName.ifBlank { "unknown" })
                .putString(KEY_TARGET_NAME, targetName?.takeIf { it.isNotBlank() })
            if (kwsEnabled != null) {
                editor.putBoolean(KEY_KWS_ENABLED, kwsEnabled)
            }
            if (listening != null) {
                editor.putBoolean(KEY_LISTENING, listening)
            }
            if (paused != null) {
                editor.putBoolean(KEY_PAUSED, paused)
            }
            if (pauseAvailable != null) {
                editor.putBoolean(KEY_PAUSE_AVAILABLE, pauseAvailable)
            }
            editor.apply()

            val manager = AppWidgetManager.getInstance(context)
            val component = ComponentName(context, OfoOziControlWidgetProvider::class.java)
            val ids = manager.getAppWidgetIds(component)
            for (id in ids) {
                updateWidget(context, manager, id)
            }
        }

        private fun updateWidget(
            context: Context,
            appWidgetManager: AppWidgetManager,
            appWidgetId: Int
        ) {
            val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            val nodeName = prefs.getString(KEY_NODE_NAME, "unknown") ?: "unknown"
            val targetName = prefs.getString(KEY_TARGET_NAME, null)
            val kwsEnabled = prefs.getBoolean(KEY_KWS_ENABLED, false)
            val listening = prefs.getBoolean(KEY_LISTENING, false)
            val paused = prefs.getBoolean(KEY_PAUSED, false)
            val pauseAvailable = prefs.getBoolean(KEY_PAUSE_AVAILABLE, false)
            val targetLabel = if (targetName.isNullOrBlank()) {
                "No active target"
            } else {
                "Target · $targetName"
            }

            val flags = PendingIntent.FLAG_UPDATE_CURRENT or
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) PendingIntent.FLAG_IMMUTABLE else 0

            val openIntent = Intent(context, MainActivity::class.java).apply {
                this.flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            }
            val openPending = PendingIntent.getActivity(context, 100, openIntent, flags)

            val speakIntent = Intent(context, MainActivity::class.java).apply {
                action = ACTION_WIDGET_SPEAK
                this.flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            }
            val speakPending = PendingIntent.getActivity(context, 102, speakIntent, flags)

            val typeIntent = Intent(context, MainActivity::class.java).apply {
                action = ACTION_WIDGET_TYPE
                this.flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            }
            val typePending = PendingIntent.getActivity(context, 103, typeIntent, flags)

            val pauseIntent = Intent(context, MainActivity::class.java).apply {
                action = ACTION_WIDGET_TOGGLE_PAUSE
                this.flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            }
            val pausePending = PendingIntent.getActivity(context, 105, pauseIntent, flags)

            val cancelIntent = Intent(context, MainActivity::class.java).apply {
                action = ACTION_WIDGET_CANCEL
                this.flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            }
            val cancelPending = PendingIntent.getActivity(context, 106, cancelIntent, flags)

            val kwsIntent = Intent(context, OfoOziControlWidgetProvider::class.java).apply {
                action = ACTION_WIDGET_TOGGLE_KWS
            }
            val kwsPending = PendingIntent.getBroadcast(context, 104, kwsIntent, flags)

            val haltIntent = Intent(context, OfoNodeForegroundService::class.java).apply {
                action = OfoNodeForegroundService.ACTION_TIER9_HALT
            }
            val haltPending = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                PendingIntent.getForegroundService(context, 101, haltIntent, flags)
            } else {
                PendingIntent.getService(context, 101, haltIntent, flags)
            }

            val speakText = when {
                listening -> "Listening"
                paused -> "Paused"
                else -> "Speak"
            }

            val views = RemoteViews(context.packageName, R.layout.ofo_ozi_control_widget).apply {
                setTextViewText(R.id.widget_node_name, nodeName)
                setTextViewText(R.id.widget_target_name, targetLabel)
                setTextViewText(R.id.widget_kws_button, if (kwsEnabled) "KWS on" else "KWS off")
                setTextColor(
                    R.id.widget_kws_button,
                    android.graphics.Color.parseColor(if (kwsEnabled) "#E5A93C" else "#A8A29A"),
                )
                setTextViewText(R.id.widget_speak_button, speakText)
                setTextViewText(R.id.widget_pause_button, if (paused) "Resume" else "Pause")
                setViewVisibility(
                    R.id.widget_pause_button,
                    if (pauseAvailable) View.VISIBLE else View.GONE,
                )
                setViewVisibility(
                    R.id.widget_cancel_button,
                    if (listening) View.VISIBLE else View.GONE,
                )
                setViewVisibility(
                    R.id.widget_type_button,
                    if (listening) View.GONE else View.VISIBLE,
                )
                setOnClickPendingIntent(R.id.widget_open_button, openPending)
                setOnClickPendingIntent(R.id.widget_kws_button, kwsPending)
                setOnClickPendingIntent(R.id.widget_pause_button, pausePending)
                setOnClickPendingIntent(R.id.widget_speak_button, speakPending)
                setOnClickPendingIntent(R.id.widget_type_button, typePending)
                setOnClickPendingIntent(R.id.widget_cancel_button, cancelPending)
                setOnClickPendingIntent(R.id.widget_halt_button, haltPending)
            }
            appWidgetManager.updateAppWidget(appWidgetId, views)
        }
    }
}

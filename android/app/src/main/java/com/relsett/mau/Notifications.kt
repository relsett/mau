package com.relsett.mau

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import org.json.JSONObject

/**
 * One notification as a computer sealed it (host/src/push.rs `alert_request`): what the agent
 * said, about which session, on which computer (`host`, 16 hex: whose key opened it).
 */
data class Alert(val title: String, val body: String, val session: String, val host: String, val checkQuestion: Boolean = false) {
    /** One notification per session: a newer one takes the place of the one before (APNs' collapse id on iOS). */
    val tag: String get() = "$host/$session"

    companion object {
        /** The sealed part opened. Null if it is not what a computer seals. */
        fun from(plain: ByteArray, host: String): Alert? {
            val o = runCatching { JSONObject(String(plain, Charsets.UTF_8)) }.getOrNull() ?: return null
            return Alert(o.optString("title").ifEmpty { "Mau" }, o.optString("body"), o.optString("session"), host, o.optJSONObject("data")?.optBoolean("checkQuestion") == true)
        }
    }
}

/**
 * Shows alerts (ios/Notify/NotificationService.swift): the opened title and text, one per
 * session; a tap opens the session. Nothing is shown of a push no key here opens.
 */
object Notifications {
    const val CHANNEL = "agents"
    const val EXTRA_SESSION = "mau.session"
    const val EXTRA_QUESTION = "mau.checkQuestion"
    const val EXTRA_HOST = "mau.host"
    /**
     * What a notification opens: `MainActivity` under a name only this app can start (not
     * exported), so another app cannot open a session screen by asking for one.
     */
    const val OPEN = "com.relsett.mau.FromNotification"

    fun channel(context: Context) {
        val channel = NotificationChannel(CHANNEL, context.getString(R.string.notifications_channel), NotificationManager.IMPORTANCE_HIGH)
        context.getSystemService(NotificationManager::class.java)?.createNotificationChannel(channel)
    }

    fun show(context: Context, alert: Alert) {
        channel(context)
        val open = Intent().setComponent(ComponentName(context, OPEN))
            .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
            .putExtra(EXTRA_SESSION, alert.session)
            .putExtra(EXTRA_HOST, alert.host)
            .putExtra(EXTRA_QUESTION, alert.checkQuestion)
        val tap = PendingIntent.getActivity(context, alert.tag.hashCode(), open, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        // On a lock screen set to hide what notifications say: only that Mau has news.
        val public = NotificationCompat.Builder(context, CHANNEL)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle("Mau")
            .build()
        val n = NotificationCompat.Builder(context, CHANNEL)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle(alert.title)
            .setContentText(alert.body)
            .setStyle(NotificationCompat.BigTextStyle().bigText(alert.body))
            .setCategory(NotificationCompat.CATEGORY_MESSAGE)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setPublicVersion(public)
            .setAutoCancel(true)
            .setContentIntent(tap)
            .build()
        // Without the permission (or with Mau's notifications off) it is not shown, and not an error.
        runCatching { NotificationManagerCompat.from(context).notify(alert.tag, 1, n) }
    }
}

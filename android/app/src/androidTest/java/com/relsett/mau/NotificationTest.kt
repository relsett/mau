package com.relsett.mau

import android.Manifest
import android.app.NotificationManager
import android.content.Intent
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * A notification as `MauMessagingService` shows one once it has opened what a computer sealed
 * (the opening itself: `PushTest`), against the demo with a second computer (MAU_DEMO_HOSTS):
 * what it says, and that a tap opens its session on its computer. Pushes through FCM itself
 * are checked by hand (FEATURES.md).
 */
@RunWith(AndroidJUnit4::class)
class NotificationTest {
    @get:Rule val compose = createEmptyComposeRule()
    @get:Rule val notify: GrantPermissionRule = GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS)

    private val demo = arrayOf("MAU_DEMO" to "1", "MAU_DEMO_HOSTS" to "1")
    /** The demo's second computer (`AppModel.DEMO_HOST_TICKET`) and one of its sessions. */
    private val server = "5e7e5e7e5e7e5e7e"
    private val session = "~$server~tmux:%2"
    private val manager get() = Ui.context.getSystemService(NotificationManager::class.java)

    /** The notification up for `alert`'s session, once it is (posting takes a moment), saying `body`. */
    private fun posted(alert: Alert): android.service.notification.StatusBarNotification? {
        val until = System.currentTimeMillis() + 5_000
        while (System.currentTimeMillis() < until) {
            manager.activeNotifications.firstOrNull {
                it.tag == alert.tag && it.notification.extras.getCharSequence("android.text")?.toString() == alert.body
            }?.let { return it }
            Thread.sleep(50)
        }
        return null
    }

    /** The demo is up with its second computer (whatever tab the list was left on by tests before). */
    private fun ready() = compose.waitUntil(10_000) {
        runCatching { Ui.model(*demo) { m -> m.extras.value.any { it.host == server } } }.getOrDefault(false)
    }

    @Test fun showsWhatTheComputerSaidAndATapOpensItsSession() {
        Ui.launch(*demo).use {
            ready()
            val alert = Alert("Rotate the TLS certificates · ops", "Done: all four renewed.", "tmux:%2", server)
            Notifications.show(Ui.context, alert)
            val n = posted(alert)
            assertNotNull("the notification is up", n)
            val extras = n!!.notification.extras
            assertEquals("Rotate the TLS certificates · ops", extras.getString("android.title"))
            assertEquals("Done: all four renewed.", extras.getCharSequence("android.text").toString())
            assertEquals(Notifications.CHANNEL, n.notification.channelId)
            val channel = manager.getNotificationChannel(Notifications.CHANNEL)
            assertEquals(Ui.string(R.string.notifications_channel), channel.name)
            assertEquals(NotificationManager.IMPORTANCE_HIGH, channel.importance)

            // A newer one about the same session takes its place.
            val newer = alert.copy(body = "Needs your answer")
            Notifications.show(Ui.context, newer)
            assertNotNull(posted(newer))
            assertEquals(1, manager.activeNotifications.count { it.tag == alert.tag })

            // Its session is on screen now: the next one stays quiet.
            posted(newer)!!.notification.contentIntent.send()
            // Through the compose rule: its clock runs the frames that navigate.
            compose.waitUntil(10_000) { Ui.model(*demo) { it.visible } == session }
            assertTrue((Ui.context.applicationContext as MauApplication).onScreen(alert))
            assertFalse("another session's is shown", (Ui.context.applicationContext as MauApplication).onScreen(alert.copy(session = "tmux:%1")))

            // A screen over it (here a subagent's): the session is no longer what shows, and a tap brings it back on top.
            Ui.model(*demo) { it.toOpen.value = listOf("$session#toolu_demo") }
            compose.waitUntil(10_000) { Ui.model(*demo) { it.onTop } == "$session#toolu_demo" }
            assertFalse((Ui.context.applicationContext as MauApplication).onScreen(alert))
            Notifications.show(Ui.context, alert)
            posted(alert)!!.notification.contentIntent.send()
            compose.waitUntil(10_000) { Ui.model(*demo) { it.onTop } == session }
            manager.cancel(alert.tag, 1)
        }
    }

    /** Another app asking for the screen with a notification's extras opens nothing: only the app's own notifications can. */
    @Test fun onlyItsOwnNotificationsOpenASession() {
        Ui.launch(*demo).use { scenario ->
            ready()
            val intent = Intent(Ui.context, MainActivity::class.java)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
                .putExtra(Notifications.EXTRA_SESSION, "tmux:%2")
                .putExtra(Notifications.EXTRA_HOST, server)
            for ((k, v) in demo) intent.putExtra(k, v)
            scenario.onActivity { it.startActivity(intent) }
            InstrumentationRegistry.getInstrumentation().waitForIdleSync()
            Thread.sleep(1000)
            assertNull(Ui.model(*demo) { it.visible })
        }
    }
}

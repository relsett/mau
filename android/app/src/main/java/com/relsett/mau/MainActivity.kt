package com.relsett.mau

import android.Manifest
import android.content.Intent
import android.content.res.Configuration
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import com.relsett.mau.ui.MauRoot
import com.relsett.mau.ui.MauTheme
import kotlinx.coroutines.launch

class MainActivity : ComponentActivity() {
    private lateinit var model: AppModel

    /** Whether Mau may notify (Android 13+); whatever the answer, the computers get the token only if it may. */
    private val askNotifications = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        Telemetry.shared.track(Telemetry.Event.NotificationsPermission(granted))
        model.refreshPush()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        model = (application as MauApplication).model(Launch.from(intent), fresh = savedInstanceState == null)
        setContent {
            MauTheme { MauRoot(model) }
        }
        if (savedInstanceState == null) {
            openFromNotification(intent)
            RuStore.proceed(intent, dark())
        }
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                model.askNotifications.collect { ask ->
                    if (!ask || Build.VERSION.SDK_INT < 33) return@collect
                    model.askingNotifications()
                    askNotifications.launch(Manifest.permission.POST_NOTIFICATIONS)
                }
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        // Not kept as the activity's intent: a screen made again later is the one launched, not the notification's.
        openFromNotification(intent)
        RuStore.proceed(intent, dark())
    }

    private fun dark() = resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES

    /** A notification tapped: its session (only from this app's own notifications, see `Notifications.OPEN`). */
    private fun openFromNotification(intent: Intent?) {
        if (intent?.component?.className != Notifications.OPEN) return
        // Brought back from Recents, the task's first intent is that old notification's: not a tap.
        if (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return
        val session = intent.getStringExtra(Notifications.EXTRA_SESSION) ?: return
        val host = intent.getStringExtra(Notifications.EXTRA_HOST) ?: return
        model.openFromNotification(host, session, intent.getBooleanExtra(Notifications.EXTRA_QUESTION, false))
    }

    override fun onResume() {
        super.onResume()
        (application as MauApplication).inFront = true
        model.list.inFront = true
        model.list.visible?.let(model::markSeen)
        val voice = Voice.get(this)
        model.appeared(voice.settings.engine.value)
        model.wake()
        voice.foreground(model.demo.value ?: model)
    }

    override fun onPause() {
        super.onPause()
        (application as MauApplication).inFront = false
        model.list.inFront = false
    }

    override fun onStop() {
        super.onStop()
        model.didEnterBackground()
    }
}

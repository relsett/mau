package com.relsett.mau

import android.app.Application

/** Holds the app's one `AppModel`: it outlives the screen (rotation, the app in the background). */
class MauApplication : Application() {
    // Read by the messaging service's thread too.
    @Volatile private var model: AppModel? = null
    private var launch: Launch? = null
    /** The screen is in front (`MainActivity` between onResume and onPause). */
    @Volatile var inFront = false

    override fun onCreate() {
        super.onCreate()
        CoreContext.start(this)
        Push.start(this)
    }

    /** FCM gave this phone a new token: the computers get it. */
    fun pushToken(token: String) {
        model?.pushTokenChanged(token)
    }

    /** Whether `alert`'s session is on screen now: then it says nothing (iOS's willPresent). */
    fun onScreen(alert: Alert): Boolean {
        val m = model ?: return false
        return inFront && m.notificationTarget(alert.host, alert.session)?.let { it == m.visible } == true
    }

    /** The model the screen uses now, if it was started with `launch` (tests read it, never make one). */
    fun current(launch: Launch): AppModel? = model.takeIf { launch == this.launch }

    /**
     * The model for a screen started with `launch`. `fresh`: a new start of the screen, not one
     * brought back. A test's launch gets a model of its own each time it starts the screen; a
     * plain launch after a test's gets the kept one again.
     */
    fun model(launch: Launch, fresh: Boolean): AppModel {
        val current = model
        if (current != null && launch == this.launch && !(fresh && launch.isTest)) return current
        Voice.forLaunch(this, launch, fresh)
        current?.close()
        return AppModel.launch(this, launch).also {
            model = it
            this.launch = launch
        }
    }
}

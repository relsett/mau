package com.relsett.mau

import android.content.Context
import android.util.Log
import androidx.core.app.NotificationManagerCompat
import com.google.firebase.FirebaseApp
import com.google.firebase.FirebaseOptions
import com.google.firebase.messaging.FirebaseMessaging

/**
 * Notifications through Firebase Cloud Messaging, as APNs carries them to the iPhone
 * (ios/App/Connection.swift's push). The computers send what they push through our push relay
 * (push/fcm.go), sealed for this phone (`PushKeys`); `MauMessagingService` opens it and shows it.
 *
 * Firebase is set up here, by hand, from what the build read of google-services.json
 * (`BuildConfig.FCM_*`, see app/build.gradle.kts): the file is not in the repository. A build
 * without it has no push and never starts Firebase.
 */
object Push {
    /** The push environment computers are told: Firebase's, not one of Apple's. */
    const val ENV = "fcm"
    private const val TAG = "mau"

    val configured: Boolean
        get() = BuildConfig.FCM_APP_ID.isNotEmpty() && BuildConfig.FCM_API_KEY.isNotEmpty() &&
            BuildConfig.FCM_PROJECT_ID.isNotEmpty() && BuildConfig.FCM_SENDER_ID.isNotEmpty()

    /** Starts Firebase, if this build has it. */
    fun start(context: Context) {
        if (!configured || FirebaseApp.getApps(context).isNotEmpty()) return
        val options = FirebaseOptions.Builder()
            .setApplicationId(BuildConfig.FCM_APP_ID)
            .setApiKey(BuildConfig.FCM_API_KEY)
            .setProjectId(BuildConfig.FCM_PROJECT_ID)
            .setGcmSenderId(BuildConfig.FCM_SENDER_ID)
            .build()
        runCatching { FirebaseApp.initializeApp(context, options) }.onFailure { Log.w(TAG, "push: Firebase did not start", it) }
    }

    /** Whether notifications reach the screen: the permission (Android 13+) and the app's own switch in Settings. */
    fun allowed(context: Context): Boolean = NotificationManagerCompat.from(context).areNotificationsEnabled()

    /** This phone's FCM token, to `done` on the main thread. Nothing without Firebase, or without Google Play services. */
    fun token(done: (String) -> Unit) {
        if (!configured) return
        val messaging = runCatching { FirebaseMessaging.getInstance() }.getOrNull() ?: return
        messaging.token
            .addOnSuccessListener { if (!it.isNullOrEmpty()) done(it) }
            .addOnFailureListener { Log.w(TAG, "push: no FCM token: ${it.message}") }
    }
}

package com.relsett.mau

import android.os.Handler
import android.os.Looper
import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage

/**
 * Where FCM hands what the computers push (Notify/NotificationService.swift on iOS): the
 * sealed part is opened with the key of the computer that sealed it, and shown. What no key
 * here opens did not come from a computer of this phone's, and shows nothing.
 */
class MauMessagingService : FirebaseMessagingService() {
    override fun onNewToken(token: String) {
        Handler(Looper.getMainLooper()).post { (application as MauApplication).pushToken(token) }
    }

    override fun onMessageReceived(message: RemoteMessage) {
        val sealed = message.data["e"] ?: return
        val (plain, host) = PushKeys(SecretStore.keystore(noBackupFilesDir)).open(sealed) ?: return
        val alert = Alert.from(plain, host) ?: return
        // Its session on screen says it all already.
        if ((application as MauApplication).onScreen(alert)) return
        Notifications.show(this, alert)
    }
}

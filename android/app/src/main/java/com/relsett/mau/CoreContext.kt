package com.relsett.mau

import android.content.Context
import android.util.Log

/**
 * Hands the core the app's context once at start (core/src/android.rs), so iroh's DNS asks the
 * resolvers of the network the app is on (the VPN's when one is up), not public ones; and starts
 * keeping our relays' list (core/src/relays.rs) in the app's files.
 */
object CoreContext {
    fun start(context: Context) {
        runCatching {
            // The same library UniFFI then reaches through JNA: loaded once, one copy.
            System.loadLibrary("mau_core")
            install(context.applicationContext)
        }.onFailure { Log.w("mau", "core context not installed", it) }
        // Our relays: the list fetched last, then a fresh one every few hours (the core keeps it).
        runCatching { com.relsett.mau.core.startRelayList(java.io.File(context.filesDir, "relays").path) }
            .onFailure { Log.w("mau", "relay list not started", it) }
    }

    @JvmStatic
    private external fun install(context: Context)
}

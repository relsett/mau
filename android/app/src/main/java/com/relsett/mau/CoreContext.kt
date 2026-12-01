package com.relsett.mau

import android.content.Context
import android.util.Log

/**
 * Hands the core the app's context once at start (core/src/android.rs), so iroh's DNS asks the
 * resolvers of the network the app is on (the VPN's when one is up), not public ones.
 */
object CoreContext {
    fun start(context: Context) {
        runCatching {
            // The same library UniFFI then reaches through JNA: loaded once, one copy.
            System.loadLibrary("mau_core")
            install(context.applicationContext)
        }.onFailure { Log.w("mau", "core context not installed", it) }
    }

    @JvmStatic
    private external fun install(context: Context)
}

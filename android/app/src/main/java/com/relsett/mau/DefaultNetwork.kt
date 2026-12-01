package com.relsett.mau

import android.net.NetworkCapabilities

/**
 * Which network the app is on, to tell the core of a change (`AppModel.watchNetwork`). Behind a
 * VPN the default network stays the VPN's while Wi-Fi gives way to cellular, or goes and comes
 * back; only the transports it runs over say so (a VPN's carry those of the network under it).
 */
class DefaultNetwork<N>(private var network: N?, private var transports: Set<Int>?) {
    /** `network` is the default one, over `transports` (null: not known yet). True if that is a change. */
    fun now(network: N, transports: Set<Int>?): Boolean {
        if (network != this.network) {
            this.network = network
            this.transports = transports
            return true
        }
        if (transports == null) return false
        val before = this.transports
        this.transports = transports
        return before != null && before != transports
    }

    /** `network` is gone. Always a change: the one the app is on may have gone with it. */
    fun lost(network: N): Boolean {
        if (network == this.network) {
            this.network = null
            transports = null
        }
        return true
    }

    companion object {
        private val ALL = listOf(
            NetworkCapabilities.TRANSPORT_CELLULAR, NetworkCapabilities.TRANSPORT_WIFI,
            NetworkCapabilities.TRANSPORT_BLUETOOTH, NetworkCapabilities.TRANSPORT_ETHERNET,
            NetworkCapabilities.TRANSPORT_VPN, NetworkCapabilities.TRANSPORT_USB,
        )

        fun transports(caps: NetworkCapabilities?): Set<Int>? = caps?.let { c -> ALL.filter(c::hasTransport).toSet() }
    }
}

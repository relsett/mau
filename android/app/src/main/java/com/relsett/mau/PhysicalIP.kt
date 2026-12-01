package com.relsett.mau

import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import java.net.Inet4Address

/**
 * The phone's physical network behind a VPN (ios/Shared/PhysicalIP.swift): the IPv4 address of
 * the network under the tunnel (Wi-Fi, else cellular), while a VPN is up; null otherwise. It is
 * what the core binds to when connecting through the tunnel fails (`run` in core/src/client.rs).
 * Without a VPN the core never binds to one address (that would lose IPv6 and other routes).
 */
class PhysicalIP(private val cm: ConnectivityManager?) {
    fun behindVPN(): String? {
        val cm = cm ?: return null
        return runCatching {
            val networks = cm.allNetworks.mapNotNull { n -> cm.getNetworkCapabilities(n)?.let { n to it } }
            if (networks.none { it.second.hasTransport(NetworkCapabilities.TRANSPORT_VPN) }) return null
            val physical = networks.filter { !it.second.hasTransport(NetworkCapabilities.TRANSPORT_VPN) }
            pick(physical.map { (n, caps) ->
                Candidate(
                    wifi = caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) || caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET),
                    cellular = caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR),
                    ipv4 = cm.getLinkProperties(n)?.linkAddresses?.map { it.address }?.filterIsInstance<Inet4Address>()
                        ?.map { it.hostAddress ?: "" } ?: emptyList(),
                )
            })
        }.getOrNull()
    }

    /** One network under the tunnel. */
    data class Candidate(val wifi: Boolean, val cellular: Boolean, val ipv4: List<String>)

    companion object {
        /** Wi-Fi's address if it has one, else cellular's; never a link-local one. */
        fun pick(networks: List<Candidate>): String? {
            fun first(c: Candidate) = c.ipv4.firstOrNull { it.isNotEmpty() && !it.startsWith("169.254.") }
            return networks.filter { it.wifi }.firstNotNullOfOrNull(::first)
                ?: networks.filter { it.cellular }.firstNotNullOfOrNull(::first)
        }
    }
}

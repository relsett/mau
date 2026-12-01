import Darwin
import Foundation

/// IPv4 of the phone's physical network: Wi-Fi (en0) if it has one, else cellular (pdp_ip*),
/// and whether a VPN tunnel is up.
enum PhysicalIP {
    /// The physical address.
    static func current() -> String? { scan().physical }

    /// The physical address while a VPN is up, nil otherwise: what the core binds to when
    /// connecting through the tunnel fails (see `run` in core/src/client.rs). Without a VPN
    /// the core never binds to one address (that would lose IPv6 and other routes).
    static func behindVPN() -> String? {
        let s = scan()
        return s.vpn ? s.physical : nil
    }

    /// A VPN shows up as a tunnel interface with an IPv4 address; iOS's own tunnels
    /// (iCloud Private Relay, …) carry only IPv6 link-local ones.
    private static func scan() -> (physical: String?, vpn: Bool) {
        var head: UnsafeMutablePointer<ifaddrs>?
        guard getifaddrs(&head) == 0, let first = head else { return (nil, false) }
        defer { freeifaddrs(head) }
        var wifi: String?, cellular: String?, vpn = false
        for p in sequence(first: first, next: { $0.pointee.ifa_next }) {
            let ifa = p.pointee
            guard let addr = ifa.ifa_addr, addr.pointee.sa_family == UInt8(AF_INET),
                  (ifa.ifa_flags & UInt32(IFF_UP)) != 0, (ifa.ifa_flags & UInt32(IFF_RUNNING)) != 0
            else { continue }
            let name = String(cString: ifa.ifa_name)
            var host = [CChar](repeating: 0, count: Int(NI_MAXHOST))
            guard getnameinfo(addr, socklen_t(addr.pointee.sa_len), &host, socklen_t(host.count), nil, 0, NI_NUMERICHOST) == 0 else { continue }
            let ip = String(decoding: host.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) }, as: UTF8.self)
            if ip.hasPrefix("169.254.") { continue }
            if name == "en0" {
                wifi = ip
            } else if name.hasPrefix("pdp_ip") {
                if cellular == nil { cellular = ip }
            } else if ["utun", "ipsec", "ppp", "tun", "tap"].contains(where: name.hasPrefix) {
                vpn = true
            }
        }
        return (wifi ?? cellular, vpn)
    }
}

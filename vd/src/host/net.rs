//! Local network addresses, and the "local network only" rule for incoming connections.

use std::net::{IpAddr, Ipv4Addr};

/// IPv4 interfaces: (name, address, netmask), loopback excluded.
pub fn interfaces() -> Vec<(String, Ipv4Addr, Ipv4Addr)> {
    let mut out = Vec::new();
    unsafe {
        let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut ifap) != 0 {
            return out;
        }
        let mut cur = ifap;
        while !cur.is_null() {
            let ifa = &*cur;
            cur = ifa.ifa_next;
            if ifa.ifa_addr.is_null() || (*ifa.ifa_addr).sa_family as i32 != libc::AF_INET {
                continue;
            }
            if ifa.ifa_flags & (libc::IFF_UP as u32) == 0 || ifa.ifa_flags & (libc::IFF_LOOPBACK as u32) != 0 {
                continue;
            }
            let sin = &*(ifa.ifa_addr as *const libc::sockaddr_in);
            let ip = Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
            let mask = if ifa.ifa_netmask.is_null() {
                Ipv4Addr::new(255, 255, 255, 0)
            } else {
                Ipv4Addr::from(u32::from_be((*(ifa.ifa_netmask as *const libc::sockaddr_in)).sin_addr.s_addr))
            };
            let name = std::ffi::CStr::from_ptr(ifa.ifa_name).to_string_lossy().into_owned();
            out.push((name, ip, mask));
        }
        libc::freeifaddrs(ifap);
    }
    out
}

/// Addresses devices on the local network can reach this computer at, best first
/// (Wi-Fi/Ethernet before container bridges and VPNs).
pub fn lan_addresses() -> Vec<(String, IpAddr)> {
    let mut v: Vec<(String, IpAddr)> = interfaces()
        .into_iter()
        .filter(|(_, ip, _)| is_private(&IpAddr::V4(*ip)))
        .map(|(n, ip, _)| (n, IpAddr::V4(ip)))
        .collect();
    let rank = |n: &str| -> u8 {
        if n.starts_with("wl") || n.starts_with("en") || n.starts_with("eth") {
            0
        } else if n.starts_with("docker") || n.starts_with("br-") || n.starts_with("virbr") || n.starts_with("veth") || n.starts_with("podman") {
            2
        } else {
            1
        }
    };
    v.sort_by_key(|(n, _)| rank(n));
    v
}

/// Private, link-local, loopback and CGNAT (Tailscale) addresses, or an address inside
/// a network this computer is directly attached to.
pub fn is_local(ip: &IpAddr) -> bool {
    let ip = match ip {
        IpAddr::V6(v) => v.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(*ip),
        _ => *ip,
    };
    is_private(&ip)
        || match ip {
            IpAddr::V4(v) => interfaces().iter().any(|(_, a, m)| u32::from(*m) != 0 && u32::from(*a) & u32::from(*m) == u32::from(v) & u32::from(*m)),
            IpAddr::V6(_) => false,
        }
}

pub fn is_private(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private() || v.is_link_local() || v.is_loopback() || (v.octets()[0] == 100 && (v.octets()[1] & 0xc0) == 64),
        IpAddr::V6(v) => v.is_loopback() || (v.segments()[0] & 0xffc0) == 0xfe80 || (v.segments()[0] & 0xfe00) == 0xfc00,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_rules() {
        assert!(is_local(&"192.168.1.20".parse().unwrap()));
        assert!(is_local(&"10.0.0.2".parse().unwrap()));
        assert!(is_local(&"100.101.1.1".parse().unwrap()));
        assert!(is_local(&"::ffff:192.168.0.3".parse().unwrap()));
        assert!(!is_private(&"8.8.8.8".parse().unwrap()));
        assert!(!is_private(&"2a00:1450::1".parse().unwrap()));
    }
}

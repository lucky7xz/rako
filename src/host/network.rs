use std::net::IpAddr;
use std::time::Instant;

use sysinfo::Networks;

#[derive(Debug, Clone, Copy)]
pub struct NetworkStatus {
    pub online: bool,
    pub bytes_sent: u64,
    pub bytes_recv: u64,
    pub time: Instant,
}

/// Reads the machine's network interfaces. It sends nothing: every answer
/// comes from what the system already knows.
pub struct Probe {
    networks: Networks,
}

impl Default for Probe {
    fn default() -> Self {
        Probe { networks: Networks::new_with_refreshed_list() }
    }
}

impl Probe {
    /// Whether the machine is likely online, and the traffic counters summed
    /// over real interfaces (not loopback, Docker, VMs and the like).
    pub fn check(&mut self) -> NetworkStatus {
        self.networks.refresh(true);
        let (mut online, mut bytes_sent, mut bytes_recv) = (false, 0u64, 0u64);
        for (name, data) in self.networks.iter() {
            if is_virtual_interface(name) {
                continue;
            }
            bytes_sent += data.total_transmitted();
            bytes_recv += data.total_received();
            // Online: a real interface that is up and holds a global unicast
            // address; that excludes link-local, so DHCP-less APIPA too.
            if has_carrier(name) && data.ip_networks().iter().any(|n| global_unicast(n.addr)) {
                online = true;
            }
        }
        NetworkStatus { online, bytes_sent, bytes_recv, time: Instant::now() }
    }
}

/// Reports whether the interface is up with a carrier.
#[cfg(target_os = "linux")]
fn has_carrier(name: &str) -> bool {
    // "up", or "unknown" for drivers that do not report; "down" and
    // "lowerlayerdown" mean no carrier. A missing file decides nothing.
    match std::fs::read_to_string(format!("/sys/class/net/{name}/operstate")) {
        Ok(state) => matches!(state.trim(), "up" | "unknown"),
        Err(_) => true,
    }
}

#[cfg(not(target_os = "linux"))]
fn has_carrier(_: &str) -> bool {
    true
}

fn global_unicast(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            !(v4.is_unspecified() || v4.is_loopback() || v4.is_multicast() || v4.is_link_local() || v4.is_broadcast())
        }
        IpAddr::V6(v6) => {
            !(v6.is_unspecified() || v6.is_loopback() || v6.is_multicast() || (v6.segments()[0] & 0xffc0) == 0xfe80)
        }
    }
}

/// True for loopback or known virtual interface prefixes. This avoids
/// counting local chatter (Docker, VMs, multicast) as WAN activity.
fn is_virtual_interface(name: &str) -> bool {
    const VIRTUAL_PREFIXES: &[&str] = &[
        "lo",
        "Loopback Pseudo-Interface",
        "docker",
        "veth",
        "br-",
        "virbr",
        "vbox",
        "vmnet",
        "tailscale",
        "tun",
        "utun",
        "tap",
        "wg",
    ];
    VIRTUAL_PREFIXES.iter().any(|p| name.starts_with(p))
}

pub fn format_traffic(bps: f64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * KB;
    if bps > MB {
        format!("{:.2} MB/s", bps / MB)
    } else if bps > KB {
        format!("{:.2} KB/s", bps / KB)
    } else {
        format!("{bps:.0} B/s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_interfaces() {
        for (name, want) in [
            ("lo", true),
            ("Loopback Pseudo-Interface 1", true),
            ("docker0", true),
            ("virbr0", true),
            ("wg0", true),
            ("utun3", true),
            ("tailscale0", true),
            ("eth0", false),
            ("wlp0s20f3", false),
            ("en0", false),
            ("Wi-Fi", false),
        ] {
            assert_eq!(is_virtual_interface(name), want, "{name}");
        }
    }

    #[test]
    fn global_unicast_excludes_local_addresses() {
        for (ip, want) in [
            ("192.168.1.20", true),
            ("8.8.8.8", true),
            ("2001:db8::1", true),
            ("127.0.0.1", false),
            ("169.254.3.4", false),
            ("0.0.0.0", false),
            ("224.0.0.1", false),
            ("fe80::1", false),
            ("::1", false),
        ] {
            assert_eq!(global_unicast(ip.parse().unwrap()), want, "{ip}");
        }
    }

    #[test]
    fn traffic_formatting() {
        assert_eq!(format_traffic(512.0), "512 B/s");
        assert_eq!(format_traffic(2048.0), "2.00 KB/s");
        assert_eq!(format_traffic(3.5 * 1024.0 * 1024.0), "3.50 MB/s");
    }

    #[test]
    fn check_reads_without_failing() {
        let status = Probe::default().check();
        assert!(status.time <= Instant::now());
    }
}

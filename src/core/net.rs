//! Network status: online detection, cumulative counters over real NICs,
//! and a sliding-window traffic meter.
//! Mirrors drako's core/network.go and core/traffic.go.

use std::time::Instant;

/// A sliding window of network counter samples reporting the average byte
/// rate across the retained window. Holds no presentation state.
#[derive(Debug, Default)]
pub struct TrafficMeter {
    pub window_seconds: f64,
    times: Vec<Instant>,
    sent: Vec<u64>,
    recv: Vec<u64>,
}

impl TrafficMeter {
    pub fn new(window_seconds: f64) -> TrafficMeter {
        TrafficMeter { window_seconds, ..Default::default() }
    }

    /// Record cumulative sent/recv counters observed at `now`, then drop any
    /// samples older than the window.
    pub fn sample(&mut self, sent: u64, recv: u64, now: Instant) {
        self.times.push(now);
        self.sent.push(sent);
        self.recv.push(recv);

        let window = std::time::Duration::from_secs_f64(self.window_seconds);
        let first = self.times.iter().take_while(|t| now.duration_since(**t) > window).count();
        if first > 0 && self.times.len() > first {
            self.times.drain(..first);
            self.sent.drain(..first);
            self.recv.drain(..first);
        }
    }

    pub fn samples(&self) -> usize {
        self.times.len()
    }

    /// Average bytes/sec for (sent, recv) across the window; None until at
    /// least two samples span a positive duration.
    pub fn rates(&self) -> Option<(f64, f64)> {
        if self.times.len() <= 1 {
            return None;
        }
        let duration = self.times.last()?.duration_since(self.times[0]).as_secs_f64();
        if duration <= 0.0 {
            return None;
        }
        let sent_delta = self.sent.last()? - self.sent[0];
        let recv_delta = self.recv.last()? - self.recv[0];
        Some((sent_delta as f64 / duration, recv_delta as f64 / duration))
    }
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

/// Loopback or known virtual interface prefixes — local chatter that must
/// not count as WAN activity.
pub fn is_virtual_interface(name: &str) -> bool {
    ["lo", "docker", "veth", "br-", "vbox", "vmnet", "tailscale", "tun", "tap"]
        .iter()
        .any(|p| name.starts_with(p))
}

/// The current status: likely-online plus cumulative counters summed over
/// real NICs.
pub struct NetworkStatus {
    pub online: bool,
    pub bytes_sent: u64,
    pub bytes_recv: u64,
    pub time: Instant,
}

pub fn check_network_status(networks: &mut sysinfo::Networks) -> NetworkStatus {
    networks.refresh(true);
    let mut online = false;
    let (mut total_sent, mut total_recv) = (0u64, 0u64);
    for (name, data) in networks.iter() {
        if is_virtual_interface(name) {
            continue;
        }
        total_sent += data.total_transmitted();
        total_recv += data.total_received();
        // Online: a real NIC with a global unicast, non-link-local address.
        for ip_net in data.ip_networks() {
            let ip = ip_net.addr;
            let usable = match ip {
                // is_link_local covers APIPA (169.254.0.0/16): no DHCP, no
                // real upstream connectivity.
                std::net::IpAddr::V4(v4) => {
                    !v4.is_loopback() && !v4.is_link_local() && !v4.is_unspecified()
                }
                std::net::IpAddr::V6(v6) => {
                    !v6.is_loopback()
                        && !v6.is_unspecified()
                        && (v6.segments()[0] & 0xffc0) != 0xfe80 // link-local
                }
            };
            if usable {
                online = true;
            }
        }
    }
    NetworkStatus { online, bytes_sent: total_sent, bytes_recv: total_recv, time: Instant::now() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn meter_window_and_rates() {
        let mut tm = TrafficMeter::new(7.5);
        let t0 = Instant::now();
        assert!(tm.rates().is_none());

        tm.sample(0, 0, t0);
        assert!(tm.rates().is_none()); // one sample
        tm.sample(1000, 2000, t0 + Duration::from_secs(2));
        let (sent, recv) = tm.rates().unwrap();
        assert!((sent - 500.0).abs() < 0.01, "{sent}");
        assert!((recv - 1000.0).abs() < 0.01, "{recv}");

        // Samples past the window are dropped.
        tm.sample(2000, 4000, t0 + Duration::from_secs(20));
        assert_eq!(tm.samples(), 1);
        assert!(tm.rates().is_none());
    }

    #[test]
    fn traffic_formatting() {
        assert_eq!(format_traffic(512.0), "512 B/s");
        assert_eq!(format_traffic(2048.0), "2.00 KB/s");
        assert_eq!(format_traffic(3.5 * 1024.0 * 1024.0), "3.50 MB/s");
    }

    #[test]
    fn virtual_interfaces() {
        assert!(is_virtual_interface("lo"));
        assert!(is_virtual_interface("docker0"));
        assert!(is_virtual_interface("br-abc123"));
        assert!(!is_virtual_interface("eth0"));
        assert!(!is_virtual_interface("wlp3s0"));
    }
}

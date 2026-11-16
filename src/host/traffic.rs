use std::time::{Duration, Instant};

/// Keeps a sliding window of network counter samples and reports the average
/// byte rate across the retained window. It holds no presentation state:
/// callers turn its numbers into labels.
#[derive(Debug, Default)]
pub struct TrafficMeter {
    /// How far back samples are kept.
    pub window_seconds: f64,
    samples: Vec<(Instant, u64, u64)>, // time, sent, received
}

impl TrafficMeter {
    pub fn new(window_seconds: f64) -> Self {
        TrafficMeter { window_seconds, samples: Vec::new() }
    }

    /// Records cumulative sent/recv counters observed at now, then drops any
    /// samples older than the window. Counters that went down (an interface
    /// left the sum) restart the window rather than wrap the rate.
    pub fn sample(&mut self, sent: u64, recv: u64, now: Instant) {
        if self.samples.last().is_some_and(|&(_, s, r)| sent < s || recv < r) {
            self.samples.clear();
        }
        self.samples.push((now, sent, recv));

        let window = Duration::from_secs_f64(self.window_seconds.max(0.0));
        let first = self.samples.iter().take_while(|(t, _, _)| now.duration_since(*t) > window).count();
        if first > 0 && self.samples.len() > first {
            self.samples.drain(..first);
        }
    }

    /// How many readings are currently retained.
    pub fn samples(&self) -> usize {
        self.samples.len()
    }

    /// The average bytes/sec for sent and recv across the window. None until
    /// at least two samples span a positive duration: the caller tells "no
    /// data yet" (samples <= 1) from "degenerate span" (None despite enough
    /// samples).
    pub fn rates(&self) -> Option<(f64, f64)> {
        let (first, last) = (self.samples.first()?, self.samples.last()?);
        let duration = last.0.duration_since(first.0).as_secs_f64();
        if self.samples.len() <= 1 || duration <= 0.0 {
            return None;
        }
        Some(((last.1 - first.1) as f64 / duration, (last.2 - first.2) as f64 / duration))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn no_data_until_two_samples() {
        let base = Instant::now();
        let mut tm = TrafficMeter::new(10.0);
        assert!(tm.rates().is_none());
        tm.sample(100, 200, base);
        assert_eq!(tm.samples(), 1);
        assert!(tm.rates().is_none());
    }

    #[test]
    fn counters_going_down_restart_the_window() {
        let base = Instant::now();
        let mut tm = TrafficMeter::new(10.0);
        tm.sample(5000, 9000, base);
        tm.sample(1000, 2000, base + secs(1)); // an interface left the sum
        assert!(tm.rates().is_none() && tm.samples() == 1);
        tm.sample(1500, 2000, base + secs(2));
        assert_eq!(tm.rates().map(|r| r.0), Some(500.0), "from the new baseline");
    }

    #[test]
    fn rate_is_delta_over_duration() {
        let base = Instant::now();
        let mut tm = TrafficMeter::new(10.0);
        tm.sample(0, 0, base);
        tm.sample(1000, 2000, base + secs(1));
        assert_eq!(tm.rates(), Some((1000.0, 2000.0)));
    }

    #[test]
    fn samples_older_than_the_window_are_dropped() {
        let base = Instant::now();
        let mut tm = TrafficMeter::new(2.0);
        tm.sample(0, 0, base); // dropped once now advances past the window
        tm.sample(500, 500, base + secs(1));
        tm.sample(1500, 1500, base + secs(3));
        assert_eq!(tm.samples(), 2);
        // The window now spans t+1..t+3: delta 1000 over 2s = 500 B/s each.
        assert_eq!(tm.rates(), Some((500.0, 500.0)));
    }

    #[test]
    fn degenerate_same_timestamp_span_is_not_ok() {
        let base = Instant::now();
        let mut tm = TrafficMeter::new(10.0);
        tm.sample(0, 0, base);
        tm.sample(1000, 1000, base);
        assert_eq!(tm.samples(), 2);
        assert!(tm.rates().is_none());
    }
}

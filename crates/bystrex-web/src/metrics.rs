//! Prometheus metrics: `/metrics` if `[server] metrics = true`.
//! Request counters by response class, a response time histogram, uptime,
//! the event queue and the element count.

use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// Response time histogram bucket bounds, in seconds.
const BUCKETS: [f64; 10] = [0.001, 0.002, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0];
const CLASSES: [&str; 5] = ["1xx", "2xx", "3xx", "4xx", "5xx"];

pub struct Metrics {
    started: Instant,
    by_class: [AtomicU64; 5],
    buckets: [AtomicU64; 10],
    count: AtomicU64,
    /// Total response time, in microseconds.
    sum_us: AtomicU64,
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            by_class: Default::default(),
            buckets: Default::default(),
            count: AtomicU64::new(0),
            sum_us: AtomicU64::new(0),
        }
    }
}

/// Values from the database for the metrics page.
pub struct Gauges {
    pub elements: i64,
    pub queue_pending: i64,
}

impl Metrics {
    pub fn observe(&self, status: u16, seconds: f64) {
        let class = usize::from(status / 100).clamp(1, 5) - 1;
        self.by_class[class].fetch_add(1, Ordering::Relaxed);
        for (bucket, bound) in self.buckets.iter().zip(BUCKETS) {
            if seconds <= bound {
                bucket.fetch_add(1, Ordering::Relaxed);
            }
        }
        self.count.fetch_add(1, Ordering::Relaxed);
        // Fractions of a microsecond are not needed; time is never negative.
        let us = (seconds * 1_000_000.0).max(0.0).round();
        self.sum_us.fetch_add(us as u64, Ordering::Relaxed);
    }

    /// Text in the Prometheus 0.0.4 exposition format.
    pub fn render(&self, gauges: &Gauges) -> String {
        let mut out = String::new();
        let load = |a: &AtomicU64| a.load(Ordering::Relaxed);
        out.push_str("# HELP bystrex_http_requests_total Requests by response code class.\n");
        out.push_str("# TYPE bystrex_http_requests_total counter\n");
        for (class, counter) in CLASSES.iter().zip(&self.by_class) {
            let _ = writeln!(
                out,
                "bystrex_http_requests_total{{code=\"{class}\"}} {}",
                load(counter)
            );
        }
        out.push_str("# HELP bystrex_http_request_duration_seconds Response time.\n");
        out.push_str("# TYPE bystrex_http_request_duration_seconds histogram\n");
        for (bound, bucket) in BUCKETS.iter().zip(&self.buckets) {
            let _ = writeln!(
                out,
                "bystrex_http_request_duration_seconds_bucket{{le=\"{bound}\"}} {}",
                load(bucket)
            );
        }
        let count = load(&self.count);
        let _ = writeln!(
            out,
            "bystrex_http_request_duration_seconds_bucket{{le=\"+Inf\"}} {count}"
        );
        let _ = writeln!(
            out,
            "bystrex_http_request_duration_seconds_sum {}",
            load(&self.sum_us) as f64 / 1_000_000.0
        );
        let _ = writeln!(out, "bystrex_http_request_duration_seconds_count {count}");
        let gauge = |out: &mut String, name: &str, help: &str, value: String| {
            let _ = write!(
                out,
                "# HELP {name} {help}\n# TYPE {name} gauge\n{name} {value}\n"
            );
        };
        gauge(
            &mut out,
            "bystrex_uptime_seconds",
            "Process uptime.",
            format!("{:.3}", self.started.elapsed().as_secs_f64()),
        );
        gauge(
            &mut out,
            "bystrex_queue_pending",
            "Queued events waiting to run.",
            gauges.queue_pending.to_string(),
        );
        gauge(
            &mut out,
            "bystrex_iblock_elements",
            "Infoblock elements.",
            gauges.elements.to_string(),
        );
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn histogram_is_cumulative() {
        let m = Metrics::default();
        m.observe(200, 0.003);
        m.observe(404, 0.2);
        let text = m.render(&Gauges {
            elements: 7,
            queue_pending: 0,
        });
        assert!(text.contains("bystrex_http_requests_total{code=\"2xx\"} 1"));
        assert!(text.contains("bystrex_http_requests_total{code=\"4xx\"} 1"));
        assert!(text.contains("bystrex_http_request_duration_seconds_bucket{le=\"0.005\"} 1"));
        assert!(text.contains("bystrex_http_request_duration_seconds_bucket{le=\"0.25\"} 2"));
        assert!(text.contains("bystrex_http_request_duration_seconds_count 2"));
        assert!(text.contains("bystrex_iblock_elements 7"));
    }
}

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub type HistogramMap = HashMap<String, (Vec<u64>, f64, u64)>;

#[derive(Debug, Default)]
pub struct Metrics {
    counters: Mutex<HashMap<String, u64>>,
    histograms: Mutex<HistogramMap>, // route+method -> buckets, sum, count
}

const BUCKETS: &[f64] = &[
    0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0,
];

fn esc(v: &str) -> String {
    v.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

impl Metrics {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn inc(&self, name: &str, labels: &[(&str, &str)]) {
        let key = format!("{}{}", name, label_key(labels));
        if let Ok(mut m) = self.counters.lock() {
            *m.entry(key).or_insert(0) += 1;
        }
    }
    pub fn inc1(&self, name: &str) {
        self.inc(name, &[]);
    }
    pub fn observe_http(&self, method: &str, route: &str, status: u16, secs: f64) {
        self.inc(
            "http_requests_total",
            &[
                ("method", method),
                ("route", route),
                ("status", &status.to_string()),
            ],
        );
        let key = format!("{}|{}", method, route);
        if let Ok(mut h) = self.histograms.lock() {
            let e = h
                .entry(key)
                .or_insert_with(|| (vec![0u64; BUCKETS.len()], 0.0, 0));
            for (i, b) in BUCKETS.iter().enumerate() {
                if secs <= *b {
                    e.0[i] += 1;
                }
            }
            e.1 += secs;
            e.2 += 1;
        }
    }
    pub fn render(&self, pool_idle: usize, pool_size: u32) -> String {
        let mut out = String::new();
        out.push_str(&format!("# HELP homepage_build_info Homepage build information\n# TYPE homepage_build_info gauge\nhomepage_build_info{{version=\"{}\"}} 1\n", esc(VERSION)));
        // process metrics (best effort on Linux; zeros elsewhere)
        let (rss, cpu_secs) = process_stats();
        out.push_str(&format!("# HELP process_resident_memory_bytes Resident memory\n# TYPE process_resident_memory_bytes gauge\nprocess_resident_memory_bytes {}\n", rss));
        out.push_str(&format!("# HELP process_cpu_seconds_total CPU seconds\n# TYPE process_cpu_seconds_total counter\nprocess_cpu_seconds_total {}\n", cpu_secs));
        out.push_str(&format!("# HELP db_pool_connections SQLx pool connections\n# TYPE db_pool_connections gauge\ndb_pool_connections{{state=\"idle\"}} {}\ndb_pool_connections{{state=\"size\"}} {}\n", pool_idle, pool_size));
        if let Ok(m) = self.counters.lock() {
            // preset custom series so scrapers see them before first event
            for (name, labels) in custom_series() {
                let key = format!("{}{}", name, label_key(&labels));
                if !m.contains_key(&key) {
                    out.push_str(&format!("{} {}\n", metric_line(name, &labels), 0));
                }
            }
            // TYPE lines for known families
            for fam in [
                "http_requests_total",
                "auth_failures_total",
                "mcp_tool_calls_total",
                "items_created_total",
                "items_deleted_total",
                "searches_total",
                "recent_records_total",
            ] {
                out.push_str(&format!("# TYPE {} counter\n", fam));
            }
            for (k, v) in m.iter() {
                out.push_str(&format!("{} {}\n", k, v));
            }
        }
        if let Ok(h) = self.histograms.lock() {
            out.push_str("# TYPE http_request_duration_seconds histogram\n");
            for (k, (buckets, sum, count)) in h.iter() {
                let mut it = k.splitn(2, '|');
                let method = it.next().unwrap_or("");
                let route = it.next().unwrap_or("");
                for (i, b) in BUCKETS.iter().enumerate() {
                    out.push_str(&format!("http_request_duration_seconds_bucket{{method=\"{}\",route=\"{}\",le=\"{}\"}} {}\n", esc(method), esc(route), b, buckets[i]));
                }
                out.push_str(&format!("http_request_duration_seconds_bucket{{method=\"{}\",route=\"{}\",le=\"+Inf\"}} {}\n", esc(method), esc(route), count));
                out.push_str(&format!(
                    "http_request_duration_seconds_sum{{method=\"{}\",route=\"{}\"}} {}\n",
                    esc(method),
                    esc(route),
                    sum
                ));
                out.push_str(&format!(
                    "http_request_duration_seconds_count{{method=\"{}\",route=\"{}\"}} {}\n",
                    esc(method),
                    esc(route),
                    count
                ));
            }
        }
        let _ = Instant::now();
        out
    }
}

fn label_key(labels: &[(&str, &str)]) -> String {
    if labels.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = labels
        .iter()
        .map(|(k, v)| format!("{}=\"{}\"", k, esc(v)))
        .collect();
    format!("{{{}}}", parts.join(","))
}
fn metric_line(name: &str, labels: &[(&str, &str)]) -> String {
    format!("{}{}", name, label_key(labels))
}
fn custom_series() -> Vec<(&'static str, Vec<(&'static str, &'static str)>)> {
    vec![
        ("items_created_total", vec![]),
        ("items_deleted_total", vec![]),
        ("searches_total", vec![]),
        ("recent_records_total", vec![]),
    ]
}

fn process_stats() -> (u64, f64) {
    let mut rss: u64 = 0;
    let mut cpu: f64 = 0.0;
    if let Ok(s) = std::fs::read_to_string("/proc/self/status") {
        for line in s.lines() {
            if let Some(rest) = line.strip_prefix("VmRSS:") {
                rss = rest
                    .split_whitespace()
                    .next()
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(0)
                    * 1024;
            }
        }
    }
    if let Ok(s) = std::fs::read_to_string("/proc/self/stat") {
        // fields after comm (in parens); utime/stime are fields 14/15 overall
        if let Some(idx) = s.rfind(')') {
            let rest: Vec<&str> = s[idx + 2..].split_whitespace().collect();
            // rest[0] is field3 (state); utime is field14 => index 11, stime index 12
            if rest.len() > 12 {
                let ut: u64 = rest.get(11).and_then(|v| v.parse().ok()).unwrap_or(0);
                let st: u64 = rest.get(12).and_then(|v| v.parse().ok()).unwrap_or(0);
                cpu = (ut + st) as f64 / 100.0;
            }
        }
    }
    (rss, cpu)
}

/// Normalize a raw path to a matched-route label. Never use raw ids/user data.
pub fn route_label(path: &str, matched: Option<&str>) -> String {
    if let Some(m) = matched {
        if !m.is_empty() {
            return m.to_string();
        }
    }
    // fallback normalization
    let mut parts: Vec<String> = Vec::new();
    for seg in path.split('/') {
        if seg.is_empty() {
            continue;
        }
        if seg.parse::<uuid::Uuid>().is_ok() || seg.chars().all(|c| c.is_ascii_digit()) {
            parts.push("{id}".to_string());
        } else {
            parts.push(seg.to_string());
        }
    }
    if parts.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", parts.join("/"))
    }
}

/// Per-IP fixed-window rate limiter.
#[derive(Debug)]
pub struct RateLimiter {
    inner: Mutex<HashMap<(String, String), (Instant, u64)>>,
}
impl Default for RateLimiter {
    fn default() -> Self {
        Self {
            inner: Mutex::new(HashMap::new()),
        }
    }
}
impl RateLimiter {
    pub fn new() -> Self {
        Self::default()
    }
    /// Returns Some(retry_after_secs) when limited.
    pub fn check(&self, category: &str, ip: &str, limit_per_min: u64) -> Option<u64> {
        if limit_per_min == 0 {
            return None;
        }
        let now = Instant::now();
        let mut map = self.inner.lock().ok()?;
        // opportunistic cleanup
        if map.len() > 10_000 {
            map.retain(|_, (start, _)| now.duration_since(*start).as_secs() < 120);
        }
        let e = map
            .entry((category.to_string(), ip.to_string()))
            .or_insert((now, 0));
        if now.duration_since(e.0).as_secs() >= 60 {
            *e = (now, 0);
        }
        e.1 += 1;
        if e.1 > limit_per_min {
            Some(60 - now.duration_since(e.0).as_secs().min(60))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn route_label_strips_ids() {
        let id = uuid::Uuid::new_v4().to_string();
        assert_eq!(
            route_label(&format!("/api/items/{}/links", id), None),
            "/api/items/{id}/links"
        );
        assert_eq!(
            route_label("/api/items/x", Some("/api/items/{id}")),
            "/api/items/{id}"
        );
        assert_eq!(route_label("/", None), "/");
    }
    #[test]
    fn render_contains_shape() {
        let m = Metrics::new();
        m.observe_http("GET", "/healthz", 200, 0.001);
        m.inc1("items_created_total");
        let s = m.render(1, 10);
        assert!(
            s.contains("http_requests_total{method=\"GET\",route=\"/healthz\",status=\"200\"} 1")
        );
        assert!(s.contains("homepage_build_info"));
        assert!(s.contains("items_created_total 1"));
        assert!(s.contains("searches_total 0"));
    }
    #[test]
    fn rate_limiter_trips() {
        let r = RateLimiter::new();
        for _ in 0..3 {
            assert!(r.check("auth", "1.2.3.4", 3).is_none());
        }
        assert!(r.check("auth", "1.2.3.4", 3).is_some());
        assert!(r.check("auth", "5.6.7.8", 3).is_none());
    }
}

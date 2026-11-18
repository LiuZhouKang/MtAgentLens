// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Collector self-observation: Prometheus text exposition for `GET /metrics`.
//!
//! Design constraints (ADR-0023 §3):
//! - fixed label whitelist; `run_id` / `session_id` are **never** labels;
//! - no unbounded label cardinality: unknown paths collapse to `route="other"`,
//!   unknown status codes collapse to `status="other"`;
//! - projection metrics are aggregated across runtimes, not per run.
//!
//! This is a hand-written registry, not a metrics SDK: the process serves a
//! handful of routes and every series is bounded by construction.

use crate::framework::runners::common::capture_health_snapshot;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Hard cap on one JSON response body. Endpoints that can exceed it must
/// paginate or return `413`, never silently truncate.
pub(crate) const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

/// Whitelisted HTTP route labels. Values are the only strings allowed in the
/// `route` label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Route {
    Health,
    Ready,
    Live,
    Metrics,
    Status,
    SessionsIndex,
    Sessions,
    SessionDetail,
    Trajectory,
    Stats,
    Spans,
    Inspector,
    Events,
    EventStream,
    OtlpTraces,
    RunsIndex,
    Static,
    Other,
}

impl Route {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Route::Health => "health",
            Route::Ready => "ready",
            Route::Live => "live",
            Route::Metrics => "metrics",
            Route::Status => "status",
            Route::SessionsIndex => "sessions_index",
            Route::Sessions => "sessions",
            Route::SessionDetail => "session_detail",
            Route::Trajectory => "trajectory",
            Route::Stats => "stats",
            Route::Spans => "spans",
            Route::Inspector => "inspector",
            Route::Events => "events",
            Route::EventStream => "event_stream",
            Route::OtlpTraces => "otlp_traces",
            Route::RunsIndex => "runs_index",
            Route::Static => "static",
            Route::Other => "other",
        }
    }

    /// Map a request path to a bounded route label without reading the query.
    pub(crate) fn from_path(path: &str) -> Self {
        match path {
            "/health" | "/api/health" => Route::Health,
            "/ready" | "/api/ready" => Route::Ready,
            "/live" | "/api/live" => Route::Live,
            "/metrics" => Route::Metrics,
            "/api/status" => Route::Status,
            "/api/events" => Route::Events,
            "/api/live/events" => Route::EventStream,
            "/api/runs" => Route::RunsIndex,
            "/v1/traces" => Route::OtlpTraces,
            "/api/sessions" => Route::SessionsIndex,
            other => {
                if let Some(rest) = other.strip_prefix("/api/runs/") {
                    let segments: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
                    return match segments.as_slice() {
                        [_, "sessions"] => Route::Sessions,
                        [_, "sessions", _] => Route::SessionDetail,
                        [_, "sessions", _, "trajectory"] => Route::Trajectory,
                        [_, "sessions", _, "stats"] => Route::Stats,
                        [_, "sessions", _, "spans"] => Route::Spans,
                        [_, "sessions", _, "inspector"] => Route::Inspector,
                        [_, "events"] => Route::Events,
                        _ => Route::Other,
                    };
                }
                if other.starts_with("/api/") {
                    Route::Other
                } else {
                    Route::Static
                }
            }
        }
    }
}

/// Fixed histogram buckets in microseconds (1 ms .. 10 s).
const BUCKETS_US: [u64; 12] = [
    1_000, 5_000, 10_000, 25_000, 50_000, 100_000, 250_000, 500_000, 1_000_000, 2_500_000,
    5_000_000, 10_000_000,
];

#[derive(Debug, Clone)]
struct Histogram {
    buckets: [u64; BUCKETS_US.len()],
    sum_us: u64,
    count: u64,
}

impl Default for Histogram {
    fn default() -> Self {
        Self {
            buckets: [0; BUCKETS_US.len()],
            sum_us: 0,
            count: 0,
        }
    }
}

impl Histogram {
    fn record(&mut self, micros: u64) {
        let index = BUCKETS_US
            .iter()
            .position(|bound| micros <= *bound)
            .unwrap_or(BUCKETS_US.len() - 1);
        self.buckets[index] += 1;
        self.sum_us = self.sum_us.saturating_add(micros);
        self.count += 1;
    }

    /// Upper-bound quantile estimate from cumulative buckets. Good enough for
    /// alerting; exact percentiles would need a second data structure for no
    /// operational benefit at this scale.
    fn quantile(&self, quantile: f64) -> Option<u64> {
        if self.count == 0 {
            return None;
        }
        let target = (quantile * self.count as f64).ceil() as u64;
        let mut cumulative = 0u64;
        for (index, count) in self.buckets.iter().enumerate() {
            cumulative += count;
            if cumulative >= target {
                return Some(BUCKETS_US[index]);
            }
        }
        Some(BUCKETS_US[BUCKETS_US.len() - 1])
    }
}

#[derive(Debug, Default)]
struct Inner {
    requests: BTreeMap<(Route, u16), u64>,
    latency: BTreeMap<Route, Histogram>,
    analyzer_latency: BTreeMap<&'static str, Histogram>,
    compression_input_bytes: u64,
    compression_output_bytes: u64,
    compression_skipped: u64,
    stream_responses: u64,
    connection_rejections: u64,
    active_connections: i64,
    http_errors: u64,
    response_cap_rejections: u64,
}

/// Process-wide metrics registry.
pub(crate) struct Metrics {
    inner: Mutex<Inner>,
    started_at: std::time::Instant,
    total_requests: AtomicU64,
    total_response_bytes: AtomicU64,
}

fn global() -> &'static Metrics {
    static METRICS: std::sync::OnceLock<Metrics> = std::sync::OnceLock::new();
    METRICS.get_or_init(|| Metrics {
        inner: Mutex::new(Inner::default()),
        started_at: std::time::Instant::now(),
        total_requests: AtomicU64::new(0),
        total_response_bytes: AtomicU64::new(0),
    })
}

fn with_inner<T>(f: impl FnOnce(&mut Inner) -> T) -> T {
    let mut guard = match global().inner.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    f(&mut guard)
}

pub(crate) fn record_http(route: Route, status: u16, elapsed: Duration) {
    global().total_requests.fetch_add(1, Ordering::Relaxed);
    let micros = u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX);
    with_inner(|inner| {
        *inner.requests.entry((route, status)).or_insert(0) += 1;
        inner.latency.entry(route).or_default().record(micros);
        if status >= 500 {
            inner.http_errors += 1;
        }
    });
}

pub(crate) fn record_response_bytes(bytes: usize) {
    global()
        .total_response_bytes
        .fetch_add(bytes as u64, Ordering::Relaxed);
}

pub(crate) fn record_compression(input: usize, output: usize) {
    with_inner(|inner| {
        inner.compression_input_bytes += input as u64;
        inner.compression_output_bytes += output as u64;
    });
}

pub(crate) fn record_compression_skipped() {
    with_inner(|inner| inner.compression_skipped += 1);
}

pub(crate) fn record_stream_response() {
    with_inner(|inner| inner.stream_responses += 1);
}

pub(crate) fn record_connection_rejected() {
    with_inner(|inner| inner.connection_rejections += 1);
}

pub(crate) fn connection_opened() {
    with_inner(|inner| inner.active_connections += 1);
}

pub(crate) fn connection_closed() {
    with_inner(|inner| inner.active_connections -= 1);
}

pub(crate) fn record_cap_rejection() {
    with_inner(|inner| inner.response_cap_rejections += 1);
}

/// Record one analyzer-stage latency. `stage` must be from a fixed whitelist;
/// unknown stages are folded into `analyzer` to keep cardinality bounded.
pub(crate) fn record_analyzer_latency(stage: &'static str, elapsed: Duration) {
    const ALLOWED: [&str; 4] = ["projection", "events_stream", "sessions_rollup", "analyzer"];
    let stage = if ALLOWED.contains(&stage) {
        stage
    } else {
        "analyzer"
    };
    let micros = u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX);
    with_inner(|inner| {
        inner
            .analyzer_latency
            .entry(stage)
            .or_default()
            .record(micros);
    });
}

fn escape_label(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

fn render_http(out: &mut String, requests: &BTreeMap<(Route, u16), u64>) {
    out.push_str(
        "# HELP mtl_http_requests_total HTTP requests served, by bounded route and status.\n",
    );
    out.push_str("# TYPE mtl_http_requests_total counter\n");
    for ((route, status), count) in requests {
        out.push_str(&format!(
            "mtl_http_requests_total{{route=\"{}\",status=\"{}\"}} {count}\n",
            route.as_str(),
            status
        ));
    }
}

fn render_latency(out: &mut String, latency: &BTreeMap<Route, Histogram>) {
    out.push_str("# HELP mtl_http_request_duration_seconds HTTP request latency histogram.\n");
    out.push_str("# TYPE mtl_http_request_duration_seconds histogram\n");
    for (route, histogram) in latency {
        let mut cumulative = 0u64;
        for (index, bound) in BUCKETS_US.iter().enumerate() {
            cumulative += histogram.buckets[index];
            let bound_seconds = *bound as f64 / 1_000_000.0;
            out.push_str(&format!(
                "mtl_http_request_duration_seconds_bucket{{route=\"{}\",le=\"{}\"}} {}\n",
                route.as_str(),
                bound_seconds,
                cumulative
            ));
        }
        out.push_str(&format!(
            "mtl_http_request_duration_seconds_bucket{{route=\"{}\",le=\"+Inf\"}} {}\n",
            route.as_str(),
            histogram.count
        ));
        out.push_str(&format!(
            "mtl_http_request_duration_seconds_sum{{route=\"{}\"}} {}\n",
            route.as_str(),
            histogram.sum_us as f64 / 1_000_000.0
        ));
        out.push_str(&format!(
            "mtl_http_request_duration_seconds_count{{route=\"{}\"}} {}\n",
            route.as_str(),
            histogram.count
        ));
    }
}

fn render_analyzer(out: &mut String, histograms: &BTreeMap<&'static str, Histogram>) {
    out.push_str("# HELP mtl_analyzer_latency_seconds Pipeline stage latency quantiles.\n");
    out.push_str("# TYPE mtl_analyzer_latency_seconds gauge\n");
    for (stage, histogram) in histograms {
        for (quantile, label) in [(0.5f64, "0.5"), (0.99f64, "0.99")] {
            if let Some(micros) = histogram.quantile(quantile) {
                out.push_str(&format!(
                    "mtl_analyzer_latency_seconds{{stage=\"{}\",quantile=\"{}\"}} {}\n",
                    stage,
                    label,
                    micros as f64 / 1_000_000.0
                ));
            }
        }
    }
    out.push_str("# HELP mtl_analyzer_events_total Events observed by analyzer stage.\n");
    out.push_str("# TYPE mtl_analyzer_events_total counter\n");
    for (stage, histogram) in histograms {
        out.push_str(&format!(
            "mtl_analyzer_events_total{{stage=\"{}\"}} {}\n",
            stage, histogram.count
        ));
    }
}

fn render_compression(out: &mut String, input: u64, output: u64, skipped: u64) {
    out.push_str("# HELP mtl_compression_bytes_total Bytes before/after response compression.\n");
    out.push_str("# TYPE mtl_compression_bytes_total counter\n");
    out.push_str(&format!(
        "mtl_compression_bytes_total{{direction=\"input\"}} {input}\n"
    ));
    out.push_str(&format!(
        "mtl_compression_bytes_total{{direction=\"output\"}} {output}\n"
    ));
    out.push_str("# HELP mtl_compression_skipped_total Responses left uncompressed.\n");
    out.push_str("# TYPE mtl_compression_skipped_total counter\n");
    out.push_str(&format!(
        "mtl_compression_skipped_total{{reason=\"not_beneficial\"}} {skipped}\n"
    ));
}

fn render_projection(out: &mut String) {
    let statuses = super::runtime::all_runtime_statuses();
    let mut events_total = 0u64;
    let mut lag_bytes = 0u64;
    let mut materializations = 0u64;
    let mut materialize_micros = 0u64;
    let mut max_materialize_micros = 0u64;
    let mut rotations = 0u64;
    let mut line_errors = 0u64;
    let mut warming = 0u64;
    let mut truncated = 0u64;
    let mut snapshot_reads = 0u64;
    let mut warming_hits = 0u64;
    let mut events_ingested = 0u64;
    let mut runtimes = 0u64;
    let mut sealed = 0u64;
    let mut snapshot_version = 0u64;
    let mut generation = 0u64;
    let mut snapshot_age_seconds = 0u64;
    for status in &statuses {
        runtimes += 1;
        events_total = events_total.saturating_add(status.events);
        lag_bytes = lag_bytes.saturating_add(status.lag_bytes);
        materializations = materializations.saturating_add(status.materializations);
        materialize_micros = materialize_micros.saturating_add(status.materialize_micros);
        max_materialize_micros = max_materialize_micros.max(status.max_materialize_micros);
        rotations = rotations.saturating_add(status.rotations);
        line_errors = line_errors.saturating_add(status.line_errors);
        snapshot_reads = snapshot_reads.saturating_add(status.snapshot_reads);
        warming_hits = warming_hits.saturating_add(status.warming_hits);
        events_ingested = events_ingested.saturating_add(status.events_ingested);
        if status.warming {
            warming += 1;
        }
        if status.window_truncated {
            truncated += 1;
        }
        if status.sealed {
            sealed += 1;
        }
        snapshot_version = snapshot_version.max(status.snapshot_version);
        generation = generation.max(status.generation);
        snapshot_age_seconds = snapshot_age_seconds.max(status.snapshot_age_seconds);
    }
    out.push_str("# HELP mtl_projection_runtimes Telemetry runtimes tracked in this process.\n");
    out.push_str("# TYPE mtl_projection_runtimes gauge\n");
    out.push_str(&format!("mtl_projection_runtimes {runtimes}\n"));
    out.push_str(
        "# HELP mtl_projection_events_total Parsed events retained in projection windows.\n",
    );
    out.push_str("# TYPE mtl_projection_events_total counter\n");
    out.push_str(&format!("mtl_projection_events_total {events_total}\n"));
    out.push_str("# HELP mtl_projection_events_ingested_total Parsed events ever ingested.\n");
    out.push_str("# TYPE mtl_projection_events_ingested_total counter\n");
    out.push_str(&format!(
        "mtl_projection_events_ingested_total {events_ingested}\n"
    ));
    out.push_str(
        "# HELP mtl_projection_lag_bytes Unconsumed artifact bytes in projection windows.\n",
    );
    out.push_str("# TYPE mtl_projection_lag_bytes gauge\n");
    out.push_str(&format!("mtl_projection_lag_bytes {lag_bytes}\n"));
    out.push_str(
        "# HELP mtl_projection_replay_total Projection materializations (snapshot rebuilds).\n",
    );
    out.push_str("# TYPE mtl_projection_replay_total counter\n");
    out.push_str(&format!("mtl_projection_replay_total {materializations}\n"));
    out.push_str("# HELP mtl_projection_materialize_seconds Time spent materializing snapshots.\n");
    out.push_str("# TYPE mtl_projection_materialize_seconds counter\n");
    out.push_str(&format!(
        "mtl_projection_materialize_seconds {}\n",
        materialize_micros as f64 / 1_000_000.0
    ));
    out.push_str(
        "# HELP mtl_projection_materialize_seconds_max Longest snapshot materialization.\n",
    );
    out.push_str("# TYPE mtl_projection_materialize_seconds_max gauge\n");
    out.push_str(&format!(
        "mtl_projection_materialize_seconds_max {}\n",
        max_materialize_micros as f64 / 1_000_000.0
    ));
    out.push_str("# HELP mtl_projection_rotations_total Tailer rotation/truncation resets.\n");
    out.push_str("# TYPE mtl_projection_rotations_total counter\n");
    out.push_str(&format!("mtl_projection_rotations_total {rotations}\n"));
    out.push_str("# HELP mtl_projection_line_errors_total Artifact lines that failed to parse.\n");
    out.push_str("# TYPE mtl_projection_line_errors_total counter\n");
    out.push_str(&format!("mtl_projection_line_errors_total {line_errors}\n"));
    out.push_str("# HELP mtl_projection_warming_runtimes Runtimes without a published snapshot.\n");
    out.push_str("# TYPE mtl_projection_warming_runtimes gauge\n");
    out.push_str(&format!("mtl_projection_warming_runtimes {warming}\n"));
    out.push_str(
        "# HELP mtl_projection_window_truncated_runtimes Runtimes serving a tail window.\n",
    );
    out.push_str("# TYPE mtl_projection_window_truncated_runtimes gauge\n");
    out.push_str(&format!(
        "mtl_projection_window_truncated_runtimes {truncated}\n"
    ));
    out.push_str("# HELP mtl_projection_sealed_runtimes Runtimes that observed a rotation.\n");
    out.push_str("# TYPE mtl_projection_sealed_runtimes gauge\n");
    out.push_str(&format!("mtl_projection_sealed_runtimes {sealed}\n"));
    out.push_str("# HELP mtl_projection_snapshot_version Latest published snapshot version.\n");
    out.push_str("# TYPE mtl_projection_snapshot_version gauge\n");
    out.push_str(&format!(
        "mtl_projection_snapshot_version {snapshot_version}\n"
    ));
    out.push_str("# HELP mtl_projection_generation Highest tailer generation.\n");
    out.push_str("# TYPE mtl_projection_generation gauge\n");
    out.push_str(&format!("mtl_projection_generation {generation}\n"));
    out.push_str(
        "# HELP mtl_projection_snapshot_age_seconds Age of the oldest published snapshot.\n",
    );
    out.push_str("# TYPE mtl_projection_snapshot_age_seconds gauge\n");
    out.push_str(&format!(
        "mtl_projection_snapshot_age_seconds {snapshot_age_seconds}\n"
    ));
    out.push_str("# HELP mtl_cache_hits_total Requests served an already-published snapshot.\n");
    out.push_str("# TYPE mtl_cache_hits_total counter\n");
    out.push_str(&format!("mtl_cache_hits_total {snapshot_reads}\n"));
    out.push_str("# HELP mtl_cache_misses_total Requests served while warming.\n");
    out.push_str("# TYPE mtl_cache_misses_total counter\n");
    out.push_str(&format!("mtl_cache_misses_total {warming_hits}\n"));
}

fn render_capture(out: &mut String) {
    let snapshot = capture_health_snapshot();
    let mut lost: BTreeMap<String, u64> = BTreeMap::new();
    let mut events: BTreeMap<String, u64> = BTreeMap::new();
    if let Some(sources) = snapshot.get("sources").and_then(|value| value.as_object()) {
        for (name, row) in sources {
            let kind = name
                .split(':')
                .next()
                .unwrap_or("other")
                .to_ascii_lowercase();
            let kind = match kind.as_str() {
                "ssl" | "process" | "stdio" | "system" => kind,
                _ => "other".to_string(),
            };
            let source_lost = row
                .get("lost")
                .and_then(|value| value.as_u64())
                .unwrap_or(0);
            let rate_limited = row
                .get("rate_limited")
                .and_then(|value| value.as_u64())
                .unwrap_or(0);
            *lost.entry(kind.clone()).or_insert(0) += source_lost;
            *lost.entry(format!("{kind}_rate_limited")).or_insert(0) += rate_limited;
            let processed = row
                .get("events_processed")
                .or_else(|| row.get("events"))
                .and_then(|value| value.as_u64())
                .unwrap_or(0);
            *events.entry(kind).or_insert(0) += processed;
        }
    }
    out.push_str(
        "# HELP mtl_bpf_dropped_total Capture-side dropped events (exact witness counts).\n",
    );
    out.push_str("# TYPE mtl_bpf_dropped_total counter\n");
    for (reason, count) in &lost {
        let reason = match reason.as_str() {
            "ssl" | "process" | "stdio" | "system" => "user_read",
            "ssl_rate_limited"
            | "process_rate_limited"
            | "stdio_rate_limited"
            | "system_rate_limited" => "rate_limited",
            _ => "other",
        };
        out.push_str(&format!(
            "mtl_bpf_dropped_total{{reason=\"{}\"}} {}\n",
            escape_label(reason),
            count
        ));
    }
    out.push_str("# HELP mtl_bpf_events_total Capture events observed per source kind.\n");
    out.push_str("# TYPE mtl_bpf_events_total counter\n");
    for (source, count) in &events {
        out.push_str(&format!(
            "mtl_bpf_events_total{{source=\"{}\"}} {count}\n",
            escape_label(source)
        ));
    }
}

fn render_process(out: &mut String) {
    let rss = resident_memory_bytes().unwrap_or(0);
    out.push_str("# HELP mtl_process_resident_memory_bytes Process RSS.\n");
    out.push_str("# TYPE mtl_process_resident_memory_bytes gauge\n");
    out.push_str(&format!("mtl_process_resident_memory_bytes {rss}\n"));
    out.push_str("# HELP mtl_process_uptime_seconds Process uptime.\n");
    out.push_str("# TYPE mtl_process_uptime_seconds gauge\n");
    out.push_str(&format!(
        "mtl_process_uptime_seconds {}\n",
        global().started_at.elapsed().as_secs_f64()
    ));
    out.push_str("# HELP mtl_build_info Build metadata.\n");
    out.push_str("# TYPE mtl_build_info gauge\n");
    out.push_str(&format!(
        "mtl_build_info{{version=\"{}\"}} 1\n",
        escape_label(env!("CARGO_PKG_VERSION"))
    ));
}

fn resident_memory_bytes() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kilobytes: u64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kilobytes * 1024);
        }
    }
    None
}

fn render_service(out: &mut String, inner: &Inner) {
    out.push_str("# HELP mtl_http_errors_total HTTP responses with status >= 500.\n");
    out.push_str("# TYPE mtl_http_errors_total counter\n");
    out.push_str(&format!("mtl_http_errors_total {}\n", inner.http_errors));
    out.push_str(
        "# HELP mtl_http_response_cap_rejections_total Responses refused by the 8 MiB body cap.\n",
    );
    out.push_str("# TYPE mtl_http_response_cap_rejections_total counter\n");
    out.push_str(&format!(
        "mtl_http_response_cap_rejections_total {}\n",
        inner.response_cap_rejections
    ));
    out.push_str("# HELP mtl_http_stream_responses_total Streaming response bodies started.\n");
    out.push_str("# TYPE mtl_http_stream_responses_total counter\n");
    out.push_str(&format!(
        "mtl_http_stream_responses_total {}\n",
        inner.stream_responses
    ));
    out.push_str(
        "# HELP mtl_connection_rejections_total Connections refused by the concurrency cap.\n",
    );
    out.push_str("# TYPE mtl_connection_rejections_total counter\n");
    out.push_str(&format!(
        "mtl_connection_rejections_total {}\n",
        inner.connection_rejections
    ));
    out.push_str("# HELP mtl_active_connections Currently served HTTP connections.\n");
    out.push_str("# TYPE mtl_active_connections gauge\n");
    out.push_str(&format!(
        "mtl_active_connections {}\n",
        inner.active_connections
    ));
    out.push_str("# HELP mtl_response_bytes_total JSON response bytes produced.\n");
    out.push_str("# TYPE mtl_response_bytes_total counter\n");
    out.push_str(&format!(
        "mtl_response_bytes_total {}\n",
        global().total_response_bytes.load(Ordering::Relaxed)
    ));
    out.push_str("# HELP mtl_http_requests_all_total All handled requests.\n");
    out.push_str("# TYPE mtl_http_requests_all_total counter\n");
    out.push_str(&format!(
        "mtl_http_requests_all_total {}\n",
        global().total_requests.load(Ordering::Relaxed)
    ));
}

/// Render the whole exposition. Called from `GET /metrics`.
pub(crate) fn render_prometheus() -> String {
    let inner = match global().inner.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let mut out = String::with_capacity(16 * 1024);
    render_http(&mut out, &inner.requests);
    render_latency(&mut out, &inner.latency);
    render_analyzer(&mut out, &inner.analyzer_latency);
    render_compression(
        &mut out,
        inner.compression_input_bytes,
        inner.compression_output_bytes,
        inner.compression_skipped,
    );
    render_service(&mut out, &inner);
    render_capture(&mut out);
    render_projection(&mut out);
    render_process(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_whitelist_never_contains_run_or_session_ids() {
        let paths = [
            "/api/runs/live/sessions",
            "/api/runs/deadbeef/sessions/s-1-2/trajectory",
            "/api/runs/secret-run-id/events",
            "/api/metrics",
            "/api/unknown",
            "/index.html",
        ];
        for path in paths {
            let label = Route::from_path(path).as_str();
            assert!(
                !label.contains("secret") && !label.contains("deadbeef") && !label.contains("s-1"),
                "{path} leaked {label}"
            );
        }
        assert_eq!(Route::from_path("/api/runs/abc/events"), Route::Events);
        assert_eq!(
            Route::from_path("/api/runs/abc/sessions/x/spans"),
            Route::Spans
        );
    }

    #[test]
    fn metrics_contract_has_required_series_and_no_run_labels() {
        record_http(Route::Sessions, 200, Duration::from_micros(1200));
        record_analyzer_latency("projection", Duration::from_micros(500));
        record_compression(10, 5);
        let text = render_prometheus();
        for required in [
            "mtl_http_requests_total",
            "mtl_http_request_duration_seconds_bucket",
            "mtl_analyzer_latency_seconds",
            "mtl_projection_lag_bytes",
            "mtl_projection_replay_total",
            "mtl_cache_hits_total",
            "mtl_compression_bytes_total",
            "mtl_connection_rejections_total",
            "mtl_projection_window_truncated_runtimes",
        ] {
            assert!(text.contains(required), "missing {required}");
        }
        assert!(!text.contains("run_id="), "run_id must not be a label");
        assert!(
            !text.contains("session_id="),
            "session_id must not be a label"
        );
    }

    #[test]
    fn quantiles_are_monotonic_and_bounded() {
        let mut histogram = Histogram::default();
        for micros in [100u64, 200, 300, 900, 5_000, 50_000] {
            histogram.record(micros);
        }
        let p50 = histogram.quantile(0.5).unwrap();
        let p99 = histogram.quantile(0.99).unwrap();
        assert!(p50 <= p99);
        assert!(p99 >= 50_000);
    }
}

// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Terminal observability dashboard (`mtagentlens top`).
//!
//! A run-scoped, read-only surface over the collector's loopback telemetry
//! API: `/api/status`, `/api/runs/:run/sessions`, and each session's
//! trajectory/stats projections. Rendering is [ratatui] on top of
//! [crossterm]; the module never opens probes, the database or raw artifacts,
//! and it performs no metric arithmetic of its own — every duration, token
//! count and pairing verdict is displayed exactly as the server projected it.
//! Missing values render as `—`; a measured zero renders as `0`.
//!
//! Three MVP views share one data model with the Web workbench:
//!
//! * **Sessions** — AgentSight-style ranking of agent sessions with an
//!   optional right-hand preview (width ≥ 100).
//! * **Trajectory** — a request/tool/effect ledger; children indent under
//!   their `parent_span_id` when the backend witnesses the link, otherwise the
//!   ledger stays flat instead of inventing hierarchy.
//! * **Stats** — the projected aggregate grid plus a per-request table built
//!   from trajectory request rows.
//!
//! `--once` renders every view through ratatui's `TestBackend` and prints
//! deterministic plain text for scripts and tests.

use anyhow::{Context, Result, bail};
use crossterm::cursor::{Hide, Show};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode, size,
};
use ratatui::Frame;
use ratatui::Terminal;
use ratatui::backend::{CrosstermBackend, TestBackend};
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Cell, Clear, HighlightSpacing, Paragraph, Row, Table, TableState, Wrap,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::io::{self, IsTerminal, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};
use tui_big_text::{BigText, PixelSize};

/// Monochrome terminal palette. Every value is black / white / greyscale
/// (equal RGB channels) and hierarchy comes from luminance, weight and glyphs,
/// never hue. The aliases keep semantic call sites readable: "accent" means the
/// brightest available ink, "red" means the strongest attention weight.
const BG: Color = Color::Black;
const RULE: Color = Color::Rgb(34, 34, 34);
const TEXT: Color = Color::Rgb(232, 232, 232);
const ACCENT: Color = Color::Rgb(255, 255, 255);
const DIM: Color = Color::Rgb(122, 122, 122);
const FAINT: Color = Color::Rgb(74, 74, 74);
const CYAN: Color = Color::Rgb(200, 200, 200);
const GREEN: Color = Color::Rgb(210, 210, 210);
const AMBER: Color = Color::Rgb(186, 186, 186);
const RED: Color = Color::Rgb(255, 255, 255);
const VIOLET: Color = Color::Rgb(166, 166, 166);
const SELECT: Color = Color::Rgb(28, 28, 28);

/// Brand accent: the same cyan-blue as the Web workbench (`#6cc2ff`).
/// Used sparingly — the launch wordmark and the live dot — so the rest of
/// the dashboard stays calm monochrome (terminal palette discipline).
const BRAND: Color = Color::Rgb(108, 194, 255);
/// Brighter brand ink for the splash wordmark's leading edge.
const BRAND_BRIGHT: Color = Color::Rgb(170, 220, 255);

/// Splash animation tick: ~16 fps. The old 250 ms full-frame redraw read as
/// slow and stuttery; the launch screen now animates on its own fine-grained
/// tick while the dashboard keeps the coarse poll slice.
const SPLASH_TICK: Duration = Duration::from_millis(60);

/// Poll slice: small enough for the live-dot pulse, large enough to stay idle.
const TICK: Duration = Duration::from_millis(250);
/// The live dot swaps brightness on this period.
const PULSE: Duration = Duration::from_millis(500);
/// Three missed refresh intervals means the displayed data is stale.
const STALE_FACTOR: u32 = 3;
/// Maximum ledger indentation depth; deeper spans stay at the cap so a
/// pathological parent chain cannot push content out of the viewport.
const MAX_DEPTH: usize = 3;

// ── Phase 1 API DTOs (mirror `collector/src/telemetry/model.rs`) ────────────
//
// The server DTOs derive `Serialize` only; the terminal owns these read-only
// `Deserialize` shapes. `#[serde(default)]` keeps both the pre-pairing and the
// post-pairing server renderable: new fields are nullable-safe and unknown
// fields are ignored. The telemetry contract is authoritative for names.

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Diagnostics {
    truncated: bool,
    window_start_ns: Option<u64>,
    window_end_ns: Option<u64>,
    synthetic_ids: bool,
    source: String,
    drops: u64,
    line_errors: u64,
    pairing: String,
    requests_total: u64,
    requests_paired: u64,
    requests_ambiguous: u64,
    requests_unpaired: u64,
    tools_proposed: u64,
    tools_dispatched: u64,
    tools_paired: u64,
    ttft_requests: u64,
    unattributed_effects: u64,
    open_spans: u64,
    // ADR-0023 additive diagnostics: a tail window is not the whole artifact,
    // and a warming response has no values at all (never fake zeros).
    window_truncated: bool,
    warming: bool,
    spans_truncated: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct RuntimeStatus {
    health: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct ActivityStatus {
    sessions: u64,
    requests: u64,
    processes: u64,
    files: u64,
    network: u64,
    truncated: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct StatusPayload {
    runtime: RuntimeStatus,
    activity: ActivityStatus,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct AgentIdentity {
    id: String,
    name: String,
    basis: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct SessionRow {
    session_id: String,
    run_id: String,
    derivation: String,
    profile: String,
    agent: Option<AgentIdentity>,
    started_at_ns: Option<u64>,
    ended_at_ns: Option<u64>,
    status: String,
    requests: u64,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_read_tokens: Option<u64>,
    cache_write_tokens: Option<u64>,
    model: Option<String>,
    tool_calls: u64,
    errors: u64,
    processes: u64,
    files: u64,
    network: u64,
    root_pid: Option<u32>,
    root_start_ns: Option<u64>,
    wall_ms: Option<u64>,
    llm_ms: Option<u64>,
    tool_sum_ms: Option<u64>,
    ttft_avg_ms: Option<u64>,
    ttft_requests: u64,
    pairing: String,
    spans: u64,
    /// True while this row came from the cross-run index and its run-scoped
    /// session detail has not been fetched yet. Detail-only columns render
    /// `—` instead of a fabricated `0` until `Enter`/selection loads them.
    #[serde(skip)]
    from_index: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct SessionsPayload {
    run_id: String,
    data: Vec<SessionRow>,
    diagnostics: Diagnostics,
}

/// One row of `GET /api/sessions` (`mtagentlens.sessions-index/v1`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct SessionIndexRow {
    run_id: String,
    session_id: String,
    agent: Option<AgentIdentity>,
    model: Option<String>,
    status: String,
    requests: u64,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    wall_ms: Option<u64>,
    pairing: String,
    spans: u64,
    started_at_ns: Option<u64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct SessionsIndexPayload {
    schema: String,
    data: Vec<SessionIndexRow>,
    next_cursor: Option<String>,
    exhausted: bool,
    diagnostics: Diagnostics,
}

/// `GET /api/runs` returns a bare JSON array of run summaries.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct RunSummaryRow {
    run_id: String,
    status: String,
    started_at_ns: Option<u64>,
    scenario_ids: Vec<String>,
}

/// `GET /api/runs/:run/sessions/:id` — lazy detail for an index row.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct SessionDetailPayload {
    data: Option<SessionRow>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct InspectorRow {
    seq: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct InspectorPayload {
    data: Vec<InspectorRow>,
    next_cursor: Option<String>,
    exhausted: bool,
}

// `/spans` (mtagentlens.spans/v1): OTLP JSON-shaped span tree. Attributes are
// rendered as witnessed; a missing value stays unknown, never a fabricated 0.

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
struct SpanAttributeValue {
    #[serde(rename = "stringValue")]
    string_value: Option<String>,
    #[serde(rename = "intValue")]
    int_value: Option<String>,
    #[serde(rename = "doubleValue")]
    double_value: Option<f64>,
    #[serde(rename = "boolValue")]
    bool_value: Option<bool>,
    #[serde(rename = "arrayValue")]
    array_value: Option<SpanArrayValue>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
struct SpanArrayValue {
    values: Vec<SpanAttributeValue>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
struct SpanAttribute {
    key: String,
    value: SpanAttributeValue,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
struct SpanStatus {
    code: String,
    message: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
struct SpanEvent {
    name: String,
    time_ns: u64,
    attributes: Vec<SpanAttribute>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
struct TraceSpan {
    trace_id: String,
    span_id: String,
    parent_span_id: Option<String>,
    name: String,
    kind: String,
    start_time_ns: u64,
    end_time_ns: Option<u64>,
    duration_ms: Option<u64>,
    status: SpanStatus,
    attributes: Vec<SpanAttribute>,
    events: Vec<SpanEvent>,
    mtl_observation_id: Option<String>,
    open: bool,
}

impl TraceSpan {
    fn attribute(&self, key: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|attribute| attribute.key == key)
            .and_then(|attribute| attribute.value.string_value.as_deref())
    }

    fn status_label(&self) -> &str {
        if self.status.code.is_empty() {
            "—"
        } else {
            self.status.code.as_str()
        }
    }

    /// Duration is only rendered when the span is closed and the projection
    /// witnessed an end; an open span stays `—` (never 0ms).
    fn rendered_duration(&self) -> Option<u64> {
        if self.open || self.end_time_ns.is_none() {
            None
        } else {
            self.duration_ms
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct SpansData {
    trace_id: String,
    spans: Vec<TraceSpan>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct SpansPayload {
    schema: String,
    run_id: String,
    session_id: String,
    data: SpansData,
    next_cursor: Option<String>,
    exhausted: bool,
    diagnostics: Diagnostics,
}

/// Loaded span tree for one selected session.
#[derive(Debug, Clone)]
struct SessionSpans {
    run_id: String,
    session_id: String,
    trace_id: String,
    spans: Vec<TraceSpan>,
    /// True when the page walk hit its bound before `exhausted`.
    truncated: bool,
    diagnostics: Diagnostics,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct TrajectoryRow {
    row_id: String,
    kind: String,
    timestamp_ns: u64,
    status: String,
    title: String,
    detail: Option<String>,
    model: Option<String>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    tool_name: Option<String>,
    agent: Option<AgentIdentity>,
    span_id: String,
    end_timestamp_ns: Option<u64>,
    duration_ms: Option<u64>,
    ttft_ms: Option<u64>,
    /// Parent witness. The frozen contract names this `parent_span_id`; the
    /// alias keeps older/prototype payloads that send `parent_row_id`.
    #[serde(alias = "parent_row_id")]
    parent_span_id: Option<String>,
    pairing: Option<String>,
    tool_call_id: Option<String>,
    provenance: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct TrajectoryPayload {
    data: Vec<TrajectoryRow>,
    // ADR-0023 §9.2: opaque keyset cursor; the TUI never parses it.
    next_cursor: Option<String>,
    exhausted: bool,
    diagnostics: Diagnostics,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct StatsData {
    requests: u64,
    llm_ms: Option<u64>,
    tool_sum_ms: Option<u64>,
    tool_union_ms: Option<u64>,
    ttft_sum_ms: Option<u64>,
    ttft_requests: u64,
    decode_ms: Option<u64>,
    decode_tokens: Option<u64>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_read_tokens: Option<u64>,
    cache_write_tokens: Option<u64>,
    prompt_total_tokens: Option<u64>,
    cache_hit_rate: Option<f64>,
    wall_ms: Option<u64>,
    derivation: String,
    model: Option<String>,
    paired_requests: u64,
    ambiguous_requests: u64,
    unpaired_requests: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct StatsPayload {
    data: StatsData,
}

#[derive(Debug, Clone)]
struct SessionDetails {
    run_id: String,
    session_id: String,
    trajectory: TrajectoryPayload,
    stats: StatsPayload,
    /// True when the trajectory page bound was hit before `exhausted`.
    trajectory_truncated: bool,
    /// Bounded inspector row count for this session (`None` = endpoint absent).
    inspector_events: Option<usize>,
}

#[derive(Debug, Clone, Default)]
struct Bundle {
    status: Option<StatusPayload>,
    /// Run-scoped sessions (`/api/runs/:run/sessions`).
    sessions: Option<SessionsPayload>,
    details: Option<SessionDetails>,
    /// Raw cross-run index (`/api/sessions`) and its display mapping.
    index: Option<SessionsIndexPayload>,
    index_view: Option<SessionsPayload>,
    /// Lazily loaded `/spans` tree for the selected session (Trace view).
    spans: Option<SessionSpans>,
}

/// Map cross-run index rows onto the run-scoped row shape the views already
/// consume. Only fields the index actually carried are populated;
/// `from_index` keeps detail-only columns at `—` until the lazy fetch lands.
fn index_view(payload: &SessionsIndexPayload) -> SessionsPayload {
    SessionsPayload {
        run_id: "all".to_string(),
        data: payload
            .data
            .iter()
            .map(|row| SessionRow {
                session_id: row.session_id.clone(),
                run_id: row.run_id.clone(),
                agent: row.agent.clone(),
                model: row.model.clone(),
                status: row.status.clone(),
                requests: row.requests,
                input_tokens: row.input_tokens,
                output_tokens: row.output_tokens,
                wall_ms: row.wall_ms,
                pairing: row.pairing.clone(),
                spans: row.spans,
                started_at_ns: row.started_at_ns,
                from_index: true,
                ..SessionRow::default()
            })
            .collect(),
        diagnostics: payload.diagnostics.clone(),
    }
}

// ── HTTP client (std TcpStream; no HTTP crate for one loopback service) ─────

fn encode_path_segment(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    out
}

/// Typed transport failure so the UI can distinguish "projection is still
/// warming" and "a bearer token is required" from a genuine outage. A dead
/// collector keeps the last good frame; warming/auth states are explicit and
/// never rendered as zero measurements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FetchErrorKind {
    Warming,
    AuthRequired,
    Forbidden,
    InvalidCursor,
    NotFound,
    Network,
    Decode,
    Http,
}

#[derive(Debug, Clone)]
struct FetchError {
    kind: FetchErrorKind,
    detail: String,
}

impl FetchError {
    fn new(kind: FetchErrorKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
        }
    }

    fn is_warming(&self) -> bool {
        self.kind == FetchErrorKind::Warming
    }

    fn is_auth(&self) -> bool {
        matches!(
            self.kind,
            FetchErrorKind::AuthRequired | FetchErrorKind::Forbidden
        )
    }
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.detail)
    }
}

/// Bearer token for token-protected collectors (ADR-0023 §4). Read from the
/// environment once per request; never displayed or logged.
fn auth_token() -> Option<String> {
    std::env::var("MTAGENTLENS_AUTH_TOKEN")
        .ok()
        .map(|token| token.trim().to_string())
        .filter(|token| !token.is_empty())
}

/// One HTTP GET against loopback. The response is bounded by the collector's
/// own 8 MiB cap; `--once` and interactive rendering both use this path.
fn fetch_json<T: DeserializeOwned>(port: u16, path: &str) -> std::result::Result<T, FetchError> {
    let address = ("127.0.0.1", port)
        .to_socket_addrs()
        .map_err(|error| {
            FetchError::new(
                FetchErrorKind::Network,
                format!("resolve loopback: {error}"),
            )
        })?
        .next()
        .ok_or_else(|| {
            FetchError::new(FetchErrorKind::Network, "no loopback address".to_string())
        })?;
    let mut stream =
        TcpStream::connect_timeout(&address, Duration::from_secs(2)).map_err(|error| {
            FetchError::new(
                FetchErrorKind::Network,
                format!("connect to 127.0.0.1:{port}: {error}"),
            )
        })?;
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .map_err(|error| {
            FetchError::new(FetchErrorKind::Network, format!("read timeout: {error}"))
        })?;
    stream
        .set_write_timeout(Some(Duration::from_secs(3)))
        .map_err(|error| {
            FetchError::new(FetchErrorKind::Network, format!("write timeout: {error}"))
        })?;
    let authorization = auth_token()
        .map(|token| format!("Authorization: Bearer {token}\r\n"))
        .unwrap_or_default();
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{authorization}Connection: close\r\n\r\n"
    )
    .map_err(|error| FetchError::new(FetchErrorKind::Network, format!("write request: {error}")))?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response).map_err(|error| {
        FetchError::new(FetchErrorKind::Network, format!("read response: {error}"))
    })?;
    let split = response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| {
            FetchError::new(
                FetchErrorKind::Decode,
                "malformed HTTP response".to_string(),
            )
        })?;
    let head = String::from_utf8_lossy(&response[..split]);
    let status: u16 = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let body = &response[split + 4..];
    if !(200..300).contains(&status) {
        return Err(http_error(status, body, path));
    }
    serde_json::from_slice(body)
        .map_err(|error| FetchError::new(FetchErrorKind::Decode, format!("decode {path}: {error}")))
}

fn http_error(status: u16, body: &[u8], path: &str) -> FetchError {
    let payload = serde_json::from_slice::<serde_json::Value>(body).ok();
    let code = payload
        .as_ref()
        .and_then(|value| value.get("error"))
        .and_then(|value| value.as_str())
        .unwrap_or("");
    let message = payload
        .as_ref()
        .and_then(|value| value.get("message"))
        .and_then(|value| value.as_str())
        .unwrap_or("");
    let detail = match (code.is_empty(), message.is_empty()) {
        (true, _) => format!("collector returned HTTP {status} for {path}"),
        (false, true) => format!("collector returned HTTP {status} ({code}) for {path}"),
        (false, false) => {
            format!("collector returned HTTP {status} ({code}: {message}) for {path}")
        }
    };
    let kind = match (status, code) {
        (503, "warming") => FetchErrorKind::Warming,
        (401, _) => FetchErrorKind::AuthRequired,
        (403, _) => FetchErrorKind::Forbidden,
        (404, _) => FetchErrorKind::NotFound,
        (400, "invalid_cursor") => FetchErrorKind::InvalidCursor,
        _ => FetchErrorKind::Http,
    };
    FetchError::new(kind, detail)
}

// ── keyset pagination (ADR-0023 §9.2) ──────────────────────────────────────

const TRAJECTORY_PAGE_LIMIT: usize = 1000;
const MAX_TRAJECTORY_PAGES: usize = 10;
const INSPECTOR_PAGE_LIMIT: usize = 200;
const MAX_INSPECTOR_PAGES: usize = 5;
const SPAN_PAGE_LIMIT: usize = 5_000;
/// `/spans` is bounded at 5 000 spans/session server-side; the walk still has
/// a hard page bound so a future larger page can never stall the terminal.
const MAX_SPAN_PAGES: usize = 4;

/// One page plus its opaque `next_cursor`. The TUI only forwards the cursor
/// string; it never constructs or inspects one.
#[derive(Debug, Clone, Default)]
struct Page<T> {
    data: Vec<T>,
    next_cursor: Option<String>,
    exhausted: bool,
    diagnostics: Diagnostics,
}

/// Follow keyset pages until exhausted or the page bound is hit. A bounded walk
/// guarantees a pathological artifact cannot stall the dashboard; `truncated`
/// is surfaced in the UI instead of silently pretending the list is complete.
fn collect_pages<T>(
    mut fetch: impl FnMut(Option<&str>) -> std::result::Result<Page<T>, FetchError>,
    max_pages: usize,
) -> std::result::Result<(Vec<T>, bool, Diagnostics), FetchError> {
    let mut all = Vec::new();
    let mut cursor: Option<String> = None;
    let mut diagnostics = Diagnostics::default();
    let mut truncated = false;
    for page_index in 0..max_pages {
        let page = fetch(cursor.as_deref())?;
        diagnostics = page.diagnostics;
        all.extend(page.data);
        if page.exhausted || page.next_cursor.is_none() {
            return Ok((all, false, diagnostics));
        }
        cursor = page.next_cursor;
        truncated = page_index + 1 == max_pages;
    }
    Ok((all, truncated, diagnostics))
}

fn trajectory_path(run_id: &str, session_id: &str, cursor: Option<&str>) -> String {
    let base = format!(
        "/api/runs/{}/sessions/{}/trajectory?limit={TRAJECTORY_PAGE_LIMIT}",
        encode_path_segment(run_id),
        encode_path_segment(session_id)
    );
    match cursor {
        Some(cursor) => format!("{base}&cursor={}", encode_path_segment(cursor)),
        None => base,
    }
}

fn inspector_path(run_id: &str, session_id: &str, cursor: Option<&str>) -> String {
    let base = format!(
        "/api/runs/{}/sessions/{}/inspector?limit={INSPECTOR_PAGE_LIMIT}",
        encode_path_segment(run_id),
        encode_path_segment(session_id)
    );
    match cursor {
        Some(cursor) => format!("{base}&cursor={}", encode_path_segment(cursor)),
        None => base,
    }
}

fn spans_path(run_id: &str, session_id: &str, cursor: Option<&str>) -> String {
    let base = format!(
        "/api/runs/{}/sessions/{}/spans?limit={SPAN_PAGE_LIMIT}",
        encode_path_segment(run_id),
        encode_path_segment(session_id)
    );
    match cursor {
        Some(cursor) => format!("{base}&cursor={}", encode_path_segment(cursor)),
        None => base,
    }
}

/// Fetch the span tree for one session. `/spans` is a bounded single object
/// (5 000 spans, pre-order); the keyset walk follows any `next_cursor` up to a
/// hard page bound and reports when the bound was hit.
fn fetch_spans(
    port: u16,
    run_id: &str,
    session_id: &str,
) -> std::result::Result<SessionSpans, FetchError> {
    let (mut spans, truncated, diagnostics) = collect_pages(
        |cursor| {
            let payload =
                fetch_json::<SpansPayload>(port, &spans_path(run_id, session_id, cursor))?;
            Ok(Page {
                data: payload.data.spans,
                next_cursor: payload.next_cursor,
                exhausted: payload.exhausted,
                diagnostics: payload.diagnostics,
            })
        },
        MAX_SPAN_PAGES,
    )?;
    // Keep the server's pre-order (the contract guarantees root-first), but
    // drop exact duplicate span_ids defensively so the tree cannot render the
    // same node twice when a page boundary overlaps.
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    spans.retain(|span| span.span_id.is_empty() || seen.insert(span.span_id.clone()));
    let trace_id = spans
        .first()
        .map(|span| span.trace_id.clone())
        .unwrap_or_default();
    Ok(SessionSpans {
        run_id: run_id.to_string(),
        session_id: session_id.to_string(),
        trace_id,
        spans,
        truncated,
        diagnostics,
    })
}

fn fetch_trajectory_paginated(
    port: u16,
    run_id: &str,
    session_id: &str,
) -> std::result::Result<(TrajectoryPayload, bool, Diagnostics), FetchError> {
    let (rows, truncated, diagnostics) = collect_pages(
        |cursor| {
            let payload = fetch_json::<TrajectoryPayload>(
                port,
                &trajectory_path(run_id, session_id, cursor),
            )?;
            Ok(Page {
                data: payload.data,
                next_cursor: payload.next_cursor,
                exhausted: payload.exhausted,
                diagnostics: payload.diagnostics,
            })
        },
        MAX_TRAJECTORY_PAGES,
    )?;
    let mut trajectory = TrajectoryPayload {
        data: rows,
        next_cursor: None,
        exhausted: !truncated,
        diagnostics: diagnostics.clone(),
    };
    // The caller merges the page diagnostics into its own display path.
    trajectory.diagnostics = diagnostics.clone();
    Ok((trajectory, truncated, diagnostics))
}

/// Bounded inspector walk. Returns `None` when the collector has no inspector
/// endpoint (404), `Some(rows)` otherwise. Invalid cursors surface as errors
/// instead of silently restarting from page one.
fn fetch_inspector_events(
    port: u16,
    run_id: &str,
    session_id: &str,
) -> std::result::Result<Option<usize>, FetchError> {
    match collect_pages(
        |cursor| {
            let payload =
                fetch_json::<InspectorPayload>(port, &inspector_path(run_id, session_id, cursor))?;
            Ok(Page {
                data: payload.data,
                next_cursor: payload.next_cursor,
                exhausted: payload.exhausted,
                diagnostics: Diagnostics::default(),
            })
        },
        MAX_INSPECTOR_PAGES,
    ) {
        Ok((rows, _, _)) => Ok(Some(rows.len())),
        Err(error) if error.kind == FetchErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn fetch_session_summary(
    port: u16,
    run_id: &str,
    session_id: &str,
) -> std::result::Result<Option<SessionRow>, FetchError> {
    let path = format!(
        "/api/runs/{}/sessions/{}",
        encode_path_segment(run_id),
        encode_path_segment(session_id)
    );
    let payload = fetch_json::<SessionDetailPayload>(port, &path)?;
    Ok(payload.data)
}

fn fetch_stats(
    port: u16,
    run_id: &str,
    session_id: &str,
) -> std::result::Result<StatsPayload, FetchError> {
    let path = format!(
        "/api/runs/{}/sessions/{}/stats",
        encode_path_segment(run_id),
        encode_path_segment(session_id)
    );
    fetch_json::<StatsPayload>(port, &path)
}

fn fetch_sessions_index(port: u16) -> std::result::Result<SessionsIndexPayload, FetchError> {
    // One bounded page (the index cap is 500 rows); `next_cursor`/`exhausted`
    // are displayed so an operator knows the cross-run list is clipped.
    fetch_json::<SessionsIndexPayload>(port, "/api/sessions?limit=500")
}

fn fetch_runs_index(port: u16) -> std::result::Result<Vec<RunSummaryRow>, FetchError> {
    fetch_json::<Vec<RunSummaryRow>>(port, "/api/runs")
}

// ── research-plane indicator (task-13 endpoints; read-only) ────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
enum ResearchState {
    Available,
    Unavailable,
}

#[derive(Debug, Clone)]
struct ResearchPlane {
    state: ResearchState,
    mode: String,
    review_only: bool,
    gates_not_run: u32,
    counts: Vec<(String, u64)>,
    source: String,
    reason: String,
}

impl Default for ResearchPlane {
    fn default() -> Self {
        Self {
            state: ResearchState::Unavailable,
            mode: String::new(),
            review_only: true,
            gates_not_run: 4,
            counts: Vec::new(),
            source: String::new(),
            reason: "not fetched".to_string(),
        }
    }
}

impl ResearchPlane {
    fn unavailable(reason: impl Into<String>) -> Self {
        Self {
            state: ResearchState::Unavailable,
            reason: reason.into(),
            ..Self::default()
        }
    }

    fn from_value(source: &str, value: &serde_json::Value) -> Self {
        // The research endpoints wrap their payload in `data` and put gate
        // status under `diagnostics.gates`; accept the flat shape too for
        // older/sparse fixtures. An explicit `research_preview=unavailable`
        // must never render as a g0_only "available" badge.
        let root = value
            .get("data")
            .filter(|data| data.is_object())
            .unwrap_or(value);
        let preview = root
            .get("research_preview")
            .or_else(|| value.get("research_preview"))
            .or_else(|| {
                value
                    .get("diagnostics")
                    .and_then(|diagnostics| diagnostics.get("research_preview"))
            })
            .and_then(|preview| preview.as_str());
        if preview == Some("unavailable") {
            let reason = root
                .get("reason")
                .or_else(|| value.get("reason"))
                .or_else(|| {
                    value
                        .get("diagnostics")
                        .and_then(|diagnostics| diagnostics.get("reason"))
                })
                .and_then(|reason| reason.as_str())
                .unwrap_or("research unavailable");
            return Self::unavailable(reason);
        }
        let mode = root
            .get("mode")
            .or_else(|| root.get("posture"))
            .or_else(|| root.get("research_preview"))
            .and_then(|mode| mode.as_str())
            .or(preview)
            .unwrap_or("g0_only")
            .to_string();
        let review_only = root
            .get("review_only")
            .and_then(|review_only| review_only.as_bool())
            .unwrap_or_else(|| {
                !root
                    .get("live_actionable")
                    .and_then(|live| live.as_bool())
                    .unwrap_or(false)
            });
        let gates = value
            .get("diagnostics")
            .and_then(|diagnostics| diagnostics.get("gates"))
            .or_else(|| value.get("gates"))
            .or_else(|| root.get("gates"));
        let gates_not_run = gates
            .and_then(|gates| gates.as_object())
            .map(|gates| {
                gates
                    .iter()
                    .filter(|(name, status)| {
                        name.starts_with('G')
                            && status.as_str() == Some("NOT_RUN")
                            && matches!(name.as_str(), "G1" | "G2" | "G3" | "G4")
                    })
                    .count() as u32
            })
            .filter(|count| *count > 0)
            .unwrap_or(4);
        let mut counts = Vec::new();
        if let Some(map) = root.get("counts").and_then(|counts| counts.as_object()) {
            for (name, count) in map {
                if let Some(count) = count.as_u64() {
                    counts.push((name.clone(), count));
                }
            }
        } else {
            for name in ["assessments", "certificates", "candidates", "claims"] {
                if let Some(count) = root
                    .get(name)
                    .and_then(|value| value.as_array().map(|rows| rows.len() as u64))
                {
                    counts.push((name.to_string(), count));
                }
            }
            for name in ["staged_claims", "unstaged_facts"] {
                if let Some(count) = root.get(name).and_then(|count| count.as_u64()) {
                    counts.push((name.to_string(), count));
                }
            }
        }
        counts.sort_by(|left, right| left.0.cmp(&right.0));
        counts.truncate(3);
        Self {
            state: ResearchState::Available,
            mode,
            review_only,
            gates_not_run,
            counts,
            source: source.to_string(),
            reason: String::new(),
        }
    }

    /// Compact footer/preview label. Deliberately states the review-only
    /// posture and NOT_RUN gates: nothing here is an actionable WAM decision.
    fn label(&self) -> String {
        match self.state {
            ResearchState::Unavailable => {
                if self.reason.is_empty() {
                    "research unavailable".to_string()
                } else {
                    format!("research unavailable ({})", self.reason)
                }
            }
            ResearchState::Available => {
                let mut label = format!(
                    "research {} · {} · G1–G4 {}",
                    if self.mode.is_empty() {
                        "g0_only"
                    } else {
                        &self.mode
                    },
                    if self.review_only {
                        "review-only"
                    } else {
                        "read-only"
                    },
                    if self.gates_not_run >= 4 {
                        "NOT_RUN".to_string()
                    } else {
                        format!("{} NOT_RUN", self.gates_not_run)
                    }
                );
                if !self.counts.is_empty() {
                    let counts = self
                        .counts
                        .iter()
                        .map(|(name, count)| format!("{name} {count}"))
                        .collect::<Vec<_>>()
                        .join(" · ");
                    label.push_str(" · ");
                    label.push_str(&counts);
                }
                label
            }
        }
    }
}

fn fetch_research_plane(port: u16, run_id: &str) -> ResearchPlane {
    for endpoint in ["wam", "cers"] {
        let path = format!("/api/runs/{}/{}", encode_path_segment(run_id), endpoint);
        match fetch_json::<serde_json::Value>(port, &path) {
            Ok(value) => return ResearchPlane::from_value(endpoint, &value),
            Err(error) if error.kind == FetchErrorKind::NotFound => continue,
            Err(error) => {
                return ResearchPlane::unavailable(error.detail);
            }
        }
    }
    ResearchPlane::unavailable("endpoint absent")
}

// ── View model ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum View {
    #[default]
    Sessions,
    Trajectory,
    Stats,
    Trace,
}

impl View {
    const ALL: [View; 4] = [View::Sessions, View::Trajectory, View::Stats, View::Trace];

    fn number(self) -> char {
        match self {
            View::Sessions => '1',
            View::Trajectory => '2',
            View::Stats => '3',
            View::Trace => '4',
        }
    }

    fn title(self) -> &'static str {
        match self {
            View::Sessions => "Sessions",
            View::Trajectory => "Trajectory",
            View::Stats => "Stats",
            View::Trace => "Trace",
        }
    }

    fn from_key(code: KeyCode) -> Option<View> {
        match code {
            KeyCode::Char('1') => Some(View::Sessions),
            KeyCode::Char('2') => Some(View::Trajectory),
            KeyCode::Char('3') => Some(View::Stats),
            KeyCode::Char('4') => Some(View::Trace),
            _ => None,
        }
    }
}

/// Ranking key for the Sessions ledger; `s` cycles it. Ranking is a
/// presentation concern over server-provided fields — no metric is recomputed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum SortKey {
    #[default]
    Tokens,
    Requests,
    Tools,
    Effects,
    Errors,
    Wall,
    Name,
}

impl SortKey {
    const ALL: [SortKey; 7] = [
        SortKey::Tokens,
        SortKey::Requests,
        SortKey::Tools,
        SortKey::Effects,
        SortKey::Errors,
        SortKey::Wall,
        SortKey::Name,
    ];

    fn next(self) -> Self {
        let index = Self::ALL
            .iter()
            .position(|key| *key == self)
            .unwrap_or_default();
        Self::ALL[(index + 1) % Self::ALL.len()]
    }
}

/// Which pane receives row movement: the primary ranking/ledger, or the
/// secondary preview/inspector pane.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Focus {
    #[default]
    Primary,
    Secondary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Overlay {
    Session,
    Row,
    /// Span detail from the Trace view.
    Span,
    Help,
}

/// One decoded key gesture. Kept separate from terminal IO so the keymap is
/// unit-testable without a terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Quit,
    Back,
    Refresh,
    Show(View),
    Up,
    Down,
    PageUp,
    PageDown,
    First,
    Last,
    Open,
    Sort,
    FocusNext,
    Filter,
    Help,
    /// `a`: toggle run-scoped vs cross-run sessions index.
    ToggleScope,
    /// `[` / `]`: cycle the run scope (live + archived runs).
    PrevRun,
    NextRun,
}

fn action_for_key(code: KeyCode, modifiers: KeyModifiers) -> Option<Action> {
    if modifiers.contains(KeyModifiers::CONTROL) {
        return (code == KeyCode::Char('c')).then_some(Action::Quit);
    }
    match code {
        KeyCode::Char('q') => Some(Action::Quit),
        KeyCode::Esc => Some(Action::Back),
        KeyCode::Char('r') => Some(Action::Refresh),
        KeyCode::Char('j') | KeyCode::Down => Some(Action::Down),
        KeyCode::Char('k') | KeyCode::Up => Some(Action::Up),
        KeyCode::PageDown => Some(Action::PageDown),
        KeyCode::PageUp => Some(Action::PageUp),
        KeyCode::Home | KeyCode::Char('g') => Some(Action::First),
        KeyCode::End | KeyCode::Char('G') => Some(Action::Last),
        KeyCode::Enter => Some(Action::Open),
        KeyCode::Tab => Some(Action::FocusNext),
        KeyCode::Char('s') => Some(Action::Sort),
        KeyCode::Char('/') => Some(Action::Filter),
        KeyCode::Char('?') => Some(Action::Help),
        KeyCode::Char('a') => Some(Action::ToggleScope),
        KeyCode::Char('[') => Some(Action::PrevRun),
        KeyCode::Char(']') => Some(Action::NextRun),
        other => View::from_key(other).map(Action::Show),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LinkStatus {
    Refreshed,
    Stale,
    Error,
    /// Projection is still materializing (`503 warming` + `Retry-After`).
    Warming,
    /// Collector requires a Bearer token (401/403).
    AuthRequired,
}

/// Data scope: one run (index 0 is always `live`) or the cross-run index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    Run(usize),
    All,
}

impl Default for Scope {
    fn default() -> Self {
        Self::Run(0)
    }
}

#[derive(Debug, Clone)]
struct App {
    port: u16,
    interval: Duration,
    view: View,
    run_id: String,
    /// Selection position inside the filtered+ranked session list.
    session_index: usize,
    /// Selection position inside the filtered ledger.
    trajectory_index: usize,
    /// Selection position inside the filtered request table.
    request_index: usize,
    /// Selection position inside the span tree (Trace view).
    span_index: usize,
    /// Scroll offset for preview / inspector / overlay panes.
    detail_scroll: usize,
    /// Scroll offset for the stats aggregate grid when focused.
    grid_scroll: usize,
    /// Show the one-time launch wordmark splash (interactive TTY only).
    splash: bool,
    focus: Focus,
    overlay: Option<Overlay>,
    sort: SortKey,
    filter: String,
    filter_before: String,
    filter_editing: bool,
    bundle: Bundle,
    /// Run selector: `live` plus archived runs from `GET /api/runs`.
    runs: Vec<RunSummaryRow>,
    scope: Scope,
    /// Explicit warming / auth state. A warming run has no values at all, so
    /// neither state may ever be rendered as zero measurements.
    warming: bool,
    auth_required: bool,
    research: ResearchPlane,
    research_run: Option<String>,
    last_error: Option<String>,
    last_refresh: Option<Instant>,
    last_attempt: Option<Instant>,
    details_attempt: Option<Instant>,
    spans_attempt: Option<Instant>,
    started: Instant,
    /// `--once` keeps the frame static; the interactive loop pulses the dot.
    animate: bool,
    /// Splash animation counter (250 ms tick); always 0 in `--once`/tests.
    splash_tick: u16,
}

impl App {
    fn new(port: u16, interval_seconds: u64) -> Self {
        Self {
            port,
            interval: Duration::from_secs(interval_seconds.max(1)),
            view: View::Sessions,
            run_id: "live".to_string(),
            session_index: 0,
            trajectory_index: 0,
            request_index: 0,
            span_index: 0,
            detail_scroll: 0,
            grid_scroll: 0,
            splash: false,
            focus: Focus::Primary,
            overlay: None,
            sort: SortKey::default(),
            filter: String::new(),
            filter_before: String::new(),
            filter_editing: false,
            bundle: Bundle::default(),
            runs: vec![RunSummaryRow {
                run_id: "live".to_string(),
                status: String::new(),
                started_at_ns: None,
                scenario_ids: Vec::new(),
            }],
            scope: Scope::default(),
            warming: false,
            auth_required: false,
            research: ResearchPlane::default(),
            research_run: None,
            last_error: None,
            last_refresh: None,
            last_attempt: None,
            details_attempt: None,
            spans_attempt: None,
            started: Instant::now(),
            animate: true,
            splash_tick: 0,
        }
    }

    /// Refresh status + the active scope's sessions, then the selected
    /// session's details. Every endpoint replaces its own last good value only
    /// on success, so a dead collector keeps the previous frame (masthead
    /// reports stale/offline). Warming and auth failures are explicit states;
    /// they never masquerade as zero-valued data.
    fn refresh(&mut self, port: u16) {
        self.port = port;
        self.last_attempt = Some(Instant::now());
        self.warming = false;
        self.auth_required = false;
        let mut errors = Vec::new();

        match fetch_json::<StatusPayload>(port, "/api/status") {
            Ok(status) => self.bundle.status = Some(status),
            Err(error) => {
                self.note_fetch_error(&error);
                errors.push(format!("status: {error}"));
            }
        }

        // Run selector data: `live` + archived runs. Failure keeps the
        // previous selector list; the first frame still has `live`.
        match fetch_runs_index(port) {
            Ok(runs) => self.merge_runs(runs),
            Err(error) => {
                self.note_fetch_error(&error);
                errors.push(format!("runs: {error}"));
            }
        }
        self.ensure_live_run();

        let previous_id = self.selected_session_id();
        let mut sessions_ok = false;
        match self.scope {
            Scope::All => match fetch_sessions_index(port) {
                Ok(payload) => {
                    sessions_ok = true;
                    self.bundle.index_view = Some(index_view(&payload));
                    self.bundle.index = Some(payload);
                    self.restore_selection(previous_id.as_deref());
                    self.last_refresh = Some(Instant::now());
                }
                Err(error) => {
                    self.note_fetch_error(&error);
                    errors.push(format!("sessions index: {error}"));
                }
            },
            Scope::Run(_) => {
                let run_id = self.scope_run_id();
                let path = format!("/api/runs/{}/sessions", encode_path_segment(&run_id));
                match fetch_json::<SessionsPayload>(port, &path) {
                    Ok(payload) => {
                        sessions_ok = true;
                        self.apply_sessions(payload, previous_id.as_deref());
                        self.last_refresh = Some(Instant::now());
                    }
                    Err(error) => {
                        self.note_fetch_error(&error);
                        errors.push(format!("sessions: {error}"));
                    }
                }
            }
        }

        // Research-plane indicator: one bounded probe per run change, read-only.
        let effective_run = self.selected_run_id_or_scope();
        if self.research_run.as_deref() != Some(effective_run.as_str()) {
            self.research = fetch_research_plane(port, &effective_run);
            self.research_run = Some(effective_run);
        }

        if sessions_ok && self.selected_session().is_some() {
            if let Err(error) = self.refresh_details(port) {
                errors.push(format!("{error}"));
            }
        }

        self.last_error = if errors.is_empty() {
            None
        } else {
            Some(errors.join(" · "))
        };
    }

    fn note_fetch_error(&mut self, error: &FetchError) {
        if error.is_warming() {
            self.warming = true;
        }
        if error.is_auth() {
            self.auth_required = true;
        }
    }

    /// Fetch the selected session's run-scoped detail: lazy summary for an
    /// index row, then keyset-paginated trajectory + stats (+ bounded
    /// inspector count). On error the previous good details survive.
    fn refresh_details(&mut self, port: u16) -> Result<()> {
        self.details_attempt = Some(Instant::now());
        let Some(session) = self.selected_session().cloned() else {
            self.bundle.details = None;
            return Ok(());
        };
        let run_id = if session.run_id.is_empty() {
            self.scope_run_id()
        } else {
            session.run_id.clone()
        };
        let session_id = session.session_id.clone();

        if session.from_index {
            match fetch_session_summary(port, &run_id, &session_id) {
                Ok(Some(summary)) => self.merge_detail_summary(summary),
                Ok(None) => {}
                Err(error) => {
                    self.note_fetch_error(&error);
                    self.last_error = Some(format!("session detail: {error}"));
                    return Err(anyhow::anyhow!("{error}"));
                }
            }
        }

        let (trajectory, trajectory_truncated) =
            match fetch_trajectory_paginated(port, &run_id, &session_id) {
                Ok((trajectory, truncated, _diagnostics)) => (trajectory, truncated),
                Err(error) => {
                    self.note_fetch_error(&error);
                    self.last_error = Some(format!("trajectory: {error}"));
                    return Err(anyhow::anyhow!("{error}"));
                }
            };
        let stats = match fetch_stats(port, &run_id, &session_id) {
            Ok(stats) => stats,
            Err(error) => {
                self.note_fetch_error(&error);
                self.last_error = Some(format!("stats: {error}"));
                return Err(anyhow::anyhow!("{error}"));
            }
        };
        let inspector_events = match fetch_inspector_events(port, &run_id, &session_id) {
            Ok(count) => count,
            Err(error) => {
                self.note_fetch_error(&error);
                None
            }
        };
        self.bundle.details = Some(SessionDetails {
            run_id,
            session_id,
            trajectory,
            stats,
            trajectory_truncated,
            inspector_events,
        });
        self.clamp_ledger();
        self.clamp_requests();
        self.last_error = None;
        Ok(())
    }

    fn apply_sessions(&mut self, payload: SessionsPayload, previous_id: Option<&str>) {
        if !payload.run_id.is_empty() {
            self.run_id = payload.run_id.clone();
        }
        self.bundle.sessions = Some(payload);
        self.restore_selection(previous_id);
    }

    /// Keep the selected session across refreshes and scopes, and drop cached
    /// details that belong to a different session/run.
    fn restore_selection(&mut self, previous_id: Option<&str>) {
        let restored = previous_id.and_then(|id| {
            self.visible_sessions().iter().position(|index| {
                self.session_at(*index)
                    .is_some_and(|row| row.session_id == id)
            })
        });
        self.session_index = restored.unwrap_or(0);
        self.clamp_sessions();
        let selected_key = self
            .selected_session()
            .map(|row| (row.run_id.clone(), row.session_id.clone()));
        self.bundle.details = self.bundle.details.take().filter(|details| {
            selected_key.as_ref().is_some_and(|(run_id, session_id)| {
                details.session_id == *session_id
                    && (details.run_id == *run_id || run_id.is_empty())
            })
        });
        self.bundle.spans = self.bundle.spans.take().filter(|spans| {
            selected_key.as_ref().is_some_and(|(run_id, session_id)| {
                spans.session_id == *session_id && (spans.run_id == *run_id || run_id.is_empty())
            })
        });
        self.clamp_spans();
        self.clamp_ledger();
        self.clamp_requests();
    }

    /// The sessions payload currently rendered: cross-run index or run scope.
    fn active_sessions(&self) -> Option<&SessionsPayload> {
        match self.scope {
            Scope::All => self.bundle.index_view.as_ref(),
            Scope::Run(_) => self.bundle.sessions.as_ref(),
        }
    }

    fn scope_run_id(&self) -> String {
        match self.scope {
            Scope::Run(index) => self
                .runs
                .get(index)
                .map(|run| run.run_id.clone())
                .filter(|run_id| !run_id.is_empty())
                .unwrap_or_else(|| "live".to_string()),
            Scope::All => "live".to_string(),
        }
    }

    fn selected_run_id_or_scope(&self) -> String {
        self.selected_session()
            .map(|session| session.run_id.clone())
            .filter(|run_id| !run_id.is_empty())
            .unwrap_or_else(|| self.scope_run_id())
    }

    fn scope_label(&self) -> String {
        match self.scope {
            Scope::All => format!("all runs ({})", self.runs.len().max(1)),
            Scope::Run(index) => self
                .runs
                .get(index)
                .map(|run| run.run_id.clone())
                .filter(|run_id| !run_id.is_empty())
                .unwrap_or_else(|| "live".to_string()),
        }
    }

    fn merge_runs(&mut self, runs: Vec<RunSummaryRow>) {
        let selected = self.scope_run_id();
        let mut list = vec![RunSummaryRow {
            run_id: "live".to_string(),
            status: String::new(),
            started_at_ns: None,
            scenario_ids: Vec::new(),
        }];
        let mut archived: Vec<RunSummaryRow> = runs
            .into_iter()
            .filter(|run| !run.run_id.is_empty() && run.run_id != "live")
            .collect();
        // Run ids are timestamp-prefixed: descending is newest first.
        archived.sort_by(|left, right| right.run_id.cmp(&left.run_id));
        list.extend(archived);
        self.runs = list;
        if let Scope::Run(_) = self.scope {
            let index = self
                .runs
                .iter()
                .position(|run| run.run_id == selected)
                .unwrap_or(0);
            self.scope = Scope::Run(index);
        }
    }

    fn ensure_live_run(&mut self) {
        if self.runs.is_empty() {
            self.runs.push(RunSummaryRow {
                run_id: "live".to_string(),
                status: String::new(),
                started_at_ns: None,
                scenario_ids: Vec::new(),
            });
        }
    }

    /// `[` / `]`: cycle the run scope (live + archived runs). Leaving `all
    /// runs` returns to the live run.
    fn cycle_run(&mut self, delta: isize) {
        let len = self.runs.len().max(1);
        let current = match self.scope {
            Scope::Run(index) => index.min(len - 1),
            Scope::All => 0,
        };
        let next = offset_index(current, delta, len);
        self.scope = Scope::Run(next);
        self.run_id = self.scope_run_id();
        self.session_index = 0;
        self.bundle.details = None;
        self.details_attempt = None;
        self.research_run = None;
        self.clamp_sessions();
    }

    /// `a`: toggle the cross-run index.
    fn toggle_scope(&mut self) {
        self.scope = match self.scope {
            Scope::All => Scope::Run(0),
            Scope::Run(_) => Scope::All,
        };
        self.session_index = 0;
        self.bundle.details = None;
        self.details_attempt = None;
        self.research_run = None;
        self.clamp_sessions();
    }

    /// Merge a lazily fetched run-scoped session detail back into the visible
    /// index row so detail-only columns stop rendering `—`.
    fn merge_detail_summary(&mut self, summary: SessionRow) {
        let matches = |row: &SessionRow| {
            row.session_id == summary.session_id
                && (summary.run_id.is_empty() || row.run_id == summary.run_id)
        };
        if let Some(payload) = self.bundle.sessions.as_mut() {
            for row in &mut payload.data {
                if matches(row) {
                    *row = summary.clone();
                }
            }
        }
        if let Some(payload) = self.bundle.index_view.as_mut() {
            for row in &mut payload.data {
                if matches(row) {
                    *row = summary.clone();
                }
            }
        }
    }

    fn diagnostics(&self) -> Option<&Diagnostics> {
        self.active_sessions().map(|payload| &payload.diagnostics)
    }

    fn session_at(&self, data_index: usize) -> Option<&SessionRow> {
        self.active_sessions()?.data.get(data_index)
    }

    /// Filtered, ranked session data indices. Ranking is descending by the
    /// active sort key; ties fall back to session id for stable frames.
    fn visible_sessions(&self) -> Vec<usize> {
        let Some(payload) = self.active_sessions() else {
            return Vec::new();
        };
        let needle = self.sessions_filter_needle();
        let mut indices: Vec<usize> = payload
            .data
            .iter()
            .enumerate()
            .filter(|(_, session)| needle.is_empty() || session_matches(session, &needle))
            .map(|(index, _)| index)
            .collect();
        let data = &payload.data;
        indices.sort_by(|left, right| {
            let ordering = session_order(&data[*left], &data[*right], self.sort);
            ordering.then_with(|| data[*left].session_id.cmp(&data[*right].session_id))
        });
        indices
    }

    fn session_count(&self) -> usize {
        self.visible_sessions().len()
    }

    fn selected_session(&self) -> Option<&SessionRow> {
        let visible = self.visible_sessions();
        let index = *visible.get(self.session_index)?;
        self.session_at(index)
    }

    fn selected_session_id(&self) -> Option<String> {
        self.selected_session()
            .map(|session| session.session_id.clone())
    }

    fn details_for_selected(&self) -> Option<&SessionDetails> {
        let session = self.selected_session()?;
        self.bundle.details.as_ref().filter(|details| {
            details.session_id == session.session_id
                && (session.run_id.is_empty() || details.run_id == session.run_id)
        })
    }

    /// Loaded span tree for the selected session (Trace view).
    fn spans_for_selected(&self) -> Option<&SessionSpans> {
        let session = self.selected_session()?;
        self.bundle.spans.as_ref().filter(|spans| {
            spans.session_id == session.session_id
                && (session.run_id.is_empty() || spans.run_id == session.run_id)
        })
    }

    fn span_tree(&self) -> Vec<SpanTreeRow> {
        self.spans_for_selected()
            .map(|spans| span_tree_rows(&spans.spans))
            .unwrap_or_default()
    }

    fn visible_span_rows(&self) -> Vec<SpanTreeRow> {
        let needle = self.filter_needle();
        self.span_tree()
            .into_iter()
            .filter(|row| {
                needle.is_empty()
                    || self
                        .spans_for_selected()
                        .and_then(|spans| spans.spans.get(row.index))
                        .is_some_and(|span| span_matches(span, &needle))
            })
            .collect()
    }

    fn span_at_visible(&self, position: usize) -> Option<&TraceSpan> {
        let row = self.visible_span_rows().into_iter().nth(position)?;
        self.spans_for_selected()?.spans.get(row.index)
    }

    fn selected_span(&self) -> Option<&TraceSpan> {
        self.span_at_visible(self.span_index)
    }

    fn clamp_spans(&mut self) {
        let len = self.visible_span_rows().len();
        self.span_index = if len == 0 {
            0
        } else {
            self.span_index.min(len - 1)
        };
        if len == 0 && matches!(self.overlay, Some(Overlay::Span)) {
            self.overlay = None;
        }
    }

    /// Fetch `/spans` lazily when the Trace view is first opened for a session,
    /// or retry after a failed attempt aged past one interval.
    fn needs_spans(&self) -> bool {
        if self.view != View::Trace || self.selected_session().is_none() {
            return false;
        }
        if self.spans_for_selected().is_some() {
            return false;
        }
        self.spans_attempt
            .is_none_or(|attempt| attempt.elapsed() >= self.interval)
    }

    fn refresh_spans(&mut self, port: u16) -> Result<()> {
        self.spans_attempt = Some(Instant::now());
        let Some(session) = self.selected_session().cloned() else {
            self.bundle.spans = None;
            return Ok(());
        };
        let run_id = if session.run_id.is_empty() {
            self.scope_run_id()
        } else {
            session.run_id.clone()
        };
        match fetch_spans(port, &run_id, &session.session_id) {
            Ok(spans) => {
                self.bundle.spans = Some(spans);
                self.clamp_spans();
                Ok(())
            }
            Err(error) => {
                self.note_fetch_error(&error);
                self.last_error = Some(format!("spans: {error}"));
                Err(anyhow::anyhow!("{error}"))
            }
        }
    }

    /// Full ledger with computed indentation. Children indent under a witnessed
    /// parent; with no parent links at all every depth is 0 (flat ordering).
    fn ledger(&self) -> Vec<LedgerRow<'_>> {
        let Some(details) = self.details_for_selected() else {
            return Vec::new();
        };
        let rows = &details.trajectory.data;
        let depths = ledger_depths(rows);
        rows.iter()
            .zip(depths)
            .map(|(row, depth)| LedgerRow { row, depth })
            .collect()
    }

    fn visible_ledger(&self) -> Vec<LedgerRow<'_>> {
        let needle = self.filter_needle();
        self.ledger()
            .into_iter()
            .filter(|row| needle.is_empty() || ledger_row_matches(row.row, &needle))
            .collect()
    }

    fn selected_trajectory(&self) -> Option<LedgerRow<'_>> {
        self.visible_ledger().into_iter().nth(self.trajectory_index)
    }

    fn selected_trajectory_len(&self) -> usize {
        self.visible_ledger().len()
    }

    /// Request rows from the trajectory ledger, used by the Stats per-request
    /// table. No timestamp or duration is recomputed here.
    fn request_rows(&self) -> Vec<&TrajectoryRow> {
        let Some(details) = self.details_for_selected() else {
            return Vec::new();
        };
        let needle = self.filter_needle();
        details
            .trajectory
            .data
            .iter()
            .filter(|row| row.kind == "request")
            .filter(|row| needle.is_empty() || ledger_row_matches(row, &needle))
            .collect()
    }

    fn selected_request(&self) -> Option<&TrajectoryRow> {
        self.request_rows().into_iter().nth(self.request_index)
    }

    fn selected_row(&self) -> Option<&TrajectoryRow> {
        match self.view {
            View::Trajectory => self.selected_trajectory().map(|ledger| ledger.row),
            View::Stats => self.selected_request(),
            View::Sessions | View::Trace => None,
        }
    }

    /// Number of tool rows witnessed under a request span. `None` when the
    /// backend sent no parent links (unknown) or the request has no span id.
    fn request_tool_count(&self, request: &TrajectoryRow) -> Option<u64> {
        let details = self.details_for_selected()?;
        if request.span_id.is_empty() {
            return None;
        }
        let rows = &details.trajectory.data;
        let linked = rows.iter().any(|row| {
            row.parent_span_id
                .as_deref()
                .is_some_and(|parent| !parent.is_empty())
        });
        if !linked {
            return None;
        }
        Some(
            rows.iter()
                .filter(|row| {
                    row.parent_span_id.as_deref() == Some(request.span_id.as_str())
                        && row.kind.starts_with("tool")
                })
                .count() as u64,
        )
    }

    fn clamp_sessions(&mut self) {
        let len = self.session_count();
        self.session_index = if len == 0 {
            0
        } else {
            self.session_index.min(len - 1)
        };
    }

    fn clamp_ledger(&mut self) {
        let len = self.selected_trajectory_len();
        self.trajectory_index = if len == 0 {
            0
        } else {
            self.trajectory_index.min(len - 1)
        };
        if len == 0 && matches!(self.overlay, Some(Overlay::Row)) {
            self.overlay = None;
        }
    }

    fn clamp_requests(&mut self) {
        let len = self.request_rows().len();
        self.request_index = if len == 0 {
            0
        } else {
            self.request_index.min(len - 1)
        };
    }

    fn status(&self) -> LinkStatus {
        if self.auth_required {
            return LinkStatus::AuthRequired;
        }
        if self.warming {
            return LinkStatus::Warming;
        }
        if self.last_error.is_some() {
            return if self.active_sessions().is_some() {
                LinkStatus::Stale
            } else {
                LinkStatus::Error
            };
        }
        match self.last_refresh {
            None => LinkStatus::Stale,
            Some(refreshed) if refreshed.elapsed() > self.stale_after() => LinkStatus::Stale,
            Some(_) => LinkStatus::Refreshed,
        }
    }

    fn stale_after(&self) -> Duration {
        self.interval.saturating_mul(STALE_FACTOR)
    }

    fn refresh_age_secs(&self) -> u64 {
        self.last_refresh
            .map(|refreshed| refreshed.elapsed().as_secs())
            .unwrap_or(0)
    }

    fn needs_refresh(&self) -> bool {
        self.last_attempt
            .is_none_or(|attempt| attempt.elapsed() >= self.interval)
    }

    /// Fetch the selected session's details once its selection changed, or
    /// retry after the previous failed attempt aged past one interval.
    fn needs_details(&self) -> bool {
        if self.selected_session().is_none() || self.details_for_selected().is_some() {
            return false;
        }
        self.details_attempt
            .is_none_or(|attempt| attempt.elapsed() >= self.interval)
    }

    fn poll_timeout(&self) -> Duration {
        match self.last_attempt {
            None => Duration::from_millis(10),
            Some(attempt) => self
                .interval
                .saturating_sub(attempt.elapsed())
                .clamp(Duration::from_millis(10), TICK),
        }
    }

    fn pulse_on(&self) -> bool {
        !self.animate || (self.started.elapsed().as_millis() / PULSE.as_millis()) % 2 == 0
    }

    fn filter_needle(&self) -> String {
        self.filter.trim().to_ascii_lowercase()
    }

    /// Sessions stay selected while the Trace filter narrows the span tree:
    /// filtering the session list there would deselect the tree being searched.
    fn sessions_filter_needle(&self) -> String {
        if self.view == View::Trace {
            String::new()
        } else {
            self.filter_needle()
        }
    }

    fn set_view(&mut self, view: View) {
        if self.view != view {
            self.view = view;
            self.focus = Focus::Primary;
            self.detail_scroll = 0;
            self.overlay = None;
        }
    }

    fn move_selection(&mut self, delta: isize) {
        match self.view {
            View::Sessions => {
                if self.focus == Focus::Secondary {
                    self.scroll_detail(delta);
                } else {
                    self.move_session(delta);
                }
            }
            View::Trajectory => {
                if self.focus == Focus::Secondary {
                    self.scroll_detail(delta);
                } else {
                    self.move_ledger(delta);
                }
            }
            View::Stats => {
                if self.focus == Focus::Secondary {
                    self.scroll_grid(delta);
                } else {
                    self.move_request(delta);
                }
            }
            View::Trace => {
                if self.focus == Focus::Secondary {
                    self.scroll_detail(delta);
                } else {
                    let len = self.visible_span_rows().len();
                    self.span_index = offset_index(self.span_index, delta, len);
                }
            }
        }
    }

    fn scroll_detail(&mut self, delta: isize) {
        self.detail_scroll = offset_by(self.detail_scroll, delta, 512);
    }

    fn scroll_grid(&mut self, delta: isize) {
        self.grid_scroll = offset_by(self.grid_scroll, delta, 64);
    }

    fn select_boundary(&mut self, last: bool) {
        match self.view {
            View::Sessions => {
                let len = self.session_count();
                let target = if last { len.saturating_sub(1) } else { 0 };
                self.set_session(target);
            }
            View::Trajectory => {
                let len = self.selected_trajectory_len();
                self.trajectory_index = if last { len.saturating_sub(1) } else { 0 };
            }
            View::Stats => {
                let len = self.request_rows().len();
                self.request_index = if last { len.saturating_sub(1) } else { 0 };
            }
            View::Trace => {
                let len = self.visible_span_rows().len();
                self.span_index = if last { len.saturating_sub(1) } else { 0 };
            }
        }
    }

    fn move_session(&mut self, delta: isize) {
        let len = self.session_count();
        if len == 0 {
            self.session_index = 0;
            return;
        }
        let current = self.session_index.min(len - 1) as isize;
        let next = current.saturating_add(delta).clamp(0, len as isize - 1);
        self.set_session(next as usize);
    }

    fn set_session(&mut self, index: usize) {
        if index == self.session_index {
            return;
        }
        self.session_index = index;
        self.trajectory_index = 0;
        self.request_index = 0;
        self.span_index = 0;
        self.detail_scroll = 0;
        self.overlay = None;
        // The new session's details/spans are fetched on the next iteration.
        self.details_attempt = None;
        self.spans_attempt = None;
    }

    fn move_ledger(&mut self, delta: isize) {
        let len = self.selected_trajectory_len();
        self.trajectory_index = offset_index(self.trajectory_index, delta, len);
    }

    fn move_request(&mut self, delta: isize) {
        let len = self.request_rows().len();
        self.request_index = offset_index(self.request_index, delta, len);
    }

    fn cycle_sort(&mut self) {
        let selected = self
            .selected_session()
            .map(|session| session.session_id.clone());
        self.sort = self.sort.next();
        self.session_index = selected
            .and_then(|id| {
                self.visible_sessions().iter().position(|index| {
                    self.session_at(*index)
                        .is_some_and(|row| row.session_id == id)
                })
            })
            .unwrap_or(0);
        self.clamp_sessions();
    }

    fn toggle_focus(&mut self) {
        self.focus = match self.focus {
            Focus::Primary => Focus::Secondary,
            Focus::Secondary => Focus::Primary,
        };
        self.detail_scroll = 0;
        self.grid_scroll = 0;
    }

    /// Enter: open the detail overlay for the selected session/ledger row.
    fn open(&mut self) {
        if self.overlay.is_some() {
            self.close_overlay();
            return;
        }
        match self.view {
            View::Sessions if self.selected_session().is_some() => {
                self.overlay = Some(Overlay::Session);
                self.detail_scroll = 0;
            }
            View::Trajectory if self.selected_trajectory().is_some() => {
                self.overlay = Some(Overlay::Row);
                self.detail_scroll = 0;
            }
            View::Stats if self.selected_request().is_some() => {
                self.overlay = Some(Overlay::Row);
                self.detail_scroll = 0;
            }
            View::Trace if self.selected_span().is_some() => {
                self.overlay = Some(Overlay::Span);
                self.detail_scroll = 0;
            }
            _ => {}
        }
    }

    fn close_overlay(&mut self) {
        self.overlay = None;
        self.detail_scroll = 0;
    }

    /// Esc: close an overlay first, then clear a filter, then return to the
    /// session list.
    fn go_back(&mut self) {
        if self.overlay.is_some() {
            self.close_overlay();
        } else if !self.filter.is_empty() {
            self.filter.clear();
            self.reset_selection();
        } else if self.view != View::Sessions {
            self.view = View::Sessions;
            self.focus = Focus::Primary;
            self.detail_scroll = 0;
        }
    }

    fn toggle_help(&mut self) {
        if self.overlay == Some(Overlay::Help) {
            self.close_overlay();
        } else {
            self.overlay = Some(Overlay::Help);
            self.detail_scroll = 0;
        }
    }

    fn start_filter(&mut self) {
        self.filter_before = self.filter.clone();
        self.filter_editing = true;
        self.overlay = None;
    }

    fn filter_push(&mut self, character: char) {
        if character.is_control() {
            return;
        }
        self.filter.push(character);
        self.reset_selection();
    }

    fn filter_backspace(&mut self) {
        self.filter.pop();
        self.reset_selection();
    }

    fn commit_filter(&mut self) {
        self.filter_editing = false;
        self.filter_before.clear();
        self.reset_selection();
    }

    fn cancel_filter(&mut self) {
        self.filter = self.filter_before.clone();
        self.filter_before.clear();
        self.filter_editing = false;
        self.reset_selection();
    }

    fn reset_selection(&mut self) {
        self.session_index = 0;
        self.trajectory_index = 0;
        self.request_index = 0;
        self.span_index = 0;
        self.clamp_sessions();
        self.clamp_ledger();
        self.clamp_requests();
        self.clamp_spans();
    }
}

/// A ledger row plus its witnessed indentation.
#[derive(Debug, Clone, Copy)]
struct LedgerRow<'a> {
    row: &'a TrajectoryRow,
    depth: usize,
}

/// Maximum rendered span-tree indentation. Deeper chains stay at the cap so a
/// pathological parent chain cannot push the name out of the viewport.
const MAX_SPAN_DEPTH: usize = 8;

/// One span plus its witnessed tree position. The server already returns
/// pre-order; this only derives indentation/ownership flags from parent links.
#[derive(Debug, Clone, Copy)]
struct SpanTreeRow {
    index: usize,
    depth: usize,
    /// Parent is absent from the retained tree/page or forms a cycle.
    orphan: bool,
}

fn span_tree_rows(spans: &[TraceSpan]) -> Vec<SpanTreeRow> {
    let by_id: HashMap<&str, usize> = spans
        .iter()
        .enumerate()
        .filter(|(_, span)| !span.span_id.is_empty())
        .map(|(index, span)| (span.span_id.as_str(), index))
        .collect();
    let mut rows = Vec::with_capacity(spans.len());
    for (index, span) in spans.iter().enumerate() {
        let mut depth = 0usize;
        let mut orphan = false;
        let mut visited = vec![span.span_id.as_str()];
        let mut parent = span
            .parent_span_id
            .as_deref()
            .filter(|parent| !parent.is_empty());
        while let Some(parent_id) = parent {
            match by_id.get(parent_id) {
                Some(parent_index) if !visited.contains(&parent_id) => {
                    visited.push(parent_id);
                    depth += 1;
                    if depth >= MAX_SPAN_DEPTH {
                        break;
                    }
                    parent = spans[*parent_index]
                        .parent_span_id
                        .as_deref()
                        .filter(|parent| !parent.is_empty());
                }
                // A cycle (already visited) or a parent outside the retained
                // window both render as an explicit orphan, never a guessed link.
                Some(_) | None => {
                    orphan = true;
                    break;
                }
            }
        }
        rows.push(SpanTreeRow {
            index,
            depth: depth.min(MAX_SPAN_DEPTH),
            orphan,
        });
    }
    rows
}

/// `mtl.span.kind` when the projection witnessed it, else the OTLP kind.
fn span_kind(span: &TraceSpan) -> String {
    span.attribute("mtl.span.kind")
        .map(str::to_string)
        .filter(|kind| !kind.is_empty())
        .unwrap_or_else(|| {
            if span.kind.is_empty() {
                "—".to_string()
            } else {
                span.kind.to_ascii_lowercase()
            }
        })
}

fn span_attribute_value(value: &SpanAttributeValue) -> String {
    if let Some(value) = &value.string_value {
        return value.clone();
    }
    if let Some(value) = &value.int_value {
        return value.clone();
    }
    if let Some(value) = value.double_value {
        return format!("{value}");
    }
    if let Some(value) = value.bool_value {
        return value.to_string();
    }
    if let Some(array) = &value.array_value {
        let items = array
            .values
            .iter()
            .map(span_attribute_value)
            .collect::<Vec<_>>()
            .join(", ");
        return format!("[{items}]");
    }
    "—".to_string()
}

// ── Formatting / semantic helpers ──────────────────────────────────────────

fn fg(color: Color) -> Style {
    Style::default().fg(color)
}

fn bold(color: Color) -> Style {
    fg(color).add_modifier(Modifier::BOLD)
}

fn kind_color(kind: &str) -> Color {
    match kind {
        "request" => CYAN,
        "tool_proposed" => AMBER,
        "tool_dispatched" => VIOLET,
        "effect" => GREEN,
        "reasoning" => VIOLET,
        "error" => RED,
        _ => DIM,
    }
}

fn kind_label(kind: &str) -> &str {
    if kind.is_empty() { "unknown" } else { kind }
}

/// Distinct glyph per ledger kind; effect rows get a sub-kind glyph so a
/// process/file/network effect is recognizable in the gutter.
fn kind_glyph(kind: &str, title: &str) -> &'static str {
    match kind {
        "request" => "▸",
        "tool_proposed" => "◌",
        "tool_dispatched" => "→",
        "effect" => effect_glyph(title),
        "reasoning" => "✻",
        "error" => "✖",
        _ => "·",
    }
}

/// Clip a span line to `width` columns with a trailing ellipsis. Used by the
/// shell chrome so a narrow terminal never shows half a word or a border
/// fragment; the body tables already clip per cell.
fn fit_line(spans: Vec<Span<'static>>, width: u16) -> Line<'static> {
    let max = width as usize;
    let mut out = Vec::new();
    let mut used = 0usize;
    for span in spans {
        let chars = span.content.chars().count();
        if used + chars <= max {
            used += chars;
            out.push(span);
            continue;
        }
        let remaining = max.saturating_sub(used);
        if remaining > 1 {
            let text = span.content.chars().take(remaining - 1).collect::<String>();
            out.push(Span::styled(format!("{text}…"), span.style));
        } else if remaining == 1 {
            out.push(Span::styled("…", span.style));
        }
        break;
    }
    Line::from(out)
}

/// One whole chrome token: labels/values are joined with a separator only when
/// the whole segment fits. Priority decides what survives narrow widths; the
/// renderer never emits half a token.
fn effect_glyph(title: &str) -> &'static str {
    let lower = title.to_ascii_lowercase();
    if lower.contains("process") || lower.contains("exec") || lower.contains("pid") {
        "⚙"
    } else if lower.contains("file") || lower.contains("open") || lower.contains("write") {
        "▤"
    } else if lower.contains("network") || lower.contains("connect") || lower.contains("socket") {
        "⇄"
    } else {
        "◆"
    }
}

fn status_color(status: &str) -> Color {
    match status {
        "completed" | "ok" | "observed" | "success" | "verified" | "paired" => GREEN,
        "error" | "failed" | "failure" | "denied" | "blocked" | "ambiguous" => RED,
        "proposed" | "starting" | "candidate" | "unpaired" | "partial" | "low" | "medium" => AMBER,
        _ => DIM,
    }
}

fn pairing_color(pairing: &str) -> Color {
    match pairing {
        "paired" | "request_paired" => GREEN,
        "partial" | "request_only" => AMBER,
        "ambiguous" => RED,
        _ => DIM,
    }
}

fn agent_label(agent: Option<&AgentIdentity>) -> &str {
    agent
        .map(|identity| {
            if identity.name.is_empty() {
                identity.id.as_str()
            } else {
                identity.name.as_str()
            }
        })
        .filter(|label| !label.is_empty())
        .unwrap_or("unattributed")
}

fn one_line(value: &str) -> String {
    value
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .trim()
        .to_string()
}

/// Fit `value` into `max` columns, marking a cut with `…`.
fn ellipsize(value: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if value.chars().count() <= max {
        return value.to_string();
    }
    if max == 1 {
        return "…".to_string();
    }
    let mut out: String = value.chars().take(max - 1).collect();
    out.push('…');
    out
}

fn format_timestamp(timestamp_ns: u64) -> String {
    let secs = (timestamp_ns / 1_000_000_000) as i64;
    let nanos = (timestamp_ns % 1_000_000_000) as u32;
    chrono::DateTime::from_timestamp(secs, nanos)
        .map(|value| value.format("%H:%M:%S").to_string())
        .unwrap_or_else(|| "--:--:--".to_string())
}

fn format_timestamp_millis(timestamp_ns: u64) -> String {
    let secs = (timestamp_ns / 1_000_000_000) as i64;
    let nanos = (timestamp_ns % 1_000_000_000) as u32;
    chrono::DateTime::from_timestamp(secs, nanos)
        // Same epoch, same rendering as the Web workbench (UTC, labelled in
        // the footer). A local-time TUI and UTC Web make one trace look like
        // two different instants.
        .map(|value| value.format("%H:%M:%S%.3f").to_string())
        .unwrap_or_else(|| "--:--:--.---".to_string())
}

/// Pairing-derived timing is only rendered when the pairing verdict permits a
/// value. `ambiguous` and `unpaired` rows keep LLM/TTFT and tool durations
/// unknown even if a payload were to carry numbers: the contract forbids
/// turning an ambiguity into a measured duration.
fn suppresses_timing(row: &TrajectoryRow) -> bool {
    matches!(row.pairing.as_deref(), Some("ambiguous") | Some("unpaired"))
}

fn row_duration(row: &TrajectoryRow) -> Option<u64> {
    if suppresses_timing(row) {
        None
    } else {
        row.duration_ms
    }
}

fn row_ttft(row: &TrajectoryRow) -> Option<u64> {
    if suppresses_timing(row) {
        None
    } else {
        row.ttft_ms
    }
}

/// Wall time measured by the server; `None` stays unknown.
fn derived_wall_ms(session: &SessionRow) -> Option<u64> {
    let started = session.started_at_ns?;
    let ended = session.ended_at_ns?;
    ended.checked_sub(started).map(|delta| delta / 1_000_000)
}

/// Table/preview wall. The contract keeps `wall_ms` authoritative; when the
/// server did not project it, the session's own start/end witness is the only
/// non-invented fallback. The detail overlay labels that fallback explicitly.
fn session_wall_ms(session: &SessionRow) -> Option<u64> {
    session.wall_ms.or_else(|| derived_wall_ms(session))
}

fn format_optional_time(timestamp_ns: Option<u64>) -> String {
    timestamp_ns
        .map(format_timestamp)
        .unwrap_or_else(|| "—".to_string())
}

fn format_age(seconds: u64) -> String {
    match seconds {
        secs if secs < 60 => format!("{secs}s"),
        secs if secs < 3_600 => format!("{}m{:02}s", secs / 60, secs % 60),
        secs => format!("{}h{:02}m", secs / 3_600, (secs % 3_600) / 60),
    }
}

fn token_count(value: Option<u64>) -> String {
    match value {
        None => "—".to_string(),
        Some(value) if value >= 1_000_000 => format!("{:.1}M", value as f64 / 1_000_000.0),
        Some(value) if value >= 1_000 => format!("{:.1}k", value as f64 / 1_000.0),
        Some(value) => value.to_string(),
    }
}

fn token_pair(input: Option<u64>, output: Option<u64>) -> String {
    if input.is_none() && output.is_none() {
        "—".to_string()
    } else {
        format!("{}/{}", token_count(input), token_count(output))
    }
}

/// Total tokens used only for ranking/presentation scale. `None` stays
/// unknown; a lone known side still contributes what was measured.
fn session_tokens(session: &SessionRow) -> Option<u64> {
    match (session.input_tokens, session.output_tokens) {
        (None, None) => None,
        (input, output) => Some(input.unwrap_or(0) + output.unwrap_or(0)),
    }
}

fn format_cache_hit(rate: Option<f64>) -> String {
    rate.map(|rate| format!("{:.1}%", (rate * 100.0).clamp(0.0, 100.0)))
        .unwrap_or_else(|| "—".to_string())
}

/// Compact duration rendering. `None` is the only unknown; `Some(0)` is a
/// measured zero and must not be re-rendered as `—`.
fn format_span_ms(value: Option<u64>) -> String {
    match value {
        None => "—".to_string(),
        Some(ms) if ms >= 60_000 => format!("{}m{:02}s", ms / 60_000, (ms % 60_000) / 1_000),
        Some(ms) if ms >= 1_000 => format!("{:.1}s", ms as f64 / 1_000.0),
        Some(ms) => format!("{ms}ms"),
    }
}

fn format_wall(wall_ms: Option<u64>) -> String {
    format_span_ms(wall_ms)
}

fn run_label(app: &App) -> String {
    app.scope_label()
}

/// Short run badge for the cross-run table/rail.
fn short_run(run_id: &str) -> String {
    if run_id.is_empty() {
        "—".to_string()
    } else if run_id == "live" {
        "live".to_string()
    } else {
        ellipsize(run_id, 14)
    }
}

fn offset_by(current: usize, delta: isize, max: usize) -> usize {
    let next = current as isize + delta;
    next.clamp(0, max as isize) as usize
}

fn offset_index(current: usize, delta: isize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let next = current.min(len - 1) as isize + delta;
    next.clamp(0, len as isize - 1) as usize
}

/// Detail-only values are `—` for an index row whose run-scoped detail has not
/// been lazily fetched. This is the difference between "unknown" and zero.
fn detail_or<T>(session: &SessionRow, value: T) -> String
where
    T: ToString,
{
    if session.from_index {
        "—".to_string()
    } else {
        value.to_string()
    }
}

fn effects_total(session: &SessionRow) -> u64 {
    session
        .processes
        .saturating_add(session.files)
        .saturating_add(session.network)
}

fn session_matches(session: &SessionRow, needle: &str) -> bool {
    let mut haystack = String::new();
    haystack.push_str(&session.session_id.to_ascii_lowercase());
    haystack.push(' ');
    haystack.push_str(&agent_label(session.agent.as_ref()).to_ascii_lowercase());
    if let Some(agent) = &session.agent {
        haystack.push(' ');
        haystack.push_str(&agent.id.to_ascii_lowercase());
    }
    if let Some(model) = &session.model {
        haystack.push(' ');
        haystack.push_str(&model.to_ascii_lowercase());
    }
    haystack.push(' ');
    haystack.push_str(&session.status.to_ascii_lowercase());
    haystack.contains(needle)
}

fn span_matches(span: &TraceSpan, needle: &str) -> bool {
    let haystack = format!(
        "{} {} {} {} {}",
        span.name,
        span.kind,
        span_kind(span),
        span.span_id,
        span.status_label()
    )
    .to_lowercase();
    haystack.contains(needle)
        || span.attributes.iter().any(|attribute| {
            attribute.key.to_lowercase().contains(needle)
                || span_attribute_value(&attribute.value)
                    .to_lowercase()
                    .contains(needle)
        })
}

fn ledger_row_matches(row: &TrajectoryRow, needle: &str) -> bool {
    let mut haystack = String::new();
    for part in [
        row.kind.as_str(),
        row.title.as_str(),
        row.detail.as_deref().unwrap_or(""),
        row.status.as_str(),
        row.provenance.as_deref().unwrap_or(""),
        row.tool_name.as_deref().unwrap_or(""),
    ] {
        haystack.push_str(&part.to_ascii_lowercase());
        haystack.push(' ');
    }
    haystack.contains(needle)
}

/// Indentation for each ledger row. Levels are only added for a parent row
/// that is visible in this window: a parent span outside the window (root or
/// process span) is a witness for grouping, not for indentation, and inventing
/// an indent under an invisible row would misstate the ledger. The walk is
/// capped so malformed/cyclic chains cannot escape the viewport.
fn ledger_depths(rows: &[TrajectoryRow]) -> Vec<usize> {
    let mut by_id: HashMap<&str, &TrajectoryRow> = HashMap::with_capacity(rows.len() * 2);
    for row in rows {
        if !row.span_id.is_empty() {
            by_id.insert(row.span_id.as_str(), row);
        }
        if !row.row_id.is_empty() {
            by_id.insert(row.row_id.as_str(), row);
        }
    }
    rows.iter()
        .map(|row| {
            let mut depth = 0usize;
            let mut cursor = row.parent_span_id.as_deref().filter(|id| !id.is_empty());
            while let Some(parent) = cursor {
                if depth >= 8 {
                    break;
                }
                let Some(parent_row) = by_id.get(parent) else {
                    break;
                };
                depth += 1;
                let next = parent_row
                    .parent_span_id
                    .as_deref()
                    .filter(|id| !id.is_empty());
                if next == Some(parent) || Some(next) == Some(Some(row.span_id.as_str())) {
                    break;
                }
                cursor = next;
            }
            depth.min(MAX_DEPTH)
        })
        .collect()
}

fn session_order(left: &SessionRow, right: &SessionRow, key: SortKey) -> Ordering {
    match key {
        SortKey::Tokens => compare_desc_opt(session_tokens(left), session_tokens(right)),
        SortKey::Requests => right.requests.cmp(&left.requests),
        SortKey::Tools => right.tool_calls.cmp(&left.tool_calls),
        SortKey::Effects => effects_total(right).cmp(&effects_total(left)),
        SortKey::Errors => right.errors.cmp(&left.errors),
        SortKey::Wall => compare_desc_opt(left.wall_ms, right.wall_ms),
        SortKey::Name => agent_label(left.agent.as_ref()).cmp(agent_label(right.agent.as_ref())),
    }
}

fn compare_desc_opt(left: Option<u64>, right: Option<u64>) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => right.cmp(&left),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

// ── Drawing ────────────────────────────────────────────────────────────────

fn header_cell(label: &'static str) -> Cell<'static> {
    Cell::from(Line::from(Span::styled(
        label,
        fg(DIM).add_modifier(Modifier::BOLD),
    )))
}

fn header_row(labels: &[&'static str]) -> Row<'static> {
    Row::new(
        labels
            .iter()
            .map(|label| header_cell(label))
            .collect::<Vec<_>>(),
    )
}

fn text_cell(value: String, color: Color) -> Cell<'static> {
    Cell::from(Line::from(Span::styled(value, fg(color))))
}

fn right_cell(value: String, color: Color) -> Cell<'static> {
    Cell::from(Line::from(Span::styled(value, fg(color))).alignment(Alignment::Right))
}

/// Compact 5x5 native ASCII identity for narrow terminals. Full-wordmark
/// BigText needs 88 columns; this keeps `MTAGENTLENS` readable at 80 without
/// half-cell glyph dithering.
const SPLASH_ASCII: [&str; 5] = [
    "#   # #####  ###   #### ##### #   # ##### #     ##### #   #  ####",
    "## ##   #   #   # #     #     ##  #   #   #     #     ##  # #    ",
    "# # #   #   ##### # ### ####  # # #   #   #     ####  # # #  ### ",
    "#   #   #   #   # #   # #     #  ##   #   #     #     #  ##     #",
    "#   #   #   #   #  #### ##### #   #   #   ##### ##### #   # #### ",
];

/// Launch screen. A crisp tui-big-text wordmark with a manual greyscale
/// luminance sweep and scanline (no color, no extra animation crate), one
/// product line, one live status line and the only two keys a new operator
/// needs. `--once`/tests render tick 0, so captures stay deterministic.
fn draw_splash(frame: &mut Frame, app: &App) {
    let area = frame.area();
    frame.render_widget(Block::new().style(Style::new().bg(BG)), area);
    if area.width < 70 || area.height < 18 {
        let fallback = vec![
            Line::from(Span::styled("MtAgentLens", bold(TEXT))),
            Line::from(Span::styled("agent observability · local-first", fg(DIM))),
            Line::from(""),
            Line::from(Span::styled("press any key to enter", fg(TEXT))),
        ];
        let height = fallback.len() as u16;
        let top = area.y + area.height.saturating_sub(height) / 2;
        frame.render_widget(
            Paragraph::new(fallback).alignment(Alignment::Center),
            Rect::new(area.x, top, area.width, height.min(area.height)),
        );
        return;
    }

    // font8x8 glyphs are 8 pixels wide: BigText needs 88 columns, so terminals
    // below 100 columns get a compact native-ASCII wordmark instead of a
    // squeezed half-cell rendering.
    let wide = area.width >= 100;
    let logo_width = if wide { 88u16 } else { 65u16 }.min(area.width);
    let logo_height = if wide { 8u16 } else { 5u16 };
    let content_height = logo_height + 9;
    let content_top = area.y + area.height.saturating_sub(content_height) / 2;
    let logo_area = Rect::new(
        area.x + area.width.saturating_sub(logo_width) / 2,
        content_top,
        logo_width,
        logo_height.min(area.height),
    );
    if wide {
        let logo = BigText::builder()
            .pixel_size(PixelSize::Full)
            .style(Style::new().fg(DIM))
            .centered()
            .lines(vec![Line::from(Span::styled("MTAGENTLENS", fg(DIM)))])
            .build();
        frame.render_widget(logo, logo_area);
    } else {
        let lines = SPLASH_ASCII
            .iter()
            .map(|line| Line::from(Span::styled(*line, fg(DIM))))
            .collect::<Vec<_>>();
        frame.render_widget(Paragraph::new(lines), logo_area);
    }

    // Smooth brand sweep — a *triangle wave* over the wordmark so the light
    // band travels back and forth instead of jumping to the start. The phase
    // is continuous in tick so motion reads fluid at the 60 ms splash tick;
    // positions near the leading edge get brand ink, near the trailing edge
    // stay grey (hierarchy is still luminance-first, brand is the accent).
    let tick = app.splash_tick as i32;
    let span = (logo_area.width + logo_area.height * 2).max(1) as i32;
    let phase = (tick % (span * 2)) as f32;
    let band = if phase <= span as f32 {
        phase
    } else {
        (2 * span) as f32 - phase
    };
    let band = band as i32;

    let buffer = frame.buffer_mut();
    for y in logo_area.y..logo_area.y.saturating_add(logo_area.height) {
        for x in logo_area.x..logo_area.x.saturating_add(logo_area.width) {
            let Some(cell) = buffer.cell_mut((x, y)) else {
                continue;
            };
            if cell.symbol().trim().is_empty() {
                continue;
            }
            // Distance is relative to the wordmark origin so the band always
            // sweeps across the glyphs (absolute coords would put the band
            // off-screen for centered wordmarks).
            let distance = ((x as i32 - logo_area.x as i32) + (y as i32 - logo_area.y as i32) * 4
                - band)
                .abs();
            let color = if distance < 3 {
                BRAND_BRIGHT
            } else if distance < 8 {
                BRAND
            } else if distance < 16 {
                TEXT
            } else if distance < 26 {
                DIM
            } else {
                FAINT
            };
            cell.set_fg(color);
        }
    }

    let mut y = content_top + logo_height + 1;
    let tagline = if area.width >= 92 {
        "AGENT OBSERVABILITY  ·  ZERO INSTRUMENTATION  ·  LOCAL-FIRST"
    } else {
        "AGENT OBSERVABILITY  ·  LOCAL-FIRST"
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(tagline, fg(DIM)))).alignment(Alignment::Center),
        Rect::new(area.x, y, area.width, 1),
    );
    y += 2;

    let sessions = app
        .bundle
        .sessions
        .as_ref()
        .map(|sessions| sessions.data.len())
        .or_else(|| app.bundle.index_view.as_ref().map(|index| index.data.len()))
        .unwrap_or(0);
    let (status_text, status_ink) = match app.status() {
        LinkStatus::Refreshed => ("collector online", TEXT),
        LinkStatus::Stale => ("stale snapshot", AMBER),
        LinkStatus::Error => ("collector offline", RED),
        LinkStatus::Warming => ("projection warming", AMBER),
        LinkStatus::AuthRequired => ("bearer token required", AMBER),
    };
    let status = Line::from(vec![
        Span::styled("run ", fg(FAINT)),
        Span::styled(run_label(app), bold(TEXT)),
        Span::styled("  ·  ", fg(FAINT)),
        Span::styled(format!("{sessions} sessions"), fg(DIM)),
        Span::styled("  ·  ", fg(FAINT)),
        Span::styled(status_text, fg(status_ink)),
    ]);
    frame.render_widget(
        Paragraph::new(status).alignment(Alignment::Center),
        Rect::new(area.x, y, area.width, 1),
    );
    y += 2;

    let palette_phase = if app.animate {
        match (tick / 2) % 3 {
            0 => DIM,
            1 => TEXT,
            _ => ACCENT,
        }
    } else {
        TEXT
    };
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("press any key to enter", fg(palette_phase)),
            Span::styled("   ·   ", fg(FAINT)),
            Span::styled("q quit", fg(DIM)),
        ]))
        .alignment(Alignment::Center),
        Rect::new(area.x, y, area.width, 1),
    );

    let version = format!("MtAgentLens {}  ·  local-first", env!("CARGO_PKG_VERSION"));
    if area.height >= 4 {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(version, fg(FAINT))))
                .alignment(Alignment::Center),
            Rect::new(area.x, area.y + area.height - 1, area.width, 1),
        );
    }
}

fn draw(frame: &mut Frame, app: &App) {
    let area = frame.area();
    frame.render_widget(
        Block::default().style(Style::default().bg(BG).fg(TEXT)),
        area,
    );

    if area.width < 24 || area.height < 8 {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "MtAgentLens · terminal too small",
                bold(AMBER),
            ))),
            area,
        );
        return;
    }

    // Quiet shell: brand + scope badge + clock, one breath, content, command
    // line. No persistent status sentence, no section prose, no key dump.
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(6),
        Constraint::Length(1),
    ])
    .split(area);

    draw_header(frame, rows[0], app);
    draw_body(frame, rows[2], app);
    draw_footer(frame, rows[3], app);

    if let Some(overlay) = app.overlay {
        draw_overlay(frame, area, app, overlay);
    }
}

// ── Header / status ───────────────────────────────────────────────────────

/// Single-line brand + breadcrumb header. The UTC clock is a fixed-width
/// right column with a one-column safety margin, so it is never clipped; the
/// left side is whole-token budgeted.
fn draw_header(frame: &mut Frame, area: Rect, app: &App) {
    let clock = clock_text(app);
    let clock_width = clock.chars().count() as u16;
    let margin = 1u16;
    let clock_area = Rect {
        x: area.x + area.width.saturating_sub(clock_width + margin),
        width: clock_width.min(area.width),
        y: area.y,
        height: 1,
    };
    let scope_badge = match app.scope {
        Scope::Run(_) => "live".to_string(),
        Scope::All => format!("all runs ({})", app.runs.len().max(1)),
    };
    // The live dot is the dashboard's one brand accent in the header (the
    // "grey first, brand accent" discipline); it pulses between brand and
    // dim so a stale backend still reads calmly.
    let pulse = if app.animate && app.pulse_on() {
        BRAND
    } else {
        DIM
    };
    let badge_style = Style::default()
        .fg(BG)
        .bg(TEXT)
        .add_modifier(Modifier::BOLD);
    let spans = vec![
        Span::styled("MtAgentLens", bold(TEXT)),
        Span::styled("   ", fg(FAINT)),
        Span::styled("● ", fg(pulse)),
        Span::styled(format!(" {scope_badge} "), badge_style),
    ];
    let width = area.width.saturating_sub(clock_width + margin + 2);
    frame.render_widget(Paragraph::new(fit_line(spans, width)), area);
    if clock_area.width > 0 {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(clock, fg(DIM)))),
            clock_area,
        );
    }
}

fn diagnostics_pairing(app: &App) -> &str {
    app.diagnostics()
        .map(|diagnostics| diagnostics.pairing.as_str())
        .filter(|pairing| !pairing.is_empty())
        .unwrap_or("—")
}

fn session_pairing<'a>(app: &'a App, session: &'a SessionRow) -> &'a str {
    if !session.pairing.is_empty() {
        session.pairing.as_str()
    } else {
        diagnostics_pairing(app)
    }
}

/// Clock in the header, always UTC to match the Web workbench. Interactive
/// frames show the current instant; `--once` frames show the data window end
/// so output stays deterministic.
fn clock_text(app: &App) -> String {
    if app.animate {
        // Timestamps are rendered in UTC to match the Web workbench, which
        // labels its clock UTC. Keep the header clock in the same domain.
        chrono::Utc::now().format("%H:%M:%S UTC").to_string()
    } else {
        app.diagnostics()
            .and_then(|diagnostics| diagnostics.window_end_ns)
            .map(|timestamp| format!("{} UTC", format_timestamp(timestamp)))
            .unwrap_or_else(|| "—".to_string())
    }
}

// ── Body ───────────────────────────────────────────────────────────────────

fn draw_body(frame: &mut Frame, area: Rect, app: &App) {
    if app.auth_required {
        draw_auth_required(frame, area, app);
        return;
    }
    if app.active_sessions().is_none() {
        if app.warming {
            draw_warming(frame, area, app);
        } else {
            draw_offline(frame, area, app);
        }
        return;
    }

    let mut body = area;
    if app.last_error.is_some() && area.height > 6 {
        let rows = Layout::vertical([Constraint::Length(1), Constraint::Min(2)]).split(area);
        draw_stale_banner(frame, rows[0], app);
        body = rows[1];
    }

    match app.view {
        View::Sessions => draw_sessions(frame, body, app),
        View::Trajectory => draw_trajectory(frame, body, app),
        View::Stats => draw_stats(frame, body, app),
        View::Trace => draw_trace(frame, body, app),
    }
}

fn draw_stale_banner(frame: &mut Frame, area: Rect, app: &App) {
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("! ", bold(RED)),
            Span::styled("collector offline / retry r", bold(AMBER)),
            Span::styled(
                format!(
                    " · showing last good data · age {}",
                    format_age(app.refresh_age_secs())
                ),
                fg(DIM),
            ),
        ])),
        area,
    );
}

fn draw_offline(frame: &mut Frame, area: Rect, app: &App) {
    let detail = app
        .last_error
        .as_deref()
        .unwrap_or("no response from the collector yet");
    let lines = vec![
        Line::from(vec![
            Span::styled("○ ", bold(RED)),
            Span::styled("collector offline / retry r", bold(TEXT)),
            Span::styled("   retry r · q quit", fg(DIM)),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            format!(
                "GET /api/status + /api/runs/live/sessions on 127.0.0.1:{}",
                app.port
            ),
            fg(DIM),
        )),
        Line::from(Span::styled(one_line(detail), fg(AMBER))),
        Line::from(""),
        Line::from(Span::styled(
            format!("auto-retry every {}s", app.interval.as_secs().max(1)),
            fg(DIM),
        )),
    ];
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: true })
            .style(Style::default().bg(BG)),
        area,
    );
}

/// Explicit `503 warming` state: the projection has no values yet. Showing
/// zeros here would fabricate a measurement the server never made.
fn draw_warming(frame: &mut Frame, area: Rect, app: &App) {
    let lines = vec![
        Line::from(vec![
            Span::styled("◐ ", bold(AMBER)),
            Span::styled("projection warming", bold(TEXT)),
            Span::styled(
                format!(
                    "   retry in ≤{}s · r retry now · q quit",
                    app.interval.as_secs().max(1)
                ),
                fg(DIM),
            ),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            "the collector is materializing this run's projection",
            fg(TEXT),
        )),
        Line::from(Span::styled(
            "HTTP 503 warming · Retry-After respected by the refresh interval",
            fg(DIM),
        )),
        Line::from(Span::styled(
            "values are absent (—), not zero; the view fills in once the snapshot publishes",
            fg(DIM),
        )),
    ];
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: true })
            .style(Style::default().bg(BG)),
        area,
    );
}

/// Explicit 401/403 state: the collector requires `Authorization: Bearer`.
fn draw_auth_required(frame: &mut Frame, area: Rect, app: &App) {
    let lines = vec![
        Line::from(vec![
            Span::styled("⊗ ", bold(RED)),
            Span::styled("Token required", bold(TEXT)),
            Span::styled("   q quit", fg(DIM)),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            "collector rejected the request (401/403): bearer token required",
            fg(TEXT),
        )),
        Line::from(Span::styled(
            format!(
                "export MTAGENTLENS_AUTH_TOKEN=<token> in this shell and restart `mtagentlens top` (port {})",
                app.port
            ),
            fg(DIM),
        )),
        Line::from(Span::styled(
            "the TUI sends Authorization: Bearer only from the environment; it never logs the token",
            fg(DIM),
        )),
        Line::from(Span::styled(
            "no data is shown because the server sent none — unknown is not zero",
            fg(DIM),
        )),
    ];
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: true })
            .style(Style::default().bg(BG)),
        area,
    );
}

// ── Sessions view ──────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy)]
struct SessionColumns {
    rank: bool,
    /// Cross-run index only: the row's run id badge.
    run: bool,
    session: bool,
    agent: bool,
    model: bool,
    requests: bool,
    wall: bool,
    tools: bool,
    effects: bool,
    errors: bool,
}

fn session_columns(width: u16, cross_run: bool) -> SessionColumns {
    SessionColumns {
        rank: width >= 44,
        run: cross_run && width >= 60,
        // The table is deliberately sparse: identity/tool/effect detail lives
        // in the preview column, not as six cramped columns in the ranking.
        session: false,
        agent: width >= 30,
        model: width >= 70,
        requests: width >= 50,
        wall: width >= 82,
        tools: false,
        effects: false,
        errors: false,
    }
}

fn session_widths(columns: SessionColumns) -> Vec<Constraint> {
    let mut widths = Vec::new();
    if columns.rank {
        widths.push(Constraint::Length(4));
    }
    if columns.run {
        widths.push(Constraint::Length(11));
    }
    if columns.session {
        widths.push(Constraint::Length(14));
    }
    if columns.agent {
        widths.push(Constraint::Length(if columns.wall { 12 } else { 13 }));
    }
    if columns.model {
        widths.push(Constraint::Length(if columns.session { 14 } else { 12 }));
    }
    if columns.requests {
        widths.push(Constraint::Length(4));
    }
    widths.push(Constraint::Length(19));
    if columns.wall {
        widths.push(Constraint::Length(7));
    }
    if columns.tools {
        widths.push(Constraint::Length(5));
    }
    if columns.effects {
        widths.push(Constraint::Length(7));
    }
    if columns.errors {
        widths.push(Constraint::Length(4));
    }
    // Stretch STATUS across the remaining width so rows fill the pane.
    widths.push(Constraint::Min(7));
    widths
}

fn session_headers(columns: SessionColumns, sort: SortKey) -> Vec<&'static str> {
    let mut labels = Vec::new();
    if columns.rank {
        labels.push("RANK");
    }
    if columns.run {
        labels.push("RUN");
    }
    if columns.session {
        labels.push("SESSION");
    }
    if columns.agent {
        labels.push(match sort {
            SortKey::Name => "AGENT ↓",
            _ => "AGENT",
        });
    }
    if columns.model {
        labels.push("MODEL");
    }
    if columns.requests {
        labels.push(match sort {
            SortKey::Requests => "REQ ↓",
            _ => "REQ",
        });
    }
    labels.push(match sort {
        SortKey::Tokens => "TOKENS ↓",
        _ => "TOKENS",
    });
    if columns.wall {
        labels.push(match sort {
            SortKey::Wall => "WALL ↓",
            _ => "WALL",
        });
    }
    if columns.tools {
        labels.push("TOOLS");
    }
    if columns.effects {
        labels.push("P/F/N");
    }
    if columns.errors {
        labels.push("ERR");
    }
    labels.push("STATUS");
    labels
}

fn session_cells(session: &SessionRow, rank: usize, columns: SessionColumns) -> Row<'static> {
    let mut cells = Vec::new();
    if columns.rank {
        cells.push(right_cell(rank.to_string(), DIM));
    }
    if columns.run {
        cells.push(text_cell(ellipsize(&short_run(&session.run_id), 11), DIM));
    }
    if columns.session {
        cells.push(text_cell(ellipsize(&session.session_id, 14), CYAN));
    }
    let agent_width = if columns.wall { 12 } else { 13 };
    let model_width = if columns.session { 14 } else { 12 };
    if columns.agent {
        cells.push(text_cell(
            ellipsize(agent_label(session.agent.as_ref()), agent_width),
            GREEN,
        ));
    }
    if columns.model {
        cells.push(text_cell(
            session
                .model
                .as_deref()
                .map(|model| ellipsize(&one_line(model), model_width))
                .unwrap_or_else(|| "—".to_string()),
            TEXT,
        ));
    }
    if columns.requests {
        cells.push(right_cell(session.requests.to_string(), CYAN));
    }
    let tokens = session_tokens(session);
    let tokens_color = if tokens.is_some() { TEXT } else { DIM };
    cells.push(text_cell(
        format!(
            "{:>9} {}",
            token_pair(session.input_tokens, session.output_tokens),
            token_sparkline(session)
        ),
        tokens_color,
    ));
    if columns.wall {
        cells.push(right_cell(format_wall(session_wall_ms(session)), TEXT));
    }
    if columns.tools {
        cells.push(right_cell(detail_or(session, session.tool_calls), AMBER));
    }
    if columns.effects {
        if session.from_index {
            cells.push(text_cell("—".to_string(), DIM));
        } else {
            cells.push(cell_effects(session));
        }
    }
    if columns.errors {
        if session.from_index {
            cells.push(right_cell("—".to_string(), DIM));
        } else {
            cells.push(right_cell(
                session.errors.to_string(),
                if session.errors > 0 { RED } else { DIM },
            ));
        }
    }
    cells.push(text_cell(
        one_line(&session.status),
        status_color(&session.status),
    ));
    Row::new(cells)
}

fn cell_effects(session: &SessionRow) -> Cell<'static> {
    Cell::from(Line::from(Span::styled(
        format!(
            "{}/{}/{}",
            session.processes, session.files, session.network
        ),
        fg(GREEN),
    )))
}

fn draw_sessions(frame: &mut Frame, area: Rect, app: &App) {
    let body = area;

    let (header_area, table_body) = if body.height >= 6 {
        let rows = Layout::vertical([Constraint::Length(1), Constraint::Min(4)]).split(body);
        (Some(rows[0]), rows[1])
    } else {
        (None, body)
    };
    if let Some(header_area) = header_area {
        draw_sessions_header(frame, header_area, app);
    }

    let preview = table_body.width >= 100;
    let (table_area, rule_area, preview_area) = if preview {
        let preview_width = if table_body.width >= 130 { 40 } else { 36 };
        let columns = Layout::horizontal([
            Constraint::Min(40),
            Constraint::Length(1),
            Constraint::Length(preview_width),
        ])
        .split(table_body);
        (columns[0], Some(columns[1]), Some(columns[2]))
    } else {
        (table_body, None, None)
    };
    if let Some(rule_area) = rule_area {
        draw_vertical_rule(frame, rule_area);
    }

    let Some(payload) = app.active_sessions() else {
        return;
    };
    let visible = app.visible_sessions();
    if visible.is_empty() {
        let message = if payload.data.is_empty() {
            if matches!(app.scope, Scope::All) {
                "no sessions in the cross-run index"
            } else {
                "no sessions in the retained window"
            }
        } else {
            return;
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(message, fg(DIM))))
                .style(Style::default().bg(BG)),
            table_area,
        );
        if let Some(preview_area) = preview_area {
            draw_session_preview(frame, preview_area, app);
        }
        return;
    }
    if !app.filter.is_empty() && visible.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                format!("no sessions match filter \"{}\"", app.filter),
                fg(DIM),
            )))
            .style(Style::default().bg(BG)),
            table_area,
        );
        if let Some(preview_area) = preview_area {
            draw_session_preview(frame, preview_area, app);
        }
        return;
    }

    let table_area = Rect {
        width: table_area.width.saturating_sub(1),
        ..table_area
    };
    let columns = session_columns(table_area.width, matches!(app.scope, Scope::All));
    let rows = visible
        .iter()
        .enumerate()
        .filter_map(|(rank, index)| {
            app.session_at(*index)
                .map(|session| session_cells(session, rank + 1, columns))
        })
        .collect::<Vec<_>>();
    let table = Table::new(rows, session_widths(columns))
        .header(header_row(&session_headers(columns, app.sort)))
        .style(Style::default().bg(BG))
        .column_spacing(1)
        .row_highlight_style(Style::default().bg(SELECT))
        .highlight_symbol("› ")
        .highlight_spacing(HighlightSpacing::Always);
    let mut state = TableState::new()
        .with_selected(Some(app.session_index.min(visible.len().saturating_sub(1))));
    frame.render_stateful_widget(table, table_area, &mut state);

    if let Some(preview_area) = preview_area {
        draw_session_preview(frame, preview_area, app);
    }
}

fn draw_sessions_header(frame: &mut Frame, area: Rect, app: &App) {
    let focused = app.focus == Focus::Primary;
    let spans = vec![
        Span::styled(if focused { "▍" } else { " " }, Style::default().fg(ACCENT)),
        Span::styled("Sessions", bold(TEXT)),
        Span::styled("   ", fg(FAINT)),
        Span::styled(app.session_count().to_string(), fg(DIM)),
    ];
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_vertical_rule(frame: &mut Frame, area: Rect) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let lines = (0..area.height)
        .map(|_| Line::from(Span::styled("│", fg(RULE))))
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(lines), area);
}

fn draw_session_preview(frame: &mut Frame, area: Rect, app: &App) {
    let focused = app.focus == Focus::Secondary;
    let rows = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).split(area);
    let header = vec![
        Span::styled(if focused { "▍" } else { " " }, Style::default().fg(ACCENT)),
        Span::styled("Preview", bold(TEXT)),
    ];
    frame.render_widget(Paragraph::new(Line::from(header)), rows[0]);
    let Some(session) = app.selected_session() else {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled("no session selected", fg(DIM))))
                .style(Style::default().bg(BG)),
            rows[1],
        );
        return;
    };
    let lines = session_preview_lines(app, session);
    frame.render_widget(
        Paragraph::new(lines)
            .scroll((app.detail_scroll as u16, 0))
            .wrap(Wrap { trim: true })
            .style(Style::default().bg(BG)),
        rows[1],
    );
}

fn research_color(app: &App) -> Color {
    match app.research.state {
        ResearchState::Available => DIM,
        ResearchState::Unavailable => FAINT,
    }
}

fn session_preview_lines(app: &App, session: &SessionRow) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let pairing = session_pairing(app, session);
    if matches!(app.scope, Scope::All) {
        lines.push(Line::from(vec![
            Span::styled("run ", fg(FAINT)),
            Span::styled(session.run_id.clone(), fg(DIM)),
        ]));
    }
    lines.push(Line::from(Span::styled(
        agent_label(session.agent.as_ref()).to_string(),
        bold(TEXT),
    )));
    lines.push(Line::from(vec![
        Span::styled(
            session
                .agent
                .as_ref()
                .map(|agent| {
                    if agent.id.is_empty() {
                        "—".to_string()
                    } else {
                        agent.id.clone()
                    }
                })
                .unwrap_or_else(|| "—".to_string()),
            fg(DIM),
        ),
        Span::styled("  ·  ", fg(FAINT)),
        Span::styled(
            session
                .model
                .as_deref()
                .map(one_line)
                .unwrap_or_else(|| "—".to_string()),
            fg(DIM),
        ),
    ]));
    lines.push(Line::from(vec![
        Span::styled(
            one_line(&session.status),
            bold(status_color(&session.status)),
        ),
        Span::styled("  ·  ", fg(FAINT)),
        Span::styled(pairing.to_string(), fg(pairing_color(pairing))),
        Span::styled("  ·  ", fg(FAINT)),
        Span::styled(
            if session.profile.is_empty() {
                "—".to_string()
            } else {
                session.profile.clone()
            },
            fg(DIM),
        ),
    ]));
    lines.push(Line::from(vec![
        Span::styled("started ", fg(FAINT)),
        Span::styled(format_optional_time(session.started_at_ns), fg(DIM)),
        Span::styled("  ·  ", fg(FAINT)),
        Span::styled("wall ", fg(FAINT)),
        Span::styled(format_wall(session_wall_ms(session)), fg(DIM)),
    ]));
    lines.push(Line::from(""));

    lines.push(Line::from(Span::styled("tokens", bold(TEXT))));
    lines.push(Line::from(vec![
        Span::styled(token_sparkline(session), fg(DIM)),
        Span::styled("   ", fg(FAINT)),
        Span::styled(
            format!(
                "in {}   out {}",
                token_count(session.input_tokens),
                token_count(session.output_tokens)
            ),
            fg(DIM),
        ),
    ]));
    lines.push(Line::from(vec![
        Span::styled("cache ", fg(FAINT)),
        Span::styled(
            format!(
                "r {}   /   w {}",
                token_count(session.cache_read_tokens),
                token_count(session.cache_write_tokens)
            ),
            fg(DIM),
        ),
    ]));
    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        Span::styled("timing ", fg(FAINT)),
        Span::styled(
            format!(
                "llm {} · tool {} · ttft {}",
                format_span_ms(session.llm_ms),
                format_span_ms(session.tool_sum_ms),
                format_span_ms(session.ttft_avg_ms)
            ),
            fg(DIM),
        ),
    ]));
    lines.push(Line::from(vec![
        Span::styled("activity ", fg(FAINT)),
        Span::styled(
            format!(
                "{} req  ·  {} tools  ·  {} err",
                session.requests, session.tool_calls, session.errors
            ),
            fg(DIM),
        ),
    ]));
    lines.push(Line::from(vec![
        Span::styled("effects ", fg(FAINT)),
        Span::styled(
            if session.from_index {
                "— proc  ·  — file  ·  — net".to_string()
            } else {
                format!(
                    "{} proc  ·  {} file  ·  {} net",
                    session.processes, session.files, session.network
                )
            },
            fg(DIM),
        ),
    ]));
    if !session.derivation.is_empty() {
        lines.push(Line::from(vec![
            Span::styled("derivation ", fg(FAINT)),
            Span::styled(one_line(&session.derivation), fg(DIM)),
        ]));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        app.research.label(),
        fg(if matches!(app.research.state, ResearchState::Available) {
            DIM
        } else {
            FAINT
        }),
    )));
    lines
}

/// Four-point monochrome sparkline for the selected session's token
/// composition (input, output, cache read, cache write). Exact numbers stay
/// adjacent; the sparkline is a glance, not a replacement measurement.
fn token_sparkline(session: &SessionRow) -> String {
    const GLYPHS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let values = [
        session.input_tokens,
        session.output_tokens,
        session.cache_read_tokens,
        session.cache_write_tokens,
    ];
    let max = values.iter().flatten().copied().max().unwrap_or(0);
    if max == 0 {
        return "▁▁▁▁▁▁▁▁".to_string();
    }
    // Eight points: each composition value occupies two cells. A square-root
    // scale keeps small cache/out values visible next to a dominant input.
    values
        .iter()
        .flat_map(|value| std::iter::repeat_n(*value, 2))
        .map(|value| {
            let ratio = (value.unwrap_or(0) as f64 / max as f64).sqrt();
            let index = ((ratio * 7.0).round() as usize).min(7);
            GLYPHS[index]
        })
        .collect()
}

// ── Trajectory view ────────────────────────────────────────────────────────

fn draw_trajectory(frame: &mut Frame, area: Rect, app: &App) {
    let split_strip = area.height >= 22;
    let (header_area, ledger_area, strip_area) = if split_strip {
        let rows = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(8),
            Constraint::Length(7),
        ])
        .split(area);
        (Some(rows[0]), rows[1], Some(rows[2]))
    } else {
        let rows = Layout::vertical([Constraint::Length(1), Constraint::Min(4)]).split(area);
        (Some(rows[0]), rows[1], None)
    };

    let bounded_note = app
        .bundle
        .details
        .as_ref()
        .filter(|details| details.trajectory_truncated)
        .map(|_| " · keyset walk bounded")
        .unwrap_or("");
    if let Some(header_area) = header_area {
        let focused = app.focus == Focus::Primary;
        let mut spans = vec![
            Span::styled(if focused { "▍" } else { " " }, Style::default().fg(ACCENT)),
            Span::styled("Trajectory", bold(TEXT)),
        ];
        if !bounded_note.is_empty() {
            spans.push(Span::styled(bounded_note, fg(AMBER)));
        }
        frame.render_widget(
            Paragraph::new(fit_line(spans, header_area.width)),
            header_area,
        );
    }

    let Some(details) = app.details_for_selected() else {
        let message = if app.selected_session().is_none() {
            "select a session on the Sessions view (Enter)"
        } else if app.last_error.is_some() {
            "session details unavailable · retry r"
        } else {
            "loading session details…"
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(message, fg(DIM))))
                .style(Style::default().bg(BG)),
            ledger_area,
        );
        return;
    };

    let ledger = app.visible_ledger();
    if ledger.is_empty() {
        let message = if details.trajectory.data.is_empty() {
            "no trajectory rows in the retained window".to_string()
        } else {
            format!("no ledger rows match filter \"{}\"", app.filter)
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(message, fg(DIM))))
                .style(Style::default().bg(BG)),
            ledger_area,
        );
    } else {
        let ledger_area = Rect {
            width: ledger_area.width.saturating_sub(1),
            ..ledger_area
        };
        let millis = ledger_area.width >= 100;
        let show_tokens = ledger_area.width >= 70;
        let show_pairing = ledger_area.width >= 120;
        let show_status = ledger_area.width >= 56;
        let mut widths = vec![
            Constraint::Length(12),
            Constraint::Length(17),
            Constraint::Min(12),
        ];
        let mut headers = vec!["TIME", "KIND", "TITLE"];
        if millis {
            widths.push(Constraint::Length(8));
            widths.push(Constraint::Length(8));
            headers.push("LLM");
            headers.push("TTFT");
        }
        if show_tokens {
            widths.push(Constraint::Length(12));
            headers.push("IN/OUT");
        }
        if show_pairing {
            widths.push(Constraint::Length(9));
            headers.push("PAIRING");
        }
        if show_status {
            widths.push(Constraint::Length(10));
            headers.push("STATUS");
        }
        let rows = ledger
            .iter()
            .map(|entry| {
                let row = entry.row;
                let indent = "  ".repeat(entry.depth);
                let title = match row.detail.as_deref().filter(|detail| !detail.is_empty()) {
                    Some(detail) => format!("{indent}{} · {detail}", one_line(&row.title)),
                    None => format!("{indent}{}", one_line(&row.title)),
                };
                let kind = format!(
                    "{} {}",
                    kind_glyph(&row.kind, &row.title),
                    kind_label(&row.kind)
                );
                let mut cells = vec![
                    text_cell(
                        if millis {
                            format_timestamp_millis(row.timestamp_ns)
                        } else {
                            format_timestamp(row.timestamp_ns)
                        },
                        DIM,
                    ),
                    text_cell(kind, kind_color(&row.kind)),
                    text_cell(title, TEXT),
                ];
                if millis {
                    cells.push(right_cell(
                        format_span_ms(row_duration(row)),
                        if row_duration(row).is_some() {
                            TEXT
                        } else {
                            DIM
                        },
                    ));
                    cells.push(right_cell(
                        format_span_ms(row_ttft(row)),
                        if row_ttft(row).is_some() { TEXT } else { DIM },
                    ));
                }
                if show_tokens {
                    cells.push(text_cell(
                        token_pair(row.input_tokens, row.output_tokens),
                        if row.input_tokens.is_some() || row.output_tokens.is_some() {
                            TEXT
                        } else {
                            DIM
                        },
                    ));
                }
                if show_pairing {
                    let pairing = row.pairing.as_deref().filter(|value| !value.is_empty());
                    cells.push(text_cell(
                        pairing.unwrap_or("—").to_string(),
                        pairing.map(pairing_color).unwrap_or(DIM),
                    ));
                }
                if show_status {
                    cells.push(text_cell(one_line(&row.status), status_color(&row.status)));
                }
                Row::new(cells)
            })
            .collect::<Vec<_>>();
        let table = Table::new(rows, widths)
            .header(header_row(&headers))
            .style(Style::default().bg(BG))
            .column_spacing(1)
            .row_highlight_style(Style::default().bg(SELECT))
            .highlight_symbol("› ")
            .highlight_spacing(HighlightSpacing::Always);
        let mut state = TableState::new().with_selected(Some(
            app.trajectory_index.min(ledger.len().saturating_sub(1)),
        ));
        frame.render_stateful_widget(table, ledger_area, &mut state);
    }

    if let Some(strip_area) = strip_area {
        draw_inspector_strip(frame, strip_area, app);
    }
}

fn draw_inspector_strip(frame: &mut Frame, area: Rect, app: &App) {
    let rows = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).split(area);
    let focused = app.focus == Focus::Secondary;
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(if focused { "▍" } else { " " }, Style::default().fg(ACCENT)),
            Span::styled("Inspector", bold(TEXT)),
        ])),
        rows[0],
    );
    let Some(entry) = app.selected_trajectory() else {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled("no row selected", fg(DIM)))),
            rows[1],
        );
        return;
    };
    let row = entry.row;
    let lines = row_strip_lines(row);
    frame.render_widget(
        Paragraph::new(lines)
            .scroll((app.detail_scroll as u16, 0))
            .wrap(Wrap { trim: true })
            .style(Style::default().bg(BG)),
        rows[1],
    );
}

fn row_strip_lines(row: &TrajectoryRow) -> Vec<Line<'static>> {
    vec![
        Line::from(vec![
            Span::styled("row ", fg(DIM)),
            Span::styled(row.row_id.clone(), fg(CYAN)),
            Span::styled("  kind ", fg(DIM)),
            Span::styled(kind_label(&row.kind).to_string(), fg(kind_color(&row.kind))),
            Span::styled("  status ", fg(DIM)),
            Span::styled(one_line(&row.status), fg(status_color(&row.status))),
        ]),
        Line::from(vec![
            Span::styled("time ", fg(DIM)),
            Span::styled(format_timestamp_millis(row.timestamp_ns), fg(TEXT)),
            Span::styled("  end ", fg(DIM)),
            Span::styled(
                row.end_timestamp_ns
                    .map(format_timestamp_millis)
                    .unwrap_or_else(|| "—".to_string()),
                fg(TEXT),
            ),
            Span::styled("  dur ", fg(DIM)),
            Span::styled(format_span_ms(row_duration(row)), fg(TEXT)),
            Span::styled("  ttft ", fg(DIM)),
            Span::styled(format_span_ms(row_ttft(row)), fg(TEXT)),
        ]),
        Line::from(vec![
            Span::styled("tokens ", fg(DIM)),
            Span::styled(token_pair(row.input_tokens, row.output_tokens), fg(TEXT)),
            Span::styled("  agent ", fg(DIM)),
            Span::styled(agent_label(row.agent.as_ref()).to_string(), fg(GREEN)),
            Span::styled("  model ", fg(DIM)),
            Span::styled(
                row.model
                    .as_deref()
                    .map(one_line)
                    .unwrap_or_else(|| "—".to_string()),
                fg(TEXT),
            ),
        ]),
        Line::from(vec![
            Span::styled("parent ", fg(DIM)),
            Span::styled(
                row.parent_span_id
                    .clone()
                    .unwrap_or_else(|| "—".to_string()),
                fg(DIM),
            ),
            Span::styled("  pairing ", fg(DIM)),
            Span::styled(
                row.pairing.clone().unwrap_or_else(|| "—".to_string()),
                fg(row.pairing.as_deref().map(pairing_color).unwrap_or(DIM)),
            ),
            Span::styled("  provenance ", fg(DIM)),
            Span::styled(
                row.provenance.clone().unwrap_or_else(|| "—".to_string()),
                fg(TEXT),
            ),
        ]),
        Line::from(vec![
            Span::styled("title ", fg(DIM)),
            Span::styled(one_line(&row.title), fg(TEXT)),
            Span::styled("  Enter full detail · Tab focus", fg(DIM)),
        ]),
    ]
}

// ── Trace view (`/spans` tree) ─────────────────────────────────────────────

fn span_glyph(kind: &str) -> &'static str {
    match kind {
        "session" => "◆",
        "process" => "⚙",
        "request" => "▸",
        "tool_proposed" => "◌",
        "tool_dispatched" => "→",
        "file" => "▤",
        "network" => "⇄",
        "reasoning" => "✳",
        _ => "·",
    }
}

fn span_kind_color(kind: &str) -> Color {
    match kind {
        "session" => CYAN,
        "process" => CYAN,
        "request" => CYAN,
        "tool_proposed" => AMBER,
        "tool_dispatched" => VIOLET,
        "file" => GREEN,
        "network" => GREEN,
        "reasoning" => VIOLET,
        _ => DIM,
    }
}

/// Key witnessed attributes rendered inline for a span row: model/tool/effect
/// names and the link basis. Unknown stays `—`; nothing is inferred from names.
fn span_attribute_summary(span: &TraceSpan) -> String {
    let mut parts: Vec<String> = Vec::new();
    for key in [
        "gen_ai.request.model",
        "gen_ai.response.model",
        "gen_ai.tool.name",
        "mtl.effect.kind",
        "mtl.link.basis",
        "mtl.observation_id",
    ] {
        if let Some(value) = span.attribute(key)
            && !value.is_empty()
        {
            parts.push(if key == "mtl.link.basis" || key == "mtl.observation_id" {
                value.to_string()
            } else {
                ellipsize(value, 20)
            });
        }
        if parts.len() >= 2 {
            break;
        }
    }
    if parts.is_empty() {
        "—".to_string()
    } else {
        parts.join(" · ")
    }
}

#[derive(Debug, Clone, Copy)]
struct SpanColumns {
    kind: bool,
    status: bool,
    duration: bool,
    start: bool,
    ids: bool,
    attributes: bool,
}

fn span_columns(width: u16) -> SpanColumns {
    SpanColumns {
        kind: width >= 54,
        status: width >= 42,
        duration: width >= 68,
        start: width >= 132,
        ids: width >= 144,
        attributes: width >= 156,
    }
}

fn span_widths(columns: SpanColumns) -> Vec<Constraint> {
    let mut widths = vec![Constraint::Min(16)];
    if columns.kind {
        widths.push(Constraint::Length(14));
    }
    if columns.status {
        widths.push(Constraint::Length(10));
    }
    if columns.duration {
        widths.push(Constraint::Length(7));
    }
    if columns.start {
        widths.push(Constraint::Length(8));
    }
    if columns.ids {
        widths.push(Constraint::Length(12));
    }
    if columns.attributes {
        widths.push(Constraint::Min(10));
    }
    widths
}

fn span_headers(columns: SpanColumns) -> Vec<&'static str> {
    let mut labels = vec!["TREE"];
    if columns.kind {
        labels.push("KIND");
    }
    if columns.status {
        labels.push("STATUS");
    }
    if columns.duration {
        labels.push("DUR");
    }
    if columns.start {
        labels.push("START");
    }
    if columns.ids {
        labels.push("SPAN");
    }
    if columns.attributes {
        labels.push("ATTRS");
    }
    labels
}

fn span_tree_label(span: &TraceSpan, row: &SpanTreeRow, compact: bool) -> String {
    let indent = "  ".repeat(row.depth);
    let connector = if row.orphan {
        "⟂ "
    } else if row.depth > 0 {
        "└ "
    } else {
        ""
    };
    let glyph = span_glyph(&span_kind(span));
    let name = if span.name.is_empty() {
        "—".to_string()
    } else {
        ellipsize(&one_line(&span.name), if compact { 34 } else { 52 })
    };
    format!("{indent}{connector}{glyph} {name}")
}

fn span_cells(span: &TraceSpan, row: &SpanTreeRow, columns: SpanColumns) -> Row<'static> {
    let kind = span_kind(span);
    let mut cells = vec![text_cell(
        span_tree_label(span, row, columns.attributes),
        if row.orphan {
            AMBER
        } else {
            span_kind_color(&kind)
        },
    )];
    if columns.kind {
        cells.push(text_cell(kind.clone(), span_kind_color(&kind)));
    }
    if columns.status {
        let label = if span.open {
            format!("{} open", span.status_label())
        } else {
            span.status_label().to_string()
        };
        let color = if span.open {
            AMBER
        } else {
            match span.status_label() {
                "OK" => GREEN,
                "ERROR" => RED,
                _ => DIM,
            }
        };
        cells.push(text_cell(label, color));
    }
    if columns.duration {
        cells.push(right_cell(
            format_span_ms(span.rendered_duration()),
            if span.open { DIM } else { TEXT },
        ));
    }
    if columns.start {
        cells.push(text_cell(format_timestamp_millis(span.start_time_ns), DIM));
    }
    if columns.ids {
        cells.push(text_cell(ellipsize(&span.span_id, 12), DIM));
    }
    if columns.attributes {
        cells.push(text_cell(span_attribute_summary(span), TEXT));
    }
    Row::new(cells)
}

fn draw_trace(frame: &mut Frame, area: Rect, app: &App) {
    let spans = app.spans_for_selected();
    let open_spans = spans
        .map(|spans| spans.spans.iter().filter(|span| span.open).count() as u64)
        .unwrap_or(0);
    let server_clipped = spans
        .map(|spans| spans.diagnostics.spans_truncated)
        .unwrap_or(false);
    let walk_truncated = spans.map(|spans| spans.truncated).unwrap_or(false);
    let badges = if open_spans > 0 || server_clipped || walk_truncated {
        let mut parts = Vec::new();
        if open_spans > 0 {
            parts.push(format!("open {open_spans}"));
        }
        if server_clipped {
            parts.push("tree clipped (5000/session)".to_string());
        }
        if walk_truncated {
            parts.push(format!("bounded at {MAX_SPAN_PAGES} keyset pages"));
        }
        format!(" · {}", parts.join(" · "))
    } else {
        String::new()
    };
    let trace_badge = spans
        .filter(|spans| !spans.trace_id.is_empty())
        .map(|spans| format!("   {}", ellipsize(&spans.trace_id, 16)))
        .unwrap_or_default();

    let rows = Layout::vertical([Constraint::Length(1), Constraint::Min(4)]).split(area);
    let focused = app.focus == Focus::Primary;
    frame.render_widget(
        Paragraph::new(fit_line(
            vec![
                Span::styled(if focused { "▍" } else { " " }, Style::default().fg(ACCENT)),
                Span::styled("Trace", bold(TEXT)),
                Span::styled(trace_badge, fg(DIM)),
                Span::styled(badges, fg(AMBER)),
            ],
            rows[0].width,
        )),
        rows[0],
    );
    let Some(spans) = spans else {
        let message = if app.selected_session().is_none() {
            "select a session on the Sessions view (Enter)"
        } else if app.last_error.is_some() {
            "span tree unavailable · retry r"
        } else {
            "loading span tree…"
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(message, fg(DIM))))
                .style(Style::default().bg(BG)),
            rows[1],
        );
        return;
    };

    let visible = app.visible_span_rows();
    if visible.is_empty() {
        let message = if spans.spans.is_empty() {
            "no spans in the retained window".to_string()
        } else {
            format!("no spans match filter \"{}\"", app.filter)
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(message, fg(DIM))))
                .style(Style::default().bg(BG)),
            rows[1],
        );
        return;
    }

    let table_area = Rect {
        width: rows[1].width.saturating_sub(1),
        ..rows[1]
    };
    let columns = span_columns(table_area.width);
    let table_rows = visible
        .iter()
        .filter_map(|row| {
            spans
                .spans
                .get(row.index)
                .map(|span| span_cells(span, row, columns))
        })
        .collect::<Vec<_>>();
    let table = Table::new(table_rows, span_widths(columns))
        .header(header_row(&span_headers(columns)))
        .style(Style::default().bg(BG))
        .column_spacing(1)
        .row_highlight_style(Style::default().bg(SELECT))
        .highlight_symbol("› ")
        .highlight_spacing(HighlightSpacing::Always);
    let mut state =
        TableState::new().with_selected(Some(app.span_index.min(visible.len().saturating_sub(1))));
    frame.render_stateful_widget(table, table_area, &mut state);
}

// ── Stats view ─────────────────────────────────────────────────────────────

fn draw_stats(frame: &mut Frame, area: Rect, app: &App) {
    let split_grid = area.height >= 14;
    let (header_area, body) = if area.height >= 5 {
        let rows = Layout::vertical([Constraint::Length(1), Constraint::Min(4)]).split(area);
        (Some(rows[0]), rows[1])
    } else {
        (None, area)
    };

    let Some(details) = app.details_for_selected() else {
        if let Some(header_area) = header_area {
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled("▍", Style::default().fg(ACCENT)),
                    Span::styled("Stats", bold(TEXT)),
                ])),
                header_area,
            );
        }
        let message = if app.selected_session().is_none() {
            "select a session on the Sessions view (Enter)"
        } else if app.last_error.is_some() {
            "session stats unavailable · retry r"
        } else {
            "loading session stats…"
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(message, fg(DIM))))
                .style(Style::default().bg(BG)),
            body,
        );
        return;
    };

    let data = &details.stats.data;
    if let Some(header_area) = header_area {
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled("▍", Style::default().fg(ACCENT)),
                Span::styled("Stats", bold(TEXT)),
            ])),
            header_area,
        );
    }

    let (grid_area, table_area) = if split_grid {
        let rows = Layout::vertical([Constraint::Length(8), Constraint::Min(4)]).split(body);
        (Some(rows[0]), rows[1])
    } else {
        (None, body)
    };

    if let Some(grid_area) = grid_area {
        draw_stats_grid(frame, grid_area, data, app);
    }

    let requests = app.request_rows();
    let table_header = Rect {
        height: 1,
        ..table_area
    };
    let table_body = Rect {
        y: table_area.y + 1,
        height: table_area.height.saturating_sub(1),
        ..table_area
    };
    frame.render_widget(
        Paragraph::new(Line::from(vec![Span::styled("Requests", bold(TEXT))])),
        table_header,
    );
    if requests.is_empty() {
        let message = if details.trajectory.data.is_empty() {
            "no request rows in the retained window".to_string()
        } else {
            format!("no request rows match filter \"{}\"", app.filter)
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(message, fg(DIM))))
                .style(Style::default().bg(BG)),
            table_body,
        );
        return;
    }

    let table_body = Rect {
        width: table_body.width.saturating_sub(1),
        ..table_body
    };
    let compact = table_body.width < 70;
    let rows = requests
        .iter()
        .map(|row| stats_request_cells(row, compact, app))
        .collect::<Vec<_>>();
    let widths = if compact {
        vec![
            Constraint::Length(8),
            Constraint::Length(7),
            Constraint::Length(7),
            Constraint::Length(11),
            Constraint::Length(8),
        ]
    } else {
        vec![
            Constraint::Length(11),
            Constraint::Length(8),
            Constraint::Length(8),
            Constraint::Length(13),
            Constraint::Length(5),
            Constraint::Length(9),
            Constraint::Min(8),
        ]
    };
    let labels = if compact {
        vec!["START", "LLM", "TTFT", "IN/OUT", "STATUS"]
    } else {
        vec![
            "START", "LLM", "TTFT", "IN/OUT", "TOOLS", "PAIRING", "STATUS",
        ]
    };
    let table = Table::new(rows, widths)
        .header(header_row(&labels))
        .style(Style::default().bg(BG))
        .column_spacing(1)
        .row_highlight_style(Style::default().bg(SELECT))
        .highlight_symbol("› ")
        .highlight_spacing(HighlightSpacing::Always);
    let mut state = TableState::new().with_selected(Some(
        app.request_index.min(requests.len().saturating_sub(1)),
    ));
    frame.render_stateful_widget(table, table_body, &mut state);
}

fn draw_stats_grid(frame: &mut Frame, area: Rect, data: &StatsData, app: &App) {
    let _ = app;
    let denominator = format!("{}/{}", data.paired_requests, data.requests);
    let rows = vec![
        stat_pair_row(
            "requests",
            data.requests.to_string(),
            TEXT,
            "paired",
            denominator.clone(),
            pairing_color(if data.paired_requests > 0 {
                "paired"
            } else {
                "unpaired"
            }),
        ),
        stat_pair_row(
            "llm",
            format!("{} ({denominator})", format_span_ms(data.llm_ms)),
            TEXT,
            "tool sum",
            format!("{} ({denominator})", format_span_ms(data.tool_sum_ms)),
            TEXT,
        ),
        stat_pair_row(
            "tool union",
            format_span_ms(data.tool_union_ms),
            TEXT,
            "ttft",
            format!(
                "{} ({}/{})",
                format_span_ms(data.ttft_sum_ms),
                data.ttft_requests,
                data.requests
            ),
            TEXT,
        ),
        stat_pair_row(
            "input",
            token_count(data.input_tokens),
            TEXT,
            "output",
            token_count(data.output_tokens),
            TEXT,
        ),
        stat_pair_row(
            "cache read",
            token_count(data.cache_read_tokens),
            TEXT,
            "cache write",
            token_count(data.cache_write_tokens),
            TEXT,
        ),
        stat_pair_row(
            "cache hit",
            format_cache_hit(data.cache_hit_rate),
            TEXT,
            "wall",
            format_wall(data.wall_ms),
            TEXT,
        ),
        stat_pair_row(
            "decode",
            format!(
                "{} / {}",
                format_span_ms(data.decode_ms),
                token_count(data.decode_tokens)
            ),
            TEXT,
            "model",
            data.model
                .as_deref()
                .map(|model| ellipsize(&one_line(model), 16))
                .unwrap_or_else(|| "—".to_string()),
            TEXT,
        ),
        stat_pair_row(
            "prompt total",
            token_count(data.prompt_total_tokens),
            TEXT,
            "decode tokens",
            token_count(data.decode_tokens),
            TEXT,
        ),
    ];
    let table = Table::new(
        rows,
        [
            Constraint::Length(14),
            Constraint::Min(10),
            Constraint::Length(14),
            Constraint::Min(10),
        ],
    )
    .style(Style::default().bg(BG))
    .column_spacing(2);
    let mut state = TableState::new().with_offset(app.grid_scroll);
    frame.render_stateful_widget(table, area, &mut state);
}

fn stat_pair_row(
    left_label: &'static str,
    left_value: String,
    left_color: Color,
    right_label: &'static str,
    right_value: String,
    right_color: Color,
) -> Row<'static> {
    Row::new(vec![
        text_cell(left_label.to_string(), DIM),
        text_cell(left_value, left_color),
        text_cell(right_label.to_string(), DIM),
        text_cell(right_value, right_color),
    ])
}

fn stats_request_cells(row: &TrajectoryRow, compact: bool, app: &App) -> Row<'static> {
    let mut cells = vec![text_cell(format_timestamp(row.timestamp_ns), DIM)];
    let duration = row_duration(row);
    cells.push(right_cell(
        format_span_ms(duration),
        if duration.is_some() { TEXT } else { DIM },
    ));
    let ttft = row_ttft(row);
    cells.push(right_cell(
        format_span_ms(ttft),
        if ttft.is_some() { TEXT } else { DIM },
    ));
    cells.push(text_cell(
        token_pair(row.input_tokens, row.output_tokens),
        if row.input_tokens.is_some() || row.output_tokens.is_some() {
            TEXT
        } else {
            DIM
        },
    ));
    if !compact {
        let tools = app.request_tool_count(row);
        cells.push(right_cell(
            tools
                .map(|count| count.to_string())
                .unwrap_or_else(|| "—".to_string()),
            if tools.is_some() { AMBER } else { DIM },
        ));
        let pairing = row.pairing.as_deref().filter(|value| !value.is_empty());
        cells.push(text_cell(
            pairing.unwrap_or("—").to_string(),
            pairing.map(pairing_color).unwrap_or(DIM),
        ));
    }
    cells.push(text_cell(one_line(&row.status), status_color(&row.status)));
    Row::new(cells)
}

// ── Footer ─────────────────────────────────────────────────────────────────

fn draw_footer(frame: &mut Frame, area: Rect, app: &App) {
    // The footer is a single command line: filter prompt + on-demand help.
    draw_prompt_line(frame, area, app);
}

fn draw_prompt_line(frame: &mut Frame, area: Rect, app: &App) {
    let width = area.width.saturating_sub(1).max(1);
    let hint = "? help";
    let hint_width = if width >= 24 {
        hint.chars().count() as u16
    } else {
        0
    };
    let prompt_area = Rect {
        width: width.saturating_sub(hint_width + 2),
        ..area
    };
    let hint_area = Rect {
        x: area.x + width.saturating_sub(hint_width),
        width: hint_width,
        ..area
    };

    let mut spans = vec![Span::styled("› ", bold(ACCENT))];
    if app.filter_editing {
        spans.push(Span::styled("filter ", fg(DIM)));
        spans.push(Span::styled(app.filter.clone(), fg(TEXT)));
        spans.push(Span::styled("▏", bold(ACCENT)));
        spans.push(Span::styled("  enter · esc", fg(FAINT)));
    } else if !app.filter.is_empty() {
        spans.push(Span::styled(
            format!("/{}/", ellipsize(&app.filter, 32)),
            fg(TEXT),
        ));
    } else {
        spans.push(Span::styled(
            match app.view {
                View::Sessions => "filter sessions",
                View::Trajectory => "filter trajectory",
                View::Stats => "filter requests",
                View::Trace => "filter spans",
            },
            fg(FAINT),
        ));
    }
    if let Some(overlay) = app.overlay {
        spans.push(Span::styled(
            match overlay {
                Overlay::Session | Overlay::Row | Overlay::Span => "  esc close",
                Overlay::Help => "  esc close",
            },
            fg(FAINT),
        ));
    }
    frame.render_widget(
        Paragraph::new(fit_line(spans, prompt_area.width)),
        prompt_area,
    );
    if hint_width > 0 {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(hint, fg(FAINT)))).alignment(Alignment::Right),
            hint_area,
        );
    }
}

fn draw_overlay(frame: &mut Frame, area: Rect, app: &App, overlay: Overlay) {
    frame.render_widget(Clear, area);
    frame.render_widget(
        Block::default().style(Style::default().bg(BG).fg(TEXT)),
        area,
    );
    let (title, lines) = match overlay {
        Overlay::Session => (
            "Session",
            app.selected_session()
                .map(|session| session_detail_lines(app, session))
                .unwrap_or_else(|| vec![Line::from(Span::styled("no session selected", fg(DIM)))]),
        ),
        Overlay::Row => (
            "Row",
            app.selected_row()
                .map(row_detail_lines)
                .unwrap_or_else(|| vec![Line::from(Span::styled("no row selected", fg(DIM)))]),
        ),
        Overlay::Span => (
            "Span",
            app.selected_span()
                .map(|span| span_detail_lines(app, span))
                .unwrap_or_else(|| vec![Line::from(Span::styled("no span selected", fg(DIM)))]),
        ),
        Overlay::Help => ("Keys", help_lines(app)),
    };
    let margin = if area.width >= 16 { 2 } else { 0 };
    let content = Rect {
        x: area.x + margin,
        y: area.y + 1,
        width: area.width.saturating_sub(margin * 2),
        height: area.height.saturating_sub(3),
    };
    let header = Rect {
        height: 1,
        ..content
    };
    let mut title_spans = vec![
        Span::styled(
            match overlay {
                Overlay::Session => "Session detail",
                Overlay::Row => "Row detail",
                Overlay::Span => "Span detail",
                Overlay::Help => "Help",
            },
            bold(TEXT),
        ),
        Span::styled("   ", fg(FAINT)),
        Span::styled(title, fg(DIM)),
    ];
    let _ = &mut title_spans;
    frame.render_widget(Paragraph::new(Line::from(title_spans)), header);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled("esc close".to_string(), fg(FAINT))))
            .alignment(Alignment::Right),
        header,
    );
    let rule = "─".repeat(content.width as usize);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(rule, fg(FAINT)))),
        Rect {
            y: content.y + 1,
            height: 1,
            ..content
        },
    );
    frame.render_widget(
        Paragraph::new(lines)
            .scroll((app.detail_scroll as u16, 0))
            .wrap(Wrap { trim: true }),
        Rect {
            y: content.y + 2,
            height: content.height.saturating_sub(2),
            ..content
        },
    );
}

fn field_line(label: &'static str, value: String, color: Color) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{label:<14} "), fg(DIM)),
        Span::styled(value, fg(color)),
    ])
}

fn session_detail_lines(app: &App, session: &SessionRow) -> Vec<Line<'static>> {
    let pairing = session_pairing(app, session);
    let wall_line = if session.wall_ms.is_some() {
        field_line("wall", format_wall(session.wall_ms), TEXT)
    } else if let Some(derived) = derived_wall_ms(session) {
        field_line("wall (start→end)", format_span_ms(Some(derived)), TEXT)
    } else {
        field_line("wall", "—".to_string(), DIM)
    };
    let mut lines = vec![
        Line::from(vec![
            Span::styled("session ", fg(DIM)),
            Span::styled(session.session_id.clone(), bold(CYAN)),
        ]),
        field_line(
            "run (session)",
            if session.run_id.is_empty() {
                run_label(app)
            } else {
                session.run_id.clone()
            },
            TEXT,
        ),
        field_line("scope", app.scope_label(), VIOLET),
        field_line(
            "derivation",
            if session.derivation.is_empty() {
                "—".to_string()
            } else {
                one_line(&session.derivation)
            },
            TEXT,
        ),
        field_line(
            "profile",
            if session.profile.is_empty() {
                "—".to_string()
            } else {
                session.profile.clone()
            },
            VIOLET,
        ),
        field_line(
            "status",
            one_line(&session.status),
            status_color(&session.status),
        ),
        field_line(
            "session pairing",
            pairing.to_string(),
            pairing_color(pairing),
        ),
        Line::from(""),
        Line::from(Span::styled("provenance", bold(CYAN))),
        field_line(
            "observation id",
            "— (mtl_observation_id is only projected on /spans)".to_string(),
            DIM,
        ),
        field_line("source", diagnostics_source(app), TEXT),
        field_line(
            "synthetic ids",
            diagnostics_flag(app, |diagnostics| diagnostics.synthetic_ids),
            TEXT,
        ),
        field_line(
            "truncated",
            diagnostics_flag(app, |diagnostics| diagnostics.truncated),
            AMBER,
        ),
        field_line(
            "window truncated",
            diagnostics_flag(app, |diagnostics| diagnostics.window_truncated),
            AMBER,
        ),
        field_line(
            "detail",
            if session.from_index {
                "index row (run-scoped detail pending)".to_string()
            } else {
                "run-scoped session".to_string()
            },
            if session.from_index { AMBER } else { TEXT },
        ),
        field_line("research", app.research.label(), research_color(app)),
        field_line(
            "research source",
            if app.research.source.is_empty() {
                "—".to_string()
            } else {
                format!("{} (read-only)", app.research.source)
            },
            DIM,
        ),
        field_line(
            "drops",
            diagnostics_number(app, |diagnostics| diagnostics.drops),
            TEXT,
        ),
        field_line(
            "line errors",
            diagnostics_number(app, |diagnostics| diagnostics.line_errors),
            TEXT,
        ),
        field_line("window", diagnostics_window(app), TEXT),
        field_line(
            "trajectory",
            app.details_for_selected()
                .map(|details| {
                    if details.trajectory_truncated {
                        format!(
                            "bounded at {} keyset pages ({} rows; more pages exist)",
                            MAX_TRAJECTORY_PAGES,
                            details.trajectory.data.len()
                        )
                    } else {
                        format!("complete ({} rows)", details.trajectory.data.len())
                    }
                })
                .unwrap_or_else(|| "—".to_string()),
            TEXT,
        ),
        field_line(
            "inspector",
            app.details_for_selected()
                .map(|details| {
                    details
                        .inspector_events
                        .map(|count| format!("{count} events (bounded walk)"))
                        .unwrap_or_else(|| "unavailable".to_string())
                })
                .unwrap_or_else(|| "—".to_string()),
            TEXT,
        ),
        field_line(
            "agent",
            format!(
                "{} ({})",
                agent_label(session.agent.as_ref()),
                session
                    .agent
                    .as_ref()
                    .map(|agent| agent.id.as_str())
                    .unwrap_or("—")
            ),
            GREEN,
        ),
        field_line(
            "agent basis",
            session
                .agent
                .as_ref()
                .map(|agent| agent.basis.clone())
                .filter(|basis| !basis.is_empty())
                .unwrap_or_else(|| "—".to_string()),
            TEXT,
        ),
        field_line(
            "model",
            session
                .model
                .as_deref()
                .map(one_line)
                .unwrap_or_else(|| "—".to_string()),
            TEXT,
        ),
        field_line(
            "root pid",
            session
                .root_pid
                .map(|pid| pid.to_string())
                .unwrap_or_else(|| "—".to_string()),
            TEXT,
        ),
        field_line(
            "root start",
            format_optional_time(session.root_start_ns),
            TEXT,
        ),
        field_line("started", format_optional_time(session.started_at_ns), TEXT),
        field_line("ended", format_optional_time(session.ended_at_ns), TEXT),
        wall_line,
        Line::from(""),
        Line::from(Span::styled("requests", bold(CYAN))),
        field_line("requests", session.requests.to_string(), CYAN),
        field_line(
            "tokens in/out",
            token_pair(session.input_tokens, session.output_tokens),
            CYAN,
        ),
        field_line("cache read", token_count(session.cache_read_tokens), TEXT),
        field_line("cache write", token_count(session.cache_write_tokens), TEXT),
        field_line("llm", format_span_ms(session.llm_ms), TEXT),
        field_line("tool sum", format_span_ms(session.tool_sum_ms), TEXT),
        field_line(
            "ttft",
            format!(
                "{} avg · {} requests",
                format_span_ms(session.ttft_avg_ms),
                session.ttft_requests
            ),
            TEXT,
        ),
        field_line(
            "spans",
            if session.spans == 0 {
                "—".to_string()
            } else {
                session.spans.to_string()
            },
            TEXT,
        ),
        Line::from(""),
        Line::from(Span::styled("effects", bold(CYAN))),
        field_line("tools proposed", session.tool_calls.to_string(), AMBER),
        field_line("processes", session.processes.to_string(), GREEN),
        field_line("files", session.files.to_string(), GREEN),
        field_line("network", session.network.to_string(), GREEN),
        field_line(
            "errors",
            session.errors.to_string(),
            if session.errors > 0 { RED } else { TEXT },
        ),
        Line::from(""),
        Line::from(Span::styled("raw fields", bold(CYAN))),
        Line::from(Span::styled(
            format!(
                "session_id={} run_id={} started_at_ns={:?} ended_at_ns={:?} \
                 requests={} input_tokens={:?} output_tokens={:?} tool_calls={} errors={}",
                session.session_id,
                if session.run_id.is_empty() {
                    "—"
                } else {
                    session.run_id.as_str()
                },
                session.started_at_ns,
                session.ended_at_ns,
                session.requests,
                session.input_tokens,
                session.output_tokens,
                session.tool_calls,
                session.errors,
            ),
            fg(DIM),
        )),
    ];
    if let Some(activity) = app.bundle.status.as_ref().map(|status| &status.activity) {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled("run activity", bold(CYAN))));
        lines.push(field_line("sessions", activity.sessions.to_string(), TEXT));
        lines.push(field_line("requests", activity.requests.to_string(), TEXT));
        lines.push(field_line(
            "effects",
            format!(
                "{} processes · {} files · {} network",
                activity.processes, activity.files, activity.network
            ),
            TEXT,
        ));
    }
    lines
}

fn row_detail_lines(row: &TrajectoryRow) -> Vec<Line<'static>> {
    let mut lines = vec![
        Line::from(vec![
            Span::styled("row ", fg(DIM)),
            Span::styled(row.row_id.clone(), bold(CYAN)),
            Span::styled("  span ", fg(DIM)),
            Span::styled(row.span_id.clone(), fg(DIM)),
        ]),
        field_line(
            "kind",
            kind_label(&row.kind).to_string(),
            kind_color(&row.kind),
        ),
        field_line("status", one_line(&row.status), status_color(&row.status)),
        field_line("time", format_timestamp_millis(row.timestamp_ns), TEXT),
        field_line(
            "end",
            row.end_timestamp_ns
                .map(format_timestamp_millis)
                .unwrap_or_else(|| "—".to_string()),
            TEXT,
        ),
        field_line("duration", format_span_ms(row_duration(row)), TEXT),
        field_line("ttft", format_span_ms(row_ttft(row)), TEXT),
        field_line(
            "parent span",
            row.parent_span_id
                .clone()
                .unwrap_or_else(|| "—".to_string()),
            DIM,
        ),
        field_line(
            "pairing",
            row.pairing.clone().unwrap_or_else(|| "—".to_string()),
            row.pairing.as_deref().map(pairing_color).unwrap_or(DIM),
        ),
        field_line(
            "tool call id",
            row.tool_call_id.clone().unwrap_or_else(|| "—".to_string()),
            DIM,
        ),
        field_line(
            "provenance",
            row.provenance.clone().unwrap_or_else(|| "—".to_string()),
            TEXT,
        ),
        field_line("agent", agent_label(row.agent.as_ref()).to_string(), GREEN),
        field_line(
            "model",
            row.model
                .as_deref()
                .map(one_line)
                .unwrap_or_else(|| "—".to_string()),
            TEXT,
        ),
        field_line(
            "tool",
            row.tool_name
                .as_deref()
                .map(one_line)
                .unwrap_or_else(|| "—".to_string()),
            AMBER,
        ),
        field_line(
            "tokens",
            token_pair(row.input_tokens, row.output_tokens),
            TEXT,
        ),
        Line::from(""),
        Line::from(Span::styled("title", bold(CYAN))),
        Line::from(Span::styled(one_line(&row.title), fg(TEXT))),
        Line::from(""),
        Line::from(Span::styled("detail", bold(CYAN))),
        Line::from(Span::styled(
            row.detail
                .as_deref()
                .map(one_line)
                .unwrap_or_else(|| "—".to_string()),
            fg(TEXT),
        )),
        Line::from(""),
        Line::from(Span::styled(
            "observation id — (spans projection Phase 2; trajectory has no mtl_observation_id)",
            fg(DIM),
        )),
    ];
    lines.push(Line::from(Span::styled("raw fields", bold(CYAN))));
    lines.push(Line::from(Span::styled(format!("{row:?}"), fg(DIM))));
    lines
}

fn span_attr_line(label: &str, value: String, color: Color) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("  {label:<28} "), fg(DIM)),
        Span::styled(value, fg(color)),
    ])
}

/// Span detail overlay. Every id/attribute is rendered exactly as the server
/// sent it; open/end-unknown and synthetic ids are stated explicitly.
fn span_detail_lines(app: &App, span: &TraceSpan) -> Vec<Line<'static>> {
    let kind = span_kind(span);
    let mut lines = vec![
        Line::from(vec![
            Span::styled("span ", fg(DIM)),
            Span::styled(
                if span.span_id.is_empty() {
                    "—".to_string()
                } else {
                    span.span_id.clone()
                },
                bold(CYAN),
            ),
            Span::styled("  trace ", fg(DIM)),
            Span::styled(
                if span.trace_id.is_empty() {
                    "—".to_string()
                } else {
                    ellipsize(&span.trace_id, 18)
                },
                fg(TEXT),
            ),
        ]),
        field_line("name", one_line(&span.name), TEXT),
        field_line(
            "kind (OTLP)",
            if span.kind.is_empty() {
                "—".to_string()
            } else {
                span.kind.clone()
            },
            TEXT,
        ),
        field_line("mtl.span.kind", kind.clone(), span_kind_color(&kind)),
        field_line(
            "status",
            format!(
                "{}{}",
                span.status_label(),
                if span.open {
                    " · open (end unknown)"
                } else {
                    ""
                }
            ),
            if span.open {
                AMBER
            } else {
                match span.status_label() {
                    "OK" => GREEN,
                    "ERROR" => RED,
                    _ => DIM,
                }
            },
        ),
        field_line(
            "status message",
            span.status
                .message
                .clone()
                .unwrap_or_else(|| "—".to_string()),
            TEXT,
        ),
        field_line(
            "open",
            if span.open { "yes (in-flight)" } else { "no" }.to_string(),
            if span.open { AMBER } else { TEXT },
        ),
        field_line(
            "parent span",
            span.parent_span_id
                .clone()
                .unwrap_or_else(|| "— (root)".to_string()),
            DIM,
        ),
        field_line(
            "mtl observation id",
            span.mtl_observation_id
                .clone()
                .or_else(|| span.attribute("mtl.observation_id").map(str::to_string))
                .unwrap_or_else(|| "—".to_string()),
            TEXT,
        ),
        field_line(
            "mtl.link.basis",
            span.attribute("mtl.link.basis").unwrap_or("—").to_string(),
            TEXT,
        ),
        field_line(
            "synthetic ids",
            span.attribute("mtl.synthetic_ids")
                .unwrap_or("—")
                .to_string(),
            TEXT,
        ),
        field_line("start", format_timestamp_millis(span.start_time_ns), TEXT),
        field_line(
            "end",
            span.end_time_ns
                .map(format_timestamp_millis)
                .unwrap_or_else(|| "— (open/incomplete)".to_string()),
            if span.end_time_ns.is_some() {
                TEXT
            } else {
                DIM
            },
        ),
        field_line(
            "duration",
            format_span_ms(span.rendered_duration()),
            if span.rendered_duration().is_some() {
                TEXT
            } else {
                DIM
            },
        ),
    ];
    // Truncation context from the loaded tree/diagnostics.
    if let Some(spans) = app.spans_for_selected() {
        if spans.diagnostics.spans_truncated {
            lines.push(Line::from(Span::styled(
                "tree clipped by the server at the 5000 spans/session bound",
                fg(AMBER),
            )));
        }
        if spans.truncated {
            lines.push(Line::from(Span::styled(
                format!("keyset walk bounded at {MAX_SPAN_PAGES} pages"),
                fg(AMBER),
            )));
        }
        let open_count = spans.spans.iter().filter(|span| span.open).count();
        if open_count > 0 {
            lines.push(Line::from(Span::styled(
                format!("{open_count} open span(s) in this session (duration unknown)"),
                fg(AMBER),
            )));
        }
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled("attributes", bold(CYAN))));
    if span.attributes.is_empty() {
        lines.push(Line::from(Span::styled("  —", fg(DIM))));
    } else {
        for attribute in &span.attributes {
            lines.push(span_attr_line(
                &attribute.key,
                span_attribute_value(&attribute.value),
                TEXT,
            ));
        }
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled("events", bold(CYAN))));
    if span.events.is_empty() {
        lines.push(Line::from(Span::styled("  —", fg(DIM))));
    } else {
        for event in &span.events {
            lines.push(Line::from(vec![
                Span::styled("  · ", fg(DIM)),
                Span::styled(one_line(&event.name), bold(TEXT)),
                Span::styled(
                    format!(" @ {}", format_timestamp_millis(event.time_ns)),
                    fg(DIM),
                ),
            ]));
            for attribute in &event.attributes {
                lines.push(span_attr_line(
                    &attribute.key,
                    span_attribute_value(&attribute.value),
                    DIM,
                ));
            }
        }
    }
    lines
}

fn help_lines(app: &App) -> Vec<Line<'static>> {
    let rows = [
        (
            "1 / 2 / 3 / 4",
            "switch Sessions / Trajectory / Stats / Trace",
        ),
        ("j k ↓ ↑", "move selection (or scroll the focused pane)"),
        ("g G Home End", "first / last row"),
        ("PgUp PgDn", "page through rows"),
        ("Tab", "move focus between primary and secondary pane"),
        ("Enter", "open the selected session/row detail overlay"),
        ("Esc", "close overlay, clear filter, or return to Sessions"),
        (
            "s",
            "cycle Sessions ranking key (tokens/requests/tools/effects/errors/wall/agent)",
        ),
        ("/", "filter the active list (Enter apply, Esc cancel)"),
        ("a", "toggle run scope vs cross-run sessions index"),
        ("[ ]", "previous / next run scope (live + archived runs)"),
        (
            "4 / Trace",
            "indented /spans tree; Enter opens span detail (open spans show — duration)",
        ),
        ("r", "refresh now"),
        ("?", "this help"),
        ("q Ctrl-C", "quit"),
    ];
    let mut lines = vec![Line::from("")];
    for (key, description) in rows {
        lines.push(Line::from(vec![
            Span::styled(format!("  {key:<14}"), bold(CYAN)),
            Span::styled(description, fg(TEXT)),
        ]));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Trace glyphs: ▸ request · ⚙ process · ◌ tool_proposed · → tool_dispatched · ▤ file · ⇄ network · ⟂ orphan.",
        fg(DIM),
    )));
    lines.push(Line::from(Span::styled(
        "Missing values are —; measured zero is 0. Durations and pairing come from the server projection, never from the TUI.",
        fg(DIM),
    )));
    lines.push(Line::from(Span::styled(
        "Research-plane/cross-run indicators are read-only: no WAM decision is actionable from this terminal.",
        fg(DIM),
    )));
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled("Runtime", bold(DIM))));
    let health = app
        .bundle
        .status
        .as_ref()
        .map(|status| status.runtime.health.as_str())
        .unwrap_or("—");
    let link = match app.status() {
        LinkStatus::Refreshed => format!("live · {}", format_age(app.refresh_age_secs())),
        LinkStatus::Stale => format!("stale · {}", format_age(app.refresh_age_secs())),
        LinkStatus::Error => format!("offline · {}", format_age(app.refresh_age_secs())),
        LinkStatus::Warming => "warming".to_string(),
        LinkStatus::AuthRequired => "token required".to_string(),
    };
    let pairing = app
        .diagnostics()
        .map(|diagnostics| diagnostics.pairing.as_str())
        .filter(|pairing| !pairing.is_empty())
        .unwrap_or("—");
    let profile = app
        .selected_session()
        .map(|session| session.profile.as_str())
        .filter(|profile| !profile.is_empty())
        .unwrap_or("—");
    let research = app.research.label();
    lines.push(Line::from(Span::styled(
        format!("  link {link} · health {health} · pairing {pairing} · profile {profile}"),
        fg(DIM),
    )));
    lines.push(Line::from(Span::styled(format!("  {research}"), fg(DIM))));
    if let Some(diagnostics) = app.diagnostics() {
        lines.push(Line::from(Span::styled(
            format!(
                "  drops {} · window {}→{}",
                diagnostics.drops,
                diagnostics
                    .window_start_ns
                    .map(format_timestamp)
                    .unwrap_or_else(|| "—".to_string()),
                diagnostics
                    .window_end_ns
                    .map(format_timestamp)
                    .unwrap_or_else(|| "—".to_string())
            ),
            fg(DIM),
        )));
    }
    lines
}

fn diagnostics_source(app: &App) -> String {
    app.diagnostics()
        .map(|diagnostics| {
            if diagnostics.source.is_empty() {
                "—".to_string()
            } else {
                one_line(&diagnostics.source)
            }
        })
        .unwrap_or_else(|| "—".to_string())
}

fn diagnostics_flag(app: &App, pick: impl Fn(&Diagnostics) -> bool) -> String {
    app.diagnostics()
        .map(|diagnostics| if pick(diagnostics) { "yes" } else { "no" }.to_string())
        .unwrap_or_else(|| "—".to_string())
}

fn diagnostics_number(app: &App, pick: impl Fn(&Diagnostics) -> u64) -> String {
    app.diagnostics()
        .map(|diagnostics| pick(diagnostics).to_string())
        .unwrap_or_else(|| "—".to_string())
}

fn diagnostics_window(app: &App) -> String {
    app.diagnostics()
        .map(|diagnostics| {
            format!(
                "{} → {}",
                diagnostics
                    .window_start_ns
                    .map(format_timestamp_millis)
                    .unwrap_or_else(|| "—".to_string()),
                diagnostics
                    .window_end_ns
                    .map(format_timestamp_millis)
                    .unwrap_or_else(|| "—".to_string())
            )
        })
        .unwrap_or_else(|| "—".to_string())
}

// ── Plain-text `--once` output ─────────────────────────────────────────────

/// Render one frame through ratatui's `TestBackend` and return the buffer as
/// plain text. No TTY, no alternate screen, no ANSI escapes.
fn render_plain(app: &App, width: u16, height: u16) -> Result<String> {
    let backend = TestBackend::new(width.max(20), height.max(6));
    let mut terminal = Terminal::new(backend).context("create test backend")?;
    terminal
        .draw(|frame| draw(frame, app))
        .context("render telemetry frame")?;
    Ok(buffer_text(terminal.backend().buffer()))
}

fn buffer_text(buffer: &ratatui::buffer::Buffer) -> String {
    let mut lines = Vec::with_capacity(buffer.area.height as usize);
    for y in 0..buffer.area.height {
        let mut line = String::new();
        for x in 0..buffer.area.width {
            line.push_str(buffer.cell((x, y)).map_or(" ", |cell| cell.symbol()));
        }
        lines.push(line.trim_end().to_string());
    }
    while lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

/// `--once` prints a deterministic summary of all three views so a single
/// command can be asserted in tests and inspected in scripts.
fn render_once(app: &App, width: u16, height: u16) -> Result<String> {
    let mut out = String::new();
    for view in View::ALL {
        let mut view_app = app.clone();
        view_app.view = view;
        view_app.focus = Focus::Primary;
        view_app.overlay = None;
        view_app.detail_scroll = 0;
        out.push_str(&format!(
            "[{} / {}] {} · run {}\n",
            view.number(),
            View::ALL.len(),
            view.title(),
            run_label(app)
        ));
        out.push_str(&render_plain(&view_app, width, height)?);
        out.push('\n');
    }
    Ok(out)
}

fn output_size() -> (u16, u16) {
    // A piped `top --once` has no meaningful terminal size; use a wide,
    // deterministic canvas so scripts get all columns. Only when stdout is a
    // real terminal do we follow its size.
    if io::stdout().is_terminal() {
        if let Ok((width, height)) = size() {
            if width >= 40 && height >= 10 {
                return (width.min(200), height.min(64));
            }
        }
    }
    let width = std::env::var("COLUMNS")
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .filter(|width| *width >= 40)
        .unwrap_or(120)
        .min(200);
    let height = std::env::var("LINES")
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .filter(|height| *height >= 20)
        .unwrap_or(40)
        .min(64);
    (width, height)
}

// ── Entry points ───────────────────────────────────────────────────────────

/// Run the terminal dashboard against a running collector.
pub(crate) fn run(port: u16, interval_seconds: u64, once: bool, no_splash: bool) -> Result<()> {
    if once {
        run_once(port)
    } else {
        run_interactive(port, interval_seconds, no_splash)
    }
}

fn run_once(port: u16) -> Result<()> {
    let mut state = App::new(port, 2);
    state.animate = false;
    state.refresh(port);
    if state.bundle.sessions.is_none() {
        let detail = state
            .last_error
            .clone()
            .unwrap_or_else(|| "no sessions response".to_string());
        bail!("collector offline: {detail}");
    }
    // Trace needs its lazily loaded span tree; fetch it so `--once` output is
    // deterministic and complete rather than a loading placeholder.
    if state.selected_session().is_some() {
        let _ = state.refresh_spans(port);
    }
    let (width, height) = output_size();
    print!("{}", render_once(&state, width, height)?);
    Ok(())
}

fn run_interactive(port: u16, interval_seconds: u64, no_splash: bool) -> Result<()> {
    let mut state = App::new(port, interval_seconds);
    state.refresh(port);
    state.splash = !no_splash
        && io::stdout().is_terminal()
        && std::env::var("MTL_TUI_NO_SPLASH").as_deref() != Ok("1");

    enable_raw_mode().context("enable terminal raw mode")?;
    let mut stdout = io::stdout();
    if let Err(error) = execute!(stdout, EnterAlternateScreen, Hide) {
        let _ = disable_raw_mode();
        return Err(error).context("enter alternate screen");
    }

    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = match Terminal::new(backend) {
        Ok(terminal) => terminal,
        Err(error) => {
            let _ = restore_terminal();
            return Err(error).context("initialize terminal");
        }
    };

    // A panic must not leave the operator's shell in raw mode or the
    // alternate screen. `--once` never reaches this path.
    let previous_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = restore_terminal();
        previous_hook(info);
    }));

    let result = run_screen(&mut terminal, &mut state, port);
    let restored = restore_terminal();
    result.and(restored)
}

fn run_screen(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    state: &mut App,
    port: u16,
) -> Result<()> {
    terminal.clear().context("clear terminal")?;
    loop {
        if state.splash {
            state.splash_tick = state.splash_tick.wrapping_add(1);
            terminal
                .draw(|frame| draw_splash(frame, state))
                .context("draw splash")?;
            // The launch screen animates on its own fine-grained tick
            // (≈16 fps) so the brand sweep reads fluid; the 250 ms poll slice
            // used to make the wordmark visibly stutter frame by frame.
            if event::poll(SPLASH_TICK).context("poll splash events")? {
                let Event::Key(key) = event::read().context("read splash event")? else {
                    continue;
                };
                if key.kind == KeyEventKind::Release {
                    continue;
                }
                if key.code == KeyCode::Char('q')
                    || (key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL))
                {
                    return Ok(());
                }
                state.splash = false;
            }
            continue;
        }
        terminal
            .draw(|frame| draw(frame, state))
            .context("draw dashboard")?;

        if state.needs_refresh() {
            state.refresh(port);
            continue;
        }
        if state.needs_details() {
            let _ = state.refresh_details(port);
            continue;
        }
        if state.needs_spans() {
            let _ = state.refresh_spans(port);
            continue;
        }

        if event::poll(state.poll_timeout()).context("poll terminal events")? {
            let Event::Key(key) = event::read().context("read terminal event")? else {
                continue;
            };
            if key.kind == KeyEventKind::Release {
                continue;
            }
            if state.filter_editing {
                if handle_filter_key(state, key.code, key.modifiers) {
                    return Ok(());
                }
                continue;
            }
            let Some(action) = action_for_key(key.code, key.modifiers) else {
                continue;
            };
            match action {
                Action::Quit => return Ok(()),
                Action::Back => {
                    if state.overlay == Some(Overlay::Help) {
                        state.close_overlay();
                    } else {
                        state.go_back();
                    }
                }
                Action::Refresh => {
                    state.research_run = None;
                    state.refresh(port);
                }
                Action::Show(view) => state.set_view(view),
                Action::Down => {
                    if state.overlay.is_some() {
                        state.scroll_detail(1);
                    } else {
                        state.move_selection(1);
                    }
                }
                Action::Up => {
                    if state.overlay.is_some() {
                        state.scroll_detail(-1);
                    } else {
                        state.move_selection(-1);
                    }
                }
                Action::PageDown => {
                    if state.overlay.is_some() {
                        state.scroll_detail(10);
                    } else {
                        state.move_selection(10);
                    }
                }
                Action::PageUp => {
                    if state.overlay.is_some() {
                        state.scroll_detail(-10);
                    } else {
                        state.move_selection(-10);
                    }
                }
                Action::First => state.select_boundary(false),
                Action::Last => state.select_boundary(true),
                Action::Open => state.open(),
                Action::Sort => state.cycle_sort(),
                Action::FocusNext => state.toggle_focus(),
                Action::Filter => state.start_filter(),
                Action::Help => state.toggle_help(),
                Action::ToggleScope => {
                    state.toggle_scope();
                    state.refresh(port);
                }
                Action::PrevRun => {
                    state.cycle_run(-1);
                    state.refresh(port);
                }
                Action::NextRun => {
                    state.cycle_run(1);
                    state.refresh(port);
                }
            }
        }
    }
}

/// Returns `true` when the gesture asks to quit (Ctrl-C while typing a filter).
fn handle_filter_key(state: &mut App, code: KeyCode, modifiers: KeyModifiers) -> bool {
    if modifiers.contains(KeyModifiers::CONTROL) {
        return code == KeyCode::Char('c');
    }
    match code {
        KeyCode::Esc => state.cancel_filter(),
        KeyCode::Enter => state.commit_filter(),
        KeyCode::Backspace => state.filter_backspace(),
        KeyCode::Char(character) => state.filter_push(character),
        _ => {}
    }
    false
}

fn restore_terminal() -> Result<()> {
    let mut stdout = io::stdout();
    let screen = execute!(stdout, Show, LeaveAlternateScreen);
    let raw = disable_raw_mode();
    screen.context("leave alternate screen")?;
    raw.context("disable raw mode")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS_JSON: &str = r#"{
      "schema": "mtagentlens.status/v1",
      "capture": {"protocols": ["anthropic", "mcp"]},
      "agents": [{"id": "claude_code", "display_name": "Claude Code"}],
      "activity": {"files": 2, "network": 2, "processes": 2, "requests": 4, "sessions": 1, "truncated": false},
      "runtime": {"health": "ok"},
      "artifacts": {"events": true, "source": "live"}
    }"#;

    const SESSIONS_JSON: &str = r#"{
      "schema": "mtagentlens.sessions/v1",
      "run_id": "live",
      "data": [{
        "session_id": "s-4001-1700000000000000000",
        "run_id": "live",
        "derivation": "agent_root",
        "profile": "S1",
        "agent": {"id": "claude_code", "name": "Claude Code", "basis": "own_exec"},
        "started_at_ns": 1700000000000000000,
        "ended_at_ns": 1700000009000000000,
        "status": "error",
        "requests": 4,
        "input_tokens": 4800,
        "output_tokens": 1360,
        "cache_read_tokens": null,
        "cache_write_tokens": null,
        "model": "claude-opus-5-5",
        "tool_calls": 4,
        "errors": 1,
        "processes": 2,
        "files": 2,
        "network": 2,
        "root_pid": 4001,
        "root_start_ns": 1700000000000000000,
        "wall_ms": 9000,
        "llm_ms": null,
        "tool_sum_ms": null,
        "ttft_avg_ms": null,
        "ttft_requests": 0,
        "pairing": "unpaired",
        "spans": 6
      }],
      "diagnostics": {
        "drops": 0, "line_errors": 0, "pairing": "unavailable",
        "source": "events_artifact", "synthetic_ids": true, "truncated": false,
        "unknown_fields": [],
        "window_start_ns": 1700000000000000000,
        "window_end_ns": 1794394034930000000,
        "requests_total": 0, "requests_paired": 0, "requests_ambiguous": 0,
        "requests_unpaired": 0, "tools_proposed": 4, "tools_dispatched": 0,
        "tools_paired": 0, "ttft_requests": 0, "unattributed_effects": 0,
        "open_spans": 0
      }
    }"#;

    const TRAJECTORY_JSON: &str = r#"{
      "schema": "mtagentlens.telemetry/v1",
      "run_id": "live",
      "session_id": "s-4001-1700000000000000000",
      "data": [
        {"row_id": "row-0-effect", "span_id": "sp-0-effect", "kind": "effect",
         "timestamp_ns": 1700000000000000000, "status": "observed",
         "title": "process exec", "detail": "/usr/local/bin/claude",
         "model": null, "input_tokens": null, "output_tokens": null,
         "tool_name": null, "agent": {"id": "claude_code", "name": "Claude Code"},
         "end_timestamp_ns": null, "duration_ms": null, "ttft_ms": null,
         "parent_span_id": "sp-6-request", "pairing": null,
         "tool_call_id": null, "provenance": "process:pid=4001"},
        {"row_id": "row-6-request", "span_id": "sp-6-request", "kind": "request",
         "timestamp_ns": 1700000006000000000, "status": "completed",
         "title": "anthropic claude-opus-5-5", "detail": "Bash, Read",
         "model": "claude-opus-5-5", "input_tokens": 1200, "output_tokens": 340,
         "tool_name": null, "agent": {"id": "claude_code", "name": "Claude Code"},
         "end_timestamp_ns": 1700000006000000000, "duration_ms": null,
         "ttft_ms": null, "parent_span_id": null, "pairing": "unpaired",
         "tool_call_id": null, "provenance": "http_parser:ssl_ptr=987"},
        {"row_id": "row-6-tool", "span_id": "sp-6-tool", "kind": "tool_proposed",
         "timestamp_ns": 1700000006000000000, "status": "proposed",
         "title": "tool proposed: Bash", "detail": null,
         "model": "claude-opus-5-5", "input_tokens": null, "output_tokens": null,
         "tool_name": "Bash", "agent": {"id": "claude_code", "name": "Claude Code"},
         "end_timestamp_ns": null, "duration_ms": null, "ttft_ms": null,
         "parent_span_id": "sp-6-request", "pairing": null,
         "tool_call_id": "call-1", "provenance": "provider:tool_use"}
      ],
      "diagnostics": {"drops": 0, "line_errors": 0, "pairing": "unavailable",
        "source": "events_artifact", "synthetic_ids": true, "truncated": false}
    }"#;

    const STATS_JSON: &str = r#"{
      "schema": "mtagentlens.telemetry/v1",
      "run_id": "live",
      "session_id": "s-4001-1700000000000000000",
      "data": {
        "requests": 4,
        "llm_ms": null,
        "tool_sum_ms": null,
        "tool_union_ms": null,
        "ttft_sum_ms": null,
        "ttft_requests": 0,
        "decode_ms": null,
        "decode_tokens": null,
        "input_tokens": 4800,
        "output_tokens": 1360,
        "cache_read_tokens": null,
        "cache_write_tokens": null,
        "prompt_total_tokens": 4800,
        "cache_hit_rate": null,
        "wall_ms": 9000,
        "derivation": "request_only",
        "model": "claude-opus-5-5",
        "paired_requests": 0,
        "ambiguous_requests": 0,
        "unpaired_requests": 4
      },
      "diagnostics": {"drops": 0, "line_errors": 0, "pairing": "unavailable",
        "source": "events_artifact", "synthetic_ids": true, "truncated": false}
    }"#;

    const SPANS_JSON: &str = r#"{
      "schema": "mtagentlens.spans/v1",
      "run_id": "live",
      "session_id": "s-4001-1700000000000000000",
      "data": {
        "trace_id": "trace-demo-1",
        "spans": [
          {"trace_id": "trace-demo-1", "span_id": "sp-session", "parent_span_id": null,
           "name": "session s-4001", "kind": "INTERNAL", "start_time_ns": 1700000000000000000,
           "end_time_ns": 1700000009000000000, "duration_ms": 9000,
           "status": {"code": "OK", "message": null},
           "attributes": [
             {"key": "mtl.span.kind", "value": {"stringValue": "session"}},
             {"key": "mtl.synthetic_ids", "value": {"stringValue": "true"}}
           ],
           "events": [], "mtl_observation_id": null, "open": false},
          {"trace_id": "trace-demo-1", "span_id": "sp-process", "parent_span_id": "sp-session",
           "name": "process 4001 claude", "kind": "INTERNAL", "start_time_ns": 1700000000000000000,
           "end_time_ns": 1700000009000000000, "duration_ms": 9000,
           "status": {"code": "OK", "message": null},
           "attributes": [
             {"key": "mtl.span.kind", "value": {"stringValue": "process"}},
             {"key": "process.pid", "value": {"intValue": "4001"}},
             {"key": "mtl.link.basis", "value": {"stringValue": "pid_process"}}
           ],
           "events": [], "mtl_observation_id": null, "open": false},
          {"trace_id": "trace-demo-1", "span_id": "sp-request", "parent_span_id": "sp-process",
           "name": "anthropic claude-opus-5-5", "kind": "CLIENT", "start_time_ns": 1700000001000000000,
           "end_time_ns": 1700000002200000000, "duration_ms": 1200,
           "status": {"code": "OK", "message": null},
           "attributes": [
             {"key": "mtl.span.kind", "value": {"stringValue": "request"}},
             {"key": "gen_ai.request.model", "value": {"stringValue": "claude-opus-5-5"}},
             {"key": "mtl.link.basis", "value": {"stringValue": "pid_process"}},
             {"key": "gen_ai.response.finish_reasons", "value": {"arrayValue": {"values": [{"stringValue": "tool_use"}]}}}
           ],
           "events": [{"name": "first_content_token", "time_ns": 1700000001250000000,
                       "attributes": [{"key": "ttft_ms", "value": {"intValue": "250"}}]}],
           "mtl_observation_id": "obs-1", "open": false},
          {"trace_id": "trace-demo-1", "span_id": "sp-tool", "parent_span_id": "sp-request",
           "name": "tool proposed: Bash", "kind": "INTERNAL", "start_time_ns": 1700000002100000000,
           "end_time_ns": null, "duration_ms": null,
           "status": {"code": "UNSET", "message": null},
           "attributes": [
             {"key": "mtl.span.kind", "value": {"stringValue": "tool_proposed"}},
             {"key": "gen_ai.tool.name", "value": {"stringValue": "Bash"}}
           ],
           "events": [], "mtl_observation_id": null, "open": true},
          {"trace_id": "trace-demo-1", "span_id": "sp-orphan", "parent_span_id": "sp-missing",
           "name": "api.anthropic.com", "kind": "CLIENT", "start_time_ns": 1700000003000000000,
           "end_time_ns": null, "duration_ms": null,
           "status": {"code": "UNSET", "message": null},
           "attributes": [
             {"key": "mtl.span.kind", "value": {"stringValue": "network"}},
             {"key": "mtl.effect.kind", "value": {"stringValue": "network"}}
           ],
           "events": [], "mtl_observation_id": null, "open": true}
        ]
      },
      "next_cursor": null,
      "exhausted": true,
      "diagnostics": {"drops": 0, "line_errors": 0, "pairing": "paired",
        "source": "events_artifact", "synthetic_ids": true, "truncated": false,
        "open_spans": 2, "spans_truncated": false}
    }"#;

    fn sample_spans() -> SessionSpans {
        let payload: SpansPayload = serde_json::from_str(SPANS_JSON).expect("parse spans fixture");
        SessionSpans {
            run_id: "live".to_string(),
            session_id: "s-4001-1700000000000000000".to_string(),
            trace_id: payload.data.trace_id.clone(),
            spans: payload.data.spans,
            truncated: false,
            diagnostics: payload.diagnostics,
        }
    }

    fn sample_status() -> StatusPayload {
        serde_json::from_str(STATUS_JSON).expect("parse status fixture")
    }

    fn sample_sessions() -> SessionsPayload {
        let mut sessions: SessionsPayload =
            serde_json::from_str(SESSIONS_JSON).expect("parse sessions fixture");
        sessions.data.push(SessionRow {
            session_id: "s-4002-1700000001000000000".to_string(),
            run_id: "live".to_string(),
            derivation: "agent_root".to_string(),
            profile: "S1".to_string(),
            agent: Some(AgentIdentity {
                id: "codex_cli".to_string(),
                name: "Codex CLI".to_string(),
                basis: "own_exec".to_string(),
            }),
            started_at_ns: Some(1_700_000_001_000_000_000),
            status: "completed".to_string(),
            requests: 2,
            input_tokens: Some(2400),
            output_tokens: Some(600),
            model: Some("gpt-6.1-sol".to_string()),
            wall_ms: Some(4000),
            pairing: "unpaired".to_string(),
            ..SessionRow::default()
        });
        sessions
    }

    fn sample_details() -> SessionDetails {
        SessionDetails {
            run_id: "live".to_string(),
            session_id: "s-4001-1700000000000000000".to_string(),
            trajectory: serde_json::from_str(TRAJECTORY_JSON).expect("parse trajectory fixture"),
            stats: serde_json::from_str(STATS_JSON).expect("parse stats fixture"),
            trajectory_truncated: false,
            inspector_events: None,
        }
    }

    fn sample_app() -> App {
        let mut app = App::new(7395, 2);
        app.animate = false;
        app.bundle.status = Some(sample_status());
        app.bundle.sessions = Some(sample_sessions());
        app.bundle.details = Some(sample_details());
        app.bundle.spans = Some(sample_spans());
        app.last_refresh = Some(Instant::now());
        app
    }

    /// The same fixture after Phase 0 pairing has produced real durations.
    fn paired_app() -> App {
        let mut app = sample_app();
        if let Some(session) = app
            .bundle
            .sessions
            .as_mut()
            .and_then(|payload| payload.data.first_mut())
        {
            session.pairing = "paired".to_string();
            session.llm_ms = Some(1234);
            session.tool_sum_ms = Some(300);
            session.ttft_avg_ms = Some(250);
            session.ttft_requests = 1;
        }
        if let Some(details) = app.bundle.details.as_mut() {
            details.stats.data.derivation = "request_paired".to_string();
            details.stats.data.llm_ms = Some(1234);
            details.stats.data.tool_sum_ms = Some(300);
            details.stats.data.tool_union_ms = Some(280);
            details.stats.data.ttft_sum_ms = Some(250);
            details.stats.data.ttft_requests = 1;
            details.stats.data.paired_requests = 1;
            details.stats.data.unpaired_requests = 3;
            for row in &mut details.trajectory.data {
                if row.kind == "request" {
                    row.duration_ms = Some(1234);
                    row.ttft_ms = Some(250);
                    row.pairing = Some("paired".to_string());
                }
            }
        }
        app
    }

    fn render_state(app: &App, width: u16, height: u16) -> String {
        render_plain(app, width, height).expect("render frame")
    }

    fn render_view(view: View, width: u16, height: u16) -> String {
        let mut app = sample_app();
        app.view = view;
        render_state(&app, width, height)
    }

    #[test]
    fn api_payloads_deserialize_from_server_shapes() {
        let status: StatusPayload = serde_json::from_str(STATUS_JSON).expect("status");
        assert_eq!(status.runtime.health, "ok");
        assert_eq!(status.activity.requests, 4);
        assert_eq!(status.activity.sessions, 1);

        let sessions: SessionsPayload = serde_json::from_str(SESSIONS_JSON).expect("sessions");
        assert_eq!(sessions.run_id, "live");
        let session = &sessions.data[0];
        assert_eq!(session.session_id, "s-4001-1700000000000000000");
        assert_eq!(
            session.agent.as_ref().map(|agent| agent.name.as_str()),
            Some("Claude Code")
        );
        assert_eq!(session.input_tokens, Some(4800));
        assert_eq!(session.output_tokens, Some(1360));
        assert_eq!(session.wall_ms, Some(9000));
        assert_eq!(session.root_pid, Some(4001));
        assert_eq!(session.pairing, "unpaired");
        assert_eq!(session.spans, 6);
        assert_eq!(sessions.diagnostics.pairing, "unavailable");
        assert!(sessions.diagnostics.synthetic_ids);

        let trajectory: TrajectoryPayload =
            serde_json::from_str(TRAJECTORY_JSON).expect("trajectory");
        assert_eq!(trajectory.data.len(), 3);
        assert_eq!(trajectory.data[0].kind, "effect");
        assert_eq!(trajectory.data[0].input_tokens, None);
        assert_eq!(
            trajectory.data[0].parent_span_id.as_deref(),
            Some("sp-6-request")
        );
        assert_eq!(
            trajectory.data[0].provenance.as_deref(),
            Some("process:pid=4001")
        );
        assert_eq!(trajectory.data[1].kind, "request");
        assert_eq!(trajectory.data[1].input_tokens, Some(1200));
        assert_eq!(trajectory.data[2].kind, "tool_proposed");

        let stats: StatsPayload = serde_json::from_str(STATS_JSON).expect("stats");
        assert_eq!(stats.data.requests, 4);
        assert_eq!(stats.data.cache_hit_rate, None);
        assert_eq!(stats.data.wall_ms, Some(9000));
        assert_eq!(stats.data.derivation, "request_only");
        assert_eq!(stats.data.paired_requests, 0);
        assert_eq!(stats.data.unpaired_requests, 4);
    }

    #[test]
    fn legacy_payload_without_new_fields_still_parses() {
        let payload: SessionsPayload = serde_json::from_str(
            r#"{"run_id":"live","data":[{"session_id":"s-old","requests":1}],
                "diagnostics":{"pairing":"unavailable"}}"#,
        )
        .expect("legacy sessions");
        assert_eq!(payload.data[0].session_id, "s-old");
        assert_eq!(payload.data[0].pairing, "");
        assert_eq!(payload.data[0].wall_ms, None);

        let row: TrajectoryRow =
            serde_json::from_str(r#"{"row_id":"r","kind":"request","timestamp_ns":1}"#)
                .expect("legacy trajectory row");
        assert_eq!(row.duration_ms, None);
        assert_eq!(row.parent_span_id, None);
        assert_eq!(row.provenance, None);
    }

    #[test]
    fn sessions_view_shows_rank_agent_model_tokens_status() {
        let frame = render_view(View::Sessions, 120, 40);
        assert!(frame.contains("Sessions"), "{frame}");
        assert!(frame.contains("RANK"), "{frame}");
        assert!(frame.contains("Claude Code"), "{frame}");
        assert!(frame.contains("Codex CLI"), "{frame}");
        assert!(frame.contains("claude-opus-5-5"), "{frame}");
        assert!(frame.contains("4.8k/1.4k"), "{frame}");
        assert!(frame.contains("error"), "{frame}");
        let started = format_timestamp(1_700_000_000_000_000_000);
        assert!(
            frame.contains(&started),
            "missing local start {started}: {frame}"
        );
        assert!(frame.contains("live"), "{frame}");
    }

    #[test]
    fn sessions_preview_pane_shows_breakdown_at_wide_width() {
        let frame = render_view(View::Sessions, 160, 40);
        assert!(frame.contains("Preview"), "{frame}");
        assert!(frame.contains("unpaired"), "{frame}");
        assert!(frame.contains("started"), "{frame}");
        let started = format_timestamp(1_700_000_000_000_000_000);
        assert!(
            frame.contains(&started),
            "missing local start {started}: {frame}"
        );
        assert!(frame.contains("2 proc"), "{frame}");
        assert!(frame.contains("in "), "{frame}");
        assert!(
            frame.contains("▁") || frame.contains("█"),
            "no token sparkline: {frame}"
        );
    }

    #[test]
    fn sessions_ranking_cycles_and_reranks() {
        let mut app = sample_app();
        // Make the second session dominate tokens.
        if let Some(second) = app
            .bundle
            .sessions
            .as_mut()
            .and_then(|payload| payload.data.get_mut(1))
        {
            second.input_tokens = Some(50_000);
            second.output_tokens = Some(10_000);
        }
        let visible = app.visible_sessions();
        assert_eq!(
            app.session_at(visible[0])
                .map(|row| row.session_id.as_str()),
            Some("s-4002-1700000001000000000")
        );
        app.sort = SortKey::Requests;
        let visible = app.visible_sessions();
        assert_eq!(
            app.session_at(visible[0])
                .map(|row| row.session_id.as_str()),
            Some("s-4001-1700000000000000000")
        );
        app.cycle_sort();
        assert_eq!(app.sort, SortKey::Tools);
    }

    #[test]
    fn filter_narrows_sessions_and_clears_with_esc() {
        let mut app = sample_app();
        app.start_filter();
        for character in "codex".chars() {
            app.filter_push(character);
        }
        app.commit_filter();
        assert_eq!(app.session_count(), 1);
        let frame = render_state(&app, 120, 40);
        assert!(frame.contains("Codex CLI"), "{frame}");
        assert!(frame.contains("/codex/"), "{frame}");
        app.go_back();
        assert_eq!(app.session_count(), 2);
        assert!(app.filter.is_empty());
    }

    #[test]
    fn trajectory_view_shows_request_tool_proposed_and_effect_rows() {
        let frame = render_view(View::Trajectory, 120, 40);
        assert!(frame.contains("Trajectory"), "{frame}");
        assert!(frame.contains("request"), "{frame}");
        assert!(frame.contains("tool_proposed"), "{frame}");
        assert!(frame.contains("effect"), "{frame}");
        assert!(frame.contains("process exec"), "{frame}");
        assert!(frame.contains("anthropic claude-opus-5-5"), "{frame}");
        assert!(frame.contains("tool proposed: Bash"), "{frame}");
        assert!(frame.contains("1.2k/340"), "{frame}");
        for layer in ["L0", "L1", "L2", "L3", "L4", "L5", "L6"] {
            assert!(!frame.contains(layer), "TUI must not show {layer}: {frame}");
        }
    }

    #[test]
    fn trajectory_nests_children_under_witnessed_parents() {
        let mut app = sample_app();
        let ledger = app.visible_ledger();
        assert_eq!(ledger.len(), 3);
        assert_eq!(ledger[0].row.row_id, "row-0-effect");
        assert_eq!(ledger[0].depth, 1, "effect indents under its request");
        assert_eq!(ledger[1].row.kind, "request");
        assert_eq!(ledger[1].depth, 0);
        assert_eq!(ledger[2].row.kind, "tool_proposed");
        assert_eq!(ledger[2].depth, 1);
        // A parent outside the loaded window adds no indentation.
        let mut orphan = sample_app();
        if let Some(details) = orphan.bundle.details.as_mut() {
            for row in &mut details.trajectory.data {
                if row.kind == "request" {
                    row.parent_span_id = Some("sp-root-outside-window".to_string());
                }
            }
        }
        let ledger = orphan.visible_ledger();
        let request = ledger
            .iter()
            .find(|entry| entry.row.kind == "request")
            .expect("request row");
        assert_eq!(request.depth, 0, "invisible parent must not indent");
        let tool = ledger
            .iter()
            .find(|entry| entry.row.kind == "tool_proposed")
            .expect("tool row");
        assert_eq!(tool.depth, 1, "visible request parent still indents");

        app.view = View::Trajectory;
        let frame = render_state(&app, 120, 40);
        assert!(frame.contains('◌'), "tool glyph missing: {frame}");
        assert!(frame.contains('⚙'), "process effect glyph missing: {frame}");
    }

    #[test]
    fn trajectory_stays_flat_without_parent_links() {
        let mut app = sample_app();
        if let Some(details) = app.bundle.details.as_mut() {
            for row in &mut details.trajectory.data {
                row.parent_span_id = None;
            }
        }
        let depths: Vec<usize> = app
            .visible_ledger()
            .iter()
            .map(|entry| entry.depth)
            .collect();
        assert_eq!(depths, vec![0, 0, 0]);
    }

    #[test]
    fn trajectory_detail_overlay_opens_with_provenance_pairing_ids() {
        let mut app = sample_app();
        app.view = View::Trajectory;
        app.trajectory_index = 0;
        app.open();
        assert_eq!(app.overlay, Some(Overlay::Row));
        let frame = render_state(&app, 120, 40);
        assert!(frame.contains("Row detail"), "{frame}");
        assert!(frame.contains("row-0-effect"), "{frame}");
        assert!(frame.contains("sp-0-effect"), "{frame}");
        assert!(frame.contains("observed"), "{frame}");
        assert!(frame.contains("provenance"), "{frame}");
        assert!(frame.contains("pairing"), "{frame}");
        assert!(frame.contains("tool call id"), "{frame}");
        assert!(frame.contains("process:pid=4001"), "{frame}");
        app.go_back();
        assert_eq!(app.overlay, None);
    }

    #[test]
    fn enter_opens_session_detail_overlay_with_pairing_and_observation_note() {
        let mut app = sample_app();
        app.open();
        assert_eq!(app.overlay, Some(Overlay::Session));
        let frame = render_state(&app, 120, 40);
        assert!(frame.contains("Session detail"), "{frame}");
        assert!(frame.contains("s-4001-1700000000000000000"), "{frame}");
        assert!(frame.contains("derivation"), "{frame}");
        assert!(frame.contains("agent basis"), "{frame}");
        assert!(frame.contains("observation id"), "{frame}");
        assert!(frame.contains("pairing"), "{frame}");
        app.go_back();
        assert_eq!(app.overlay, None);
        assert_eq!(app.view, View::Sessions);
    }

    #[test]
    fn stats_view_shows_request_only_aggregates_and_requests() {
        let frame = render_view(View::Stats, 120, 40);
        assert!(frame.contains("Stats"), "{frame}");
        assert!(frame.contains("requests"), "{frame}");
        assert!(frame.contains("llm"), "{frame}");
        assert!(frame.contains("tool sum"), "{frame}");
        assert!(frame.contains("tool union"), "{frame}");
        assert!(frame.contains("ttft"), "{frame}");
        assert!(frame.contains("input"), "{frame}");
        assert!(frame.contains("output"), "{frame}");
        assert!(frame.contains("cache read"), "{frame}");
        assert!(frame.contains("cache write"), "{frame}");
        assert!(frame.contains("cache hit"), "{frame}");
        assert!(frame.contains("wall"), "{frame}");
        assert!(frame.contains("model"), "{frame}");
        assert!(frame.contains("9.0s"), "{frame}");
        assert!(frame.contains("—"), "{frame}");
        assert!(frame.contains("Requests"), "{frame}");
    }

    #[test]
    fn stats_view_shows_paired_badge_and_denominators() {
        let mut app = paired_app();
        app.view = View::Stats;
        let frame = render_state(&app, 120, 40);
        assert!(frame.contains("1.2s (1/4)"), "{frame}");
        assert!(frame.contains("250ms"), "{frame}");
        assert!(frame.contains("1/4"), "{frame}");
        assert!(frame.contains("paired"), "{frame}");
    }

    #[test]
    fn stats_per_request_table_derives_tool_counts_from_children() {
        let mut app = sample_app();
        app.view = View::Stats;
        let requests = app.request_rows();
        assert_eq!(requests.len(), 1);
        let tools = app
            .request_tool_count(requests[0])
            .expect("tool count derivable from linked children");
        assert_eq!(tools, 1);
        let frame = render_state(&app, 120, 40);
        assert!(frame.contains("TOOLS"), "{frame}");
    }

    #[test]
    fn splash_renders_wordmark_status_and_exit_hint() {
        let mut app = sample_app();
        app.splash = true;
        let backend = TestBackend::new(100, 30);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| draw_splash(frame, &app)).unwrap();
        let rendered = buffer_text(terminal.backend().buffer());
        assert!(rendered.contains("MtAgentLens"), "{rendered}");
        assert!(rendered.contains("AGENT OBSERVABILITY"), "{rendered}");
        assert!(rendered.contains("press any key to enter"), "{rendered}");
        assert!(rendered.contains("q quit"), "{rendered}");
        assert!(rendered.contains("collector"), "{rendered}");
    }

    #[test]
    fn splash_falls_back_cleanly_on_a_small_terminal() {
        let mut app = sample_app();
        app.splash = true;
        let backend = TestBackend::new(40, 12);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| draw_splash(frame, &app)).unwrap();
        let rendered = buffer_text(terminal.backend().buffer());
        assert!(rendered.contains("MtAgentLens"), "{rendered}");
        assert!(rendered.contains("press any key"), "{rendered}");
    }

    #[test]
    fn all_views_render_at_80x24_without_panicking() {
        for view in View::ALL {
            let frame = render_view(view, 80, 24);
            assert!(!frame.is_empty(), "{view:?} is empty");
            assert!(frame.contains("MtAgentLens"), "{view:?}: {frame}");
            assert!(
                frame.contains("stale") || frame.contains("live"),
                "{view:?}: {frame}"
            );
            assert!(!frame.contains('\u{0}'), "{view:?} contains NUL");
        }
    }

    #[test]
    fn tiny_terminal_degrades_without_panicking() {
        for view in View::ALL {
            let frame = render_view(view, 20, 6);
            assert!(frame.contains("MtAgentLens"), "{view:?}: {frame}");
        }
    }

    #[test]
    fn empty_session_list_renders_empty_states() {
        let mut app = App::new(7395, 2);
        app.animate = false;
        app.bundle.status = Some(sample_status());
        app.bundle.sessions = Some(SessionsPayload::default());
        app.last_refresh = Some(Instant::now());
        let sessions = render_state(&app, 120, 40);
        assert!(sessions.contains("no sessions"), "{sessions}");
        app.view = View::Trajectory;
        let trajectory = render_state(&app, 120, 40);
        assert!(trajectory.contains("select a session"), "{trajectory}");
        app.view = View::Stats;
        let stats = render_state(&app, 120, 40);
        assert!(stats.contains("select a session"), "{stats}");
    }

    #[test]
    fn failed_refresh_keeps_last_good_data_with_age_and_warns() {
        let mut app = sample_app();
        app.last_error = Some("connect to 127.0.0.1:7395: Connection refused".to_string());
        let frame = render_state(&app, 120, 40);
        assert!(frame.contains("collector offline / retry r"), "{frame}");
        assert!(frame.contains("showing last good data"), "{frame}");
        assert!(frame.contains("Claude Code"), "{frame}");
        app.view = View::Trajectory;
        let trajectory = render_state(&app, 120, 40);
        assert!(trajectory.contains("process exec"), "{trajectory}");
    }

    #[test]
    fn no_snapshot_shows_offline_panel() {
        let mut app = App::new(7395, 2);
        app.animate = false;
        app.last_error = Some("connect: Connection refused".to_string());
        let frame = render_state(&app, 100, 30);
        assert!(frame.contains("collector offline / retry r"), "{frame}");
        assert!(frame.contains("127.0.0.1:7395"), "{frame}");
        assert!(frame.contains("auto-retry every 2s"), "{frame}");
        assert!(frame.contains("offline"), "{frame}");
    }

    #[test]
    fn once_output_is_plain_text() {
        let app = sample_app();
        let frame = render_state(&app, 120, 40);
        assert!(!frame.contains('\u{1b}'), "ANSI escape leaked into --once");
        assert!(frame.contains("MtAgentLens"), "{frame}");
        assert!(frame.contains("Sessions"), "{frame}");
        assert!(frame.contains("Claude Code"), "{frame}");
        assert!(frame.lines().count() > 20, "expected a full frame");
    }

    #[test]
    fn once_output_contains_all_four_views_and_is_deterministic() {
        let app = sample_app();
        let first = render_once(&app, 120, 40).expect("once render");
        let second = render_once(&app, 120, 40).expect("once render again");
        assert_eq!(first, second, "--once output must be deterministic");
        assert!(first.contains("[1 / 4] Sessions"), "{first}");
        assert!(first.contains("[2 / 4] Trajectory"), "{first}");
        assert!(first.contains("[3 / 4] Stats"), "{first}");
        assert!(first.contains("[4 / 4] Trace"), "{first}");
        assert!(first.contains("Claude Code"), "{first}");
        assert!(!first.contains('\u{1b}'), "ANSI escape in --once output");
    }

    #[test]
    fn ambiguous_pairing_suppresses_timing_even_if_payload_has_numbers() {
        let mut app = paired_app();
        if let Some(details) = app.bundle.details.as_mut() {
            for row in &mut details.trajectory.data {
                if row.kind == "request" {
                    row.pairing = Some("ambiguous".to_string());
                    row.duration_ms = Some(2100);
                    row.ttft_ms = Some(250);
                }
            }
        }
        let request = app.request_rows()[0];
        assert_eq!(
            row_duration(request),
            None,
            "ambiguous llm must stay unknown"
        );
        assert_eq!(row_ttft(request), None, "ambiguous ttft must stay unknown");

        app.view = View::Trajectory;
        let ledger = render_state(&app, 120, 40);
        assert!(!ledger.contains("2.1s"), "ambiguous LLM rendered: {ledger}");
        assert!(
            !ledger.contains("250ms"),
            "ambiguous TTFT rendered: {ledger}"
        );

        app.view = View::Stats;
        let stats = render_state(&app, 120, 40);
        assert!(!stats.contains("2.1s"), "ambiguous LLM in stats: {stats}");
    }

    #[test]
    fn unpaired_tool_dispatch_duration_is_suppressed() {
        let mut app = paired_app();
        if let Some(details) = app.bundle.details.as_mut() {
            details.trajectory.data.push(TrajectoryRow {
                row_id: "tool-ambiguous".to_string(),
                kind: "tool_dispatched".to_string(),
                timestamp_ns: 1_700_000_010_000_000_000,
                status: "paired".to_string(),
                title: "mcp tool call".to_string(),
                pairing: Some("ambiguous".to_string()),
                duration_ms: Some(999),
                ..TrajectoryRow::default()
            });
        }
        let row = app
            .visible_ledger()
            .into_iter()
            .find(|entry| entry.row.row_id == "tool-ambiguous")
            .expect("tool row present");
        assert_eq!(row_duration(row.row), None);
    }

    #[test]
    fn sessions_wall_falls_back_to_started_ended_and_labels_detail() {
        let mut app = sample_app();
        if let Some(session) = app
            .bundle
            .sessions
            .as_mut()
            .and_then(|payload| payload.data.first_mut())
        {
            session.wall_ms = None;
        }
        let frame = render_state(&app, 160, 40);
        assert!(frame.contains("9.0s"), "derived wall missing: {frame}");

        app.open();
        let detail = render_state(&app, 120, 40);
        assert!(
            detail.contains("wall (start→end)"),
            "fallback wall must be labelled: {detail}"
        );

        let mut measured = sample_app();
        measured.open();
        let detail = render_state(&measured, 120, 40);
        assert!(!detail.contains("wall (start→end)"), "{detail}");
        assert!(detail.contains("wall"), "{detail}");
    }

    #[test]
    fn run_and_session_scopes_are_labelled_separately() {
        let mut app = paired_app();
        app.overlay = Some(Overlay::Help);
        let help = render_state(&app, 160, 40);
        assert!(help.contains("pairing"), "{help}");
        assert!(help.contains("drops"), "{help}");
        assert!(help.contains("health"), "{help}");

        let mut stats = paired_app();
        stats.view = View::Stats;
        let stats_frame = render_state(&stats, 160, 40);
        assert!(stats_frame.contains("Stats"), "{stats_frame}");
        assert!(stats_frame.contains("Requests"), "{stats_frame}");
    }

    #[test]
    fn keymap_maps_views_navigation_refresh_back_and_quit() {
        assert_eq!(
            action_for_key(KeyCode::Char('q'), KeyModifiers::NONE),
            Some(Action::Quit)
        );
        assert_eq!(
            action_for_key(KeyCode::Char('c'), KeyModifiers::CONTROL),
            Some(Action::Quit)
        );
        assert_eq!(
            action_for_key(KeyCode::Esc, KeyModifiers::NONE),
            Some(Action::Back)
        );
        assert_eq!(
            action_for_key(KeyCode::Char('r'), KeyModifiers::NONE),
            Some(Action::Refresh)
        );
        assert_eq!(
            action_for_key(KeyCode::Enter, KeyModifiers::NONE),
            Some(Action::Open)
        );
        assert_eq!(
            action_for_key(KeyCode::Char('1'), KeyModifiers::NONE),
            Some(Action::Show(View::Sessions))
        );
        assert_eq!(
            action_for_key(KeyCode::Char('2'), KeyModifiers::NONE),
            Some(Action::Show(View::Trajectory))
        );
        assert_eq!(
            action_for_key(KeyCode::Char('3'), KeyModifiers::NONE),
            Some(Action::Show(View::Stats))
        );
        assert_eq!(
            action_for_key(KeyCode::Char('4'), KeyModifiers::NONE),
            Some(Action::Show(View::Trace))
        );
        assert_eq!(
            View::ALL,
            [View::Sessions, View::Trajectory, View::Stats, View::Trace]
        );
        assert_eq!(
            action_for_key(KeyCode::Char('j'), KeyModifiers::NONE),
            Some(Action::Down)
        );
        assert_eq!(
            action_for_key(KeyCode::Down, KeyModifiers::NONE),
            Some(Action::Down)
        );
        assert_eq!(
            action_for_key(KeyCode::Char('k'), KeyModifiers::NONE),
            Some(Action::Up)
        );
        assert_eq!(
            action_for_key(KeyCode::PageDown, KeyModifiers::NONE),
            Some(Action::PageDown)
        );
        assert_eq!(
            action_for_key(KeyCode::Home, KeyModifiers::NONE),
            Some(Action::First)
        );
        assert_eq!(
            action_for_key(KeyCode::End, KeyModifiers::NONE),
            Some(Action::Last)
        );
        assert_eq!(
            action_for_key(KeyCode::Tab, KeyModifiers::NONE),
            Some(Action::FocusNext)
        );
        assert_eq!(
            action_for_key(KeyCode::Char('s'), KeyModifiers::NONE),
            Some(Action::Sort)
        );
        assert_eq!(
            action_for_key(KeyCode::Char('/'), KeyModifiers::NONE),
            Some(Action::Filter)
        );
        assert_eq!(
            action_for_key(KeyCode::Char('?'), KeyModifiers::NONE),
            Some(Action::Help)
        );
        assert_eq!(
            action_for_key(KeyCode::Char('a'), KeyModifiers::NONE),
            Some(Action::ToggleScope)
        );
        assert_eq!(
            action_for_key(KeyCode::Char('['), KeyModifiers::NONE),
            Some(Action::PrevRun)
        );
        assert_eq!(
            action_for_key(KeyCode::Char(']'), KeyModifiers::NONE),
            Some(Action::NextRun)
        );
        assert_eq!(action_for_key(KeyCode::Char('x'), KeyModifiers::NONE), None);
        assert_eq!(
            action_for_key(KeyCode::Char('j'), KeyModifiers::CONTROL),
            None
        );
    }

    #[test]
    fn navigation_selection_and_overlay_back_navigation() {
        let mut app = sample_app();
        assert_eq!(app.session_index, 0);

        app.move_selection(1);
        assert_eq!(app.session_index, 1);
        app.move_selection(-10);
        assert_eq!(app.session_index, 0);
        app.select_boundary(true);
        assert_eq!(app.session_index, 1);
        app.select_boundary(false);
        assert_eq!(app.session_index, 0);

        app.open();
        assert_eq!(app.overlay, Some(Overlay::Session));
        app.go_back();
        assert_eq!(app.overlay, None);
        assert_eq!(app.view, View::Sessions);

        app.set_view(View::Trajectory);
        app.move_selection(1_000);
        assert_eq!(app.trajectory_index, 2);
        app.open();
        assert_eq!(app.overlay, Some(Overlay::Row));
        app.go_back();
        assert_eq!(app.overlay, None);
        app.go_back();
        assert_eq!(app.view, View::Sessions);
    }

    #[test]
    fn help_overlay_toggles_and_closes_with_esc() {
        let mut app = sample_app();
        app.toggle_help();
        assert_eq!(app.overlay, Some(Overlay::Help));
        let frame = render_state(&app, 120, 40);
        assert!(frame.contains("Help"), "{frame}");
        assert!(
            frame.contains("switch Sessions / Trajectory / Stats"),
            "{frame}"
        );
        app.go_back();
        assert_eq!(app.overlay, None);
    }

    #[test]
    fn focus_toggles_between_primary_and_secondary_panes() {
        let mut app = sample_app();
        assert_eq!(app.focus, Focus::Primary);
        app.toggle_focus();
        assert_eq!(app.focus, Focus::Secondary);
        app.move_selection(1);
        assert_eq!(app.session_index, 0, "secondary focus scrolls preview");
        assert!(app.detail_scroll > 0);
        app.toggle_focus();
        assert_eq!(app.focus, Focus::Primary);
        app.move_selection(1);
        assert_eq!(app.session_index, 1);
    }

    #[test]
    fn switching_to_a_session_without_details_starts_empty_until_fetched() {
        let mut app = sample_app();
        app.move_selection(1);
        assert_eq!(app.session_index, 1);
        assert!(app.details_for_selected().is_none());
        assert!(app.needs_details());
        assert_eq!(app.selected_trajectory_len(), 0);
    }

    #[test]
    fn status_reports_refreshed_stale_and_error() {
        let mut app = App::new(7395, 2);
        assert_eq!(app.status(), LinkStatus::Stale);
        app.bundle.sessions = Some(sample_sessions());
        app.last_refresh = Some(Instant::now());
        assert_eq!(app.status(), LinkStatus::Refreshed);
        app.last_error = Some("connection refused".to_string());
        assert_eq!(app.status(), LinkStatus::Stale);
        app.bundle.sessions = None;
        assert_eq!(app.status(), LinkStatus::Error);
    }

    #[test]
    fn formatting_helpers_never_fabricate_values() {
        assert_eq!(token_count(None), "—");
        assert_eq!(token_count(Some(4_800)), "4.8k");
        assert_eq!(token_pair(None, None), "—");
        assert_eq!(token_pair(Some(1_200), Some(340)), "1.2k/340");
        assert_eq!(format_cache_hit(None), "—");
        assert_eq!(format_cache_hit(Some(0.625)), "62.5%");
        assert_eq!(format_wall(None), "—");
        assert_eq!(format_wall(Some(0)), "0ms");
        assert_eq!(format_wall(Some(9_000)), "9.0s");
        assert_eq!(format_span_ms(Some(250)), "250ms");
        assert_eq!(format_span_ms(Some(61_000)), "1m01s");
        assert_eq!(format_optional_time(None), "—");
        assert_eq!(format_age(12), "12s");
        assert_eq!(format_age(125), "2m05s");
        assert_eq!(encode_path_segment("s-4001 x"), "s-4001%20x");
        assert_eq!(kind_glyph("request", ""), "▸");
        assert_eq!(kind_glyph("tool_proposed", ""), "◌");
        assert_eq!(kind_glyph("tool_dispatched", ""), "→");
        assert_eq!(kind_glyph("effect", "network connect"), "⇄");
        assert_eq!(kind_glyph("effect", "file open"), "▤");
    }

    #[test]
    fn ellipsize_marks_cuts_without_dangling_separators() {
        assert_eq!(ellipsize("abcdef", 4), "abc…");
        assert_eq!(ellipsize("abc", 4), "abc");
        assert_eq!(ellipsize("abc", 0), "");
        assert_eq!(ellipsize("abc", 1), "…");
    }

    // ── P11: cross-run workspace, warming/auth states, research indicator ──

    fn sample_index_payload() -> SessionsIndexPayload {
        SessionsIndexPayload {
            schema: "mtagentlens.sessions-index/v1".to_string(),
            data: vec![
                SessionIndexRow {
                    run_id: "run-20261115-a".to_string(),
                    session_id: "s-a-1".to_string(),
                    status: "completed".to_string(),
                    requests: 2,
                    input_tokens: Some(200),
                    output_tokens: Some(20),
                    wall_ms: Some(1000),
                    pairing: "paired".to_string(),
                    spans: 4,
                    started_at_ns: Some(1_700_000_000_000_000_000),
                    model: Some("claude-opus-5-5".to_string()),
                    ..SessionIndexRow::default()
                },
                SessionIndexRow {
                    run_id: "run-20261115-b".to_string(),
                    session_id: "s-b-1".to_string(),
                    status: "error".to_string(),
                    requests: 9,
                    input_tokens: Some(900),
                    output_tokens: Some(90),
                    wall_ms: Some(9000),
                    pairing: "unpaired".to_string(),
                    spans: 7,
                    started_at_ns: Some(1_700_000_100_000_000_000),
                    model: Some("gpt-6.1-sol".to_string()),
                    ..SessionIndexRow::default()
                },
            ],
            next_cursor: None,
            exhausted: true,
            diagnostics: Diagnostics::default(),
        }
    }

    fn all_runs_app() -> App {
        let mut app = sample_app();
        app.scope = Scope::All;
        app.runs = vec![
            RunSummaryRow {
                run_id: "live".to_string(),
                ..RunSummaryRow::default()
            },
            RunSummaryRow {
                run_id: "run-20261115-a".to_string(),
                ..RunSummaryRow::default()
            },
            RunSummaryRow {
                run_id: "run-20261115-b".to_string(),
                ..RunSummaryRow::default()
            },
        ];
        let payload = sample_index_payload();
        app.bundle.index_view = Some(index_view(&payload));
        app.bundle.index = Some(payload);
        app
    }

    #[test]
    fn cross_run_index_badges_runs_and_keeps_unknown_detail_as_dash() {
        let app = all_runs_app();
        assert_eq!(app.active_sessions().map(|p| p.data.len()), Some(2));
        let frame = render_state(&app, 160, 40);
        assert!(frame.contains("all runs"), "{frame}");
        assert!(frame.contains("RUN"), "missing run column: {frame}");
        // Table badges are width-bounded; the selected row's preview shows the
        // full run id. Both rows must be attributable to their run.
        assert!(frame.contains("run-20261115-b"), "{frame}");
        assert!(
            frame.matches("run-202611").count() >= 2,
            "both rows must carry a run badge: {frame}"
        );
        // Index rows have no run-scoped detail yet: detail-only cells stay —.
        assert!(frame.contains("—"), "{frame}");
        let row = app.session_at(0).expect("index row");
        assert!(row.from_index);
        assert_eq!(detail_or(row, row.tool_calls), "—");
    }

    #[test]
    fn cross_run_index_sorts_and_filters_like_run_scope() {
        let mut app = all_runs_app();
        app.sort = SortKey::Requests;
        let visible = app.visible_sessions();
        assert_eq!(
            app.session_at(visible[0])
                .map(|row| row.session_id.as_str()),
            Some("s-b-1"),
            "sort=requests must rank the 9-request row first"
        );
        app.start_filter();
        for character in "s-a-1".chars() {
            app.filter_push(character);
        }
        app.commit_filter();
        assert_eq!(app.session_count(), 1);
        let frame = render_state(&app, 160, 40);
        assert!(frame.contains("s-a-1"), "{frame}");
        assert!(!frame.contains("s-b-1"), "{frame}");
    }

    #[test]
    fn lazy_detail_merge_replaces_index_placeholders() {
        let mut app = all_runs_app();
        let mut summary = SessionRow {
            run_id: "run-20261115-a".to_string(),
            session_id: "s-a-1".to_string(),
            status: "completed".to_string(),
            requests: 2,
            processes: 3,
            files: 4,
            network: 5,
            tool_calls: 6,
            errors: 1,
            pairing: "paired".to_string(),
            ..SessionRow::default()
        };
        summary.from_index = false;
        app.merge_detail_summary(summary);
        let row = app
            .active_sessions()
            .and_then(|payload| payload.data.first())
            .expect("merged row");
        assert!(
            !row.from_index,
            "lazy detail must clear the placeholder flag"
        );
        assert_eq!(row.processes, 3);
        assert_eq!(detail_or(row, row.tool_calls), "6");
    }

    #[test]
    fn warming_state_is_explicit_and_never_zero() {
        let mut app = App::new(7395, 2);
        app.animate = false;
        app.warming = true;
        app.last_error =
            Some("collector returned HTTP 503 (warming) for /api/runs/live/sessions".to_string());
        let frame = render_state(&app, 120, 40);
        assert!(frame.contains("projection warming"), "{frame}");
        assert!(
            frame.contains("not zero") || frame.contains("absent"),
            "{frame}"
        );
        assert!(frame.contains("warming"), "{frame}");
        assert!(
            !frame.contains("no sessions in the retained window"),
            "warming must not look like an empty run: {frame}"
        );
    }

    #[test]
    fn auth_required_state_is_explicit_and_never_zero() {
        let mut app = App::new(7395, 2);
        app.animate = false;
        app.auth_required = true;
        app.last_error = Some("collector returned HTTP 401 for /api/status".to_string());
        let frame = render_state(&app, 120, 40);
        assert!(frame.contains("Token required"), "{frame}");
        assert!(frame.contains("MTAGENTLENS_AUTH_TOKEN"), "{frame}");
        assert!(frame.contains("401/403"), "{frame}");
        assert!(
            !frame.contains("collector offline / retry r"),
            "auth failure must not be reported as a dead collector: {frame}"
        );
    }

    #[test]
    fn research_indicator_shows_review_only_not_run_posture() {
        let mut app = sample_app();
        app.research = ResearchPlane::from_value(
            "wam",
            &serde_json::json!({
                "mode": "g0_only",
                "review_only": true,
                "gates": {"G1": "NOT_RUN", "G2": "NOT_RUN", "G3": "NOT_RUN", "G4": "NOT_RUN"},
                "counts": {"candidates": 3}
            }),
        );
        let frame = render_state(&app, 160, 40);
        assert!(frame.contains("research"), "{frame}");
        assert!(frame.contains("g0_only"), "{frame}");
        assert!(frame.contains("review-only"), "{frame}");
        assert!(frame.contains("NOT_RUN"), "{frame}");
        assert!(frame.contains("candidates 3"), "{frame}");
        // Read-only plane: no action affordance may be advertised.
        let help = help_lines(&app)
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join(" ");
        assert!(help.contains("no WAM decision is actionable"), "{help}");
    }

    #[test]
    fn research_indicator_marks_unavailable_endpoints_explicitly() {
        let mut app = sample_app();
        app.research = ResearchPlane::unavailable("endpoint absent");
        let frame = render_state(&app, 160, 40);
        assert!(frame.contains("research unavailable"), "{frame}");
        assert!(frame.contains("endpoint absent"), "{frame}");
    }

    #[test]
    fn research_plane_does_not_show_g0_only_when_the_api_says_unavailable() {
        let plane = ResearchPlane::from_value(
            "wam",
            &serde_json::json!({
                "data": {
                    "assessments": [],
                    "research_preview": "unavailable",
                    "reason": "no_responsibility_db",
                    "live_actionable": false
                },
                "diagnostics": {
                    "gates": {"G1": "NOT_RUN", "G2": "NOT_RUN", "G3": "NOT_RUN", "G4": "NOT_RUN"}
                }
            }),
        );
        assert_eq!(plane.state, ResearchState::Unavailable);
        assert!(plane.label().contains("research unavailable"));
        assert!(plane.label().contains("no_responsibility_db"));
        assert!(!plane.label().contains("g0_only"));
    }

    #[test]
    fn research_plane_reads_the_nested_live_payload() {
        let plane = ResearchPlane::from_value(
            "wam",
            &serde_json::json!({
                "data": {
                    "assessments": [{"claim_key": "a"}, {"claim_key": "b"}],
                    "staged_claims": 2,
                    "unstaged_facts": 1,
                    "research_preview": "g0_only",
                    "live_actionable": false
                },
                "diagnostics": {
                    "gates": {"G1": "NOT_RUN", "G2": "NOT_RUN", "G3": "NOT_RUN", "G4": "NOT_RUN"}
                }
            }),
        );
        assert_eq!(plane.state, ResearchState::Available);
        assert_eq!(plane.mode, "g0_only");
        assert!(plane.review_only);
        assert_eq!(plane.gates_not_run, 4);
        assert!(plane.label().contains("assessments 2"));
    }

    #[test]
    fn research_plane_parses_a_sparse_payload_without_fabricating_counts() {
        let plane = ResearchPlane::from_value("cers", &serde_json::json!({}));
        assert_eq!(plane.state, ResearchState::Available);
        assert_eq!(plane.mode, "g0_only");
        assert!(plane.review_only);
        assert_eq!(plane.gates_not_run, 4);
        assert!(plane.counts.is_empty());
        assert!(plane.label().contains("G1–G4 NOT_RUN"));
    }

    #[test]
    fn collect_pages_follows_next_cursor_until_exhausted() {
        let mut calls = 0;
        let (rows, truncated, _) = collect_pages(
            |cursor| {
                calls += 1;
                Ok(match cursor {
                    None => Page {
                        data: vec![1, 2],
                        next_cursor: Some("page-2".to_string()),
                        exhausted: false,
                        diagnostics: Diagnostics::default(),
                    },
                    Some("page-2") => Page {
                        data: vec![3],
                        next_cursor: Some("page-3".to_string()),
                        exhausted: false,
                        diagnostics: Diagnostics::default(),
                    },
                    Some(_) => Page {
                        data: vec![4],
                        next_cursor: None,
                        exhausted: true,
                        diagnostics: Diagnostics::default(),
                    },
                })
            },
            10,
        )
        .expect("pages");
        assert_eq!(rows, vec![1, 2, 3, 4]);
        assert!(!truncated, "exhausted walk is not truncated");
        assert_eq!(calls, 3);
    }

    #[test]
    fn collect_pages_honors_the_page_bound_and_reports_truncation() {
        let (rows, truncated, _) = collect_pages(
            |cursor| {
                let page = match cursor {
                    None => 0,
                    Some("p1") => 1,
                    _ => 2,
                };
                Ok(Page {
                    data: vec![page],
                    next_cursor: Some(format!("p{}", page + 1)),
                    exhausted: false,
                    diagnostics: Diagnostics::default(),
                })
            },
            2,
        )
        .expect("bounded pages");
        assert_eq!(rows, vec![0, 1]);
        assert!(truncated, "hitting the page bound must be surfaced");
    }

    #[test]
    fn collect_pages_surfaces_invalid_cursor_instead_of_restarting() {
        let error = collect_pages::<u8>(
            |_cursor| {
                Err(FetchError::new(
                    FetchErrorKind::InvalidCursor,
                    "collector returned HTTP 400 (invalid_cursor)",
                ))
            },
            3,
        )
        .expect_err("invalid cursor must fail");
        assert_eq!(error.kind, FetchErrorKind::InvalidCursor);
    }

    #[test]
    fn page_paths_forward_opaque_cursors_and_limits() {
        assert!(
            trajectory_path("live", "s-1", None)
                .ends_with(&format!("/trajectory?limit={TRAJECTORY_PAGE_LIMIT}")),
            "{}",
            trajectory_path("live", "s-1", None)
        );
        let with_cursor = trajectory_path("run x", "s-1", Some("abc+/="));
        assert!(with_cursor.contains("limit=1000"), "{with_cursor}");
        assert!(!with_cursor.contains("abc+/="), "cursor must be encoded");
        assert!(
            with_cursor.contains("cursor=abc%2B%2F%3D"),
            "cursor must round-trip encoded: {with_cursor}"
        );
        let inspector = inspector_path("live", "s-1", Some("c1"));
        assert!(inspector.contains("inspector?limit=200"), "{inspector}");
    }

    #[test]
    fn scope_cycles_runs_and_toggles_cross_run_index() {
        let mut app = all_runs_app();
        app.scope = Scope::Run(0);
        assert_eq!(app.scope_label(), "live");
        app.cycle_run(1);
        assert_eq!(app.scope, Scope::Run(1));
        assert_eq!(app.scope_label(), "run-20261115-a");
        app.toggle_scope();
        assert_eq!(app.scope, Scope::All);
        app.toggle_scope();
        assert_eq!(app.scope, Scope::Run(0));
        assert_eq!(app.scope_label(), "live");
    }

    #[test]
    fn merge_runs_preserves_the_selected_run_and_puts_live_first() {
        let mut app = sample_app();
        app.runs = vec![
            RunSummaryRow {
                run_id: "live".to_string(),
                ..RunSummaryRow::default()
            },
            RunSummaryRow {
                run_id: "run-20261114-old".to_string(),
                ..RunSummaryRow::default()
            },
        ];
        app.scope = Scope::Run(1);
        app.merge_runs(vec![
            RunSummaryRow {
                run_id: "run-20261115-new".to_string(),
                ..RunSummaryRow::default()
            },
            RunSummaryRow {
                run_id: "run-20261114-old".to_string(),
                ..RunSummaryRow::default()
            },
        ]);
        assert_eq!(app.runs[0].run_id, "live");
        assert_eq!(
            app.runs[1].run_id, "run-20261115-new",
            "timestamped run ids sort newest first"
        );
        assert_eq!(
            app.scope_label(),
            "run-20261114-old",
            "selection follows the run id"
        );
    }

    #[test]
    fn fetch_errors_classify_warming_auth_and_invalid_cursor() {
        let warming = http_error(503, br#"{"error":"warming"}"#, "/api/runs/live/sessions");
        assert_eq!(warming.kind, FetchErrorKind::Warming);
        let auth = http_error(401, b"", "/api/status");
        assert_eq!(auth.kind, FetchErrorKind::AuthRequired);
        let cursor = http_error(400, br#"{"error":"invalid_cursor"}"#, "/trajectory");
        assert_eq!(cursor.kind, FetchErrorKind::InvalidCursor);
        let missing = http_error(404, b"", "/api/runs/x/wam");
        assert_eq!(missing.kind, FetchErrorKind::NotFound);
    }

    #[test]
    fn once_output_remains_deterministic_in_cross_run_scope() {
        let app = all_runs_app();
        let first = render_once(&app, 120, 40).expect("once render");
        let second = render_once(&app, 120, 40).expect("once render again");
        assert_eq!(first, second);
        assert!(first.contains("all runs"), "{first}");
    }

    // ── P15: Trace view (`/spans` tree + span detail) ──────────────────────

    fn select_span(app: &mut App, span_id: &str) {
        app.view = View::Trace;
        let position = app
            .visible_span_rows()
            .iter()
            .position(|row| {
                app.spans_for_selected()
                    .and_then(|spans| spans.spans.get(row.index))
                    .is_some_and(|span| span.span_id == span_id)
            })
            .unwrap_or_else(|| panic!("span {span_id} not in tree"));
        app.span_index = position;
    }

    #[test]
    fn span_tree_indents_witnessed_children_and_flags_orphans() {
        let app = sample_app();
        let rows = app.span_tree();
        assert_eq!(rows.len(), 5);
        let depths: Vec<usize> = rows.iter().map(|row| row.depth).collect();
        assert_eq!(
            depths,
            vec![0, 1, 2, 3, 0],
            "witnessed chain indents depth-first"
        );
        assert!(!rows[3].orphan, "request parent is visible");
        assert!(
            rows[4].orphan,
            "missing parent must render as an explicit orphan"
        );
        let frame = render_view(View::Trace, 160, 40);
        assert!(frame.contains("Trace"), "{frame}");
        assert!(frame.contains("⟂"), "orphan marker missing: {frame}");
        assert!(frame.contains("orphan"), "legend must explain ⟂: {frame}");
        for name in [
            "session s-4001",
            "process 4001 claude",
            "tool proposed: Bash",
        ] {
            assert!(frame.contains(name), "tree row {name:?} missing: {frame}");
        }
    }

    #[test]
    fn trace_view_shows_kind_status_duration_and_open_state() {
        let frame = render_view(View::Trace, 160, 40);
        for header in ["TREE", "KIND", "STATUS", "DUR", "START", "SPAN"] {
            assert!(frame.contains(header), "missing {header}: {frame}");
        }
        assert!(frame.contains("request"), "{frame}");
        assert!(frame.contains("tool_proposed"), "{frame}");
        assert!(frame.contains("9.0s"), "root duration missing: {frame}");
        assert!(frame.contains("1.2s"), "request duration missing: {frame}");
        assert!(frame.contains("open"), "open state missing: {frame}");
        assert!(frame.contains("UNSET"), "status code missing: {frame}");
        // An open span's duration is unknown, never 0ms.
        let app = sample_app();
        let open_span = app
            .spans_for_selected()
            .and_then(|spans| spans.spans.iter().find(|span| span.span_id == "sp-tool"))
            .expect("open span");
        assert!(open_span.open);
        assert_eq!(open_span.rendered_duration(), None);
    }

    #[test]
    fn span_detail_overlay_shows_ids_attributes_events_and_open_state() {
        let mut app = sample_app();
        select_span(&mut app, "sp-request");
        app.open();
        assert_eq!(app.overlay, Some(Overlay::Span));
        let frame = render_state(&app, 160, 40);
        for needle in [
            "Span detail",
            "trace-demo-1",
            "sp-request",
            "parent span",
            "attributes",
            "gen_ai.request.model",
            "gen_ai.response.finish_reasons",
            "[tool_use]",
            "events",
            "first_content_token",
            "mtl.link.basis",
            "mtl observation id",
            "obs-1",
            "synthetic ids",
        ] {
            assert!(
                frame.contains(needle),
                "span detail missing {needle:?}: {frame}"
            );
        }

        // Open span detail states end/duration as unknown.
        let mut open = sample_app();
        select_span(&mut open, "sp-tool");
        open.open();
        let open_frame = render_state(&open, 160, 40);
        assert!(open_frame.contains("open (end unknown)"), "{open_frame}");
        assert!(open_frame.contains("— (open/incomplete)"), "{open_frame}");
        open.go_back();
        assert_eq!(open.overlay, None);
    }

    #[test]
    fn trace_truncation_and_open_badges_surface_operator_facts() {
        let mut app = sample_app();
        if let Some(spans) = app.bundle.spans.as_mut() {
            spans.truncated = true;
            spans.diagnostics.spans_truncated = true;
        }
        app.view = View::Trace;
        let frame = render_state(&app, 160, 40);
        assert!(frame.contains("tree clipped (5000/session)"), "{frame}");
        assert!(frame.contains("bounded at"), "{frame}");
        assert!(frame.contains("open 2"), "{frame}");
    }

    #[test]
    fn trace_filter_narrows_the_span_tree() {
        let mut app = sample_app();
        app.view = View::Trace;
        app.start_filter();
        for character in "Bash".chars() {
            app.filter_push(character);
        }
        app.commit_filter();
        assert_eq!(app.visible_span_rows().len(), 1, "filter must narrow spans");
        let frame = render_state(&app, 160, 40);
        assert!(frame.contains("Bash"), "{frame}");
        assert!(!frame.contains("process 4001"), "{frame}");
    }

    #[test]
    fn trace_view_renders_at_80x24_without_panicking() {
        let frame = render_view(View::Trace, 80, 24);
        assert!(!frame.is_empty());
        assert!(frame.contains("MtAgentLens"), "{frame}");
        assert!(frame.contains("Trace"), "{frame}");
        assert!(frame.contains("session s-4001"), "{frame}");
        assert!(!frame.contains('\u{0}'), "NUL in trace frame");
    }

    #[test]
    fn trace_warming_and_auth_states_are_explicit() {
        let mut warming = App::new(7395, 2);
        warming.animate = false;
        warming.view = View::Trace;
        warming.warming = true;
        let frame = render_state(&warming, 120, 40);
        assert!(frame.contains("projection warming"), "{frame}");

        let mut auth = App::new(7395, 2);
        auth.animate = false;
        auth.view = View::Trace;
        auth.auth_required = true;
        let frame = render_state(&auth, 120, 40);
        assert!(frame.contains("Token required"), "{frame}");
    }

    #[test]
    fn trace_empty_and_loading_states_are_explicit() {
        let mut loading = sample_app();
        loading.bundle.spans = None;
        loading.view = View::Trace;
        loading.last_error = None;
        assert!(
            render_state(&loading, 120, 40).contains("loading span tree"),
            "loading state missing"
        );
        let mut no_session = App::new(7395, 2);
        no_session.animate = false;
        no_session.view = View::Trace;
        no_session.bundle.sessions = Some(SessionsPayload::default());
        let frame = render_state(&no_session, 120, 40);
        assert!(frame.contains("select a session"), "{frame}");
    }

    #[test]
    fn span_attribute_values_render_every_otlp_union_member() {
        let span: TraceSpan = serde_json::from_str(
            r#"{"span_id":"sp-1",
                "attributes":[
                  {"key":"string","value":{"stringValue":"abc"}},
                  {"key":"int","value":{"intValue":"42"}},
                  {"key":"double","value":{"doubleValue":1.5}},
                  {"key":"bool","value":{"boolValue":true}},
                  {"key":"array","value":{"arrayValue":{"values":[{"stringValue":"a"},{"stringValue":"b"}]}}},
                  {"key":"empty","value":{}}
                ]}"#,
        )
        .expect("span attributes");
        let values: Vec<String> = span
            .attributes
            .iter()
            .map(|attribute| span_attribute_value(&attribute.value))
            .collect();
        assert_eq!(values, vec!["abc", "42", "1.5", "true", "[a, b]", "—"]);
    }

    #[test]
    fn trace_once_output_is_deterministic_and_contains_the_tree() {
        let app = sample_app();
        let first = render_once(&app, 160, 40).expect("once render");
        let second = render_once(&app, 160, 40).expect("once render again");
        assert_eq!(first, second, "--once with Trace must be deterministic");
        assert!(first.contains("[4 / 4] Trace"), "{first}");
        assert!(first.contains("tool proposed: Bash"), "{first}");
        assert!(
            !first.contains('\u{1b}'),
            "ANSI escape in --once Trace output"
        );
    }

    // ── Redesigned shell: visual contract at 80/120/160 ──────────────

    fn line_display_width(line: &str) -> usize {
        line.chars().count()
    }

    #[test]
    fn redesigned_shell_stays_borderless_and_fits_at_80_120_160() {
        for (width, height) in [(80u16, 24u16), (120, 36), (160, 42)] {
            let app = sample_app();
            let frame = render_state(&app, width, height);
            assert!(
                frame
                    .lines()
                    .all(|line| line_display_width(line) <= width as usize),
                "{}x{}: line overflow\n{frame}",
                width,
                height
            );
            for rounded in ['╭', '╮', '╰', '╯'] {
                assert!(
                    !frame.contains(rounded),
                    "{}x{}: rounded box border leaked: {rounded}\n{frame}",
                    width,
                    height
                );
            }
            assert!(frame.contains("MtAgentLens"), "{width}x{height}: {frame}");
            assert!(
                frame.contains('›'),
                "{width}x{height}: prompt marker: {frame}"
            );
            assert!(frame.contains("Sessions"), "{width}x{height}: {frame}");
            assert!(frame.lines().count() <= height as usize);
        }
    }

    #[test]
    fn wide_shell_uses_a_vertical_rule_and_narrow_shell_does_not() {
        let wide = render_view(View::Sessions, 160, 40);
        assert!(wide.contains("Preview"), "{wide}");
        assert!(
            wide.contains('│'),
            "wide shell should use a thin vertical rule"
        );
        let narrow = render_view(View::Sessions, 80, 24);
        assert!(
            !narrow.contains("Preview"),
            "narrow shell drops the preview pane"
        );
        assert!(narrow.contains("Sessions"), "{narrow}");
    }

    #[test]
    fn splash_wordmark_renders_at_80_120_160_and_no_splash_is_draw_only() {
        for (width, height) in [(80u16, 24u16), (120, 36), (160, 42)] {
            let mut app = App::new(7395, 2);
            app.animate = false;
            app.splash = true;
            let backend = TestBackend::new(width, height);
            let mut terminal = Terminal::new(backend).unwrap();
            terminal
                .draw(|frame| draw_splash(frame, &app))
                .expect("draw splash");
            let rendered = buffer_text(terminal.backend().buffer());
            assert!(
                rendered.contains("MtAgentLens"),
                "{width}x{height}: {rendered}"
            );
            assert!(
                rendered.lines().count() <= height as usize,
                "splash overflow at {width}x{height}"
            );
        }
        // --no-splash goes straight to the dashboard: no splash-only wordmark.
        let mut app = sample_app();
        app.splash = false;
        let frame = render_state(&app, 120, 36);
        assert!(!frame.contains("AGENT OBSERVABILITY"), "{frame}");
    }

    /// Capture hook for docs/screenshots: only runs when an output directory
    /// is explicitly provided, so the normal suite never writes files.
    #[test]
    fn tui_redesign_capture_frames_when_requested() {
        let Ok(directory) = std::env::var("MTL_TUI_CAPTURE_DIR") else {
            return;
        };
        std::fs::create_dir_all(&directory).expect("create capture dir");
        for (width, height) in [(80u16, 24u16), (120, 36), (160, 42)] {
            let mut splash = App::new(7395, 2);
            splash.animate = false;
            splash.splash = true;
            std::fs::write(
                format!("{directory}/splash-{width}.ansi"),
                ansi_frame(&splash, width, height),
            )
            .expect("write splash capture");

            let dashboard = sample_app();
            std::fs::write(
                format!("{directory}/dashboard-{width}.ansi"),
                ansi_frame(&dashboard, width, height),
            )
            .expect("write dashboard capture");

            let mut trace = sample_app();
            trace.view = View::Trace;
            std::fs::write(
                format!("{directory}/trace-{width}.ansi"),
                ansi_frame(&trace, width, height),
            )
            .expect("write trace capture");

            let mut stats = sample_app();
            stats.view = View::Stats;
            std::fs::write(
                format!("{directory}/stats-{width}.ansi"),
                ansi_frame(&stats, width, height),
            )
            .expect("write stats capture");
        }
    }

    fn ansi_color(color: Color, foreground: bool) -> String {
        let base = if foreground { 30 } else { 40 };
        match color {
            Color::Reset => {
                if foreground {
                    "39".to_string()
                } else {
                    "49".to_string()
                }
            }
            Color::Black => format!("{base}"),
            Color::Red => format!("{}", base + 1),
            Color::Green => format!("{}", base + 2),
            Color::Yellow => format!("{}", base + 3),
            Color::Blue => format!("{}", base + 4),
            Color::Magenta => format!("{}", base + 5),
            Color::Cyan => format!("{}", base + 6),
            Color::Gray => format!("{base}"),
            Color::DarkGray => format!("{}", base),
            Color::LightRed => format!("{}", base + 1),
            Color::LightGreen => format!("{}", base + 2),
            Color::LightYellow => format!("{}", base + 3),
            Color::LightBlue => format!("{}", base + 4),
            Color::LightMagenta => format!("{}", base + 5),
            Color::LightCyan => format!("{}", base + 6),
            Color::White => format!("{}", base + 7),
            Color::Rgb(r, g, b) => format!("{};2;{r};{g};{b}", if foreground { 38 } else { 48 }),
            Color::Indexed(index) => {
                format!("{};5;{index}", if foreground { 38 } else { 48 })
            }
        }
    }

    /// Serialize a TestBackend frame to 24-bit ANSI for screenshot rendering.
    fn ansi_frame(app: &App, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("test backend");
        terminal
            .draw(|frame| {
                if app.splash {
                    draw_splash(frame, app);
                } else {
                    draw(frame, app);
                }
            })
            .expect("draw capture frame");
        let buffer = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..buffer.area.height {
            for x in 0..buffer.area.width {
                let cell = buffer.cell((x, y)).expect("cell");
                let mut codes = vec![ansi_color(cell.fg, true), ansi_color(cell.bg, false)];
                if cell.modifier.contains(Modifier::BOLD) {
                    codes.push("1".to_string());
                }
                out.push_str(&format!("\x1b[0;{}m", codes.join(";")));
                out.push_str(cell.symbol());
            }
            out.push_str("\x1b[0m\n");
        }
        out
    }

    #[test]
    fn chrome_clock_and_hints_are_whole_tokens_at_80_100_120_160() {
        let app = sample_app();
        let clock = clock_text(&app);
        for (width, height) in [(80u16, 24u16), (100, 30), (120, 36), (160, 42)] {
            let frame = render_state(&app, width, height);
            let lines = frame.lines().collect::<Vec<_>>();
            assert!(
                lines[0].ends_with(&clock),
                "{width}x{height}: header must end with the full UTC clock: {}\n{frame}",
                lines[0]
            );
            assert!(
                !lines[0].contains('…'),
                "{width}x{height}: clock/breadcrumb clipped: {frame}"
            );
            for line in lines
                .iter()
                .take(2)
                .chain(lines.iter().skip(lines.len().saturating_sub(2)))
            {
                if let Some(position) = line.find('…') {
                    let before = line[..position].chars().last();
                    assert!(
                        matches!(before, Some(' ') | None),
                        "{width}x{height}: ellipsis must follow a whole token: {line}"
                    );
                    assert_eq!(
                        line[position..].trim(),
                        "…",
                        "{width}x{height}: text after the truncation ellipsis: {line}"
                    );
                }
                assert!(
                    !line.trim_end().ends_with('·'),
                    "{width}x{height}: dangling separator: {line}"
                );
            }
            assert!(
                lines
                    .iter()
                    .rev()
                    .take(2)
                    .any(|line| line.trim_start().starts_with("› ")),
                "{width}x{height}: prompt marker missing: {frame}"
            );
            // No half segments: `hea…`/`mod…` were the pre-fix symptoms; a
            // whole `tab` token followed by a separator is fine.
            assert!(!frame.contains("hea…"), "{width}x{height}: {frame}");
            assert!(!frame.contains("mod…"), "{width}x{height}: {frame}");
        }
    }

    // ── TUI v2: monochrome and motion ────────────────────────────────

    fn is_monochrome(color: Color) -> bool {
        match color {
            Color::Reset | Color::Black | Color::White | Color::Gray | Color::DarkGray => true,
            Color::Rgb(red, green, blue) => red == green && green == blue,
            _ => false,
        }
    }

    fn assert_monochrome(buffer: &ratatui::buffer::Buffer, label: &str) {
        for y in 0..buffer.area.height {
            for x in 0..buffer.area.width {
                let Some(cell) = buffer.cell((x, y)) else {
                    continue;
                };
                assert!(
                    is_monochrome(cell.fg) && is_monochrome(cell.bg),
                    "{label}: colored cell at ({x},{y}) fg={:?} bg={:?}",
                    cell.fg,
                    cell.bg
                );
            }
        }
    }

    /// Brand ink is permitted on the launch screen (wordmark sweep) and on
    /// the live dot in the header — the accent discipline keeps the rest of
    /// the dashboard monochrome. This is the "grey first, brand accent"
    /// contract that replaced the strict all-grey shell (2026-11-22).
    fn is_brand_accent(color: Color) -> bool {
        color == super::BRAND || color == super::BRAND_BRIGHT
    }

    fn assert_dashboard_is_monochrome_or_brand(buffer: &ratatui::buffer::Buffer, label: &str) {
        for y in 0..buffer.area.height {
            for x in 0..buffer.area.width {
                let Some(cell) = buffer.cell((x, y)) else {
                    continue;
                };
                let fg_ok = is_monochrome(cell.fg) || is_brand_accent(cell.fg);
                let bg_ok = is_monochrome(cell.bg) || is_brand_accent(cell.bg);
                assert!(
                    fg_ok && bg_ok,
                    "{label}: off-brand colored cell at ({x},{y}) fg={:?} bg={:?}",
                    cell.fg,
                    cell.bg
                );
            }
        }
    }

    #[test]
    fn shell_is_monochrome_with_brand_accents_across_views_and_splash() {
        for (width, height) in [(80u16, 24u16), (120, 36), (160, 42)] {
            for view in View::ALL {
                let mut app = sample_app();
                app.view = view;
                let backend = TestBackend::new(width, height);
                let mut terminal = Terminal::new(backend).unwrap();
                terminal.draw(|frame| draw(frame, &app)).unwrap();
                // Dashboard is grey-first but the header live dot carries the
                // brand accent — the combined assertion is the contract.
                assert_dashboard_is_monochrome_or_brand(
                    terminal.backend().buffer(),
                    &format!("{view:?} {width}x{height}"),
                );
            }
            let mut splash = App::new(7395, 2);
            splash.animate = false;
            splash.splash = true;
            let backend = TestBackend::new(width, height);
            let mut terminal = Terminal::new(backend).unwrap();
            terminal.draw(|frame| draw_splash(frame, &splash)).unwrap();
            // The launch screen may carry the brand sweep; the dashboard
            // views must stay strictly monochrome.
            assert_dashboard_is_monochrome_or_brand(
                terminal.backend().buffer(),
                &format!("splash {width}x{height}"),
            );
        }
    }

    #[test]
    fn splash_brand_sweep_travels_smoothly_across_the_wordmark() {
        let render = |tick: u16| {
            let mut app = App::new(7395, 2);
            app.animate = true;
            app.splash = true;
            app.splash_tick = tick;
            let backend = TestBackend::new(120, 36);
            let mut terminal = Terminal::new(backend).unwrap();
            terminal.draw(|frame| draw_splash(frame, &app)).unwrap();
            let buffer = terminal.backend().buffer().clone();
            let symbols = (0..buffer.area.height)
                .flat_map(|y| (0..buffer.area.width).map(move |x| (x, y)))
                .filter_map(|(x, y)| buffer.cell((x, y)).map(|cell| cell.symbol().to_string()))
                .collect::<Vec<_>>();
            let styles = (0..buffer.area.height)
                .flat_map(|y| (0..buffer.area.width).map(move |x| (x, y)))
                .filter_map(|(x, y)| buffer.cell((x, y)).map(|cell| (cell.fg, cell.bg)))
                .collect::<Vec<_>>();
            (buffer_text(&buffer), symbols, styles)
        };
        let (text_a, symbols_a, styles_a) = render(0);
        let (text_b, symbols_b, styles_b) = render(11);
        assert_eq!(symbols_a, symbols_b, "sweep must not move glyphs");
        assert_ne!(styles_a, styles_b, "sweep must change ink along the band");
        assert_eq!(text_a, text_b, "sweep must not change glyph text");
        // Brand accent appears on the wordmark (not every cell — the sweep
        // band is a few columns wide), and at least one cell carries it.
        assert!(
            styles_a
                .iter()
                .any(|(fg, _)| *fg == super::BRAND || *fg == super::BRAND_BRIGHT),
            "brand sweep missing from splash: {styles_a:?}"
        );
        assert!(
            text_a.contains('█') || text_a.contains('▀') || text_a.contains('▄'),
            "tui-big-text wordmark missing: {text_a}"
        );
        assert!(text_a.contains("MtAgentLens"), "{text_a}");
    }
}

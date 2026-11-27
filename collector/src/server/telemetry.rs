// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Phase 1 run-scoped telemetry API. Read-only projections over the existing
//! events artifact; no second write path and no inferred turn/step.
//!
//! Read path rules (ADR-0023 §1–§2):
//! - a cold projection returns `503 warming` with `Retry-After` instead of
//!   blocking the request for seconds;
//! - `trajectory` / `inspector` / `spans` paginate with **opaque keyset
//!   cursors**, so head eviction cannot skip or duplicate rows;
//! - every response is capped by [`MAX_RESPONSE_BYTES`]; a page that cannot fit
//!   is split, and an indivisible payload returns `413`, never a silent cut.

use super::web::json_response;
use crate::framework::agents::ProfileSet;
use crate::telemetry::metrics::MAX_RESPONSE_BYTES;
use crate::telemetry::runtime::RuntimeStatus;
use crate::telemetry::{
    Diagnostics, InspectorResponse, ProjectedRun, ProjectionStatus, SESSIONS_INDEX_SCHEMA,
    SESSIONS_SCHEMA, SPANS_SCHEMA, STATUS_SCHEMA, SessionIndexResponse, SessionIndexRow,
    SessionsResponse, SpansData, SpansResponse, StatsResponse, StatusAgent, TELEMETRY_SCHEMA,
    TrajectoryResponse, empty_projection, projection_status, trace_id_for,
};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use http_body_util::Full;
use hyper::body::Bytes;
use hyper::{Response, StatusCode};
use serde::Serialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const DEFAULT_LIMIT: usize = 200;
const MAX_LIMIT: usize = 1000;
/// Spans are pre-order bounded at 5 000 per session in the projector; the HTTP
/// page never exceeds that.
const MAX_SPANS_PAGE: usize = 5_000;
const MAX_SESSIONS_INDEX_ROWS: usize = 500;
/// Space reserved for the response envelope (schema/run/session/diagnostics)
/// when budgeting row bytes.
const PAGE_ENVELOPE_BYTES: usize = 4 * 1024;

// ── response helpers ────────────────────────────────────────────────────────

/// Serialize and enforce the hard response cap. Used by endpoints whose shape
/// is not paginated (sessions list/detail/stats/status).
fn capped_telemetry_response<T: Serialize>(value: T, endpoint: &str) -> Response<Full<Bytes>> {
    let bytes = match serde_json::to_vec(&value) {
        Ok(bytes) => bytes,
        Err(_) => return error_json(StatusCode::INTERNAL_SERVER_ERROR, "serialization_failed"),
    };
    if bytes.len() > MAX_RESPONSE_BYTES {
        crate::telemetry::metrics::record_cap_rejection();
        return error_json_with_details(
            StatusCode::PAYLOAD_TOO_LARGE,
            "response_too_large",
            json!({
                "endpoint": endpoint,
                "max_bytes": MAX_RESPONSE_BYTES,
                "hint": "use the paginated trajectory/inspector/spans endpoints with limit and cursor",
            }),
            Some("response over the hard 8 MiB cap; paginate instead of streaming one object"),
        );
    }
    crate::telemetry::metrics::record_response_bytes(bytes.len());
    json_response_bytes(bytes)
}

fn json_response_bytes(bytes: Vec<u8>) -> Response<Full<Bytes>> {
    Response::builder()
        .status(StatusCode::OK)
        .header("Content-Type", "application/json")
        .body(Full::new(Bytes::from(bytes)))
        .unwrap()
}

fn error_json(status: StatusCode, error: &str) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header("Content-Type", "application/json")
        .body(Full::new(Bytes::from(json!({"error": error}).to_string())))
        .unwrap()
}

fn error_json_with_details(
    status: StatusCode,
    error: &str,
    details: Value,
    message: Option<&str>,
) -> Response<Full<Bytes>> {
    let body = json!({
        "error": error,
        "message": message,
        "details": details,
    });
    Response::builder()
        .status(status)
        .header("Content-Type", "application/json")
        .body(Full::new(Bytes::from(body.to_string())))
        .unwrap()
}

fn invalid_cursor(endpoint: &str) -> Response<Full<Bytes>> {
    error_json_with_details(
        StatusCode::BAD_REQUEST,
        "invalid_cursor",
        json!({"endpoint": endpoint}),
        Some("cursor must be the opaque next_cursor value returned by the previous page"),
    )
}

fn warming_diagnostics(status: &RuntimeStatus) -> Diagnostics {
    Diagnostics {
        warming: true,
        source: "events_artifact".to_string(),
        window_truncated: status.window_truncated,
        ..Diagnostics::default()
    }
}

/// Explicit warming response: values are absent (null/empty), not zero.
fn warming_response(
    schema: &str,
    run_id: &str,
    session_id: Option<&str>,
    status: &RuntimeStatus,
) -> Response<Full<Bytes>> {
    let mut body = json!({
        "schema": schema,
        "run_id": run_id,
        "error": "warming",
        "warming": true,
        "retry_after_ms": 250,
        "diagnostics": warming_diagnostics(status),
    });
    if let Some(session_id) = session_id {
        body["session_id"] = json!(session_id);
    }
    Response::builder()
        .status(StatusCode::SERVICE_UNAVAILABLE)
        .header("Content-Type", "application/json")
        .header("Retry-After", "1")
        .header("Cache-Control", "no-cache, no-store")
        .body(Full::new(Bytes::from(body.to_string())))
        .unwrap()
}

enum Loaded {
    Ready(Arc<ProjectedRun>),
    Warming(Response<Full<Bytes>>),
}

fn load_projection(
    run_id: &str,
    events_path: Option<&Path>,
    schema: &str,
    session_id: Option<&str>,
) -> Loaded {
    let Some(path) = events_path else {
        // OTLP-imported runs have no JSONL artifact; their projection lives in
        // the runtime import slot. Otherwise absence stays an explicit empty.
        return Loaded::Ready(
            crate::telemetry::runtime::imported_projection(run_id)
                .unwrap_or_else(|| Arc::new(empty_projection(run_id))),
        );
    };
    match projection_status(run_id, path) {
        ProjectionStatus::Ready(projected) => Loaded::Ready(projected),
        ProjectionStatus::Warming(status) => {
            Loaded::Warming(warming_response(schema, run_id, session_id, &status))
        }
    }
}

// ── opaque keyset cursors ───────────────────────────────────────────────────

/// Cursors are opaque base64url strings: `v1 <kind> <primary> <secondary>`.
/// `primary` is the sort key (timestamp/seq) and `secondary` the tie-breaker
/// (row id / span id). Keeping them opaque lets the encoding change later.
mod cursor {
    use super::URL_SAFE_NO_PAD;
    use base64::Engine as _;

    const SEP: char = '\u{1f}';

    pub(super) fn encode(kind: &str, primary: u64, secondary: Option<&str>) -> String {
        let payload = format!(
            "v1{SEP}{kind}{SEP}{primary}{SEP}{}",
            secondary.unwrap_or("")
        );
        URL_SAFE_NO_PAD.encode(payload)
    }

    pub(super) fn decode(kind: &str, cursor: &str) -> Option<(u64, Option<String>)> {
        let bytes = URL_SAFE_NO_PAD.decode(cursor.trim()).ok()?;
        let text = String::from_utf8(bytes).ok()?;
        let parts: Vec<&str> = text.split(SEP).collect();
        if parts.len() != 4 || parts[0] != "v1" || parts[1] != kind {
            return None;
        }
        let primary = parts[2].parse().ok()?;
        let secondary = Some(parts[3].to_string()).filter(|value| !value.is_empty());
        Some((primary, secondary))
    }
}

// ── page fitting ────────────────────────────────────────────────────────────

enum Page<T> {
    Rows {
        rows: Vec<T>,
        next_cursor: Option<String>,
        exhausted: bool,
    },
    TooLarge,
}

/// Fit as many serialized rows as the byte budget allows.
///
/// `rows` is the already-filtered remainder. When even one row would exceed the
/// budget the page is `TooLarge` and the caller answers `413`; truncating a row
/// or a list silently is never allowed.
fn paginate<T: Serialize + Clone>(
    rows: &[T],
    limit: usize,
    max_bytes: usize,
    cursor_of: impl Fn(&T) -> String,
) -> Page<T> {
    let mut page: Vec<T> = Vec::new();
    let mut used = 0usize;
    for row in rows.iter().take(limit) {
        let size = serde_json::to_vec(row)
            .map(|bytes| bytes.len() + 1)
            .unwrap_or(0);
        if used + size > max_bytes {
            if page.is_empty() {
                return Page::TooLarge;
            }
            break;
        }
        used += size;
        page.push(row.clone());
    }
    let exhausted = page.len() >= rows.len();
    let next_cursor = if exhausted {
        None
    } else {
        page.last().map(cursor_of)
    };
    Page::Rows {
        rows: page,
        next_cursor,
        exhausted,
    }
}

// ── /api/status ─────────────────────────────────────────────────────────────

pub(super) fn serve_status(log_file: Option<&str>) -> Response<Full<Bytes>> {
    let profiles = ProfileSet::embedded();
    let agents: Vec<StatusAgent> = profiles
        .profiles()
        .iter()
        .map(|profile| StatusAgent {
            id: profile.id.clone(),
            display_name: profile.display_name.clone(),
            runtime: profile.runtime.clone(),
            tls: serde_json::to_value(profile.capture.tls)
                .ok()
                .and_then(|value| value.as_str().map(str::to_string))
                .unwrap_or_else(|| "unknown".to_string()),
            evidence: serde_json::to_value(profile.evidence)
                .ok()
                .and_then(|value| value.as_str().map(str::to_string))
                .unwrap_or_else(|| "unknown".to_string()),
            protocols: profile
                .protocols
                .iter()
                .map(|protocol| format!("{protocol:?}").to_ascii_lowercase())
                .collect(),
            tool_count: profile.tools.len() as u64,
            limits_count: profile.limits.len() as u64,
        })
        .collect();

    let (activity, artifacts, runtime_state) = match log_file
        .filter(|path| Path::new(path).is_file())
    {
        Some(path) => match projection_status("live", Path::new(path)) {
            ProjectionStatus::Ready(projected) => (
                activity_json(&projected),
                json!({"events": true, "source": "live"}),
                json!({"state": "ready", "warming": false}),
            ),
            ProjectionStatus::Warming(status) => (
                json!({
                    "processes": null, "files": null, "network": null,
                    "requests": null, "sessions": null, "truncated": false,
                }),
                json!({"events": true, "source": "live"}),
                json!({
                    "state": "warming",
                    "warming": true,
                    "lag_bytes": status.lag_bytes,
                    "events": status.events,
                }),
            ),
        },
        _ => (
            json!({"processes":0,"files":0,"network":0,"requests":0,"sessions":0,"truncated":false}),
            json!({"events": false, "source": "none"}),
            json!({"state": "unavailable", "warming": false}),
        ),
    };

    json_response(json!({
        "schema": STATUS_SCHEMA,
        "capture": {
            "tls": [
                {"id":"openssl_symbol","status":"available"},
                {"id":"boring_ssl_pattern","status":"verified"},
                {"id":"rustls_funnel","status":"planned"}
            ],
            "stdio": {"status":"candidate"},
            "protocols": ["anthropic","openai_chat","openai_responses","gemini","mcp"]
        },
        "agents": agents,
        "activity": activity,
        "projection": runtime_state,
        "runtime": {"health": if log_file.is_some() {"ok"} else {"unknown"}},
        "artifacts": artifacts
    }))
}

fn activity_json(projected: &ProjectedRun) -> Value {
    let processes = projected.sessions.iter().map(|s| s.processes).sum::<u64>();
    let files = projected.sessions.iter().map(|s| s.files).sum::<u64>();
    let network = projected.sessions.iter().map(|s| s.network).sum::<u64>();
    let llm = projected.sessions.iter().map(|s| s.requests).sum::<u64>();
    json!({
        "processes": processes,
        "files": files,
        "network": network,
        "requests": llm,
        "sessions": projected.sessions.len(),
        "truncated": projected.diagnostics.truncated,
        "window_truncated": projected.diagnostics.window_truncated,
    })
}

// ── sessions ────────────────────────────────────────────────────────────────

pub(super) fn serve_sessions(run_id: &str, events_path: Option<&Path>) -> Response<Full<Bytes>> {
    let projected = match load_projection(run_id, events_path, SESSIONS_SCHEMA, None) {
        Loaded::Ready(projected) => projected,
        Loaded::Warming(response) => return response,
    };
    capped_telemetry_response(
        SessionsResponse {
            schema: SESSIONS_SCHEMA.to_string(),
            run_id: run_id.to_string(),
            data: projected.sessions.clone(),
            diagnostics: projected.diagnostics.clone(),
        },
        "sessions",
    )
}

pub(super) fn serve_session_detail(
    run_id: &str,
    session_id: &str,
    events_path: Option<&Path>,
) -> Response<Full<Bytes>> {
    let projected = match load_projection(run_id, events_path, TELEMETRY_SCHEMA, Some(session_id)) {
        Loaded::Ready(projected) => projected,
        Loaded::Warming(response) => return response,
    };
    let session = projected
        .sessions
        .iter()
        .find(|session| session.session_id == session_id)
        .cloned();
    capped_telemetry_response(
        json!({
            "schema": TELEMETRY_SCHEMA,
            "run_id": run_id,
            "session_id": session_id,
            "data": session,
            "diagnostics": projected.diagnostics,
        }),
        "session_detail",
    )
}

/// Project the span tree into explicit state intervals. This is a derived view:
/// every interval points back to its span, and an open span keeps `end_ns=null`
/// instead of inventing a completion time.
pub(super) fn serve_session_states(
    run_id: &str,
    session_id: &str,
    events_path: Option<&Path>,
) -> Response<Full<Bytes>> {
    let projected = match load_projection(run_id, events_path, TELEMETRY_SCHEMA, Some(session_id)) {
        Loaded::Ready(projected) => projected,
        Loaded::Warming(response) => return response,
    };
    let mut states: Vec<Value> = projected
        .spans
        .get(session_id)
        .map(|spans| {
            spans
                .spans
                .iter()
                .map(|span| {
                    json!({
                        "state": state_for_span(span),
                        "span_id": span.span_id,
                        "parent_span_id": span.parent_span_id,
                        "name": span.name,
                        "start_ns": span.start_time_ns,
                        "end_ns": span.end_time_ns,
                        "open": span.open,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    states.sort_by_key(|state| state["start_ns"].as_u64().unwrap_or(0));
    let mut totals: std::collections::BTreeMap<&str, (u64, u64, u64)> =
        std::collections::BTreeMap::new();
    let mut intervals: Vec<(String, u64, u64)> = Vec::new();
    for state in &states {
        let Some(name) = state["state"].as_str() else {
            continue;
        };
        let entry = totals.entry(name).or_default();
        entry.0 += 1;
        if state["open"].as_bool() == Some(true) {
            entry.2 += 1;
        } else if let (Some(start), Some(end)) =
            (state["start_ns"].as_u64(), state["end_ns"].as_u64())
        {
            intervals.push((name.to_string(), start, end));
        }
    }
    // Nested spans overlap. Summing each span's duration double-counts the
    // whole session (the agent root contains every child), so attribute each
    // time slice to the deepest active interval instead.
    for (state, duration) in exclusive_state_durations(&intervals) {
        if let Some(entry) = totals.get_mut(state.as_str()) {
            entry.1 = duration;
        }
    }
    let summary: Vec<Value> = totals
        .into_iter()
        .map(|(state, (intervals, duration_ns, open))| {
            json!({
                "state": state,
                "intervals": intervals,
                "duration_ns": duration_ns,
                "open": open,
            })
        })
        .collect();
    let dominant = summary
        .iter()
        .max_by_key(|row| row["duration_ns"].as_u64().unwrap_or(0));
    let dominant_state = dominant
        .and_then(|row| row["state"].as_str())
        .unwrap_or("unknown");
    let dominant_duration_ns = dominant
        .and_then(|row| row["duration_ns"].as_u64())
        .unwrap_or(0);
    capped_telemetry_response(
        json!({
            "schema": crate::telemetry::model::STATES_SCHEMA,
            "run_id": run_id,
            "session_id": session_id,
            "data": states,
            "summary": summary,
            "dominant_state": dominant_state,
            "dominant_duration_ns": dominant_duration_ns,
            "diagnostics": projected.diagnostics,
        }),
        "session_states",
    )
}

/// Exclusive duration per state: sweep all closed intervals and charge each
/// slice to the deepest (latest-starting) active interval. The returned sum is
/// bounded by the union window, unlike a naive sum of nested span durations.
fn exclusive_state_durations(
    intervals: &[(String, u64, u64)],
) -> std::collections::BTreeMap<String, u64> {
    use std::collections::{BTreeMap, BTreeSet};
    let mut events: Vec<(u64, bool, usize)> = Vec::with_capacity(intervals.len() * 2);
    for (index, (_, start, end)) in intervals.iter().enumerate() {
        if end > start {
            events.push((*start, false, index));
            events.push((*end, true, index));
        }
    }
    // End before start at the same timestamp: touching intervals must not
    // create a zero-length active slice or steal time from each other.
    events.sort_by_key(|(time, is_end, index)| (*time, !*is_end, *index));
    let mut active: BTreeSet<(u64, usize)> = BTreeSet::new();
    let mut durations: BTreeMap<String, u64> = BTreeMap::new();
    let mut last: Option<u64> = None;
    for (time, is_end, index) in events {
        if let Some(previous) = last
            && time > previous
            && let Some(&(_, deepest)) = active.iter().next_back()
        {
            *durations.entry(intervals[deepest].0.clone()).or_default() += time - previous;
        }
        let start = intervals[index].1;
        if is_end {
            active.remove(&(start, index));
        } else {
            active.insert((start, index));
        }
        last = Some(time);
    }
    durations
}

/// Per-target memory aggregation for one session. Targets are identified by the
/// sha256 digest only; the path is never part of this response.
pub(super) fn serve_session_memory(
    run_id: &str,
    session_id: &str,
    events_path: Option<&Path>,
) -> Response<Full<Bytes>> {
    let projected = match load_projection(run_id, events_path, TELEMETRY_SCHEMA, Some(session_id)) {
        Loaded::Ready(projected) => projected,
        Loaded::Warming(response) => return response,
    };
    let mut targets: std::collections::BTreeMap<String, Value> = std::collections::BTreeMap::new();
    if let Some(spans) = projected.spans.get(session_id) {
        for span in &spans.spans {
            let Some(digest) = span
                .attributes
                .iter()
                .find(|attribute| attribute.key == "mtl.memory.target_digest")
                .and_then(|attribute| attribute.value.string_value.clone())
            else {
                continue;
            };
            let entry = targets.entry(digest.clone()).or_insert_with(|| {
                json!({
                    "target_digest": digest,
                    "reads": 0u64,
                    "writes": 0u64,
                    "first_ns": span.start_time_ns,
                    "last_ns": span.end_time_ns.unwrap_or(span.start_time_ns),
                    "span_ids": Vec::<String>::new(),
                })
            });
            match span.semantic_kind.as_str() {
                "memory_read" => {
                    entry["reads"] = json!(entry["reads"].as_u64().unwrap_or(0) + 1);
                }
                "memory_write" => {
                    entry["writes"] = json!(entry["writes"].as_u64().unwrap_or(0) + 1);
                }
                _ => {}
            }
            entry["first_ns"] = json!(
                entry["first_ns"]
                    .as_u64()
                    .unwrap_or(span.start_time_ns)
                    .min(span.start_time_ns)
            );
            let end = span.end_time_ns.unwrap_or(span.start_time_ns);
            entry["last_ns"] = json!(entry["last_ns"].as_u64().unwrap_or(end).max(end));
            if let Some(ids) = entry["span_ids"].as_array_mut() {
                ids.push(json!(span.span_id));
            }
        }
    }
    capped_telemetry_response(
        json!({
            "schema": crate::telemetry::model::MEMORY_SCHEMA,
            "run_id": run_id,
            "session_id": session_id,
            "data": targets.into_values().collect::<Vec<_>>(),
            "diagnostics": projected.diagnostics,
        }),
        "session_memory",
    )
}

/// Cross-session memory graph: aggregate target digests over every ready run
/// projection. Targets are digests only; paths never enter this response.
pub(super) fn serve_memory_graph(query: Option<&str>) -> Response<Full<Bytes>> {
    let runs_dir = match std::env::current_dir() {
        Ok(dir) => dir.join("env").join("runs"),
        Err(_) => PathBuf::from("env/runs"),
    };
    memory_graph(&runs_dir, query)
}

fn memory_graph(runs_dir: &Path, query: Option<&str>) -> Response<Full<Bytes>> {
    let mut targets: std::collections::BTreeMap<String, Value> = std::collections::BTreeMap::new();
    let mut scanned = 0u64;
    let mut warming = 0u64;
    let mut push = |run_id: &str, path: &Path| match projection_status(run_id, path) {
        ProjectionStatus::Ready(projected) => {
            scanned += 1;
            for (session_id, spans) in &projected.spans {
                for span in &spans.spans {
                    let Some(digest) = span
                        .attributes
                        .iter()
                        .find(|attribute| attribute.key == "mtl.memory.target_digest")
                        .and_then(|attribute| attribute.value.string_value.clone())
                    else {
                        continue;
                    };
                    let entry = targets.entry(digest.clone()).or_insert_with(|| {
                        json!({
                            "target_digest": digest,
                            "reads": 0u64,
                            "writes": 0u64,
                            "sessions": 0u64,
                            "first_ns": span.start_time_ns,
                            "last_ns": span.end_time_ns.unwrap_or(span.start_time_ns),
                            "session_keys": Vec::<String>::new(),
                            "session_timeline": Vec::<Value>::new(),
                        })
                    });
                    match span.semantic_kind.as_str() {
                        "memory_read" => {
                            entry["reads"] = json!(entry["reads"].as_u64().unwrap_or(0) + 1)
                        }
                        "memory_write" => {
                            entry["writes"] = json!(entry["writes"].as_u64().unwrap_or(0) + 1)
                        }
                        _ => {}
                    }
                    let key = format!("{run_id}:{session_id}");
                    if let Some(keys) = entry["session_keys"].as_array_mut()
                        && !keys
                            .iter()
                            .any(|value| value.as_str() == Some(key.as_str()))
                    {
                        keys.push(json!(key));
                        entry["sessions"] = json!(keys.len());
                    }
                    entry["first_ns"] = json!(
                        entry["first_ns"]
                            .as_u64()
                            .unwrap_or(span.start_time_ns)
                            .min(span.start_time_ns)
                    );
                    let end = span.end_time_ns.unwrap_or(span.start_time_ns);
                    entry["last_ns"] = json!(entry["last_ns"].as_u64().unwrap_or(end).max(end));
                    let key = format!("{run_id}:{session_id}");
                    if let Some(timeline) = entry["session_timeline"].as_array_mut() {
                        if let Some(existing) = timeline
                            .iter_mut()
                            .find(|row| row["session_key"].as_str() == Some(key.as_str()))
                        {
                            existing["first_ns"] = json!(
                                existing["first_ns"]
                                    .as_u64()
                                    .unwrap_or(span.start_time_ns)
                                    .min(span.start_time_ns)
                            );
                            existing["last_ns"] =
                                json!(existing["last_ns"].as_u64().unwrap_or(end).max(end));
                            if span.semantic_kind == "memory_read" {
                                existing["reads"] =
                                    json!(existing["reads"].as_u64().unwrap_or(0) + 1);
                            } else if span.semantic_kind == "memory_write" {
                                existing["writes"] =
                                    json!(existing["writes"].as_u64().unwrap_or(0) + 1);
                            }
                        } else {
                            timeline.push(json!({
                                "session_key": key,
                                "reads": if span.semantic_kind == "memory_read" { 1 } else { 0 },
                                "writes": if span.semantic_kind == "memory_write" { 1 } else { 0 },
                                "first_ns": span.start_time_ns,
                                "last_ns": end,
                            }));
                        }
                    }
                }
            }
        }
        ProjectionStatus::Warming(_) => warming += 1,
    };
    for (run_id, events_path) in discover_archived_run_artifacts(runs_dir) {
        push(&run_id, &events_path);
    }
    for (run_id, projected) in crate::telemetry::runtime::imported_snapshots() {
        scanned += 1;
        for (session_id, spans) in &projected.spans {
            for span in &spans.spans {
                let Some(digest) = span
                    .attributes
                    .iter()
                    .find(|attribute| attribute.key == "mtl.memory.target_digest")
                    .and_then(|attribute| attribute.value.string_value.clone())
                else {
                    continue;
                };
                let entry = targets.entry(digest.clone()).or_insert_with(|| {
                    json!({
                        "target_digest": digest,
                        "reads": 0u64,
                        "writes": 0u64,
                        "sessions": 0u64,
                        "first_ns": span.start_time_ns,
                        "last_ns": span.end_time_ns.unwrap_or(span.start_time_ns),
                        "session_keys": Vec::<String>::new(),
                        "session_timeline": Vec::<Value>::new(),
                    })
                });
                match span.semantic_kind.as_str() {
                    "memory_read" => {
                        entry["reads"] = json!(entry["reads"].as_u64().unwrap_or(0) + 1)
                    }
                    "memory_write" => {
                        entry["writes"] = json!(entry["writes"].as_u64().unwrap_or(0) + 1)
                    }
                    _ => {}
                }
                let key = format!("{run_id}:{session_id}");
                if let Some(keys) = entry["session_keys"].as_array_mut()
                    && !keys
                        .iter()
                        .any(|value| value.as_str() == Some(key.as_str()))
                {
                    keys.push(json!(key));
                    entry["sessions"] = json!(keys.len());
                }
                let end_ns = span.end_time_ns.unwrap_or(span.start_time_ns);
                if let Some(timeline) = entry["session_timeline"].as_array_mut() {
                    if let Some(existing) = timeline
                        .iter_mut()
                        .find(|row| row["session_key"].as_str() == Some(key.as_str()))
                    {
                        existing["first_ns"] = json!(
                            existing["first_ns"]
                                .as_u64()
                                .unwrap_or(span.start_time_ns)
                                .min(span.start_time_ns)
                        );
                        existing["last_ns"] =
                            json!(existing["last_ns"].as_u64().unwrap_or(end_ns).max(end_ns));
                        if span.semantic_kind == "memory_read" {
                            existing["reads"] = json!(existing["reads"].as_u64().unwrap_or(0) + 1);
                        } else if span.semantic_kind == "memory_write" {
                            existing["writes"] =
                                json!(existing["writes"].as_u64().unwrap_or(0) + 1);
                        }
                    } else {
                        timeline.push(json!({
                            "session_key": key,
                            "reads": if span.semantic_kind == "memory_read" { 1 } else { 0 },
                            "writes": if span.semantic_kind == "memory_write" { 1 } else { 0 },
                            "first_ns": span.start_time_ns,
                            "last_ns": end_ns,
                        }));
                    }
                }
            }
        }
    }
    let min_writes = parse_query(query, "min_writes")
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);
    let min_sessions = parse_query(query, "min_sessions")
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);
    let sort = parse_query(query, "sort").unwrap_or_else(|| "writes".to_string());
    let limit = parse_limit(query).unwrap_or(500).clamp(1, 500);
    let mut data: Vec<Value> = targets
        .into_values()
        .filter(|row| {
            row["writes"].as_u64().unwrap_or(0) >= min_writes
                && row["sessions"].as_u64().unwrap_or(0) >= min_sessions
        })
        .collect();
    let filtered_count = data.len();
    data.sort_by(|left, right| {
        let key = |row: &Value| match sort.as_str() {
            "sessions" => row["sessions"].as_u64().unwrap_or(0),
            "recent" => row["last_ns"].as_u64().unwrap_or(0),
            _ => row["writes"].as_u64().unwrap_or(0),
        };
        key(right).cmp(&key(left)).then_with(|| {
            left["target_digest"]
                .as_str()
                .cmp(&right["target_digest"].as_str())
        })
    });
    for row in &mut data {
        if let Some(timeline) = row["session_timeline"].as_array_mut() {
            timeline.sort_by_key(|entry| entry["first_ns"].as_u64().unwrap_or(0));
        }
        let timeline = row["session_timeline"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let first_write = timeline
            .iter()
            .find(|entry| entry["writes"].as_u64().unwrap_or(0) > 0);
        let first_read = timeline
            .iter()
            .find(|entry| entry["reads"].as_u64().unwrap_or(0) > 0);
        let write_then_read = match (first_write, first_read) {
            (Some(write), Some(read)) => {
                write["first_ns"].as_u64().unwrap_or(0) < read["first_ns"].as_u64().unwrap_or(0)
                    && write["session_key"].as_str() != read["session_key"].as_str()
            }
            _ => false,
        };
        row["write_then_read"] = json!(write_then_read);
        row["first_write_session"] = first_write
            .and_then(|entry| entry["session_key"].as_str())
            .map_or(Value::Null, |value| json!(value));
        row["first_read_session"] = first_read
            .and_then(|entry| entry["session_key"].as_str())
            .map_or(Value::Null, |value| json!(value));
    }
    data.truncate(limit);
    capped_telemetry_response(
        json!({
            "schema": crate::telemetry::model::MEMORY_GRAPH_SCHEMA,
            "data": data,
            "diagnostics": {
                "scanned": scanned,
                "warming": warming,
                "truncated": filtered_count > limit,
                "filters": {
                    "min_writes": min_writes,
                    "min_sessions": min_sessions,
                    "sort": sort,
                    "limit": limit,
                },
            },
        }),
        "memory_graph",
    )
}

fn state_for_span(span: &crate::telemetry::model::Span) -> &'static str {
    match span.semantic_kind.as_str() {
        "agent" => "agent",
        "llm" => "llm",
        "tool" => "tool",
        "process" => "process",
        "memory_read" => "memory_read",
        "memory_write" => "memory_write",
        "memory" => "memory",
        "effect" => "effect",
        _ => "unknown",
    }
}

pub(super) fn serve_stats(
    run_id: &str,
    session_id: &str,
    events_path: Option<&Path>,
) -> Response<Full<Bytes>> {
    let projected = match load_projection(run_id, events_path, TELEMETRY_SCHEMA, Some(session_id)) {
        Loaded::Ready(projected) => projected,
        Loaded::Warming(response) => return response,
    };
    let data =
        projected
            .stats
            .get(session_id)
            .cloned()
            .unwrap_or_else(|| crate::telemetry::StatsData {
                requests: 0,
                paired_requests: 0,
                ambiguous_requests: 0,
                unpaired_requests: 0,
                llm_ms: None,
                tool_sum_ms: None,
                tool_union_ms: None,
                ttft_sum_ms: None,
                ttft_requests: 0,
                decode_ms: None,
                decode_tokens: None,
                input_tokens: None,
                output_tokens: None,
                cache_read_tokens: None,
                cache_write_tokens: None,
                prompt_total_tokens: None,
                cache_hit_rate: None,
                wall_ms: None,
                derivation: "unavailable".to_string(),
                model: None,
                cost_micros: None,
                cost_currency: None,
                cost_kind: None,
                cost_price_version: None,
                cost_priced_requests: 0,
            });
    capped_telemetry_response(
        StatsResponse {
            schema: TELEMETRY_SCHEMA.to_string(),
            run_id: run_id.to_string(),
            session_id: session_id.to_string(),
            data,
            diagnostics: projected.diagnostics.clone(),
        },
        "stats",
    )
}

// ── trajectory (keyset paginated) ───────────────────────────────────────────

/// Drop every row at or before the cursor. Head eviction removes older rows,
/// which is exactly the set already served, so this filter cannot duplicate or
/// skip rows for a live window.
fn trajectory_after_cursor(
    rows: &mut Vec<crate::telemetry::TrajectoryRow>,
    cursor: &str,
) -> Result<(), ()> {
    let Some((timestamp_ns, Some(row_id))) = cursor::decode("t", cursor) else {
        return Err(());
    };
    rows.retain(|row| (row.timestamp_ns, row.row_id.as_str()) > (timestamp_ns, row_id.as_str()));
    Ok(())
}

pub(super) fn serve_trajectory(
    run_id: &str,
    session_id: &str,
    events_path: Option<&Path>,
    limit: Option<usize>,
    cursor: Option<&str>,
) -> Response<Full<Bytes>> {
    let projected = match load_projection(run_id, events_path, TELEMETRY_SCHEMA, Some(session_id)) {
        Loaded::Ready(projected) => projected,
        Loaded::Warming(response) => return response,
    };
    let mut rows = projected
        .trajectories
        .get(session_id)
        .cloned()
        .unwrap_or_default();
    if let Some(cursor) = cursor
        && trajectory_after_cursor(&mut rows, cursor).is_err()
    {
        return invalid_cursor("trajectory");
    }
    let limit = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let page = paginate(
        &rows,
        limit,
        MAX_RESPONSE_BYTES - PAGE_ENVELOPE_BYTES,
        |row| cursor::encode("t", row.timestamp_ns, Some(&row.row_id)),
    );
    match page {
        Page::TooLarge => error_json_with_details(
            StatusCode::PAYLOAD_TOO_LARGE,
            "response_too_large",
            json!({"endpoint": "trajectory", "max_bytes": MAX_RESPONSE_BYTES}),
            Some("a single trajectory row exceeds the hard response cap"),
        ),
        Page::Rows {
            rows: data,
            next_cursor,
            exhausted,
        } => capped_telemetry_response(
            TrajectoryResponse {
                schema: TELEMETRY_SCHEMA.to_string(),
                run_id: run_id.to_string(),
                session_id: session_id.to_string(),
                data,
                next_cursor,
                exhausted,
                diagnostics: projected.diagnostics.clone(),
            },
            "trajectory",
        ),
    }
}

// ── inspector (keyset paginated by seq) ─────────────────────────────────────

pub(super) fn serve_inspector(
    run_id: &str,
    session_id: &str,
    events_path: Option<&Path>,
    limit: Option<usize>,
    cursor: Option<&str>,
) -> Response<Full<Bytes>> {
    let projected = match load_projection(run_id, events_path, TELEMETRY_SCHEMA, Some(session_id)) {
        Loaded::Ready(projected) => projected,
        Loaded::Warming(response) => return response,
    };
    let mut rows = projected
        .inspectors
        .get(session_id)
        .cloned()
        .unwrap_or_default();
    if let Some(cursor) = cursor {
        let Some((seq, _)) = cursor::decode("i", cursor) else {
            return invalid_cursor("inspector");
        };
        rows.retain(|row| row.seq > seq);
    }
    let limit = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let page = paginate(
        &rows,
        limit,
        MAX_RESPONSE_BYTES - PAGE_ENVELOPE_BYTES,
        |row| cursor::encode("i", row.seq, None),
    );
    match page {
        Page::TooLarge => error_json_with_details(
            StatusCode::PAYLOAD_TOO_LARGE,
            "response_too_large",
            json!({"endpoint": "inspector", "max_bytes": MAX_RESPONSE_BYTES}),
            Some("a single inspector row exceeds the hard response cap"),
        ),
        Page::Rows {
            rows: data,
            next_cursor,
            exhausted,
        } => capped_telemetry_response(
            InspectorResponse {
                schema: TELEMETRY_SCHEMA.to_string(),
                run_id: run_id.to_string(),
                session_id: session_id.to_string(),
                data,
                next_cursor,
                exhausted,
                diagnostics: projected.diagnostics.clone(),
            },
            "inspector",
        ),
    }
}

// ── spans (pre-order, keyset paginated, never parentless-only truncation) ───

pub(super) fn serve_spans(
    run_id: &str,
    session_id: &str,
    events_path: Option<&Path>,
    limit: Option<usize>,
    cursor: Option<&str>,
) -> Response<Full<Bytes>> {
    let projected = match load_projection(run_id, events_path, SPANS_SCHEMA, Some(session_id)) {
        Loaded::Ready(projected) => projected,
        Loaded::Warming(response) => return response,
    };
    let data = projected
        .spans
        .get(session_id)
        .cloned()
        .unwrap_or_else(|| SpansData {
            trace_id: trace_id_for(session_id),
            spans: Vec::new(),
        });
    let all_spans = data.spans.clone();
    let mut start = 0usize;
    if let Some(cursor) = cursor {
        let Some((start_time_ns, Some(span_id))) = cursor::decode("s", cursor) else {
            return invalid_cursor("spans");
        };
        start = match all_spans.iter().position(|span| span.span_id == span_id) {
            // The anchor is still in the window: continue exactly after it.
            Some(index) => index + 1,
            // The anchor was evicted with the head of the window: resume at
            // the first span whose key sorts after the anchor. Strict keyset
            // comparison cannot duplicate an already served span.
            None => all_spans
                .iter()
                .position(|span| {
                    (span.start_time_ns, span.span_id.as_str()) > (start_time_ns, span_id.as_str())
                })
                .unwrap_or(all_spans.len()),
        };
    }
    let limit = limit.unwrap_or(MAX_SPANS_PAGE).clamp(1, MAX_SPANS_PAGE);
    let page = paginate(
        &all_spans[start..],
        limit,
        MAX_RESPONSE_BYTES - PAGE_ENVELOPE_BYTES,
        |span| cursor::encode("s", span.start_time_ns, Some(&span.span_id)),
    );
    match page {
        Page::TooLarge => error_json_with_details(
            StatusCode::PAYLOAD_TOO_LARGE,
            "response_too_large",
            json!({"endpoint": "spans", "max_bytes": MAX_RESPONSE_BYTES}),
            Some("a single span exceeds the hard response cap"),
        ),
        Page::Rows {
            rows: spans,
            next_cursor,
            exhausted,
        } => capped_telemetry_response(
            SpansResponse {
                schema: SPANS_SCHEMA.to_string(),
                run_id: run_id.to_string(),
                session_id: session_id.to_string(),
                data: SpansData {
                    trace_id: data.trace_id.clone(),
                    spans,
                },
                next_cursor,
                exhausted,
                diagnostics: projected.diagnostics.clone(),
            },
            "spans",
        ),
    }
}

// ── cross-run sessions index ────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SessionSort {
    StartedDesc,
    StartedAsc,
    RequestsDesc,
}

impl SessionSort {
    fn parse(value: Option<&str>) -> Self {
        match value {
            Some("started_asc") => Self::StartedAsc,
            Some("requests_desc") => Self::RequestsDesc,
            _ => Self::StartedDesc,
        }
    }
}

/// `GET /api/sessions?query=&sort=&limit=&cursor=`
///
/// One bounded list over the live run and the archived runs under `env/runs`.
/// Rows are built from the same immutable projections as the run-scoped
/// endpoints; no second projection code path exists.
pub(super) fn serve_sessions_index(
    live_log: Option<&str>,
    query: Option<&str>,
) -> Response<Full<Bytes>> {
    let runs_dir = match std::env::current_dir() {
        Ok(dir) => dir.join("env").join("runs"),
        Err(_) => PathBuf::from("env/runs"),
    };
    sessions_index(&runs_dir, live_log, query)
}

fn session_memory_counts(projected: &ProjectedRun, session_id: &str) -> (u64, u64, u64, u64) {
    projected
        .spans
        .get(session_id)
        .map(|data| {
            let mut reads = 0u64;
            let mut writes = 0u64;
            let mut targets = std::collections::BTreeSet::new();
            let mut reasoning_chars = 0u64;
            for span in &data.spans {
                match span.semantic_kind.as_str() {
                    "memory_read" => reads += 1,
                    "memory_write" => writes += 1,
                    _ => {}
                }
                if let Some(digest) = span
                    .attributes
                    .iter()
                    .find(|attribute| attribute.key == "mtl.memory.target_digest")
                    .and_then(|attribute| attribute.value.string_value.as_ref())
                {
                    targets.insert(digest.clone());
                }
                if let Some(chars) = span
                    .attributes
                    .iter()
                    .find(|attribute| attribute.key == "mtl.reasoning.chars")
                    .and_then(|attribute| attribute.value.int_value.as_deref())
                    .and_then(|value| value.parse::<u64>().ok())
                {
                    reasoning_chars = reasoning_chars.saturating_add(chars);
                }
            }
            (reads, writes, targets.len() as u64, reasoning_chars)
        })
        .unwrap_or((0, 0, 0, 0))
}

fn sessions_index(
    runs_dir: &Path,
    live_log: Option<&str>,
    query: Option<&str>,
) -> Response<Full<Bytes>> {
    let query_text = parse_query(query, "query").map(|value| value.to_lowercase());
    let sort = SessionSort::parse(parse_query(query, "sort").as_deref());
    let limit = parse_limit(query)
        .unwrap_or(DEFAULT_LIMIT)
        .clamp(1, MAX_SESSIONS_INDEX_ROWS);
    let cursor = parse_cursor(query);

    let mut rows: Vec<SessionIndexRow> = Vec::new();
    let mut warming = 0u64;

    let push_projection =
        |run_id: &str, path: &Path, rows: &mut Vec<SessionIndexRow>, warming: &mut u64| {
            match projection_status(run_id, path) {
                ProjectionStatus::Ready(projected) => {
                    for session in &projected.sessions {
                        let (memory_reads, memory_writes, memory_targets, reasoning_chars) =
                            session_memory_counts(&projected, &session.session_id);
                        rows.push(SessionIndexRow {
                            run_id: run_id.to_string(),
                            session_id: session.session_id.clone(),
                            agent: session.agent.clone(),
                            model: session.model.clone(),
                            status: session.status.clone(),
                            requests: session.requests,
                            input_tokens: session.input_tokens,
                            output_tokens: session.output_tokens,
                            wall_ms: session.wall_ms,
                            pairing: session.pairing.clone(),
                            spans: session.spans,
                            memory_reads,
                            memory_writes,
                            memory_targets,
                            reasoning_chars,
                            started_at_ns: session.started_at_ns,
                        });
                    }
                }
                ProjectionStatus::Warming(_) => *warming += 1,
            }
        };

    if let Some(log) = live_log
        && Path::new(log).is_file()
    {
        push_projection("live", Path::new(log), &mut rows, &mut warming);
    }
    for (run_id, events_path) in discover_archived_run_artifacts(runs_dir) {
        push_projection(&run_id, &events_path, &mut rows, &mut warming);
    }
    for (run_id, projected) in crate::telemetry::runtime::imported_snapshots() {
        for session in &projected.sessions {
            let (memory_reads, memory_writes, memory_targets, reasoning_chars) =
                session_memory_counts(&projected, &session.session_id);
            rows.push(SessionIndexRow {
                run_id: run_id.clone(),
                session_id: session.session_id.clone(),
                agent: session.agent.clone(),
                model: session.model.clone(),
                status: session.status.clone(),
                requests: session.requests,
                input_tokens: session.input_tokens,
                output_tokens: session.output_tokens,
                wall_ms: session.wall_ms,
                pairing: session.pairing.clone(),
                spans: session.spans,
                memory_reads,
                memory_writes,
                memory_targets,
                reasoning_chars,
                started_at_ns: session.started_at_ns,
            });
        }
    }

    if let Some(query_text) = query_text.as_deref() {
        rows.retain(|row| {
            row.session_id.to_lowercase().contains(query_text)
                || row.run_id.to_lowercase().contains(query_text)
                || row
                    .model
                    .as_deref()
                    .is_some_and(|model| model.to_lowercase().contains(query_text))
                || row.agent.as_ref().is_some_and(|agent| {
                    agent.id.to_lowercase().contains(query_text)
                        || agent.name.to_lowercase().contains(query_text)
                })
                || row.status.to_lowercase().contains(query_text)
        });
    }

    rows.sort_by(|left, right| match sort {
        SessionSort::StartedDesc => right
            .started_at_ns
            .unwrap_or(0)
            .cmp(&left.started_at_ns.unwrap_or(0))
            .then_with(|| left.run_id.cmp(&right.run_id))
            .then_with(|| left.session_id.cmp(&right.session_id)),
        SessionSort::StartedAsc => left
            .started_at_ns
            .unwrap_or(u64::MAX)
            .cmp(&right.started_at_ns.unwrap_or(u64::MAX))
            .then_with(|| left.run_id.cmp(&right.run_id))
            .then_with(|| left.session_id.cmp(&right.session_id)),
        SessionSort::RequestsDesc => right
            .requests
            .cmp(&left.requests)
            .then_with(|| left.run_id.cmp(&right.run_id))
            .then_with(|| left.session_id.cmp(&right.session_id)),
    });

    if let Some(cursor) = cursor {
        let Some((primary, Some(tie))) = cursor::decode("idx", &cursor) else {
            return invalid_cursor("sessions_index");
        };
        let (run_id, session_id) = match tie.split_once('\u{1e}') {
            Some((run_id, session_id)) => (run_id.to_string(), session_id.to_string()),
            None => return invalid_cursor("sessions_index"),
        };
        rows.retain(|row| {
            let row_primary = match sort {
                SessionSort::StartedDesc | SessionSort::StartedAsc => {
                    row.started_at_ns.unwrap_or(0)
                }
                SessionSort::RequestsDesc => row.requests,
            };
            let row_tie = (row.run_id.as_str(), row.session_id.as_str());
            let cursor_tie = (run_id.as_str(), session_id.as_str());
            match sort {
                SessionSort::StartedDesc | SessionSort::RequestsDesc => {
                    row_primary < primary || (row_primary == primary && row_tie > cursor_tie)
                }
                SessionSort::StartedAsc => {
                    row_primary > primary || (row_primary == primary && row_tie > cursor_tie)
                }
            }
        });
    }

    let page = paginate(
        &rows,
        limit,
        MAX_RESPONSE_BYTES - PAGE_ENVELOPE_BYTES,
        |row| {
            let primary = match sort {
                SessionSort::StartedDesc | SessionSort::StartedAsc => {
                    row.started_at_ns.unwrap_or(0)
                }
                SessionSort::RequestsDesc => row.requests,
            };
            cursor::encode(
                "idx",
                primary,
                Some(&format!("{}\u{1e}{}", row.run_id, row.session_id)),
            )
        },
    );
    let diagnostics = Diagnostics {
        warming: warming > 0,
        source: "runs_index".to_string(),
        ..Diagnostics::default()
    };
    let body = match page {
        Page::TooLarge => {
            return error_json_with_details(
                StatusCode::PAYLOAD_TOO_LARGE,
                "response_too_large",
                json!({"endpoint": "sessions_index", "max_bytes": MAX_RESPONSE_BYTES}),
                Some("one session row exceeds the hard response cap"),
            );
        }
        Page::Rows {
            rows: data,
            next_cursor,
            exhausted,
        } => SessionIndexResponse {
            schema: SESSIONS_INDEX_SCHEMA.to_string(),
            data,
            next_cursor,
            exhausted,
            diagnostics,
        },
    };
    capped_telemetry_response(body, "sessions_index")
}

fn discover_archived_run_artifacts(runs_dir: &Path) -> Vec<(String, PathBuf)> {
    let mut artifacts = Vec::new();
    let Ok(read_dir) = std::fs::read_dir(runs_dir) else {
        return artifacts;
    };
    for entry in read_dir.filter_map(Result::ok) {
        let run_dir = entry.path();
        if !run_dir.is_dir() {
            continue;
        }
        let Some(run_id) = run_dir.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let trace_log = run_dir.join("trace.log");
        if trace_log.is_file() {
            artifacts.push((run_id.to_string(), trace_log));
        }
    }
    // Newest run ids first: avoids depending on directory iteration order.
    artifacts.sort_by(|left, right| right.0.cmp(&left.0));
    artifacts
}

// ── query parsing ───────────────────────────────────────────────────────────

pub(super) fn parse_limit(query: Option<&str>) -> Option<usize> {
    parse_query(query, "limit").and_then(|value| value.parse().ok())
}

pub(super) fn parse_cursor(query: Option<&str>) -> Option<String> {
    parse_query(query, "cursor")
}

fn parse_query(query: Option<&str>, key: &str) -> Option<String> {
    query?.split('&').find_map(|pair| {
        let (name, value) = pair.split_once('=')?;
        if name == key {
            Some(percent_decode(value))
        } else {
            None
        }
    })
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let high = (bytes[index + 1] as char).to_digit(16);
            let low = (bytes[index + 2] as char).to_digit(16);
            if let (Some(high), Some(low)) = (high, low) {
                out.push((high * 16 + low) as u8);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::runtime::blocking_projection;

    fn fixture_artifact(name: &str) -> PathBuf {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let path = std::env::temp_dir().join(format!(
            "mtl-telemetry-api-{name}-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let content = std::fs::read_to_string(source.join("demo_observability_v1.json")).unwrap();
        std::fs::write(&path, content).unwrap();
        path
    }

    fn body_json(response: Response<Full<Bytes>>) -> Value {
        let future = http_body_util::BodyExt::collect(response.into_body());
        let bytes = tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(future)
            .unwrap()
            .to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    fn warm(run_id: &str, path: &Path) -> Arc<ProjectedRun> {
        blocking_projection(run_id, path)
    }

    #[test]
    fn status_reports_all_agents_and_no_legacy_layers() {
        let response = serve_status(None);
        assert_eq!(response.status(), hyper::StatusCode::OK);
        let value = body_json(response);
        assert_eq!(value["schema"], STATUS_SCHEMA);
        assert_eq!(value["agents"].as_array().unwrap().len(), 15);
        assert!(value.get("research").is_none());
        assert!(!value.to_string().contains("L0"));
    }

    #[test]
    fn missing_artifact_is_an_explicit_empty_session_list_not_404() {
        let response = serve_sessions("live", None);
        assert_eq!(response.status(), hyper::StatusCode::OK);
        let value = body_json(response);
        assert_eq!(value["schema"], SESSIONS_SCHEMA);
        assert_eq!(value["data"].as_array().unwrap().len(), 0);
        assert_eq!(value["diagnostics"]["source"], "none");
    }

    #[test]
    fn cursor_round_trips_and_is_opaque() {
        let encoded = cursor::encode("t", 42, Some("row-1"));
        assert!(!encoded.contains("42"));
        assert_eq!(
            cursor::decode("t", &encoded),
            Some((42, Some("row-1".to_string())))
        );
        assert_eq!(cursor::decode("i", &encoded), None);
        assert_eq!(cursor::decode("t", "not-base64!!"), None);
    }

    #[test]
    fn memory_endpoint_aggregates_by_target_digest_without_paths() {
        let base = std::env::temp_dir().join(format!(
            "mtl-memory-api-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).unwrap();
        let path = base.join("trace.log");
        let lines = [
            json!({
                "timestamp_ns": 1_000u64, "pid": 9_001, "comm": "claude", "source": "process",
                "data": {"event": "EXEC", "pid": 9_001, "ppid": 1, "comm": "claude",
                         "filename": "/usr/local/bin/claude", "start_time_ns": 1_000}
            }),
            json!({
                "timestamp_ns": 2_000u64, "pid": 9_001, "comm": "claude", "source": "file_access",
                "data": {"event": "FILE_OPEN", "filepath": "/home/u/.claude/memory/MEMORY.md",
                         "access_type": "Write", "risk_level": "low"}
            }),
        ];
        std::fs::write(
            &path,
            lines
                .iter()
                .map(|line| line.to_string())
                .collect::<Vec<_>>()
                .join("\n")
                + "\n",
        )
        .unwrap();
        let projected = warm("memory-run", &path);
        let session_id = projected.sessions[0].session_id.clone();
        let value = body_json(serve_session_memory("memory-run", &session_id, Some(&path)));
        let data = value["data"].as_array().expect("memory targets");
        assert_eq!(data.len(), 1);
        assert_eq!(data[0]["writes"], 1);
        let digest = data[0]["target_digest"].as_str().expect("digest");
        assert_eq!(digest.len(), 64);
        assert!(
            !value.to_string().contains("MEMORY.md"),
            "path must not leak"
        );
        std::fs::remove_dir_all(base).ok();
    }

    #[test]
    fn states_endpoint_projects_spans_into_state_intervals() {
        let path = fixture_artifact("states");
        let projected = warm("states-run", &path);
        let session_id = projected.sessions[0].session_id.clone();
        let value = body_json(serve_session_states("states-run", &session_id, Some(&path)));
        assert_eq!(value["schema"], crate::telemetry::model::STATES_SCHEMA);
        let states = value["data"].as_array().expect("state array");
        assert!(!states.is_empty(), "fixture must project at least one span");
        assert!(
            states
                .iter()
                .all(|state| state.get("span_id").is_some() && state.get("state").is_some()),
            "every interval points back to its span"
        );
        assert!(value["dominant_state"].is_string());
        assert!(value["dominant_duration_ns"].is_number());
        let summary = value["summary"].as_array().expect("state summary");
        assert!(
            !summary.is_empty(),
            "state summary must aggregate intervals"
        );
        assert!(
            summary
                .iter()
                .all(|row| row.get("state").is_some() && row.get("intervals").is_some()),
            "summary rows carry state and interval counts"
        );
        let exclusive_total: u64 = summary
            .iter()
            .filter_map(|row| row["duration_ns"].as_u64())
            .sum();
        let window_start = states.iter().filter_map(|s| s["start_ns"].as_u64()).min();
        let window_end = states.iter().filter_map(|s| s["end_ns"].as_u64()).max();
        if let (Some(start), Some(end)) = (window_start, window_end) {
            assert!(
                exclusive_total <= end.saturating_sub(start),
                "exclusive state durations must not exceed the session window"
            );
        }
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn trajectory_keyset_pagination_has_no_gaps_or_duplicates() {
        let path = fixture_artifact("trajectory");
        let run_id = "test-run";
        let projected = warm(run_id, &path);
        let session = projected
            .sessions
            .iter()
            .find(|session| !session.session_id.is_empty())
            .unwrap()
            .session_id
            .clone();
        let expected: Vec<String> = projected
            .trajectories
            .get(&session)
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|row| row.row_id.clone())
            .collect();
        assert!(expected.len() > 1);

        let first = body_json(serve_trajectory(
            run_id,
            &session,
            Some(&path),
            Some(1),
            None,
        ));
        let mut collected: Vec<String> = first["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["row_id"].as_str().unwrap().to_string())
            .collect();
        let mut next = first["next_cursor"].as_str().map(str::to_string);
        while let Some(cursor) = next {
            let page = body_json(serve_trajectory(
                run_id,
                &session,
                Some(&path),
                Some(1),
                Some(&cursor),
            ));
            for row in page["data"].as_array().unwrap() {
                collected.push(row["row_id"].as_str().unwrap().to_string());
            }
            next = page["next_cursor"].as_str().map(str::to_string);
        }
        assert_eq!(
            collected, expected,
            "keyset pages must cover every row once"
        );
    }

    #[test]
    fn inspector_keyset_pagination_has_no_gaps_or_duplicates() {
        let path = fixture_artifact("inspector");
        let run_id = "test-run";
        let projected = warm(run_id, &path);
        let session = projected.sessions[0].session_id.clone();
        let expected: Vec<u64> = projected
            .inspectors
            .get(&session)
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|row| row.seq)
            .collect();
        assert!(expected.len() > 1);
        let first = body_json(serve_inspector(
            run_id,
            &session,
            Some(&path),
            Some(2),
            None,
        ));
        let mut collected: Vec<u64> = first["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["seq"].as_u64().unwrap())
            .collect();
        let mut next = first["next_cursor"].as_str().map(str::to_string);
        while let Some(cursor) = next {
            let page = body_json(serve_inspector(
                run_id,
                &session,
                Some(&path),
                Some(2),
                Some(&cursor),
            ));
            for row in page["data"].as_array().unwrap() {
                collected.push(row["seq"].as_u64().unwrap());
            }
            next = page["next_cursor"].as_str().map(str::to_string);
        }
        assert_eq!(collected, expected);
    }

    #[test]
    fn spans_keyset_pagination_has_no_gaps_or_duplicates() {
        let path = fixture_artifact("spans");
        let run_id = "test-run";
        let projected = warm(run_id, &path);
        let session = projected.sessions[0].session_id.clone();
        let expected: Vec<String> = projected
            .spans
            .get(&session)
            .map(|data| data.spans.clone())
            .unwrap_or_default()
            .iter()
            .map(|span| span.span_id.clone())
            .collect();
        assert!(expected.len() > 1);
        let first = body_json(serve_spans(run_id, &session, Some(&path), Some(2), None));
        let mut collected: Vec<String> = first["data"]["spans"]
            .as_array()
            .unwrap()
            .iter()
            .map(|span| span["span_id"].as_str().unwrap().to_string())
            .collect();
        let mut next = first["next_cursor"].as_str().map(str::to_string);
        while let Some(cursor) = next {
            let page = body_json(serve_spans(
                run_id,
                &session,
                Some(&path),
                Some(2),
                Some(&cursor),
            ));
            for span in page["data"]["spans"].as_array().unwrap() {
                collected.push(span["span_id"].as_str().unwrap().to_string());
            }
            next = page["next_cursor"].as_str().map(str::to_string);
        }
        assert_eq!(collected, expected);
    }

    #[test]
    fn invalid_cursor_returns_400_not_a_silently_wrong_page() {
        let path = fixture_artifact("bad-cursor");
        let run_id = "test-run";
        let projected = warm(run_id, &path);
        let session = projected.sessions[0].session_id.clone();
        let response = serve_trajectory(run_id, &session, Some(&path), Some(1), Some("garbage"));
        assert_eq!(response.status(), hyper::StatusCode::BAD_REQUEST);
        let value = body_json(response);
        assert_eq!(value["error"], "invalid_cursor");
    }

    #[test]
    fn sessions_index_is_empty_without_any_artifact() {
        let empty_dir = std::env::temp_dir().join(format!(
            "mtl-sessions-index-empty-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&empty_dir).unwrap();
        let response = sessions_index(&empty_dir, None, None);
        assert_eq!(response.status(), hyper::StatusCode::OK);
        let value = body_json(response);
        assert_eq!(value["schema"], SESSIONS_INDEX_SCHEMA);
        assert_eq!(value["data"].as_array().unwrap().len(), 0);
        assert_eq!(value["exhausted"], true);
        std::fs::remove_dir_all(empty_dir).ok();
    }

    #[test]
    fn paginate_returns_too_large_for_indivisible_row() {
        #[derive(Serialize, Clone)]
        struct Row {
            payload: String,
        }
        let rows = vec![Row {
            payload: "x".repeat(500),
        }];
        match paginate(&rows, 1, 100, |_| "c".to_string()) {
            Page::TooLarge => {}
            Page::Rows { .. } => panic!("a row larger than the budget must not be truncated"),
        }
    }

    #[test]
    fn capped_response_returns_413_above_8mib() {
        let huge = json!({"schema": TELEMETRY_SCHEMA, "blob": "x".repeat(MAX_RESPONSE_BYTES + 16)});
        let response = capped_telemetry_response(huge, "test");
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
        let value = body_json(response);
        assert_eq!(value["error"], "response_too_large");
    }

    #[test]
    fn trajectory_keyset_survives_head_eviction_without_skip_or_dup() {
        use crate::telemetry::TrajectoryRow;
        fn row(ts: u64) -> TrajectoryRow {
            TrajectoryRow {
                row_id: format!("row-{ts}"),
                kind: "request".to_string(),
                timestamp_ns: ts,
                end_timestamp_ns: None,
                duration_ms: None,
                ttft_ms: None,
                parent_span_id: None,
                pairing: None,
                tool_call_id: None,
                provenance: None,
                status: "ok".to_string(),
                title: "t".to_string(),
                detail: None,
                model: None,
                input_tokens: None,
                output_tokens: None,
                tool_name: None,
                agent: None,
                span_id: format!("span-{ts}"),
                cost_micros: None,
                cost_currency: None,
                cost_kind: None,
                cost_price_version: None,
            }
        }
        let mut rows: Vec<TrajectoryRow> = (1..=5).map(row).collect();
        // Page 1 with limit 2 emitted rows 1,2; the cursor is row 2.
        let cursor = cursor::encode("t", 2, Some("row-2"));
        // Head eviction: rows 1..=3 are gone from the retained window.
        rows.drain(0..3);
        trajectory_after_cursor(&mut rows, &cursor).unwrap();
        let remaining: Vec<u64> = rows.iter().map(|row| row.timestamp_ns).collect();
        assert_eq!(remaining, vec![4, 5], "cursor must not re-emit or skip");
    }

    fn write_run_artifact(base: &Path, run_id: &str, pid: u32, start_ns: u64) {
        let run_dir = base.join(run_id);
        std::fs::create_dir_all(&run_dir).unwrap();
        let event = json!({
            "timestamp_ns": start_ns,
            "pid": pid,
            "comm": "claude",
            "source": "process",
            "data": {
                "event": "EXEC",
                "pid": pid,
                "ppid": 1,
                "comm": "claude",
                "filename": "/usr/local/bin/claude",
                "start_time_ns": start_ns
            }
        });
        std::fs::write(run_dir.join("trace.log"), format!("{event}\n")).unwrap();
    }

    #[test]
    fn memory_graph_aggregates_targets_across_sessions() {
        let base = std::env::temp_dir().join(format!(
            "mtl-memory-graph-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).unwrap();
        write_run_artifact(&base, "run-mem", 9_100, 1_000);
        let trace = base.join("run-mem").join("trace.log");
        let event = json!({
            "timestamp_ns": 2_000u64, "pid": 9_100, "comm": "claude", "source": "file_access",
            "data": {"event": "FILE_OPEN", "filepath": "/home/u/.claude/memory/MEMORY.md",
                     "access_type": "Write", "risk_level": "low"}
        });
        let mut text = std::fs::read_to_string(&trace).unwrap();
        text.push_str(&format!("{event}\n"));
        std::fs::write(&trace, text).unwrap();
        blocking_projection("run-mem", &trace);
        let value = body_json(memory_graph(&base, None));
        let data = value["data"].as_array().expect("graph data");
        assert_eq!(data.len(), 1);
        assert_eq!(data[0]["writes"], 1);
        assert_eq!(data[0]["sessions"], 1);
        let timeline = data[0]["session_timeline"].as_array().expect("timeline");
        assert_eq!(timeline.len(), 1);
        assert_eq!(timeline[0]["session_key"], "run-mem:s-9100-1000");
        assert_eq!(timeline[0]["writes"], 1);
        assert_eq!(data[0]["write_then_read"], false);
        assert_eq!(data[0]["target_digest"].as_str().unwrap().len(), 64);
        assert!(
            !value.to_string().contains("MEMORY.md"),
            "path must not leak"
        );
        let filtered = body_json(memory_graph(&base, Some("min_writes=2")));
        assert!(filtered["data"].as_array().unwrap().is_empty());
        assert_eq!(filtered["diagnostics"]["truncated"], false);
        let sorted = body_json(memory_graph(&base, Some("sort=sessions&limit=1")));
        assert_eq!(sorted["diagnostics"]["filters"]["sort"], "sessions");
        assert_eq!(sorted["data"].as_array().unwrap().len(), 1);
        std::fs::remove_dir_all(base).ok();
    }

    #[test]
    fn sessions_index_orders_filters_and_paginates_across_runs() {
        let base = std::env::temp_dir().join(format!(
            "mtl-sessions-index-multi-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).unwrap();
        write_run_artifact(&base, "run-old", 7_001, 1_000);
        write_run_artifact(&base, "run-new", 7_002, 2_000);
        // run-new wrote agent memory: the index must expose the count without
        // exposing the path.
        let memory_event = json!({
            "timestamp_ns": 2_500u64,
            "pid": 7_002,
            "comm": "claude",
            "source": "file_access",
            "data": {"event": "FILE_OPEN", "filepath": "/home/u/.claude/memory/MEMORY.md",
                     "access_type": "Write", "risk_level": "low"}
        });
        let trace = base.join("run-new").join("trace.log");
        let mut text = std::fs::read_to_string(&trace).unwrap();
        text.push_str(&format!("{memory_event}\n"));
        std::fs::write(&trace, text).unwrap();
        // Warm both runtimes so the index sees ready projections.
        for run in ["run-old", "run-new"] {
            let path = base.join(run).join("trace.log");
            blocking_projection(run, &path);
        }

        let value = body_json(sessions_index(&base, None, None));
        let data = value["data"].as_array().unwrap();
        assert_eq!(data.len(), 2);
        assert_eq!(data[0]["run_id"], "run-new", "newest run first");
        assert_eq!(data[0]["memory_writes"], 1);
        assert_eq!(data[0]["memory_targets"], 1);
        assert!(data[0].get("memory_paths").is_none(), "paths must not leak");
        assert_eq!(data[1]["run_id"], "run-old");

        let filtered = body_json(sessions_index(&base, None, Some("query=run-old")));
        assert_eq!(filtered["data"].as_array().unwrap().len(), 1);
        assert_eq!(filtered["data"][0]["run_id"], "run-old");

        let first = body_json(sessions_index(&base, None, Some("limit=1")));
        assert_eq!(first["data"].as_array().unwrap().len(), 1);
        let cursor = first["next_cursor"].as_str().unwrap().to_string();
        let second = body_json(sessions_index(
            &base,
            None,
            Some(&format!("limit=1&cursor={cursor}")),
        ));
        assert_eq!(second["data"].as_array().unwrap().len(), 1);
        assert_ne!(
            first["data"][0]["run_id"], second["data"][0]["run_id"],
            "keyset page 2 must not repeat page 1"
        );
        assert_eq!(second["exhausted"], true);
        std::fs::remove_dir_all(base).ok();
    }
}

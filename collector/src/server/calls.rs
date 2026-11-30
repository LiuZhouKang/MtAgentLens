// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 eunomia-bpf org.

//! Bounded call-observation snapshots for `/api/runs/:id/calls`.
//!
//! The endpoint reads only the versioned `data.call_observations` annotation
//! from the selected events artifact. Captured request bodies, arguments and
//! headers are never inspected or re-exported: observations are deserialized
//! into the shared DTO and re-serialized from that DTO.

use crate::framework::agents::{AgentRef, ProcessTable, ProfileSet};
use crate::framework::analyzers::call_observation::{CALL_OBSERVATION_SCHEMA, CallObservation};
use http_body_util::Full;
use hyper::body::Bytes;
use hyper::{Response, StatusCode};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;

pub(super) const CALLS_SCHEMA: &str = "mtagentlens.calls/v1";
pub(super) const CALLS_SCOPE: &str = "events_artifact";
pub(super) const MAX_ARTIFACT_BYTES: u64 = 64 * 1024 * 1024;
pub(super) const MAX_LINE_BYTES: usize = 4 * 1024 * 1024;
pub(super) const MAX_OBSERVATIONS: usize = 1000;

#[derive(Serialize)]
pub(super) struct CallsSnapshot {
    pub(super) schema: &'static str,
    pub(super) scope: &'static str,
    pub(super) observations: Vec<CallObservationRow>,
    pub(super) total_observations: u64,
    pub(super) omitted_observations: u64,
    pub(super) incomplete_tail: bool,
    pub(super) rotated_logs_included: bool,
    /// True when process facts were evicted by the bounded table. Agent hints
    /// may then be missing; present only when true so the v1 golden is stable.
    #[serde(default, skip_serializing_if = "is_false")]
    pub(super) process_facts_truncated: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Serialize)]
pub(super) struct CallObservationRow {
    pub(super) id: String,
    pub(super) timestamp_ns: String,
    pub(super) pid: u32,
    pub(super) comm: String,
    pub(super) source: String,
    pub(super) observation: CallObservation,
    /// Documented process-ancestry hint from this artifact's OS facts. Absent
    /// when no profile matched; the field is additive to the v1 row contract.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) agent: Option<AgentRef>,
}

#[derive(Debug)]
pub(super) enum SnapshotError {
    ArtifactTooLarge,
    LineTooLarge { line: usize },
    InvalidArtifact { line: usize, reason: &'static str },
    NotFound,
    Io,
}

/// Serve the bounded snapshot for an already-resolved events artifact.
///
/// `is_live` distinguishes the process's own growing log from an archived
/// run: only a live file may end in a partially written JSON line.
pub(super) async fn serve_calls_artifact(
    events_path: &Path,
    run_id: &str,
    is_live: bool,
) -> Result<Response<Full<Bytes>>, std::convert::Infallible> {
    let path = events_path.to_path_buf();
    let run_id = run_id.to_string();
    let error_run_id = run_id.clone();
    let result =
        tokio::task::spawn_blocking(move || read_calls_snapshot(&path, &run_id, is_live)).await;

    match result {
        Ok(Ok(snapshot)) => Ok(json_response(StatusCode::OK, &snapshot)),
        Ok(Err(err)) => Ok(error_response(&err, events_path, &error_run_id)),
        Err(_) => Ok(error_response(
            &SnapshotError::Io,
            events_path,
            &error_run_id,
        )),
    }
}

/// The events artifact plus its rotated segments, ordered **oldest first**.
///
/// A rotating writer leaves `<artifact>.1` (most recent) through `<artifact>.N`
/// (oldest) beside the current file. Segment numbers are compared numerically,
/// never lexicographically (`.10` sorts before `.2` as text). Bounded probe so a
/// stray file cannot make this scan unbounded.
pub(crate) fn rotated_segments(path: &Path) -> Vec<std::path::PathBuf> {
    const MAX_SEGMENTS: u32 = 64;
    let mut rotated: Vec<(u32, std::path::PathBuf)> = Vec::new();
    for index in 1..=MAX_SEGMENTS {
        let candidate = std::path::PathBuf::from(format!("{}.{}", path.to_string_lossy(), index));
        if candidate.is_file() {
            rotated.push((index, candidate));
        }
    }
    // Higher index = older, so descending index is chronological.
    rotated.sort_by(|left, right| right.0.cmp(&left.0));
    let mut ordered: Vec<std::path::PathBuf> = rotated
        .into_iter()
        .map(|(_, candidate)| candidate)
        .collect();
    if path.is_file() {
        ordered.push(path.to_path_buf());
    }
    ordered
}

pub(super) fn read_calls_snapshot(
    path: &Path,
    run_id: &str,
    is_live: bool,
) -> Result<CallsSnapshot, SnapshotError> {
    // A rotating writer leaves `<artifact>.1..N` (N oldest) next to the current
    // file. Reading only the current file showed an empty snapshot for every
    // long manual capture, because the observations had already rolled over
    // (ADR-0352). Segments are read oldest -> newest so ordering matches the
    // merged event stream.
    let segments = rotated_segments(path);
    if segments.is_empty() {
        return Err(SnapshotError::NotFound);
    }
    let rotated_logs_included = segments.len() > 1;
    let mut observations: VecDeque<CallObservationRow> = VecDeque::with_capacity(MAX_OBSERVATIONS);
    let mut process_table = ProcessTable::new();
    let mut total_observations: u64 = 0;
    let mut omitted_observations: u64 = 0;
    let mut incomplete_tail = false;
    let mut line_number = 0usize;
    let mut line = Vec::new();
    let mut total_bytes: u64 = 0;

    for (segment_index, segment) in segments.iter().enumerate() {
        let is_last_segment = segment_index + 1 == segments.len();
        // Only the current (last) file may end in a partially written line.
        let live_tail = is_live && is_last_segment;
        let file = match std::fs::File::open(segment) {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err(SnapshotError::Io),
        };
        let metadata = file.metadata().map_err(|_| SnapshotError::Io)?;
        total_bytes = total_bytes.saturating_add(metadata.len());
        if total_bytes > MAX_ARTIFACT_BYTES {
            return Err(SnapshotError::ArtifactTooLarge);
        }
        // The `take` limit is one byte over the contract: hitting it proves the
        // file grew past the limit between the metadata check and this read.
        let limited = file.take(MAX_ARTIFACT_BYTES + 1);
        let mut reader = BufReader::new(limited);

        loop {
            line.clear();
            // Bound each line independently; `BufRead::lines` would grow an
            // unbounded String before the limit could be checked.
            let read = {
                let mut bounded = reader
                    .by_ref()
                    .take((MAX_LINE_BYTES as u64).saturating_add(1));
                bounded
                    .read_until(b'\n', &mut line)
                    .map_err(|_| SnapshotError::Io)?
            };
            if read == 0 {
                break;
            }
            line_number += 1;

            let terminated = line.last() == Some(&b'\n');
            if !terminated && line.len() > MAX_LINE_BYTES {
                return Err(SnapshotError::LineTooLarge { line: line_number });
            }

            let content = line.strip_suffix(b"\n").unwrap_or(&line);
            if content.iter().all(u8::is_ascii_whitespace) {
                if live_tail && !terminated && !content.is_empty() {
                    incomplete_tail = true;
                }
                continue;
            }

            let event: Value = match serde_json::from_slice(content) {
                Ok(event) => event,
                Err(_) if live_tail && !terminated => {
                    // A live writer may be in the middle of its final record.
                    incomplete_tail = true;
                    break;
                }
                Err(_) => {
                    return Err(SnapshotError::InvalidArtifact {
                        line: line_number,
                        reason: "event is not valid JSON",
                    });
                }
            };
            if !event.is_object() {
                if live_tail && !terminated {
                    incomplete_tail = true;
                    break;
                }
                return Err(SnapshotError::InvalidArtifact {
                    line: line_number,
                    reason: "event is not a JSON object",
                });
            }

            // Process facts are consumed independently of observation annotations:
            // an artifact can carry either, both, or neither.
            process_table.observe(&event);

            let parsed = match parse_event_observations(&event, line_number) {
                Ok(parsed) => parsed,
                Err(_) if live_tail && !terminated => {
                    // A growing final record is not trusted until its newline
                    // arrives; discard the whole line, not a partial row set.
                    incomplete_tail = true;
                    break;
                }
                Err(err) => return Err(err),
            };
            if let Some(parsed) = parsed {
                let ParsedEvent {
                    timestamp_ns,
                    pid,
                    comm,
                    source,
                    observations: parsed_observations,
                } = parsed;
                for (index, observation) in parsed_observations {
                    total_observations += 1;
                    observations.push_back(CallObservationRow {
                        id: format!("{run_id}:{line_number}:{index}"),
                        timestamp_ns: timestamp_ns.clone(),
                        pid,
                        comm: comm.clone(),
                        source: source.clone(),
                        observation,
                        agent: None,
                    });
                }
                while observations.len() > MAX_OBSERVATIONS {
                    observations.pop_front();
                    omitted_observations += 1;
                }
            }
        }

        if reader.get_ref().limit() == 0 {
            return Err(SnapshotError::ArtifactTooLarge);
        }
    }

    // Resolve only after the whole window was read: an ancestor EXEC may be
    // written after the call event in the merged stream, and a later PID start
    // must not explain an earlier row.
    let profiles = ProfileSet::embedded();
    for row in &mut observations {
        let at_ns = row.timestamp_ns.parse::<u64>().unwrap_or(0);
        row.agent = process_table.resolve(row.pid, &row.comm, at_ns, profiles);
    }

    Ok(CallsSnapshot {
        schema: CALLS_SCHEMA,
        scope: CALLS_SCOPE,
        observations: observations.into_iter().collect(),
        total_observations,
        omitted_observations,
        incomplete_tail,
        rotated_logs_included,
        process_facts_truncated: process_table.is_truncated(),
    })
}

struct ParsedEvent {
    timestamp_ns: String,
    pid: u32,
    comm: String,
    source: String,
    observations: Vec<(usize, CallObservation)>,
}

fn parse_event_observations(
    event: &Value,
    line_number: usize,
) -> Result<Option<ParsedEvent>, SnapshotError> {
    let Some(raw_observations) = event
        .get("data")
        .and_then(|data| data.get("call_observations"))
    else {
        return Ok(None);
    };
    if raw_observations.is_null() {
        return Ok(None);
    }
    let Some(items) = raw_observations.as_array() else {
        return Err(SnapshotError::InvalidArtifact {
            line: line_number,
            reason: "call_observations is not an array",
        });
    };
    if items.is_empty() {
        return Ok(None);
    }
    if items
        .iter()
        .any(|item| item.get("schema").and_then(Value::as_str) != Some(CALL_OBSERVATION_SCHEMA))
    {
        return Err(SnapshotError::InvalidArtifact {
            line: line_number,
            reason: "unsupported call observation schema",
        });
    }

    // Only rows that are actually emitted need canonical event metadata.
    // Legacy events without annotations remain a successful empty snapshot.
    let timestamp_ns = event.get("timestamp_ns").and_then(Value::as_u64).ok_or(
        SnapshotError::InvalidArtifact {
            line: line_number,
            reason: "missing or invalid event timestamp_ns",
        },
    )?;
    let pid = event
        .get("pid")
        .and_then(Value::as_u64)
        .and_then(|pid| u32::try_from(pid).ok())
        .ok_or(SnapshotError::InvalidArtifact {
            line: line_number,
            reason: "missing or invalid event pid",
        })?;
    let comm = event
        .get("comm")
        .and_then(Value::as_str)
        .ok_or(SnapshotError::InvalidArtifact {
            line: line_number,
            reason: "missing or invalid event comm",
        })?;
    let source =
        event
            .get("source")
            .and_then(Value::as_str)
            .ok_or(SnapshotError::InvalidArtifact {
                line: line_number,
                reason: "missing or invalid event source",
            })?;

    let mut observations = Vec::new();
    for (index, item) in items.iter().enumerate() {
        // Deserialize through the shared DTO: any fields the DTO does not
        // model (body, arguments, headers, credentials) are dropped here.
        let observation: CallObservation =
            serde_json::from_value(item.clone()).map_err(|_| SnapshotError::InvalidArtifact {
                line: line_number,
                reason: "call observation does not match its schema",
            })?;
        observations.push((index, observation));
    }

    Ok(Some(ParsedEvent {
        timestamp_ns: timestamp_ns.to_string(),
        pid,
        comm: comm.to_string(),
        source: source.to_string(),
        observations,
    }))
}

fn artifact_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("events_artifact")
        .to_string()
}

fn error_response(err: &SnapshotError, events_path: &Path, run_id: &str) -> Response<Full<Bytes>> {
    let artifact = artifact_name(events_path);
    match err {
        SnapshotError::NotFound => json_response(
            StatusCode::NOT_FOUND,
            &json!({
                "error": "artifact_unavailable",
                "run_id": run_id,
                "artifact": "events",
            }),
        ),
        SnapshotError::ArtifactTooLarge => error_json(
            StatusCode::PAYLOAD_TOO_LARGE,
            "calls_artifact_too_large",
            "events artifact exceeds the 64 MiB limit",
            json!({ "artifact": artifact }),
        ),
        SnapshotError::LineTooLarge { line } => error_json(
            StatusCode::PAYLOAD_TOO_LARGE,
            "calls_artifact_line_too_large",
            "events artifact line exceeds the 4 MiB limit",
            json!({ "artifact": artifact, "line": line }),
        ),
        SnapshotError::InvalidArtifact { line, reason } => error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            "invalid_events_artifact",
            "failed to parse events artifact for call observations",
            json!({ "artifact": artifact, "line": line, "reason": reason }),
        ),
        SnapshotError::Io => error_json(
            StatusCode::INTERNAL_SERVER_ERROR,
            "calls_artifact_read_failed",
            "failed to read events artifact",
            json!({ "artifact": artifact }),
        ),
    }
}

fn error_json(
    status: StatusCode,
    error: &str,
    message: &str,
    details: Value,
) -> Response<Full<Bytes>> {
    json_response(
        status,
        &json!({
            "error": error,
            "message": message,
            "details": details,
        }),
    )
}

fn json_response<T: Serialize>(status: StatusCode, value: &T) -> Response<Full<Bytes>> {
    let body = serde_json::to_vec(value).unwrap_or_else(|_| {
        br#"{"error":"calls_serialization_failed","message":"failed to serialize calls snapshot"}"#
            .to_vec()
    });
    Response::builder()
        .status(status)
        .header("Content-Type", "application/json")
        .body(Full::new(Bytes::from(body)))
        .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::{Path, PathBuf};
    use tempfile::TempDir;

    /// Observation clock (epoch ns), anchored above the machine's boot time.
    /// The producer reports `timestamp_ns` as epoch ns but `start_time_ns` as
    /// nanoseconds since boot, so fixtures must not conflate the two clocks.
    fn ts() -> u64 {
        boot_ns() + 100_000_000_000
    }

    fn boot_ns() -> u64 {
        crate::framework::core::timestamp::get_boot_time_ns()
    }

    /// Convert an epoch-ns intent into the boot-clock value the producer emits.
    fn as_boot_ns(epoch_ns: u64) -> u64 {
        epoch_ns.saturating_sub(boot_ns())
    }

    fn temp_file(name: &str, content: &[u8]) -> (TempDir, PathBuf) {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(name);
        std::fs::write(&path, content).unwrap();
        (dir, path)
    }

    fn observation() -> Value {
        json!({
            "schema": "mtagentlens.call-observation/v1",
            "protocol": "anthropic",
            "kind": "llm_response",
            "status": "completed",
            "model": "synthetic-model",
            "operation": "generate",
            "response_id": "synthetic-response",
            "rpc_id": null,
            "input_tokens": 10,
            "output_tokens": 2,
            "cache_creation_input_tokens": null,
            "cache_read_input_tokens": null,
            "tool_names": ["Read"],
            "finish_reasons": ["tool_use"],
            "streaming": false,
            "latency_ns": null,
            "ttft_ns": null
        })
    }

    /// Fixed epoch-ns value pinned by the cross-language golden fixture
    /// (`tests/fixtures/call_observation_v1.json`). Observation-only events do
    /// not carry a kernel boot timestamp, so they must stay independent of the
    /// machine's boot time.
    const GOLDEN_TS: u64 = 1_700_000_000_000_000_000;

    fn event(observations: &[Value]) -> Value {
        json!({
            "timestamp_ns": GOLDEN_TS,
            "pid": 42,
            "comm": "synthetic-agent",
            "source": "http_parser",
            "data": { "call_observations": observations }
        })
    }

    fn line(value: &Value) -> String {
        serde_json::to_string(value).unwrap()
    }

    fn read(path: &Path, is_live: bool) -> Result<CallsSnapshot, SnapshotError> {
        read_calls_snapshot(path, "run", is_live)
    }

    #[test]
    fn artifact_snapshot_matches_the_shared_cross_language_golden() {
        let golden: Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/call_observation_v1.json"
        ))
        .unwrap();
        let (_dir, path) = temp_file(
            "golden.log",
            format!(
                "{}\n",
                line(&event(&[golden["observations"][0]["observation"].clone()]))
            )
            .as_bytes(),
        );
        let snapshot = read(&path, false).unwrap();
        assert_eq!(serde_json::to_value(snapshot).unwrap(), golden);
    }

    /// Rotated segments are read oldest -> newest so a long capture whose
    /// observations already rolled over still yields a complete snapshot
    /// (ADR-0352). Segment numbers are compared numerically, not as text.
    #[test]
    fn rotated_segments_are_read_oldest_first() {
        let body = format!("{}\n", line(&event(&[observation()])));
        let (_dir, path) = temp_file("trace.log", body.as_bytes());
        let segment = |index: u32| std::path::PathBuf::from(format!("{}.{index}", path.display()));
        // `.2` is the oldest, `.1` newer, the base file newest.
        std::fs::write(segment(2), body.as_bytes()).unwrap();
        std::fs::write(segment(1), body.as_bytes()).unwrap();

        let snapshot = read(&path, false).unwrap();
        assert!(snapshot.rotated_logs_included);
        assert_eq!(snapshot.total_observations, 3);
        // Line numbers continue across segments so ids stay unique.
        let ids: Vec<&str> = snapshot
            .observations
            .iter()
            .map(|row| row.id.as_str())
            .collect();
        assert_eq!(ids, vec!["run:1:0", "run:2:0", "run:3:0"]);
    }

    #[test]
    fn empty_and_legacy_events_have_no_observations() {
        let (_dir, path) = temp_file("empty.log", b"");
        let snapshot = read(&path, false).unwrap();
        assert_eq!(snapshot.schema, CALLS_SCHEMA);
        assert_eq!(snapshot.scope, CALLS_SCOPE);
        assert!(snapshot.observations.is_empty());
        assert_eq!(snapshot.total_observations, 0);
        assert_eq!(snapshot.omitted_observations, 0);
        assert!(!snapshot.incomplete_tail);
        assert!(!snapshot.rotated_logs_included);

        let legacy = json!({
            "timestamp_ns": ts(),
            "pid": 42,
            "comm": "synthetic-agent",
            "source": "process",
            "data": { "event": "PROCESS_SNAPSHOT" }
        });
        let (_dir, path) = temp_file("legacy.log", format!("{}\n", line(&legacy)).as_bytes());
        let snapshot = read(&path, false).unwrap();
        assert!(snapshot.observations.is_empty());
        assert_eq!(snapshot.total_observations, 0);
    }

    #[test]
    fn numeric_timestamp_is_preserved_as_a_decimal_string() {
        let (_dir, path) = temp_file(
            "one.log",
            format!("{}\n", line(&event(&[observation()]))).as_bytes(),
        );
        let snapshot = read(&path, false).unwrap();
        assert_eq!(snapshot.observations.len(), 1);
        assert_eq!(snapshot.observations[0].timestamp_ns, GOLDEN_TS.to_string());
        assert_eq!(snapshot.observations[0].pid, 42);
        assert_eq!(snapshot.observations[0].id, "run:1:0");

        let serialized = serde_json::to_value(&snapshot).unwrap();
        assert_eq!(
            serialized["observations"][0]["timestamp_ns"],
            json!(GOLDEN_TS.to_string())
        );
    }

    #[test]
    fn malformed_middle_line_is_never_skipped() {
        let good = line(&event(&[observation()]));
        let raw = format!("{good}\n{{not-json}}\n{good}\n");
        let (_dir, path) = temp_file("bad-middle.log", raw.as_bytes());
        match read(&path, false) {
            Err(SnapshotError::InvalidArtifact { line, .. }) => assert_eq!(line, 2),
            other => panic!("expected invalid artifact at line 2, got {:?}", other.err()),
        }

        let (_dir, path) = temp_file("scalar.log", b"\"not-an-event\"\n");
        match read(&path, false) {
            Err(SnapshotError::InvalidArtifact { line, .. }) => assert_eq!(line, 1),
            other => panic!(
                "expected non-object event to be invalid, got {:?}",
                other.err()
            ),
        }
    }

    #[test]
    fn live_incomplete_tail_is_marked_and_archive_rejects_it() {
        let good = line(&event(&[observation()]));
        let raw = format!("{good}\n{{\"timestamp_ns\":{},\"pid\":42", ts());
        let (_dir, path) = temp_file("growing.log", raw.as_bytes());

        let live = read(&path, true).unwrap();
        assert!(live.incomplete_tail);
        assert_eq!(live.observations.len(), 1);
        assert_eq!(live.total_observations, 1);

        match read(&path, false) {
            Err(SnapshotError::InvalidArtifact { line, .. }) => assert_eq!(line, 2),
            other => panic!(
                "expected archived tail to be invalid, got {:?}",
                other.err()
            ),
        }
    }

    #[test]
    fn live_incomplete_event_discards_all_rows_from_the_partial_line() {
        let good = line(&event(&[observation()]));
        let mut broken = observation();
        broken.as_object_mut().unwrap().remove("protocol");
        let partial = line(&event(&[observation(), broken]));
        let raw = format!("{good}\n{partial}");
        let (_dir, path) = temp_file("partial-event.log", raw.as_bytes());

        let live = read(&path, true).unwrap();
        assert!(live.incomplete_tail);
        assert_eq!(live.observations.len(), 1);
        assert_eq!(live.total_observations, 1);

        match read(&path, false) {
            Err(SnapshotError::InvalidArtifact { line, .. }) => assert_eq!(line, 2),
            other => panic!(
                "expected archived tail to be invalid, got {:?}",
                other.err()
            ),
        }
    }

    #[test]
    fn complete_final_json_without_newline_parses() {
        let raw = line(&event(&[observation()]));
        let (_dir, path) = temp_file("no-newline.log", raw.as_bytes());

        for is_live in [true, false] {
            let snapshot = read(&path, is_live).unwrap();
            assert!(!snapshot.incomplete_tail);
            assert_eq!(snapshot.observations.len(), 1);
        }
    }

    #[test]
    fn only_the_latest_thousand_observations_are_retained() {
        let mut raw = String::new();
        for _ in 0..1005 {
            raw.push_str(&line(&event(&[observation()])));
            raw.push('\n');
        }
        let (_dir, path) = temp_file("bounded.log", raw.as_bytes());

        let snapshot = read(&path, false).unwrap();
        assert_eq!(snapshot.observations.len(), MAX_OBSERVATIONS);
        assert_eq!(snapshot.total_observations, 1005);
        assert_eq!(snapshot.omitted_observations, 5);
        assert_eq!(snapshot.observations[0].id, "run:6:0");
        assert_eq!(snapshot.observations[MAX_OBSERVATIONS - 1].id, "run:1005:0");
    }

    #[test]
    fn sparse_files_beyond_the_file_limit_are_rejected() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("huge.log");
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(MAX_ARTIFACT_BYTES + 1).unwrap();
        match read(&path, false) {
            Err(SnapshotError::ArtifactTooLarge) => {}
            other => panic!("expected artifact too large, got {:?}", other.err()),
        }
    }

    #[test]
    fn sparse_lines_beyond_the_line_limit_are_rejected() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("long-line.log");
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(MAX_LINE_BYTES as u64 + 1).unwrap();
        match read(&path, false) {
            Err(SnapshotError::LineTooLarge { line }) => assert_eq!(line, 1),
            other => panic!("expected line too large, got {:?}", other.err()),
        }
    }

    #[test]
    fn shared_dto_strips_unknown_payload_fields() {
        let mut observation = observation();
        observation["body"] = json!("SECRET BODY");
        observation["arguments"] = json!({ "token": "SECRET ARGUMENT" });
        observation["headers"] = json!({ "authorization": "SECRET HEADER" });
        observation["authorization"] = json!("Bearer SECRET");
        let (_dir, path) = temp_file(
            "payload.log",
            format!("{}\n", line(&event(&[observation]))).as_bytes(),
        );

        let snapshot = read(&path, false).unwrap();
        let serialized = serde_json::to_value(&snapshot).unwrap();
        let exported = &serialized["observations"][0]["observation"];
        for forbidden in ["body", "arguments", "headers", "authorization"] {
            assert!(
                exported.get(forbidden).is_none(),
                "unknown field {forbidden} must not be exported"
            );
        }
        assert_eq!(exported["schema"], "mtagentlens.call-observation/v1");
        assert_eq!(exported["protocol"], "anthropic");
        assert_eq!(exported["input_tokens"], 10);
        assert_eq!(exported["tool_names"], json!(["Read"]));
    }

    #[test]
    fn invalid_event_metadata_is_rejected_only_when_observations_are_exported() {
        let mut negative_pid = event(&[observation()]);
        negative_pid["pid"] = json!(-1);
        let (_dir, path) = temp_file(
            "negative-pid.log",
            format!("{}\n", line(&negative_pid)).as_bytes(),
        );
        match read(&path, false) {
            Err(SnapshotError::InvalidArtifact { line, .. }) => assert_eq!(line, 1),
            other => panic!("expected invalid pid, got {:?}", other.err()),
        }

        let mut negative_timestamp = event(&[observation()]);
        negative_timestamp["timestamp_ns"] = json!(-1);
        let (_dir, path) = temp_file(
            "negative-ts.log",
            format!("{}\n", line(&negative_timestamp)).as_bytes(),
        );
        match read(&path, false) {
            Err(SnapshotError::InvalidArtifact { line, .. }) => assert_eq!(line, 1),
            other => panic!("expected invalid timestamp, got {:?}", other.err()),
        }

        let mut legacy = json!({ "pid": -1, "timestamp_ns": -1 });
        legacy["data"] = json!({ "event": "PROCESS_SNAPSHOT" });
        let (_dir, path) = temp_file(
            "legacy-invalid.log",
            format!("{}\n", line(&legacy)).as_bytes(),
        );
        assert!(read(&path, false).unwrap().observations.is_empty());
    }

    #[test]
    fn mismatched_observation_schema_is_unavailable_instead_of_empty() {
        let mut other_schema = observation();
        other_schema["schema"] = json!("mtagentlens.call-observation/v2");
        let (_dir, path) = temp_file(
            "schema-v2.log",
            format!("{}\n", line(&event(&[other_schema]))).as_bytes(),
        );
        assert!(
            matches!(
                read(&path, false),
                Err(SnapshotError::InvalidArtifact { .. })
            ),
            "unsupported observations must not look like zero observations"
        );
    }

    #[test]
    fn malformed_matching_observation_is_an_invalid_artifact() {
        let mut broken = observation();
        broken.as_object_mut().unwrap().remove("protocol");
        let (_dir, path) = temp_file(
            "broken-observation.log",
            format!("{}\n", line(&event(&[broken]))).as_bytes(),
        );
        match read(&path, false) {
            Err(SnapshotError::InvalidArtifact { line, .. }) => assert_eq!(line, 1),
            other => panic!("expected invalid observation, got {:?}", other.err()),
        }
    }

    fn event_for(pid: u32, comm: &str, observations: &[Value]) -> Value {
        json!({
            "timestamp_ns": ts(),
            "pid": pid,
            "comm": comm,
            "source": "http_parser",
            "data": { "call_observations": observations }
        })
    }

    fn exec_event(pid: u32, ppid: u32, comm: &str, filename: &str, start_ns: u64) -> Value {
        // `start_ns` is an epoch-ns intent; the producer emits the kernel boot
        // clock for `start_time_ns`, so convert it here.
        json!({
            "timestamp_ns": start_ns,
            "pid": pid,
            "comm": comm,
            "source": "process",
            "data": {
                "event": "EXEC",
                "pid": pid,
                "ppid": ppid,
                "comm": comm,
                "filename": filename,
                "full_command": format!("{filename} run"),
                "start_time_ns": as_boot_ns(start_ns)
            }
        })
    }

    #[test]
    fn ancestor_process_resolves_the_agent_hint_for_a_call_row() {
        let (_dir, path) = temp_file(
            "agent-ancestor.log",
            format!(
                "{}\n{}\n{}\n",
                line(&exec_event(
                    100,
                    1,
                    "claude",
                    "/usr/local/bin/claude",
                    ts() - 10_000
                )),
                line(&exec_event(200, 100, "node", "/usr/bin/node", ts() - 9_000)),
                line(&event_for(200, "node", &[observation()]))
            )
            .as_bytes(),
        );
        let snapshot = read(&path, false).unwrap();
        assert_eq!(snapshot.observations.len(), 1);
        let agent = snapshot.observations[0].agent.as_ref().unwrap();
        assert_eq!(agent.id, "claude_code");
        assert_eq!(
            agent.basis,
            crate::framework::agents::MatchBasis::AncestorExec
        );
        assert_eq!(agent.depth, 1);
    }

    #[test]
    fn direct_executable_match_uses_own_exec_basis() {
        let (_dir, path) = temp_file(
            "agent-direct.log",
            format!(
                "{}\n{}\n",
                line(&exec_event(
                    42,
                    1,
                    "claude",
                    "/usr/local/bin/claude",
                    ts() - 10_000
                )),
                line(&event_for(42, "node", &[observation()]))
            )
            .as_bytes(),
        );
        let snapshot = read(&path, false).unwrap();
        let agent = snapshot.observations[0].agent.as_ref().unwrap();
        assert_eq!(agent.id, "claude_code");
        assert_eq!(agent.basis, crate::framework::agents::MatchBasis::OwnExec);
        assert_eq!(agent.depth, 0);
    }

    #[test]
    fn unknown_process_keeps_the_agent_field_absent() {
        let (_dir, path) = temp_file(
            "agent-unknown.log",
            format!("{}\n", line(&event(&[observation()]))).as_bytes(),
        );
        let snapshot = read(&path, false).unwrap();
        assert!(snapshot.observations[0].agent.is_none());
        let value = serde_json::to_value(&snapshot).unwrap();
        assert!(
            value["observations"][0].get("agent").is_none(),
            "unknown agents must not be invented"
        );
    }

    #[test]
    fn a_later_process_start_cannot_explain_an_earlier_row() {
        let (_dir, path) = temp_file(
            "agent-pid-reuse.log",
            format!(
                "{}\n{}\n",
                line(&event(&[observation()])),
                line(&exec_event(
                    42,
                    1,
                    "claude",
                    "/usr/local/bin/claude",
                    ts() + 10_000
                ))
            )
            .as_bytes(),
        );
        let snapshot = read(&path, false).unwrap();
        assert!(snapshot.observations[0].agent.is_none());
    }

    #[test]
    fn truncated_process_facts_are_reported_to_clients() {
        let mut lines = String::new();
        for generation in 0..9u64 {
            lines.push_str(&line(&exec_event(
                42,
                1,
                "node",
                "/usr/bin/node",
                ts() - 20_000 + generation * 100,
            )));
            lines.push('\n');
        }
        lines.push_str(&line(&event(&[observation()])));
        lines.push('\n');
        let (_dir, path) = temp_file("truncated-facts.log", lines.as_bytes());
        let snapshot = read(&path, false).unwrap();
        assert!(snapshot.process_facts_truncated);
        let value = serde_json::to_value(&snapshot).unwrap();
        assert_eq!(value["process_facts_truncated"], true);
    }

    #[tokio::test]
    async fn error_responses_omit_paths_and_payload_content() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("credential-bearing.log");
        std::fs::write(
            &path,
            b"{\"authorization\":\"SECRET-TOKEN\",\"body\":\"SECRET-BODY\"",
        )
        .unwrap();

        let response = serve_calls_artifact(&path, "run", false).await.unwrap();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let bytes = http_body_util::BodyExt::collect(response.into_body())
            .await
            .unwrap()
            .to_bytes();
        let text = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(!text.contains("SECRET-TOKEN"));
        assert!(!text.contains("SECRET-BODY"));
        assert!(!text.contains(&dir.path().to_string_lossy().to_string()));
        assert!(text.contains("invalid_events_artifact"));
    }

    #[tokio::test]
    async fn missing_artifact_is_not_found() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("missing.log");

        let response = serve_calls_artifact(&path, "run", false).await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        let bytes = http_body_util::BodyExt::collect(response.into_body())
            .await
            .unwrap()
            .to_bytes();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["error"], "artifact_unavailable");
        assert_eq!(body["run_id"], "run");
        assert_eq!(body["artifact"], "events");
    }
}

// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! JSONL artifact ingest primitives shared by the batch projector and the
//! incremental [`super::runtime::TelemetryRuntime`] tailer.
//!
//! Two invariants matter here:
//!
//! 1. **Complete lines only.** A partly written tail line is never committed,
//!    so a reader can never observe half an event.
//! 2. **Tail window, not head window.** `MAX_EVENTS` / `MAX_BYTES` bound the
//!    *most recent* events. Live recordings overflow at the head; dropping the
//!    newest events would make the live view lie about the present.
//!
//! The helpers allocate at most `MAX_LINE` bytes per line even when the
//! artifact holds a pathological multi-gigabyte single line.

use super::model::Diagnostics;
use serde_json::Value;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Seek, SeekFrom};
use std::path::Path;

/// Bytes of event lines retained in the projection window.
pub(crate) const MAX_BYTES: u64 = 64 * 1024 * 1024;
/// Largest single JSONL line accepted. Longer lines are skipped and counted.
pub(crate) const MAX_LINE: usize = 4 * 1024 * 1024;
/// Events retained in the projection window (most recent).
pub(crate) const MAX_EVENTS: usize = 20_000;

/// One parsed artifact line retained in the tail window.
#[derive(Debug, Clone)]
pub(crate) struct EventRecord {
    pub(crate) seq: u64,
    pub(crate) timestamp_ns: u64,
    pub(crate) pid: u32,
    pub(crate) comm: String,
    pub(crate) source: String,
    pub(crate) data: Value,
    /// Original line length in bytes (including `\n` when present); lets the
    /// byte window be enforced without re-serializing the event.
    pub(crate) line_bytes: usize,
}

/// Parse one complete, non-blank JSONL line.
pub(crate) fn parse_event_line(line: &[u8], seq: u64) -> Result<EventRecord, ()> {
    let value: Value = serde_json::from_slice(line).map_err(|_| ())?;
    let object = value.as_object().ok_or(())?;
    let timestamp_ns = object
        .get("timestamp_ns")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let pid = object
        .get("pid")
        .and_then(Value::as_u64)
        .and_then(|pid| u32::try_from(pid).ok())
        .unwrap_or(0);
    let comm = object
        .get("comm")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let source = object
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    Ok(EventRecord {
        seq,
        timestamp_ns,
        pid,
        comm,
        source,
        data: value,
        line_bytes: line.len(),
    })
}

/// Outcome of one capped line read. `bytes` is always the number of bytes
/// consumed from the reader, including the newline when present.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineStatus {
    /// Clean EOF with no buffered bytes.
    Eof,
    /// A line terminated by `\n`.
    Complete,
    /// EOF with a trailing line that has no `\n` yet (a writer may still be
    /// appending to it).
    Incomplete,
    /// A line longer than [`MAX_LINE`]; its bytes were consumed but the content
    /// was dropped.
    TooLong,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LineRead {
    pub(crate) status: LineStatus,
    pub(crate) bytes: usize,
}

/// Read one line while never buffering more than `MAX_LINE` bytes.
pub(crate) fn read_line_capped<R: BufRead>(
    reader: &mut R,
    line: &mut Vec<u8>,
) -> io::Result<LineRead> {
    line.clear();
    let mut total = 0usize;
    let mut too_long = false;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            let status = if too_long {
                LineStatus::TooLong
            } else if total == 0 {
                LineStatus::Eof
            } else {
                LineStatus::Incomplete
            };
            return Ok(LineRead {
                status,
                bytes: total,
            });
        }
        let newline = available.iter().position(|byte| *byte == b'\n');
        let (chunk_len, has_newline) = match newline {
            Some(position) => (position + 1, true),
            None => (available.len(), false),
        };
        total += chunk_len;
        if !too_long {
            if line.len() + chunk_len > MAX_LINE {
                // Drop the partial content; keep consuming so the next call
                // starts on a line boundary.
                too_long = true;
                line.clear();
            } else {
                line.extend_from_slice(&available[..chunk_len]);
            }
        }
        reader.consume(chunk_len);
        if has_newline {
            return Ok(LineRead {
                status: if too_long {
                    LineStatus::TooLong
                } else {
                    LineStatus::Complete
                },
                bytes: total,
            });
        }
    }
}

/// Bounded sliding window over the most recent parsed events.
#[derive(Debug, Default)]
pub(crate) struct TailWindow {
    events: VecDeque<EventRecord>,
    retained_bytes: usize,
    /// True when at least one event was dropped from the head of the window.
    pub(crate) truncated: bool,
}

impl TailWindow {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Append one parsed event and drop the oldest events until both bounds
    /// hold. The newest event is always retained, even when its own line
    /// exceeds the byte budget.
    pub(crate) fn push(&mut self, event: EventRecord) {
        self.retained_bytes += event.line_bytes;
        self.events.push_back(event);
        self.trim();
    }

    fn trim(&mut self) {
        while self.events.len() > MAX_EVENTS
            || (self.retained_bytes > MAX_BYTES as usize && self.events.len() > 1)
        {
            let Some(dropped) = self.events.pop_front() else {
                break;
            };
            self.retained_bytes = self.retained_bytes.saturating_sub(dropped.line_bytes);
            self.truncated = true;
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.events.len()
    }

    fn timestamp_bounds(&self) -> Option<(u64, u64)> {
        let mut timestamps = self.events.iter().map(|event| event.timestamp_ns);
        let first = timestamps.next()?;
        Some(timestamps.fold((first, first), |(start, end), ts| {
            (start.min(ts), end.max(ts))
        }))
    }

    /// Contiguous slice of the window. Mutably borrows so `VecDeque` can be
    /// made contiguous lazily (only one allocation when it is not).
    pub(crate) fn slice(&mut self) -> &[EventRecord] {
        self.events.make_contiguous()
    }

    pub(crate) fn into_vec(self) -> Vec<EventRecord> {
        self.events.into()
    }
}

/// Result of a full artifact read (batch oracle path).
pub(crate) struct ArtifactRead {
    pub(crate) events: Vec<EventRecord>,
    pub(crate) diagnostics: Diagnostics,
}

/// Read the newest events of `path` into a tail window.
///
/// This is the batch oracle implementation: it must stay semantically equal to
/// the incremental tailer on the same artifact (see
/// `runtime::tests::incremental_matches_batch`).
pub(crate) fn read_artifact_tail(path: &Path) -> ArtifactRead {
    let mut diagnostics = Diagnostics::default();
    let mut window = TailWindow::new();
    let file = match File::open(path) {
        Ok(file) => file,
        Err(_) => {
            return ArtifactRead {
                events: Vec::new(),
                diagnostics,
            };
        }
    };
    let file_len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    let mut reader = BufReader::new(file);
    if file_len > MAX_BYTES {
        // Seek into the tail window and discard the (possibly partial) first
        // line so parsing starts on a line boundary.
        diagnostics.window_truncated = true;
        if reader.seek(SeekFrom::Start(file_len - MAX_BYTES)).is_err() {
            return ArtifactRead {
                events: Vec::new(),
                diagnostics,
            };
        }
        let mut discard = Vec::new();
        let _ = read_line_capped(&mut reader, &mut discard);
    }

    let mut line = Vec::new();
    let mut seq = 0u64;
    loop {
        let read = match read_line_capped(&mut reader, &mut line) {
            Ok(read) => read,
            Err(_) => {
                diagnostics.line_errors += 1;
                break;
            }
        };
        let process = matches!(read.status, LineStatus::Complete | LineStatus::Incomplete);
        if matches!(read.status, LineStatus::TooLong) {
            diagnostics.line_errors += 1;
            continue;
        }
        if !process {
            break;
        }
        if !line.iter().all(u8::is_ascii_whitespace) {
            match parse_event_line(&line, seq) {
                Ok(event) => {
                    seq += 1;
                    window.push(event);
                }
                Err(()) => diagnostics.line_errors += 1,
            }
        }
        if read.status == LineStatus::Incomplete {
            break;
        }
    }

    finish_window_diagnostics(&mut diagnostics, &window);
    ArtifactRead {
        events: window.into_vec(),
        diagnostics,
    }
}

/// Fold window bounding facts into the shared diagnostics.
pub(crate) fn finish_window_diagnostics(diagnostics: &mut Diagnostics, window: &TailWindow) {
    diagnostics.window_truncated |= window.truncated;
    diagnostics.truncated = diagnostics.window_truncated;
    let bounds = window.timestamp_bounds();
    diagnostics.window_start_ns = bounds.map(|(start, _)| start);
    diagnostics.window_end_ns = bounds.map(|(_, end)| end);
}

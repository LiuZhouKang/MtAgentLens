// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Production telemetry runtime: one tailer per artifact, immutable snapshots.
//!
//! `project_events` rebuilds the whole world from a file on every call. This
//! module is the single-writer replacement described by ADR-0023:
//!
//! - a **tailer thread** stat()s the artifact by `(dev, ino, len, mtime_ns)`,
//!   keeps a byte offset checkpoint and only commits complete lines; rotation
//!   (`dev`/`ino` change) or truncation resets the window and bumps a
//!   generation counter;
//! - an **incremental projector** owns the retained event window and
//!   materializes a [`ProjectionSnapshot`] in the same thread (single writer);
//! - readers take an `Arc<ProjectionSnapshot>` from an `RwLock` and never touch
//!   the artifact or block on projection. Cold readers get an explicit
//!   `warming` status instead of a multi-second request.
//!
//! The projection itself is the same pure function as the batch oracle
//! ([`super::projection::project_records`]) applied to the incremental window.
//! That trades CPU on *new* events for exact semantic equality with the batch
//! projector; it is the only way to keep the frozen API contract provably
//! identical while the data structures are still whole-run objects.
//!
//! Deliberately not implemented here (reported as a follow-up risk): a
//! persistent SQLite checkpoint. A restart re-reads from offset 0, which is
//! always correct — only the cold cost is repeated.

use super::ingest::{
    LineStatus, MAX_BYTES, TailWindow, finish_window_diagnostics, parse_event_line,
    read_line_capped,
};
use super::model::Diagnostics;
use super::projection::{ProjectedRun, empty_projection, project_records};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

/// Poll cadence and projection debounce. Tests shorten these through
/// [`RuntimeConfig`]; production values keep the HTTP path hot without
/// spending the whole CPU budget on re-materialization.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RuntimeConfig {
    pub(crate) poll_interval: Duration,
    pub(crate) project_interval: Duration,
    /// How long a trailing line without `\n` must stay unchanged before it is
    /// accepted as a complete line (sealed/archived artifacts).
    pub(crate) trailing_settle: Duration,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            poll_interval: Duration::from_millis(env_u64("MTL_TELEMETRY_POLL_MS", 100)),
            project_interval: Duration::from_millis(env_u64("MTL_TELEMETRY_PROJECT_MS", 300)),
            trailing_settle: Duration::from_millis(env_u64(
                "MTL_TELEMETRY_TRAILING_SETTLE_MS",
                1_500,
            )),
        }
    }
}

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .filter(|value| *value > 0)
        .unwrap_or(default)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileFingerprint {
    dev: u64,
    ino: u64,
    len: u64,
    mtime_ns: i128,
}

impl FileFingerprint {
    #[cfg(unix)]
    fn of(metadata: &std::fs::Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self {
            dev: metadata.dev(),
            ino: metadata.ino(),
            len: metadata.len(),
            mtime_ns: i128::from(metadata.mtime()) * 1_000_000_000
                + i128::from(metadata.mtime_nsec()),
        }
    }

    #[cfg(not(unix))]
    fn of(metadata: &std::fs::Metadata) -> Self {
        let mtime_ns = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|duration| i128::try_from(duration.as_nanos()).ok())
            .unwrap_or(0);
        Self {
            dev: 0,
            ino: 0,
            len: metadata.len(),
            mtime_ns,
        }
    }
}

/// One published, immutable read model.
#[derive(Debug)]
pub(crate) struct ProjectionSnapshot {
    pub(crate) projected: Arc<ProjectedRun>,
    pub(crate) version: u64,
    pub(crate) generation: u64,
    pub(crate) prepared_at: Instant,
    pub(crate) events: u64,
    pub(crate) lag_bytes: u64,
}

/// Cheap, atomic view of a runtime used by `/metrics` and `/ready`.
#[derive(Debug, Clone, Default)]
pub(crate) struct RuntimeStatus {
    pub(crate) warming: bool,
    pub(crate) sealed: bool,
    pub(crate) snapshot_version: u64,
    pub(crate) generation: u64,
    pub(crate) snapshot_age_seconds: u64,
    pub(crate) events: u64,
    pub(crate) lag_bytes: u64,
    pub(crate) window_truncated: bool,
    pub(crate) materializations: u64,
    pub(crate) materialize_micros: u64,
    pub(crate) max_materialize_micros: u64,
    pub(crate) rotations: u64,
    pub(crate) line_errors: u64,
    pub(crate) snapshot_reads: u64,
    pub(crate) warming_hits: u64,
    pub(crate) events_ingested: u64,
}

/// Result of a read-path request: a snapshot, or an explicit warming state.
pub(crate) enum ProjectionStatus {
    Ready(Arc<ProjectedRun>),
    Warming(RuntimeStatus),
}

#[derive(Default)]
struct Counters {
    events_ingested: AtomicU64,
    materializations: AtomicU64,
    materialize_micros: AtomicU64,
    max_materialize_micros: AtomicU64,
    rotations: AtomicU64,
    line_errors: AtomicU64,
    tail_events: AtomicU64,
    lag_bytes: AtomicU64,
    window_truncated: AtomicU64,
    sealed: AtomicU64,
    snapshot_reads: AtomicU64,
    warming_hits: AtomicU64,
}

/// One artifact tailer + incremental projector.
pub(crate) struct TelemetryRuntime {
    run_id: String,
    path: PathBuf,
    stop: Arc<AtomicBool>,
    snapshot: Arc<RwLock<Option<Arc<ProjectionSnapshot>>>>,
    ready: Arc<(Mutex<bool>, Condvar)>,
    counters: Arc<Counters>,
    handle: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl TelemetryRuntime {
    pub(crate) fn start(run_id: &str, path: &Path) -> Arc<Self> {
        Self::start_with_config(run_id, path, RuntimeConfig::default())
    }

    pub(crate) fn start_with_config(run_id: &str, path: &Path, config: RuntimeConfig) -> Arc<Self> {
        let runtime = Arc::new(Self {
            run_id: run_id.to_string(),
            path: path.to_path_buf(),
            stop: Arc::new(AtomicBool::new(false)),
            snapshot: Arc::new(RwLock::new(None)),
            ready: Arc::new((Mutex::new(false), Condvar::new())),
            counters: Arc::new(Counters::default()),
            handle: Mutex::new(None),
        });
        let stop = Arc::clone(&runtime.stop);
        let snapshot = Arc::clone(&runtime.snapshot);
        let ready = Arc::clone(&runtime.ready);
        let counters = Arc::clone(&runtime.counters);
        let run_id_owned = runtime.run_id.clone();
        let path_owned = runtime.path.clone();
        let thread = std::thread::Builder::new()
            .name(format!("mtl-telemetry-{}", sanitize_thread_name(run_id)))
            .spawn(move || {
                tailer_loop(
                    &run_id_owned,
                    &path_owned,
                    config,
                    stop,
                    snapshot,
                    ready,
                    counters,
                );
            });
        if let Ok(thread) = thread
            && let Ok(mut slot) = runtime.handle.lock()
        {
            *slot = Some(thread);
        }
        runtime
    }

    /// Latest published snapshot. O(1); never reads the artifact.
    pub(crate) fn snapshot(&self) -> Option<Arc<ProjectionSnapshot>> {
        let snapshot = self.snapshot.read().ok().and_then(|guard| guard.clone())?;
        self.counters.snapshot_reads.fetch_add(1, Ordering::Relaxed);
        Some(snapshot)
    }

    pub(crate) fn projection(&self) -> Option<Arc<ProjectedRun>> {
        self.snapshot()
            .map(|snapshot| Arc::clone(&snapshot.projected))
    }

    pub(crate) fn status(&self) -> RuntimeStatus {
        let snapshot = self.snapshot.read().ok().and_then(|guard| guard.clone());
        let warming = snapshot.is_none();
        if warming {
            self.counters.warming_hits.fetch_add(1, Ordering::Relaxed);
        }
        let snapshot_version = snapshot.as_ref().map_or(0, |snapshot| snapshot.version);
        let generation = snapshot.as_ref().map_or_else(
            || self.counters.rotations.load(Ordering::Relaxed),
            |snapshot| snapshot.generation,
        );
        let snapshot_age_seconds = snapshot
            .as_ref()
            .map_or(0, |snapshot| snapshot.prepared_at.elapsed().as_secs());
        let events = snapshot.as_ref().map_or_else(
            || self.counters.tail_events.load(Ordering::Relaxed),
            |snapshot| snapshot.events,
        );
        let lag_bytes = snapshot.as_ref().map_or_else(
            || self.counters.lag_bytes.load(Ordering::Relaxed),
            |snapshot| snapshot.lag_bytes,
        );
        RuntimeStatus {
            warming,
            sealed: self.counters.sealed.load(Ordering::Relaxed) != 0,
            snapshot_version,
            generation,
            snapshot_age_seconds,
            events,
            lag_bytes,
            window_truncated: self.counters.window_truncated.load(Ordering::Relaxed) != 0,
            materializations: self.counters.materializations.load(Ordering::Relaxed),
            materialize_micros: self.counters.materialize_micros.load(Ordering::Relaxed),
            max_materialize_micros: self.counters.max_materialize_micros.load(Ordering::Relaxed),
            rotations: self.counters.rotations.load(Ordering::Relaxed),
            line_errors: self.counters.line_errors.load(Ordering::Relaxed),
            snapshot_reads: self.counters.snapshot_reads.load(Ordering::Relaxed),
            warming_hits: self.counters.warming_hits.load(Ordering::Relaxed),
            events_ingested: self.counters.events_ingested.load(Ordering::Relaxed),
        }
    }

    /// Block until a snapshot exists (CLI/TUI/tests) or `timeout` elapses.
    pub(crate) fn wait_ready(&self, timeout: Duration) -> Option<Arc<ProjectedRun>> {
        if let Some(projection) = self.projection() {
            return Some(projection);
        }
        let (lock, condition) = &*self.ready;
        let guard = lock.lock().ok()?;
        let (guard, _) = condition
            .wait_timeout_while(guard, timeout, |ready| !*ready)
            .ok()?;
        drop(guard);
        self.projection()
    }
}

impl Drop for TelemetryRuntime {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Ok(mut slot) = self.handle.lock()
            && let Some(handle) = slot.take()
        {
            let _ = handle.join();
        }
    }
}

fn sanitize_thread_name(run_id: &str) -> String {
    run_id
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                '_'
            }
        })
        .take(24)
        .collect()
}

struct TailerState {
    fingerprint: Option<FileFingerprint>,
    offset: u64,
    window: TailWindow,
    diagnostics: Diagnostics,
    next_seq: u64,
    generation: u64,
    dirty: bool,
    last_materialize: Option<Instant>,
    last_len: u64,
    last_change: Instant,
    trailing_committed: bool,
    /// True while the file ends in a partial line that was not committed yet.
    /// The tailer must not publish an empty first snapshot for such a file:
    /// the writer is mid-line, not "zero events".
    pending_partial: bool,
    version: u64,
    started: bool,
}

impl TailerState {
    fn new() -> Self {
        let diagnostics = Diagnostics {
            warming: true,
            ..Diagnostics::default()
        };
        Self {
            fingerprint: None,
            offset: 0,
            window: TailWindow::new(),
            diagnostics,
            next_seq: 0,
            generation: 0,
            dirty: true,
            last_materialize: None,
            last_len: 0,
            last_change: Instant::now(),
            trailing_committed: false,
            pending_partial: false,
            version: 0,
            started: false,
        }
    }

    fn reset(&mut self, diagnostics: &mut Diagnostics) {
        self.window = TailWindow::new();
        *diagnostics = Diagnostics::default();
        diagnostics.warming = true;
        self.offset = 0;
        self.next_seq = 0;
        self.generation += 1;
        self.trailing_committed = false;
        self.pending_partial = false;
        self.started = false;
        self.dirty = true;
    }

    fn push_line(&mut self, line: &[u8], counters: &Counters) -> bool {
        if line.iter().all(u8::is_ascii_whitespace) {
            return false;
        }
        match parse_event_line(line, self.next_seq) {
            Ok(event) => {
                self.next_seq += 1;
                self.window.push(event);
                counters.events_ingested.fetch_add(1, Ordering::Relaxed);
                true
            }
            Err(()) => {
                self.diagnostics.line_errors += 1;
                counters.line_errors.fetch_add(1, Ordering::Relaxed);
                false
            }
        }
    }

    fn lag_bytes(&self) -> u64 {
        self.last_len.saturating_sub(self.offset)
    }

    fn materialize(
        &mut self,
        run_id: &str,
        snapshot: &RwLock<Option<Arc<ProjectionSnapshot>>>,
        ready: &(Mutex<bool>, Condvar),
        counters: &Counters,
    ) {
        let started = Instant::now();
        // Warming describes the *response*, not the fact layer: a published
        // snapshot is never warming, so clear it before the projection is
        // materialized (the batch oracle always has warming=false).
        self.diagnostics.warming = false;
        let events = self.window.slice();
        // `window` is the same retained tail window the batch oracle reads, so
        // the materialized projection is field-identical to `project_events`.
        let projected = project_records(run_id, events, self.diagnostics.clone());
        let elapsed = started.elapsed();
        let micros = u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX);
        crate::telemetry::metrics::record_analyzer_latency("projection", elapsed);
        self.version += 1;
        counters.materializations.fetch_add(1, Ordering::Relaxed);
        counters
            .materialize_micros
            .fetch_add(micros, Ordering::Relaxed);
        counters
            .max_materialize_micros
            .fetch_max(micros, Ordering::Relaxed);
        counters
            .tail_events
            .store(self.window.len() as u64, Ordering::Relaxed);
        counters.window_truncated.store(
            u64::from(self.diagnostics.window_truncated),
            Ordering::Relaxed,
        );
        let published = Arc::new(ProjectionSnapshot {
            projected: Arc::new(projected),
            version: self.version,
            generation: self.generation,
            prepared_at: Instant::now(),
            events: self.window.len() as u64,
            lag_bytes: self.lag_bytes(),
        });
        if let Ok(mut slot) = snapshot.write() {
            *slot = Some(published);
        }
        let (lock, condition) = ready;
        if let Ok(mut ready) = lock.lock() {
            *ready = true;
            condition.notify_all();
        }
    }
}

fn tailer_loop(
    run_id: &str,
    path: &Path,
    config: RuntimeConfig,
    stop: Arc<AtomicBool>,
    snapshot: Arc<RwLock<Option<Arc<ProjectionSnapshot>>>>,
    ready: Arc<(Mutex<bool>, Condvar)>,
    counters: Arc<Counters>,
) {
    let mut state = TailerState::new();
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let added = pump_once(path, &mut state, &config, &counters);
        let has_snapshot = snapshot
            .read()
            .map(|guard| guard.is_some())
            .unwrap_or(false);
        let due = state
            .last_materialize
            .is_some_and(|last| last.elapsed() >= config.project_interval);
        // First snapshot: publish once there is nothing mid-write, or once at
        // least one complete event is available. A file that ends in a partial
        // first line stays warming instead of reporting an empty run.
        let first_ready = !has_snapshot && (!state.pending_partial || state.window.len() > 0);
        if state.dirty && (due || first_ready) {
            state.dirty = false;
            state.last_materialize = Some(Instant::now());
            state.materialize(run_id, &snapshot, &ready, &counters);
        } else {
            counters
                .tail_events
                .store(state.window.len() as u64, Ordering::Relaxed);
            counters
                .lag_bytes
                .store(state.lag_bytes(), Ordering::Relaxed);
            counters
                .line_errors
                .store(state.diagnostics.line_errors, Ordering::Relaxed);
        }
        counters.sealed.store(
            u64::from(state.generation > 0 || state.trailing_committed),
            Ordering::Relaxed,
        );
        counters
            .rotations
            .store(state.generation, Ordering::Relaxed);
        counters
            .lag_bytes
            .store(state.lag_bytes(), Ordering::Relaxed);
        counters
            .tail_events
            .store(state.window.len() as u64, Ordering::Relaxed);
        counters.window_truncated.store(
            u64::from(state.diagnostics.window_truncated),
            Ordering::Relaxed,
        );
        let _ = added;
        interruptible_sleep(&stop, config.poll_interval);
    }
}

fn interruptible_sleep(stop: &AtomicBool, duration: Duration) {
    let step = Duration::from_millis(20);
    let mut slept = Duration::ZERO;
    while slept < duration {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let chunk = step.min(duration - slept);
        std::thread::sleep(chunk);
        slept += chunk;
    }
}

/// One tailer iteration. Returns the number of events added.
fn pump_once(
    path: &Path,
    state: &mut TailerState,
    config: &RuntimeConfig,
    counters: &Counters,
) -> u64 {
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(_) => return 0,
    };
    let fingerprint = FileFingerprint::of(&metadata);
    let mut rotated = false;
    if let Some(previous) = state.fingerprint
        && (previous.dev != fingerprint.dev
            || previous.ino != fingerprint.ino
            || fingerprint.len < state.offset)
    {
        let mut diagnostics = std::mem::take(&mut state.diagnostics);
        state.reset(&mut diagnostics);
        state.diagnostics = diagnostics;
        rotated = true;
    }
    state.fingerprint = Some(fingerprint);
    if fingerprint.len != state.last_len {
        state.last_change = Instant::now();
        state.last_len = fingerprint.len;
        state.trailing_committed = false;
    }
    // Probe while a partial line is uncommitted (`offset < len`) or a fresh
    // projection is still pending.
    if state.offset >= state.last_len && !state.dirty && !rotated {
        counters
            .lag_bytes
            .store(state.lag_bytes(), Ordering::Relaxed);
        return 0;
    }
    let file = match File::open(path) {
        Ok(file) => file,
        Err(_) => return 0,
    };
    let mut reader = BufReader::new(file);
    // Oversized artifacts start from the tail window. Re-reading 64 MiB of
    // history cannot produce a different retained window than the batch
    // oracle (`read_artifact_tail` does the same seek), and it keeps cold
    // startup proportional to the window rather than the whole file.
    let mut read_start = state.offset;
    let mut discarding_prefix = false;
    if !state.started && fingerprint.len > MAX_BYTES {
        state.diagnostics.window_truncated = true;
        read_start = fingerprint.len - MAX_BYTES;
        discarding_prefix = true;
    }
    state.started = true;
    if reader.seek(SeekFrom::Start(read_start)).is_err() {
        return 0;
    }
    let mut line: Vec<u8> = Vec::new();
    let mut added = 0u64;
    if discarding_prefix {
        // The tail seek may land mid-line: drop that first partial line so
        // parsing starts on a boundary. A checkpointed `offset` is already a
        // line boundary and must not discard anything.
        if let Ok(discard) = read_line_capped(&mut reader, &mut line) {
            state.offset = read_start + discard.bytes as u64;
        }
        line.clear();
    }
    loop {
        let read = match read_line_capped(&mut reader, &mut line) {
            Ok(read) => read,
            Err(_) => {
                state.diagnostics.line_errors += 1;
                break;
            }
        };
        match read.status {
            LineStatus::Eof => {
                state.pending_partial = false;
                break;
            }
            LineStatus::TooLong => {
                state.diagnostics.line_errors += 1;
                counters.line_errors.fetch_add(1, Ordering::Relaxed);
                state.offset += read.bytes as u64;
            }
            LineStatus::Complete => {
                state.pending_partial = false;
                state.offset += read.bytes as u64;
                if state.push_line(&line, counters) {
                    added += 1;
                }
            }
            LineStatus::Incomplete => {
                // A writer may be mid-line. Only accept a trailing line
                // without `\n` once the file has been stable long enough
                // (sealed/archived artifact, or a process that exited).
                if state.last_change.elapsed() >= config.trailing_settle
                    && !state.trailing_committed
                {
                    state.trailing_committed = true;
                    state.pending_partial = false;
                    state.offset += read.bytes as u64;
                    if state.push_line(&line, counters) {
                        added += 1;
                    }
                } else {
                    state.pending_partial = true;
                }
                break;
            }
        }
    }
    if added > 0 || state.window.len() > 0 && state.last_materialize.is_none() || rotated {
        finish_window_diagnostics(&mut state.diagnostics, &state.window);
        state.dirty = true;
    }
    counters
        .tail_events
        .store(state.window.len() as u64, Ordering::Relaxed);
    counters
        .lag_bytes
        .store(state.lag_bytes(), Ordering::Relaxed);
    counters
        .line_errors
        .store(state.diagnostics.line_errors, Ordering::Relaxed);
    added
}

// ── process-wide runtime registry ───────────────────────────────────────────

struct RegistryEntry {
    runtime: Arc<TelemetryRuntime>,
    touched: u64,
}

struct Registry {
    entries: HashMap<(PathBuf, String), RegistryEntry>,
    clock: u64,
}

const REGISTRY_CAPACITY: usize = 32;

fn registry() -> &'static Mutex<Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        Mutex::new(Registry {
            entries: HashMap::new(),
            clock: 0,
        })
    })
}

fn lock_registry() -> std::sync::MutexGuard<'static, Registry> {
    match registry().lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Get or start the runtime for `(path, run_id)`.
pub(crate) fn runtime_for(run_id: &str, path: &Path) -> Arc<TelemetryRuntime> {
    let key = (path.to_path_buf(), run_id.to_string());
    let mut evicted: Option<Arc<TelemetryRuntime>> = None;
    {
        let mut guard = lock_registry();
        guard.clock += 1;
        let clock = guard.clock;
        if let Some(entry) = guard.entries.get_mut(&key) {
            entry.touched = clock;
            return Arc::clone(&entry.runtime);
        }
        if guard.entries.len() >= REGISTRY_CAPACITY {
            // Never evict the live runtime: it is the artifact being recorded
            // right now. Archived runs are cheap to restart.
            let candidate = guard
                .entries
                .iter()
                .filter(|((_, run_id), _)| run_id != "live")
                .min_by_key(|(_, entry)| entry.touched)
                .map(|(key, _)| key.clone());
            if let Some(candidate) = candidate
                && let Some(entry) = guard.entries.remove(&candidate)
            {
                evicted = Some(entry.runtime);
            }
        }
        let runtime = TelemetryRuntime::start(run_id, path);
        guard.entries.insert(
            key,
            RegistryEntry {
                runtime: Arc::clone(&runtime),
                touched: clock,
            },
        );
        drop(guard);
        drop(evicted);
        runtime
    }
}

/// Start warming the projection for `(run_id, path)` without blocking the
/// caller. Called by the HTTP server before accepting connections.
pub(crate) fn prewarm(run_id: &str, path: &Path) -> Arc<TelemetryRuntime> {
    runtime_for(run_id, path)
}

/// Read-path entry point for the HTTP server.
pub(crate) fn projection_status(run_id: &str, path: &Path) -> ProjectionStatus {
    let runtime = runtime_for(run_id, path);
    match runtime.projection() {
        Some(projected) => ProjectionStatus::Ready(projected),
        None => ProjectionStatus::Warming(runtime.status()),
    }
}

/// True when the runtime for `(run_id, path)` has published a snapshot.
/// `/ready` uses this; it never blocks on projection.
pub(crate) fn is_ready(run_id: &str, path: &Path) -> bool {
    runtime_for(run_id, path).projection().is_some()
}

/// Blocking entry point for CLI/TUI consumers and tests.
pub(crate) fn blocking_projection(run_id: &str, path: &Path) -> Arc<ProjectedRun> {
    let runtime = runtime_for(run_id, path);
    let timeout_ms = env_u64("MTL_TELEMETRY_WAIT_MS", 30_000);
    runtime
        .wait_ready(Duration::from_millis(timeout_ms))
        .unwrap_or_else(|| Arc::new(empty_projection(run_id)))
}

pub(crate) fn all_runtime_statuses() -> Vec<RuntimeStatus> {
    let runtimes: Vec<Arc<TelemetryRuntime>> = {
        let guard = lock_registry();
        guard
            .entries
            .values()
            .map(|entry| Arc::clone(&entry.runtime))
            .collect()
    };
    runtimes.iter().map(|runtime| runtime.status()).collect()
}

// ── OTLP import slots ───────────────────────────────────────────────────────
//
// Imported traces have no JSONL artifact: their projection is the imported
// `ProjectedRun`. They live in a bounded registry keyed by run id so the normal
// sessions endpoints can serve them without a second DTO or route.

const IMPORT_CAPACITY: usize = 8;

struct ImportEntry {
    projected: Arc<ProjectedRun>,
    touched: u64,
}

#[derive(Default)]
struct ImportRegistry {
    entries: HashMap<String, ImportEntry>,
    clock: u64,
}

fn imports() -> &'static Mutex<ImportRegistry> {
    static IMPORTS: OnceLock<Mutex<ImportRegistry>> = OnceLock::new();
    IMPORTS.get_or_init(|| Mutex::new(ImportRegistry::default()))
}

fn lock_imports() -> std::sync::MutexGuard<'static, ImportRegistry> {
    match imports().lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Install an imported projection for `run_id`, replacing any previous import
/// for the same run and evicting the least-recently-used slot when full.
pub(crate) fn install_import(run_id: &str, projected: ProjectedRun) -> Arc<ProjectedRun> {
    let projected = Arc::new(projected);
    let mut guard = lock_imports();
    guard.clock += 1;
    let clock = guard.clock;
    if guard.entries.len() >= IMPORT_CAPACITY && !guard.entries.contains_key(run_id) {
        if let Some(oldest) = guard
            .entries
            .iter()
            .min_by_key(|(_, entry)| entry.touched)
            .map(|(key, _)| key.clone())
        {
            guard.entries.remove(&oldest);
        }
    }
    guard.entries.insert(
        run_id.to_string(),
        ImportEntry {
            projected: Arc::clone(&projected),
            touched: clock,
        },
    );
    projected
}

/// Imported projection for `run_id`, if an import installed it.
pub(crate) fn imported_projection(run_id: &str) -> Option<Arc<ProjectedRun>> {
    let mut guard = lock_imports();
    guard.clock += 1;
    let clock = guard.clock;
    let entry = guard.entries.get_mut(run_id)?;
    entry.touched = clock;
    Some(Arc::clone(&entry.projected))
}

/// All installed imports (run id, projection) for the cross-run sessions index.
pub(crate) fn imported_snapshots() -> Vec<(String, Arc<ProjectedRun>)> {
    let guard = lock_imports();
    guard
        .entries
        .iter()
        .map(|(run_id, entry)| (run_id.clone(), Arc::clone(&entry.projected)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::projection::project_events;
    use std::io::Write;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "mtl-runtime-{name}-{}-{}.log",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    fn fast_config() -> RuntimeConfig {
        RuntimeConfig {
            poll_interval: Duration::from_millis(5),
            project_interval: Duration::from_millis(5),
            // Tests that append partial lines must not race the settle timer;
            // `trailing_line_settles_when_artifact_is_sealed` covers the timer.
            trailing_settle: Duration::from_secs(30),
        }
    }

    fn sealed_config() -> RuntimeConfig {
        RuntimeConfig {
            trailing_settle: Duration::from_millis(50),
            ..fast_config()
        }
    }

    fn wait_for_snapshot(
        runtime: &TelemetryRuntime,
        minimum_version: u64,
    ) -> Arc<ProjectionSnapshot> {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(snapshot) = runtime.snapshot()
                && snapshot.version >= minimum_version
            {
                return snapshot;
            }
            assert!(
                Instant::now() < deadline,
                "snapshot version {minimum_version} not reached"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Append a complete line in one write, matching the FileLogger's
    /// `writeln!` behavior (a reader may still observe it partially, which is
    /// exactly what the half-line handling covers).
    fn append_line(path: &Path, line: &str) {
        let mut payload = line.as_bytes().to_vec();
        payload.push(b'\n');
        append_bytes(path, &payload);
    }

    fn append_bytes(path: &Path, payload: &[u8]) {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        file.write_all(payload).unwrap();
        file.flush().unwrap();
    }

    fn append(path: &Path, line: &str) {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        file.write_all(line.as_bytes()).unwrap();
        file.flush().unwrap();
    }

    fn process_exec(ts: u64, pid: u32) -> String {
        serde_json::json!({
            "timestamp_ns": ts,
            "pid": pid,
            "comm": "claude",
            "source": "process",
            "data": {
                "event": "EXEC",
                "pid": pid,
                "ppid": 1,
                "comm": "claude",
                "filename": "/usr/local/bin/claude",
                "start_time_ns": ts
            }
        })
        .to_string()
    }

    #[test]
    fn half_line_is_not_committed_until_complete() {
        let path = temp_path("half-line");
        append_line(&path, &process_exec(1_000, 4_001));
        // A writer stopped mid-line: the first line is complete, the second is
        // not committed until its newline arrives.
        append_bytes(&path, b"{\"timestamp_ns\":2");
        let runtime = TelemetryRuntime::start_with_config("live", &path, fast_config());
        let first = wait_for_snapshot(&runtime, 1);
        assert_eq!(first.events, 1);
        assert_eq!(first.projected.sessions.len(), 1);

        append_bytes(&path, b"000,\"pid\":4002}\n");
        let second = wait_for_snapshot(&runtime, 2);
        assert_eq!(second.events, 2);
        drop(runtime);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn rotation_resets_the_window_and_bumps_generation() {
        let path = temp_path("rotation");
        append(&path, &process_exec(5_000, 4_101));
        append(&path, "\n");
        let runtime = TelemetryRuntime::start_with_config("live", &path, fast_config());
        let first = wait_for_snapshot(&runtime, 1);
        assert_eq!(first.events, 1);
        assert_eq!(first.generation, 0);

        // Rotation: the old inode is moved away and a new file takes its name.
        let rotated = path.with_extension("1");
        std::fs::rename(&path, &rotated).unwrap();
        append(&path, &process_exec(9_000, 4_202));
        append(&path, "\n");
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(snapshot) = runtime.snapshot()
                && snapshot.generation >= 1
                && snapshot.events == 1
            {
                assert_eq!(snapshot.projected.sessions.len(), 1);
                assert_eq!(snapshot.projected.diagnostics.window_start_ns, Some(9_000));
                break;
            }
            assert!(Instant::now() < deadline, "rotation never observed");
            std::thread::sleep(Duration::from_millis(10));
        }
        drop(runtime);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&rotated);
    }

    #[test]
    fn incremental_projection_equals_batch_oracle_on_demo_fixture() {
        let source =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/demo_observability_v1.json");
        let content = std::fs::read_to_string(&source).unwrap();
        let path = temp_path("equivalence");
        std::fs::write(&path, "").unwrap();
        let lines: Vec<&str> = content.lines().collect();
        let midpoint = lines.len() / 2;
        for line in &lines[..midpoint] {
            append_line(&path, line);
        }
        let runtime = TelemetryRuntime::start_with_config("live", &path, fast_config());
        let _first = wait_for_snapshot(&runtime, 1);
        for line in &lines[midpoint..] {
            append_line(&path, line);
        }
        // Let the tailer catch up to the final artifact.
        let batch = project_events("live", &path);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(snapshot) = runtime.snapshot() {
                let incremental = &*snapshot.projected;
                if *incremental == batch {
                    break;
                }
                println!("incremental != batch yet: events={}", snapshot.events);
            }
            assert!(
                Instant::now() < deadline,
                "incremental != batch before timeout"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(runtime);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn restart_rebuilds_from_zero_and_matches_batch() {
        let path = temp_path("restart");
        append(&path, &process_exec(11_000, 4_301));
        append(&path, "\n");
        let runtime = TelemetryRuntime::start_with_config("live", &path, fast_config());
        wait_for_snapshot(&runtime, 1);
        drop(runtime);

        let restarted = TelemetryRuntime::start_with_config("live", &path, fast_config());
        let snapshot = wait_for_snapshot(&restarted, 1);
        let batch = project_events("live", &path);
        assert_eq!(*snapshot.projected, batch);
        drop(restarted);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn missing_artifact_is_explicitly_warming_until_it_appears() {
        let path = temp_path("missing");
        let runtime = TelemetryRuntime::start_with_config("live", &path, fast_config());
        assert!(runtime.projection().is_none());
        assert!(runtime.status().warming);
        append(&path, &process_exec(13_000, 4_401));
        append(&path, "\n");
        let snapshot = wait_for_snapshot(&runtime, 1);
        assert!(!snapshot.projected.sessions.is_empty());
        drop(runtime);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn trailing_line_settles_when_artifact_is_sealed() {
        let path = temp_path("trailing");
        // Archived artifacts may end without a newline; accept the final line
        // once the file stops changing.
        std::fs::write(&path, process_exec(7_000, 4_501)).unwrap();
        let runtime = TelemetryRuntime::start_with_config("live", &path, sealed_config());
        let snapshot = wait_for_snapshot(&runtime, 1);
        assert_eq!(snapshot.events, 1);
        assert_eq!(snapshot.projected.diagnostics.window_start_ns, Some(7_000));
        drop(runtime);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn tail_window_keeps_newest_events_not_oldest() {
        let path = temp_path("tail-window");
        let mut content = String::new();
        for index in 0..20_050u64 {
            content.push_str(&process_exec(1_000_000 + index, 5_000));
            content.push('\n');
        }
        std::fs::write(&path, content).unwrap();
        let batch = project_events("live", &path);
        assert_eq!(batch.diagnostics.window_start_ns, Some(1_000_000 + 50));
        assert_eq!(batch.diagnostics.window_end_ns, Some(1_000_000 + 20_049));
        assert!(batch.diagnostics.window_truncated);
        assert!(batch.diagnostics.truncated);

        let runtime = TelemetryRuntime::start_with_config("live", &path, fast_config());
        let snapshot = wait_for_snapshot(&runtime, 1);
        assert_eq!(*snapshot.projected, batch);
        drop(runtime);
        let _ = std::fs::remove_file(&path);
    }

    fn benchmark_percentile(sorted: &[u128], quantile: f64) -> u128 {
        if sorted.is_empty() {
            return 0;
        }
        let index = ((sorted.len() - 1) as f64 * quantile).round() as usize;
        sorted[index.min(sorted.len() - 1)]
    }

    fn benchmark_proc_status_kilobytes(field: &str) -> Option<u64> {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix(field) {
                return rest.split_whitespace().next()?.parse().ok();
            }
        }
        None
    }

    fn benchmark_gzip_len(bytes: &[u8]) -> usize {
        use flate2::Compression;
        use flate2::write::GzEncoder;
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        let _ = encoder.write_all(bytes);
        encoder
            .finish()
            .map(|compressed| compressed.len())
            .unwrap_or(0)
    }

    /// Synthetic artifact benchmark used by `scripts/bench-telemetry.sh`.
    /// Kept as a normal lib test that only runs when the script supplies
    /// `MTL_BENCH_ARTIFACT`, so it does not count as ignored debt (ADR-0004)
    /// and exposes no public bench-only API.
    #[test]
    fn bench_projection_artifact() {
        use super::super::model::{
            SESSIONS_SCHEMA, SPANS_SCHEMA, SessionsResponse, SpansData, SpansResponse,
        };
        let Ok(path) = std::env::var("MTL_BENCH_ARTIFACT") else {
            return;
        };
        let path = PathBuf::from(path);
        let iterations: usize = std::env::var("MTL_BENCH_ITERS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(200)
            .max(1);
        let artifact_bytes = std::fs::metadata(&path).expect("artifact exists").len();
        let runtime = TelemetryRuntime::start("live", &path);
        let cold_started = Instant::now();
        runtime
            .wait_ready(Duration::from_secs(600))
            .expect("cold projection must finish");
        let cold_ns = cold_started.elapsed().as_nanos();
        let rss_after_cold_kb = benchmark_proc_status_kilobytes("VmRSS:").unwrap_or(0);
        let peak_rss_kb = benchmark_proc_status_kilobytes("VmHWM:").unwrap_or(rss_after_cold_kb);
        let snapshot = runtime.snapshot().expect("snapshot");
        let projected = Arc::clone(&snapshot.projected);
        let mut samples: Vec<u128> = Vec::with_capacity(iterations);
        for _ in 0..iterations {
            let started = Instant::now();
            let snapshot = runtime.snapshot().expect("snapshot");
            std::hint::black_box(&snapshot);
            samples.push(started.elapsed().as_nanos());
        }
        samples.sort_unstable();
        let rss_after_warm_kb = benchmark_proc_status_kilobytes("VmRSS:").unwrap_or(0);
        let sessions_json = serde_json::to_vec(&SessionsResponse {
            schema: SESSIONS_SCHEMA.to_string(),
            run_id: "live".to_string(),
            data: projected.sessions.clone(),
            diagnostics: projected.diagnostics.clone(),
        })
        .expect("sessions serialize");
        let spans_json = projected
            .spans
            .values()
            .max_by_key(|data| data.spans.len())
            .map(|data| {
                serde_json::to_vec(&SpansResponse {
                    schema: SPANS_SCHEMA.to_string(),
                    run_id: "live".to_string(),
                    session_id: String::new(),
                    data: SpansData {
                        trace_id: data.trace_id.clone(),
                        spans: data.spans.clone(),
                    },
                    next_cursor: None,
                    exhausted: true,
                    diagnostics: super::super::model::Diagnostics::default(),
                })
                .expect("spans serialize")
            })
            .unwrap_or_default();
        let result = serde_json::json!({
            "artifact_bytes": artifact_bytes,
            "artifact_mb": artifact_bytes as f64 / (1024.0 * 1024.0),
            "cold_ms": cold_ns as f64 / 1_000_000.0,
            "warm_iterations": iterations,
            "warm_p50_us": benchmark_percentile(&samples, 0.50) as f64 / 1_000.0,
            "warm_p95_us": benchmark_percentile(&samples, 0.95) as f64 / 1_000.0,
            "warm_p99_us": benchmark_percentile(&samples, 0.99) as f64 / 1_000.0,
            "rss_mb": rss_after_warm_kb as f64 / 1024.0,
            "peak_rss_mb": rss_after_warm_kb.max(peak_rss_kb) as f64 / 1024.0,
            "sessions": projected.sessions.len(),
            "trajectory_rows": projected.trajectories.values().map(Vec::len).sum::<usize>(),
            "spans": projected.spans.values().map(|data| data.spans.len()).sum::<usize>(),
            "window_truncated": projected.diagnostics.window_truncated,
            "window_start_ns": projected.diagnostics.window_start_ns,
            "window_end_ns": projected.diagnostics.window_end_ns,
            "sessions_response_bytes": sessions_json.len(),
            "spans_response_bytes": spans_json.len(),
            "spans_response_gzip_bytes": benchmark_gzip_len(&spans_json),
        });
        println!("BENCH_RESULT {result}");
        drop(runtime);
    }
}

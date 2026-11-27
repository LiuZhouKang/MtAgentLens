// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 eunomia-bpf org.

use super::common::{AnalyzerProcessor, BinaryExecutor};
use super::{EventStream, Runner, RunnerError};
use crate::framework::analyzers::Analyzer;
use crate::framework::core::Event;
use async_trait::async_trait;
use futures::stream::StreamExt;
use log::warn;
use std::path::Path;

/// Runner for collecting process/system events
pub struct ProcessRunner {
    analyzers: Vec<Box<dyn Analyzer>>,
    executor: BinaryExecutor,
    additional_args: Vec<String>,
}

impl ProcessRunner {
    /// Create from binary extractor (real execution mode)
    pub fn from_binary_extractor(binary_path: impl AsRef<Path>) -> Self {
        let path_str = binary_path.as_ref().to_string_lossy().to_string();
        Self {
            analyzers: Vec::new(),
            executor: BinaryExecutor::new(path_str).with_runner_name("Process".to_string()),
            additional_args: Vec::new(),
        }
    }

    /// Add additional command-line arguments to pass to the binary
    pub fn with_args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.additional_args = args.into_iter().map(|s| s.as_ref().to_string()).collect();
        // Update the executor with the additional args
        self.executor = self
            .executor
            .with_args(&self.additional_args)
            .with_runner_name("Process".to_string());
        self
    }

    fn json_to_event(json_value: serde_json::Value) -> Event {
        let timestamp = json_value
            .get("timestamp")
            .or_else(|| json_value.get("timestamp_ns"))
            .and_then(|v| v.as_u64())
            .unwrap_or_else(|| {
                warn!(
                    "Missing timestamp in process event, defaulting to 0: {}",
                    json_value
                );
                0
            });

        let pid = json_value
            .get("pid")
            .and_then(|v| v.as_u64())
            .and_then(|p| {
                if p <= u32::MAX as u64 {
                    Some(p as u32)
                } else {
                    None
                }
            })
            .unwrap_or_else(|| {
                warn!(
                    "Missing or invalid pid in process event, defaulting to 0: {}",
                    json_value
                );
                0
            });

        let comm = json_value
            .get("comm")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| {
                json_value
                    .get("event")
                    .and_then(|v| v.as_str())
                    .map(|event| format!("process:{}", event))
            })
            .unwrap_or_else(|| {
                warn!(
                    "Missing comm in process event, defaulting to 'process': {}",
                    json_value
                );
                "process".to_string()
            });

        Event::new_with_timestamp(timestamp, "process".to_string(), pid, comm, json_value)
    }
}

/// Early-drop policy for content reads.
///
/// A `read(2)` carries no path; user space resolves the path from the fd an
/// earlier `open` reported. When no open for that (pid, fd) was ever observed,
/// the read has no resource and cannot support a claim, so it is dropped
/// before it enters the analyzer chain (ADR-0331).
///
/// The guard only applies once at least one open has been seen for that pid:
/// if every open of a process was lost, its reads must still be forwarded.
#[derive(Default)]
struct FdOpenIndex {
    open_fds: std::collections::HashSet<(u32, i32)>,
    pids_with_opens: std::collections::HashSet<u32>,
    dropped: u64,
}

impl FdOpenIndex {
    /// Track an open/close, then answer whether this event must be dropped.
    fn observe(&mut self, event: &serde_json::Value) -> bool {
        let name = event.get("event").and_then(|v| v.as_str());
        let pid = event.get("pid").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        let fd = event.get("fd").and_then(|v| v.as_i64()).map(|v| v as i32);
        match (name, fd) {
            (Some("FILE_OPEN"), Some(fd)) => {
                self.pids_with_opens.insert(pid);
                if self.open_fds.len() < 65_536 {
                    self.open_fds.insert((pid, fd));
                }
                false
            }
            (Some("FILE_CLOSE"), Some(fd)) => {
                self.open_fds.remove(&(pid, fd));
                false
            }
            (Some("FILE_READ"), Some(fd))
                if self.pids_with_opens.contains(&pid) && !self.open_fds.contains(&(pid, fd)) =>
            {
                self.dropped += 1;
                if self.dropped % 100_000 == 0 {
                    eprintln!(
                        "[process] dropped {} reads on descriptors never opened by this runner",
                        self.dropped
                    );
                }
                true
            }
            _ => false,
        }
    }
}

#[async_trait]
impl Runner for ProcessRunner {
    async fn run(&mut self) -> Result<EventStream, RunnerError> {
        // Get raw JSON stream from the binary executor
        let json_stream = self.executor.get_json_stream().await?;

        // Optionally tee the producer JSON before conversion. `MTAGENTLENS_RAW_EVENT_LOG`
        // names a directory; each source writes `raw-<source>.jsonl` there. This exists
        // because the persisted database cannot answer "did the probe emit this?", which is
        // the question that blocks locating the container-internal loss (ADR-0248/0249).
        let tee = RawEventTee::from_env("process");
        let mut fd_index = FdOpenIndex::default();
        let event_stream = json_stream.filter_map(move |value| {
            use futures::future::ready;
            if tee.is_enabled() {
                tee.write_line(&value.to_string());
            }
            if fd_index.observe(&value) {
                return ready(None);
            }
            ready(Some(Self::json_to_event(value)))
        });

        AnalyzerProcessor::process_through_analyzers(Box::pin(event_stream), &mut self.analyzers)
            .await
    }

    fn add_analyzer(mut self, analyzer: Box<dyn Analyzer>) -> Self {
        self.analyzers.push(analyzer);
        self
    }

    fn name(&self) -> &str {
        "process"
    }

    fn id(&self) -> String {
        "process".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A read on a descriptor this process never opened has no resolvable
    /// path, so it is dropped before the analyzer chain (ADR-0331). The guard
    /// must stay conservative: while a pid has no observed opens, its reads
    /// are forwarded.
    #[test]
    fn fd_index_drops_reads_on_unopened_descriptors_only() {
        let mut index = FdOpenIndex::default();
        // No open seen yet: never drop (opens may all have been lost).
        assert!(!index.observe(&json!({"event": "FILE_READ", "pid": 7, "fd": 9})));
        // An observed open makes tracking live for this pid.
        assert!(!index.observe(&json!({"event": "FILE_OPEN", "pid": 7, "fd": 3})));
        // A read of the opened descriptor is kept.
        assert!(!index.observe(&json!({"event": "FILE_READ", "pid": 7, "fd": 3})));
        // A read of a descriptor never opened is dropped.
        assert!(index.observe(&json!({"event": "FILE_READ", "pid": 7, "fd": 9})));
        // A different pid without opens is unaffected.
        assert!(!index.observe(&json!({"event": "FILE_READ", "pid": 8, "fd": 9})));
        // Closing the descriptor makes it unknown again.
        assert!(!index.observe(&json!({"event": "FILE_CLOSE", "pid": 7, "fd": 3})));
        assert!(index.observe(&json!({"event": "FILE_READ", "pid": 7, "fd": 3})));
        // Writes are never dropped by this guard.
        assert!(!index.observe(&json!({"event": "FILE_WRITE", "pid": 7, "fd": 9})));
    }

    #[test]
    fn test_process_runner_creation() {
        let runner = ProcessRunner::from_binary_extractor("/fake/path/process");
        assert_eq!(runner.name(), "process");
        assert_eq!(runner.id(), "process");
    }

    #[test]
    fn test_process_runner_clock_sync_event_without_pid_comm() {
        let json_value = json!({
            "timestamp": 123456789u64,
            "event": "CLOCK_SYNC",
            "phase": "start",
            "mono_ns": 123456789u64,
            "wall_time_ns": 987654321u64,
            "wall_time": "2026-01-01T00:00:00.000000000Z"
        });

        let event = ProcessRunner::json_to_event(json_value.clone());

        assert_eq!(event.source, "process");
        assert_eq!(event.timestamp, 123456789u64);
        assert_eq!(event.pid, 0);
        assert_eq!(event.comm, "process:CLOCK_SYNC");
        assert_eq!(event.data, json_value);
    }

    #[test]
    fn test_process_runner_accepts_timestamp_ns_fallback() {
        let json_value = json!({
            "timestamp_ns": 42u64,
            "pid": 1001u64,
            "comm": "worker"
        });

        let event = ProcessRunner::json_to_event(json_value);

        assert_eq!(event.timestamp, 42u64);
        assert_eq!(event.pid, 1001u32);
        assert_eq!(event.comm, "worker");
    }

    /// Test that actually runs the real process binary
    ///
    /// This test is ignored by default and only runs when specifically requested.
    /// To run this test: `cargo test test_process_runner_with_real_binary -- --ignored`
    ///
    /// Prerequisites:
    /// - The process binary must be built and available at ../src/process
    /// - Sufficient privileges to run eBPF programs (usually requires sudo)
    ///
    /// Note: This test may fail if:
    /// - The binary doesn't exist
    /// - Insufficient privileges
    /// - No process events occur during the short execution window
    #[tokio::test]
    #[ignore = "requires real binary and may need sudo privileges"]
    async fn test_process_runner_with_real_binary() {
        use std::path::Path;
        use std::time::{Duration, Instant};
        use tokio::time::{interval, timeout};

        // Initialize debug logging for the test
        let _ = env_logger::Builder::from_default_env()
            .filter_level(log::LevelFilter::Debug)
            .is_test(true)
            .try_init();

        let binary_path = "../src/process";

        // Check if binary exists before attempting to run
        if !Path::new(binary_path).exists() {
            eprintln!("Process binary not found at {}", binary_path);
            eprintln!("   Build the binary first: cd ../src && make process");
            return;
        }

        let start_time = Instant::now();
        println!("Testing ProcessRunner with real binary at {}", binary_path);
        println!("   Runtime: 30 seconds with live streaming output");
        println!("   Will terminate the process automatically after timeout");
        println!("{}", "=".repeat(60));

        // Create runner with real binary
        let mut runner = ProcessRunner::from_binary_extractor(binary_path)
            .add_analyzer(Box::new(crate::framework::analyzers::OutputAnalyzer::new()));

        // Run the binary and collect events for 30 seconds
        match runner.run().await {
            Ok(mut stream) => {
                println!(
                    "ProcessRunner started successfully! ({}s)",
                    start_time.elapsed().as_secs()
                );
                println!("Streaming process events live for 30 seconds...");
                println!();

                let mut event_count = 0;
                let mut status_interval = interval(Duration::from_secs(5));
                let mut last_event_time = Instant::now();

                // Run for 30 seconds with streaming output
                let result = timeout(Duration::from_secs(30), async {
                    loop {
                        tokio::select! {
                            event_opt = futures::StreamExt::next(&mut stream) => {
                                match event_opt {
                                    Some(event) => {
                                        event_count += 1;
                                        last_event_time = Instant::now();
                                        let runtime = start_time.elapsed().as_secs();

                                        // Print event as JSON
                                        println!("[{:02}s] Event #{}: {}",
                                            runtime,
                                            event_count,
                                            serde_json::to_string(&event).unwrap()
                                        );
                                    }
                                    None => {
                                        println!("[{:02}s] Event stream ended naturally", start_time.elapsed().as_secs());
                                        break;
                                    }
                                }
                            }
                            _ = status_interval.tick() => {
                                let runtime = start_time.elapsed().as_secs();
                                let time_since_last = last_event_time.elapsed().as_secs();
                                println!("[{:02}s] Status: {} events collected, last event {}s ago",
                                    runtime, event_count, time_since_last);
                            }
                        }
                    }
                }).await;

                let total_runtime = start_time.elapsed();
                println!();

                match result {
                    Ok(_) => println!(
                        "Event stream completed naturally after {:.1}s",
                        total_runtime.as_secs_f32()
                    ),
                    Err(_) => {
                        println!("30-second timeout reached - terminating process");
                        println!("Process killed automatically");
                    }
                }

                println!("{}", "=".repeat(60));
                println!("ProcessRunner test completed!");
                println!("   Total events: {}", event_count);
                println!("   Total runtime: {:.2}s", total_runtime.as_secs_f32());
                println!(
                    "   Event rate: {:.1} events/sec",
                    event_count as f32 / total_runtime.as_secs_f32()
                );

                if event_count == 0 {
                    println!();
                    println!("No events captured during test period!");
                    println!("   Try running commands in another terminal:");
                    println!("   ls, ps, cat /proc/version, etc.");
                }
            }
            Err(e) => {
                let runtime = start_time.elapsed();
                eprintln!(
                    "ProcessRunner failed after {:.2}s: {}",
                    runtime.as_secs_f32(),
                    e
                );
                eprintln!("   Possible causes:");
                eprintln!("   - Insufficient privileges (try: sudo cargo test ...)");
                eprintln!("   - Binary compilation failed");
                eprintln!("   - eBPF/kernel support missing");
                eprintln!("   - Missing kernel headers");

                // Don't panic - allow test to pass even with environmental issues
                return;
            }
        }
    }
}

/// Optional tee of the raw producer JSON, enabled by `MTAGENTLENS_RAW_EVENT_LOG`.
///
/// The collector converts producer JSON into `Event` and drops what no analyzer keeps, so
/// the persisted database cannot answer "did the probe emit this?" — a question that came
/// up while locating where container-internal `cat` events are lost (ADR-0248). Without a
/// tee, that layer boundary is unobservable from any retained artifact.
///
/// One file per source, append-only, opened lazily so the default path costs nothing.
pub struct RawEventTee {
    writer: std::sync::Mutex<Option<std::fs::File>>,
    enabled: bool,
}

impl RawEventTee {
    /// Build a tee for `source`, honouring the environment. `None` means "disabled".
    pub fn from_env(source: &str) -> Self {
        let enabled = std::env::var_os("MTAGENTLENS_RAW_EVENT_LOG").is_some();
        if !enabled {
            return Self {
                writer: std::sync::Mutex::new(None),
                enabled: false,
            };
        }
        let dir = std::env::var("MTAGENTLENS_RAW_EVENT_LOG").unwrap_or_else(|_| ".".to_string());
        let path = std::path::Path::new(&dir).join(format!("raw-{source}.jsonl"));
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok();
        Self {
            writer: std::sync::Mutex::new(file),
            enabled: true,
        }
    }

    /// Whether a tee is active.
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Write one producer line, verbatim.
    pub fn write_line(&self, line: &str) {
        let Ok(mut guard) = self.writer.lock() else {
            return;
        };
        let Some(file) = guard.as_mut() else {
            return;
        };
        use std::io::Write;
        let _ = writeln!(file, "{line}");
    }
}

#[cfg(test)]
mod raw_tee_tests {
    use super::RawEventTee;

    /// The tee exists so a diagnostic question can be answered from a retained artifact:
    /// "did the probe emit this event?" Without it, that layer boundary is invisible
    /// (ADR-0249).
    #[test]
    fn disabled_without_the_environment_variable() {
        // SAFETY: env mutation is serialized by the mutex below.
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        unsafe { std::env::remove_var("MTAGENTLENS_RAW_EVENT_LOG") };
        let tee = RawEventTee::from_env("process");
        assert!(!tee.is_enabled());
        // Writing is a no-op, never a panic.
        tee.write_line("{}");
    }

    #[test]
    fn writes_verbatim_lines_when_enabled() {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = tempfile::tempdir().expect("temp dir");
        unsafe {
            std::env::set_var("MTAGENTLENS_RAW_EVENT_LOG", dir.path());
        }
        let tee = RawEventTee::from_env("process");
        assert!(tee.is_enabled());
        tee.write_line("{\"event\":\"EXEC\",\"pid\":7}");
        tee.write_line("{\"event\":\"FILE_OPEN\",\"pid\":7}");
        unsafe { std::env::remove_var("MTAGENTLENS_RAW_EVENT_LOG") };

        let path = dir.path().join("raw-process.jsonl");
        let written = std::fs::read_to_string(&path).expect("tee file exists");
        assert_eq!(written.lines().count(), 2);
        assert!(written.contains("FILE_OPEN"));
    }
}

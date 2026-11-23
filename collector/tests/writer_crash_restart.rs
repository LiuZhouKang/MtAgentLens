// SPDX-License-Identifier: Apache-2.0 OR MIT
//! Crash/restart consistency for the single-writer (handoff §5 NOT_RUN).
//!
//! The writer is a separate tokio task that owns the only SQLite connection.
//! What happens to the database when the *process* dies mid-write was never
//! measured: WAL recovery is SQLite's job, but "the run is observably
//! unfinished" and "a restarted writer can keep appending to the same run" are
//! this project's contract, and neither had a test.
//!
//! The crash is real: this test re-executes itself as a child that writes
//! through the production `PersistenceWriter` and then kills itself with
//! SIGKILL, so no destructor, flush or checkpoint runs. The parent then opens
//! the same database with the production reader and writer.
//!
//!     cargo test --test writer_crash_restart
//!
//! The child mode is selected by `MTL_CRASH_CHILD_DB`; without it the parent
//! path runs and the test is hermetic (tempdir only, no privileges).

use mtagentlens::responsibility::persistence::{
    PersistRecord, PersistenceReader, PersistenceWriter, WriterConfig,
};

const CHILD_ENV: &str = "MTL_CRASH_CHILD_DB";
const RUN_ID: &str = "crash-run";

/// Child: write through the real writer, then die without any cleanup.
fn crash_child(db_path: &str) -> ! {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("child runtime");
    runtime.block_on(async {
        let writer = PersistenceWriter::new(WriterConfig {
            db_path: db_path.to_string(),
            batch_size: 1,
            batch_interval_ms: 5,
            ..WriterConfig::default()
        })
        .expect("child writer");
        writer
            .write_blocking(PersistRecord::RunStart {
                run_id: RUN_ID.to_string(),
                timestamp_ns: 1,
            })
            .await;
        // Enough committed checkpoints that the crash lands mid-stream, not
        // before the first durable write.
        for index in 0..64 {
            writer
                .write_blocking(PersistRecord::AnalysisCheckpointSerialized {
                    run_id: RUN_ID.to_string(),
                    kind: format!("cp-{index:03}"),
                    version: 1,
                    encoded_payload: format!("payload-{index:03}"),
                })
                .await;
        }
        writer.flush().await.expect("child flush");
        // Announce readiness so the parent kills a writer that is mid-flight
        // rather than one that has not started.
        eprintln!("CHILD_READY");
        loop {
            writer
                .write_blocking(PersistRecord::AnalysisCheckpointSerialized {
                    run_id: RUN_ID.to_string(),
                    kind: "cp-late".to_string(),
                    version: 1,
                    encoded_payload: "late".to_string(),
                })
                .await;
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
    })
}

#[test]
fn sigkill_mid_write_leaves_a_readable_but_unfinished_run() {
    if let Ok(db_path) = std::env::var(CHILD_ENV) {
        crash_child(&db_path);
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("crash.db");
    let db_string = db_path.to_string_lossy().into_owned();

    // Spawn the child and wait for it to be writing before killing it.
    let mut child = std::process::Command::new(std::env::current_exe().expect("current exe"))
        .args([
            "sigkill_mid_write_leaves_a_readable_but_unfinished_run",
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_ENV, &db_string)
        .stderr(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .expect("spawn crash child");
    {
        use std::io::{BufRead, BufReader};
        let stderr = child.stderr.take().expect("child stderr");
        let mut reader = BufReader::new(stderr);
        let mut line = String::new();
        loop {
            line.clear();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                panic!("crash child exited before announcing readiness");
            }
            if line.contains("CHILD_READY") {
                break;
            }
        }
    }
    // Real SIGKILL: no Drop, no flush, no WAL checkpoint.
    child.kill().expect("SIGKILL the writer process");
    let status = child.wait().expect("wait for killed child");
    assert!(!status.success(), "child must not exit cleanly");

    // ── After the crash: the database must still be openable and readable.
    let reader = PersistenceReader::open(&db_string).expect("reader opens a crashed database");
    let runs = reader
        .list_runs()
        .expect("crashed database still lists runs");
    let run = runs
        .iter()
        .find(|candidate| candidate.run_id == RUN_ID)
        .expect("the crashed run row survived");
    assert_eq!(
        run.started_at_ns, 1,
        "committed run row must survive the crash"
    );
    assert!(
        run.ended_at_ns.is_none(),
        "a killed writer never wrote RunEnd, so ended_at_ns must be NULL — this is the \
         only observable marker that distinguishes a crashed run from a completed one"
    );

    let durable_before = count_checkpoints(&db_string);
    assert!(
        durable_before > 0,
        "committed writes before the crash must survive WAL recovery"
    );

    // ── Restart: a new writer must be able to keep appending to the same run.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("restart runtime");
    // `PersistenceWriter::new` spawns its writer task, so it must be created
    // inside the runtime context.
    let writer = runtime.block_on(async {
        PersistenceWriter::new(WriterConfig {
            db_path: db_string.clone(),
            batch_size: 1,
            batch_interval_ms: 5,
            ..WriterConfig::default()
        })
        .expect("a restarted writer can open the crashed database")
    });
    // A restarted writer starts with no run context, so a bare checkpoint is
    // dropped rather than written. That trap must stay observable instead of
    // looking like a clean restart: the drop is counted, not swallowed.
    runtime.block_on(async {
        writer
            .write_blocking(PersistRecord::AnalysisCheckpointSerialized {
                run_id: RUN_ID.to_string(),
                kind: "cp-before-runstart".to_string(),
                version: 1,
                encoded_payload: "no-run-context".to_string(),
            })
            .await;
        writer
            .flush()
            .await
            .expect("flush after context-free write");
    });
    assert_eq!(
        writer.lost_persist_count(),
        1,
        "a restarted writer without RunStart must count the dropped record"
    );
    assert_eq!(count_checkpoints(&db_string), durable_before);

    // Re-announcing the run re-establishes context. `RunStart` inserts with
    // OR IGNORE, so the original started_at_ns survives.
    runtime.block_on(async {
        writer
            .write_blocking(PersistRecord::RunStart {
                run_id: RUN_ID.to_string(),
                timestamp_ns: 999,
            })
            .await;
        writer
            .write_blocking(PersistRecord::AnalysisCheckpointSerialized {
                run_id: RUN_ID.to_string(),
                kind: "cp-after-restart".to_string(),
                version: 1,
                encoded_payload: "after-restart".to_string(),
            })
            .await;
        writer
            .write_blocking(PersistRecord::RunEnd {
                run_id: RUN_ID.to_string(),
                timestamp_ns: 2,
            })
            .await;
        writer.flush().await.expect("restart flush");
    });
    assert_eq!(
        writer.write_failure_count(),
        0,
        "restart must not hit write failures"
    );

    let after = count_checkpoints(&db_string);
    assert_eq!(
        after,
        durable_before + 1,
        "the restarted writer must add exactly its own row on top of the recovered data"
    );

    // ── The finished marker becomes observable only after the restart.
    let reader = PersistenceReader::open(&db_string).expect("reader reopens after restart");
    let run = reader
        .get_run(RUN_ID)
        .expect("get_run works after restart")
        .expect("run row present after restart");
    assert_eq!(
        run.ended_at_ns,
        Some(2),
        "the restarted writer must be able to complete the previously unfinished run"
    );
}

fn count_checkpoints(db_path: &str) -> i64 {
    let conn = rusqlite::Connection::open(db_path).expect("open for counting");
    conn.query_row("SELECT COUNT(*) FROM analysis_checkpoints", [], |row| {
        row.get(0)
    })
    .expect("count analysis_checkpoints")
}

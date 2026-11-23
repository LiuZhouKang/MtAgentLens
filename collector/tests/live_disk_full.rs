// SPDX-License-Identifier: Apache-2.0 OR MIT
//! Real filesystem-full (ENOSPC) contract for the single-writer.
//!
//! `storage_exhausted` is normally exercised in unit tests by handing the
//! classifier a hand-built `rusqlite::Error`. That proves the mapping but not
//! that a *real* full disk drives the writer task into the sticky state. This
//! test mounts nothing itself: point `MTL_ENOSPC_DIR` at a small writable
//! filesystem (e.g. a `tmpfs` of a few MB) and it fills that filesystem until
//! SQLite returns a genuine disk-full error.
//!
//!     mkdir -p /tmp/mtl-enospc
//!     sudo mount -t tmpfs -o size=8m tmpfs /tmp/mtl-enospc
//!     MTL_ENOSPC_DIR=/tmp/mtl-enospc \
//!       cargo test --test live_disk_full -- --nocapture
//!     sudo umount /tmp/mtl-enospc
//!
//! Without `MTL_ENOSPC_DIR` it prints a skip line and returns, so the default
//! offline gate stays hermetic and needs no privileges.

use mtagentlens::responsibility::persistence::{PersistRecord, PersistenceWriter, WriterConfig};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_filesystem_full_sets_storage_exhausted_on_live_writer() {
    let Ok(dir) = std::env::var("MTL_ENOSPC_DIR") else {
        eprintln!("ENOSPC_SKIP: set MTL_ENOSPC_DIR to a small writable filesystem to run");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    assert!(
        dir.is_dir(),
        "MTL_ENOSPC_DIR must be an existing directory: {dir:?}"
    );
    let db_path = dir.join("disk-full.db");

    let writer = PersistenceWriter::new(WriterConfig {
        db_path: db_path.to_string_lossy().into_owned(),
        channel_capacity: 4_096,
        batch_size: 64,
        batch_interval_ms: 10,
        ..WriterConfig::default()
    })
    .expect("open writer on the small filesystem");

    writer
        .write_blocking(PersistRecord::RunStart {
            run_id: "run-disk-full".into(),
            timestamp_ns: 1,
        })
        .await;

    // Write large checkpoints until the filesystem is genuinely full. Each
    // payload is stored verbatim (no compression) so the bytes do land on disk.
    let blob = "z".repeat(256 * 1024);
    let mut queued = 0u64;
    while !writer.storage_exhausted() && queued < 4_000 {
        let ok = writer
            .write_blocking(PersistRecord::AnalysisCheckpointSerialized {
                run_id: "run-disk-full".into(),
                kind: format!("cp-{queued}"),
                version: 1,
                encoded_payload: blob.clone(),
            })
            .await;
        if !ok {
            break;
        }
        queued += 1;
        if queued % 8 == 0 {
            // Flush so the writer actually attempts the commit and surfaces a
            // real ENOSPC instead of buffering in memory forever.
            let _ = writer.flush().await;
        }
    }
    // One final flush to force the last commit attempt against the full disk.
    let flush_result = writer.flush().await;

    assert!(
        writer.storage_exhausted(),
        "a real full filesystem must set the sticky storage-exhausted flag \
         (queued {queued} checkpoints, write_failures {})",
        writer.write_failure_count()
    );
    assert!(
        writer.write_failure_count() > 0,
        "real ENOSPC failures must be counted; flush result: {flush_result:?}"
    );
    // The flush must not claim success while storage is exhausted. A failed
    // commit returns Err rather than a silent Ok.
    assert!(
        flush_result.is_err(),
        "flush must report failure once storage is exhausted, got {flush_result:?}"
    );
}

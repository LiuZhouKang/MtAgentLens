// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Bounded, process-wide cache for read-only telemetry projections.
//!
//! Every sessions endpoint used to re-read and re-project the whole events
//! artifact. On a 12.5 MB / 20k-event artifact one HTTP request cost
//! 1.5–2.5 s and the dashboard issues six requests per poll. The cache keys a
//! projection by the artifact's file identity (`dev`, `ino`, `len`, `mtime`)
//! so a burst of endpoint calls shares one projection, while any append,
//! rotation or replacement invalidates it.
//!
//! The cache is a derived read model. Raw events stay the only source of
//! truth; deleting this cache is always safe.

use super::projection::{ProjectedRun, project_events};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Fingerprint {
    dev: u64,
    ino: u64,
    len: u64,
    mtime_ns: i128,
}

impl Fingerprint {
    fn of(path: &Path) -> Option<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let metadata = std::fs::metadata(path).ok()?;
            let mtime_ns =
                i128::from(metadata.mtime()) * 1_000_000_000 + i128::from(metadata.mtime_nsec());
            Some(Self {
                dev: metadata.dev(),
                ino: metadata.ino(),
                len: metadata.len(),
                mtime_ns,
            })
        }
        #[cfg(not(unix))]
        {
            let metadata = std::fs::metadata(path).ok()?;
            let mtime_ns = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|duration| i128::try_from(duration.as_nanos()).unwrap_or(0))
                .unwrap_or(0);
            Some(Self {
                dev: 0,
                ino: 0,
                len: metadata.len(),
                mtime_ns,
            })
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub entries: u64,
    pub hits: u64,
    pub misses: u64,
    pub last_project_micros: u64,
}

struct Entry {
    fingerprint: Fingerprint,
    projected: Arc<ProjectedRun>,
    computed_at: Instant,
    refresh_in_flight: bool,
    last_refresh_attempt: Instant,
}

#[derive(Default)]
struct Inner {
    entries: HashMap<(PathBuf, String), Entry>,
    hits: u64,
    misses: u64,
    last_project_micros: u64,
}

/// A bounded cache of recent projections.
///
/// The bound is deliberately small: an operator watches a handful of runs, and
/// an unbounded projection cache would turn a memory-bounded read model into a
/// leak. Eviction is deterministic (least recently computed first).
pub struct ProjectionCache {
    inner: Mutex<Inner>,
    capacity: usize,
    /// When true, a changed artifact returns the previous projection immediately
    /// and refreshes in a background thread. This keeps HTTP latency independent
    /// of artifact size for the common case (a live run is appended to while the
    /// dashboard polls). Tests use the inline mode for deterministic assertions.
    stale_while_revalidate: bool,
}

impl ProjectionCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
            capacity: capacity.max(1),
            stale_while_revalidate: false,
        }
    }

    pub fn new_stale_while_revalidate(capacity: usize) -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
            capacity: capacity.max(1),
            stale_while_revalidate: true,
        }
    }

    fn store(
        &self,
        key: (PathBuf, String),
        fingerprint: Fingerprint,
        projected: Arc<ProjectedRun>,
    ) {
        let mut inner = match self.inner.lock() {
            Ok(inner) => inner,
            Err(poisoned) => poisoned.into_inner(),
        };
        if inner.entries.len() >= self.capacity && !inner.entries.contains_key(&key) {
            if let Some(oldest) = inner
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.computed_at)
                .map(|(key, _)| key.clone())
            {
                inner.entries.remove(&oldest);
            }
        }
        inner.entries.insert(
            key,
            Entry {
                fingerprint,
                projected,
                computed_at: Instant::now(),
                refresh_in_flight: false,
                last_refresh_attempt: Instant::now(),
            },
        );
    }

    /// Return a shared projection for `path`, recomputing only if the artifact
    /// identity changed. A missing/unreadable artifact is projected as an
    /// explicit empty run and cached by the failure fingerprint (none).
    pub fn project(&self, run_id: &str, path: &Path) -> Arc<ProjectedRun> {
        let key = (path.to_path_buf(), run_id.to_string());
        let fingerprint = Fingerprint::of(path);

        // Fast path: unchanged artifact or no new fingerprint (missing file).
        {
            let mut inner = match self.inner.lock() {
                Ok(inner) => inner,
                Err(poisoned) => poisoned.into_inner(),
            };
            let decision = inner.entries.get(&key).map(|entry| {
                let unchanged = match fingerprint {
                    Some(fingerprint) => entry.fingerprint == fingerprint,
                    None => false,
                };
                // Under stale-while-revalidate, an in-flight refresh must never
                // fall through to the synchronous cold path: that would turn the
                // cache into a per-request full replay again.
                let can_spawn = self.stale_while_revalidate
                    && !entry.refresh_in_flight
                    && entry.last_refresh_attempt.elapsed()
                        >= std::time::Duration::from_millis(200);
                (unchanged, can_spawn, Arc::clone(&entry.projected))
            });
            if let Some((unchanged, can_spawn, projected)) = decision {
                inner.hits += 1;
                if unchanged || self.stale_while_revalidate {
                    if can_spawn {
                        if let Some(entry) = inner.entries.get_mut(&key) {
                            entry.refresh_in_flight = true;
                            entry.last_refresh_attempt = Instant::now();
                        }
                        let path = path.to_path_buf();
                        let run_id = run_id.to_string();
                        let key = key.clone();
                        std::thread::spawn(move || {
                            let started = Instant::now();
                            let recomputed = Arc::new(project_events(&run_id, &path));
                            let fingerprint = Fingerprint::of(&path);
                            let cache = global_cache();
                            let elapsed =
                                u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
                            if let Ok(mut inner) = cache.inner.lock() {
                                inner.last_project_micros = elapsed;
                                if let Some(entry) = inner.entries.get_mut(&key) {
                                    entry.refresh_in_flight = false;
                                    entry.last_refresh_attempt = Instant::now();
                                }
                            }
                            if let Some(fingerprint) = fingerprint {
                                cache.store(key, fingerprint, recomputed);
                            }
                        });
                    }
                    return projected;
                }
            }
        }

        // Cold path (no previous projection): compute synchronously. There is no
        // stale value to serve, and pretending the run is empty would fabricate
        // a zero-activity observation.
        let started = Instant::now();
        let projected = Arc::new(project_events(run_id, path));
        let elapsed = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
        if let Some(fingerprint) = fingerprint {
            self.store(key, fingerprint, Arc::clone(&projected));
        }
        if let Ok(mut inner) = self.inner.lock() {
            inner.misses += 1;
            inner.last_project_micros = elapsed;
        }
        projected
    }

    pub fn stats(&self) -> CacheStats {
        let inner = match self.inner.lock() {
            Ok(inner) => inner,
            Err(poisoned) => poisoned.into_inner(),
        };
        CacheStats {
            entries: inner.entries.len() as u64,
            hits: inner.hits,
            misses: inner.misses,
            last_project_micros: inner.last_project_micros,
        }
    }
}

/// Process-wide cache shared by every endpoint and HTTP connection.
///
/// A process serves one live artifact plus a bounded number of archived runs;
/// 16 projections keep a small working set without unbounded growth.
pub fn global_cache() -> &'static ProjectionCache {
    static CACHE: OnceLock<ProjectionCache> = OnceLock::new();
    CACHE.get_or_init(|| ProjectionCache::new_stale_while_revalidate(16))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp_artifact(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "mtl-cache-{name}-{}-{}.log",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&path, "").unwrap();
        path
    }

    fn append(path: &Path, event: serde_json::Value) {
        let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
        writeln!(file, "{event}").unwrap();
    }

    #[test]
    fn reuses_projection_until_artifact_changes() {
        let path = temp_artifact("reuse");
        let cache = ProjectionCache::new(4);
        let first = cache.project("live", &path);
        let second = cache.project("live", &path);
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(cache.stats().hits, 1);
        assert_eq!(cache.stats().misses, 1);

        append(
            &path,
            serde_json::json!({
                "timestamp_ns": 1_700_000_000_000_000_000u64,
                "pid": 4001,
                "comm": "claude",
                "source": "process",
                "data": {"event": "EXEC", "pid": 4001, "ppid": 1, "comm": "claude",
                         "filename": "/usr/local/bin/claude",
                         "start_time_ns": 1_700_000_000_000_000_000u64},
            }),
        );
        let third = cache.project("live", &path);
        assert!(!Arc::ptr_eq(&first, &third));
        assert_eq!(third.sessions.len(), 1);
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn missing_artifact_is_an_explicit_empty_projection_without_stale_data() {
        let path = std::env::temp_dir().join(format!(
            "mtl-cache-missing-{}.log",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let cache = ProjectionCache::new(2);
        let projected = cache.project("live", &path);
        assert!(projected.sessions.is_empty());
        assert_eq!(projected.diagnostics.source, "events_artifact");
        assert_eq!(projected.diagnostics.line_errors, 0);
    }

    #[test]
    fn capacity_evicts_oldest_entry_not_errors() {
        let cache = ProjectionCache::new(1);
        let first = temp_artifact("a");
        let second = temp_artifact("b");
        let _ = cache.project("live", &first);
        let _ = cache.project("live", &second);
        let _third = cache.project("live", &first);
        assert_eq!(cache.stats().entries, 1);
        std::fs::remove_file(first).ok();
        std::fs::remove_file(second).ok();
    }
}

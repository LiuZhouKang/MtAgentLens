// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Bounded runs index + dry-run retention policy.
//!
//! Two responsibilities, both read-only:
//!
//! * [`RunsIndexCache`] bounds and caches the `env/runs` directory scan so
//!   `/api/runs` does not re-read every `summary.json` on every request. The
//!   cache is keyed by runs root, honours a TTL, and reports scan errors and
//!   truncation instead of failing the whole index.
//! * [`evaluate`] computes *dry-run* retention candidates from index metadata
//!   (max runs / max age / max bytes). It performs **no deletion**: pruning is
//!   an explicit operator action documented in `docs/operations/deployment.md`.
//!
//! The module deliberately contains no `std::fs::remove*` call; a unit test
//! scans its own source to keep the dry-run guarantee honest.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

pub(crate) const RUNS_INDEX_SCHEMA: &str = "mtagentlens.runs-index/v1";
pub(crate) const RETENTION_SCHEMA: &str = "mtagentlens.retention/v1";
pub(crate) const RETENTION_NOTE: &str =
    "dry-run only: no files were deleted or modified; pruning is an operator action with a backup";
pub(crate) const DEFAULT_INDEX_TTL_MS: u64 = 3_000;
pub(crate) const MAX_INDEX_TTL_MS: u64 = 60_000;
/// Bound on how many candidate run directories one scan considers.
pub(crate) const MAX_SCAN_RUNS: usize = 1_000;
/// Larger `summary.json` files are treated as malformed index input.
pub(crate) const MAX_SUMMARY_BYTES: u64 = 2 * 1024 * 1024;
/// Bound on entries walked when sizing one run directory.
pub(crate) const MAX_SIZE_WALK_ENTRIES: usize = 10_000;
pub(crate) const DEFAULT_INDEX_LIMIT: usize = 100;
pub(crate) const MAX_INDEX_LIMIT: usize = 500;

const DAY_SECONDS: u64 = 86_400;

/// One run row in the bounded index.
#[derive(Debug, Clone)]
pub(crate) struct RunsIndexEntry {
    pub(crate) run_id: String,
    /// Legacy `/api/runs` element payload (`run_summary_value`).
    pub(crate) payload: Value,
    pub(crate) run_dir: PathBuf,
    /// Total bytes under the run directory (bounded walk; usable for policy).
    pub(crate) size_bytes: u64,
    /// Latest modification time observed in the run directory (ns since epoch).
    pub(crate) last_modified_ns: u64,
    /// Lowercased haystack: run id + summary fields (agent/model/status raw).
    pub(crate) search: String,
}

/// Result of one bounded directory scan.
#[derive(Debug, Clone, Default)]
pub(crate) struct RunsIndexData {
    pub(crate) root: PathBuf,
    pub(crate) entries: Vec<RunsIndexEntry>,
    /// Candidate directories considered before the scan bound.
    pub(crate) scanned: usize,
    /// Directories skipped due to unreadable/malformed summaries.
    pub(crate) errors: u64,
    /// True when the scan bound stopped the index before the directory ended.
    pub(crate) truncated: bool,
    /// Set when the runs directory itself could not be read (endpoint → 500).
    pub(crate) read_error: Option<String>,
}

/// Cache view handed to a request.
#[derive(Debug, Clone)]
pub(crate) struct RunsIndexView {
    pub(crate) entries: Vec<RunsIndexEntry>,
    pub(crate) errors: u64,
    pub(crate) truncated: bool,
    pub(crate) cache_age_ms: u64,
    pub(crate) read_error: Option<String>,
}

/// TTL cache for the bounded runs index, keyed by runs root.
#[derive(Debug)]
pub(crate) struct RunsIndexCache {
    ttl: Duration,
    state: Mutex<Option<Cached>>,
}

#[derive(Debug)]
struct Cached {
    data: RunsIndexData,
    loaded_at: Instant,
}

impl RunsIndexCache {
    pub(crate) fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            state: Mutex::new(None),
        }
    }

    /// Return the cached index when the root matches and the TTL has not
    /// elapsed; otherwise call `load` once and cache the result.
    ///
    /// The loader runs while the cache lock is held, so concurrent requests at
    /// expiry collapse into one scan. Callers must invoke this from a blocking
    /// context (`spawn_blocking`) because the loader does directory I/O.
    pub(crate) fn get_or_load_at<F>(&self, root: &Path, now: Instant, load: F) -> RunsIndexView
    where
        F: FnOnce() -> RunsIndexData,
    {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let reuse = match guard.as_ref() {
            Some(cached) => {
                cached.data.root == root
                    && now
                        .checked_duration_since(cached.loaded_at)
                        .unwrap_or_default()
                        <= self.ttl
            }
            None => false,
        };
        if !reuse {
            *guard = Some(Cached {
                data: load(),
                loaded_at: now,
            });
        }
        let cached = guard.as_ref().expect("cache populated");
        RunsIndexView {
            entries: cached.data.entries.clone(),
            errors: cached.data.errors,
            truncated: cached.data.truncated,
            read_error: cached.data.read_error.clone(),
            cache_age_ms: now
                .checked_duration_since(cached.loaded_at)
                .unwrap_or_default()
                .as_millis() as u64,
        }
    }

    pub(crate) fn get_or_load<F>(&self, root: &Path, load: F) -> RunsIndexView
    where
        F: FnOnce() -> RunsIndexData,
    {
        self.get_or_load_at(root, Instant::now(), load)
    }
}

/// TTL from `MTL_RUNS_INDEX_TTL_MS` (default 3000 ms, clamped to [0, 60000]).
pub(crate) fn index_ttl_from_env() -> Duration {
    let millis = std::env::var("MTL_RUNS_INDEX_TTL_MS")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_INDEX_TTL_MS)
        .min(MAX_INDEX_TTL_MS);
    Duration::from_millis(millis)
}

/// Bounded recursive size/mtime walk for one run directory.
///
/// Returns `(bytes, latest_mtime_ns, capped)`. Symlinks are not followed; the
/// walk stops after [`MAX_SIZE_WALK_ENTRIES`] entries and reports `capped`.
pub(crate) fn directory_usage(root: &Path) -> (u64, u64, bool) {
    let mut bytes = 0u64;
    let mut latest_ns = 0u64;
    let mut capped = false;
    let mut stack = vec![root.to_path_buf()];
    let mut seen = 0usize;
    while let Some(path) = stack.pop() {
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        seen += 1;
        if seen > MAX_SIZE_WALK_ENTRIES {
            capped = true;
            break;
        }
        if let Ok(modified) = metadata.modified()
            && let Ok(duration) = modified.duration_since(UNIX_EPOCH)
        {
            latest_ns = latest_ns.max(duration.as_nanos() as u64);
        }
        if metadata.is_dir() {
            let Ok(read_dir) = std::fs::read_dir(&path) else {
                continue;
            };
            for entry in read_dir.filter_map(Result::ok) {
                stack.push(entry.path());
            }
        } else if metadata.is_file() {
            bytes = bytes.saturating_add(metadata.len());
        }
    }
    (bytes, latest_ns, capped)
}

/// Decode `YYYYMMDD-HHMMSS` run-id prefixes into ns since the Unix epoch.
pub(crate) fn run_timestamp_ns(run_id: &str) -> Option<u64> {
    let bytes = run_id.as_bytes();
    if bytes.len() < 15 || bytes[8] != b'-' {
        return None;
    }
    let date = &run_id[..8];
    let time = &run_id[9..15];
    if !date.bytes().all(|byte| byte.is_ascii_digit())
        || !time.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let year: i64 = date[0..4].parse().ok()?;
    let month: i64 = date[4..6].parse().ok()?;
    let day: i64 = date[6..8].parse().ok()?;
    let hour: u64 = time[0..2].parse().ok()?;
    let minute: u64 = time[2..4].parse().ok()?;
    let second: u64 = time[4..6].parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let seconds = days
        .checked_mul(DAY_SECONDS as i64)?
        .checked_add((hour * 3_600 + minute * 60 + second) as i64)?;
    u64::try_from(seconds).ok()?.checked_mul(1_000_000_000)
}

/// Howard Hinnant's `days_from_civil` (days since 1970-01-01).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_prime = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month_prime + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Retention policy read from the environment (all `None` = disabled).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RetentionPolicy {
    pub(crate) max_runs: Option<usize>,
    pub(crate) max_age_days: Option<u64>,
    pub(crate) max_bytes: Option<u64>,
}

impl RetentionPolicy {
    pub(crate) fn enabled(&self) -> bool {
        self.max_runs.is_some() || self.max_age_days.is_some() || self.max_bytes.is_some()
    }
}

/// Parsed policy plus explicit parse errors (reported, policy left disabled).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PolicyParse {
    pub(crate) policy: RetentionPolicy,
    pub(crate) errors: Vec<String>,
}

pub(crate) fn policy_from_env() -> PolicyParse {
    policy_from_values(
        std::env::var("MTL_RETENTION_MAX_RUNS").ok().as_deref(),
        std::env::var("MTL_RETENTION_MAX_AGE_DAYS").ok().as_deref(),
        std::env::var("MTL_RETENTION_MAX_BYTES").ok().as_deref(),
    )
}

/// Testable policy parser. Empty string / `0` disables a limit; malformed
/// values are reported instead of silently ignored.
pub(crate) fn policy_from_values(
    max_runs: Option<&str>,
    max_age_days: Option<&str>,
    max_bytes: Option<&str>,
) -> PolicyParse {
    let mut parse = PolicyParse::default();
    parse.policy.max_runs = parse_usize("MTL_RETENTION_MAX_RUNS", max_runs, &mut parse.errors);
    parse.policy.max_age_days = parse_u64(
        "MTL_RETENTION_MAX_AGE_DAYS",
        max_age_days,
        &mut parse.errors,
    );
    parse.policy.max_bytes = parse_u64("MTL_RETENTION_MAX_BYTES", max_bytes, &mut parse.errors);
    parse
}

fn parse_usize(name: &str, raw: Option<&str>, errors: &mut Vec<String>) -> Option<usize> {
    let raw = raw?.trim();
    if raw.is_empty() {
        return None;
    }
    match raw.parse::<usize>() {
        Ok(0) => None,
        Ok(value) => Some(value),
        Err(_) => {
            errors.push(format!(
                "{name} must be a non-negative integer, got `{raw}`"
            ));
            None
        }
    }
}

fn parse_u64(name: &str, raw: Option<&str>, errors: &mut Vec<String>) -> Option<u64> {
    let raw = raw?.trim();
    if raw.is_empty() {
        return None;
    }
    match raw.parse::<u64>() {
        Ok(0) => None,
        Ok(value) => Some(value),
        Err(_) => {
            errors.push(format!(
                "{name} must be a non-negative integer, got `{raw}`"
            ));
            None
        }
    }
}

/// One dry-run retention candidate with the policy reasons that selected it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RetentionCandidate {
    pub(crate) run_id: String,
    pub(crate) path: PathBuf,
    pub(crate) size_bytes: u64,
    pub(crate) last_modified_ns: u64,
    pub(crate) run_timestamp_ns: Option<u64>,
    pub(crate) age_days: Option<u64>,
    pub(crate) reasons: Vec<&'static str>,
}

/// Dry-run outcome. Contains no delete API by construction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RetentionReport {
    pub(crate) policy: RetentionPolicy,
    pub(crate) policy_errors: Vec<String>,
    pub(crate) scanned_runs: usize,
    pub(crate) scanned_bytes: u64,
    pub(crate) index_truncated: bool,
    pub(crate) index_errors: u64,
    pub(crate) candidates: Vec<RetentionCandidate>,
}

impl RetentionReport {
    pub(crate) fn eligible_count(&self) -> usize {
        self.candidates.len()
    }

    /// Operator-facing JSON. `deletion_performed` is hard-coded false.
    pub(crate) fn to_json(&self, cache_age_ms: u64, generated_at_ns: u64) -> Value {
        let candidates: Vec<Value> = self
            .candidates
            .iter()
            .map(|candidate| {
                json!({
                    "run_id": candidate.run_id,
                    "path": candidate.path.to_string_lossy(),
                    "size_bytes": candidate.size_bytes,
                    "last_modified_ns": candidate.last_modified_ns,
                    "run_timestamp_ns": candidate.run_timestamp_ns,
                    "age_days": candidate.age_days,
                    "reasons": candidate.reasons,
                })
            })
            .collect();
        json!({
            "schema": RETENTION_SCHEMA,
            "generated_at_ns": generated_at_ns,
            "dry_run": true,
            "deletion_performed": false,
            "note": RETENTION_NOTE,
            "policy": {
                "enabled": self.policy.enabled(),
                "max_runs": self.policy.max_runs,
                "max_age_days": self.policy.max_age_days,
                "max_bytes": self.policy.max_bytes,
                "errors": self.policy_errors,
            },
            "scanned": {
                "runs": self.scanned_runs,
                "bytes": self.scanned_bytes,
                "index_truncated": self.index_truncated,
                "index_errors": self.index_errors,
                "cache_age_ms": cache_age_ms,
            },
            "eligible": {
                "count": self.eligible_count(),
                "bytes": self.candidates.iter().map(|candidate| candidate.size_bytes).sum::<u64>(),
            },
            "candidates": candidates,
            "operator_action": {
                "automatic": false,
                "requires_backup": true,
                "dry_run_only": true,
            },
        })
    }
}

/// Compute dry-run candidates from index metadata. Pure and deterministic.
pub(crate) fn evaluate(
    parse: &PolicyParse,
    entries: &[RunsIndexEntry],
    now: SystemTime,
    index_truncated: bool,
    index_errors: u64,
) -> RetentionReport {
    let now_ns = now
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let policy = parse.policy.clone();
    let mut reasons: Vec<Vec<&'static str>> = vec![Vec::new(); entries.len()];
    let mut ages: Vec<Option<u64>> = vec![None; entries.len()];

    for (index, entry) in entries.iter().enumerate() {
        let timestamp_ns = run_timestamp_ns(&entry.run_id)
            .filter(|timestamp| *timestamp > 0)
            .or_else(|| (entry.last_modified_ns > 0).then_some(entry.last_modified_ns));
        let age_days = timestamp_ns.map(|timestamp| {
            now_ns
                .saturating_sub(timestamp)
                .saturating_div(DAY_SECONDS * 1_000_000_000)
        });
        ages[index] = age_days;
        if let (Some(max_age_days), Some(age_days)) = (policy.max_age_days, age_days)
            && age_days > max_age_days
        {
            reasons[index].push("older_than_max_age_days");
        }
    }

    // Newest-first is the index order; keep the first `max_runs`.
    if let Some(max_runs) = policy.max_runs {
        for (index, entry_reasons) in reasons.iter_mut().enumerate() {
            if index >= max_runs {
                entry_reasons.push("exceeds_max_run_count");
            }
        }
    }

    // Total bytes: keep newest runs while the cumulative size stays within the
    // budget; everything after the first overflow is eligible.
    if let Some(max_bytes) = policy.max_bytes {
        let mut cumulative = 0u64;
        let mut over_budget = false;
        for (index, entry) in entries.iter().enumerate() {
            if over_budget {
                reasons[index].push("exceeds_max_total_bytes");
                continue;
            }
            cumulative = cumulative.saturating_add(entry.size_bytes);
            if cumulative > max_bytes {
                over_budget = true;
                reasons[index].push("exceeds_max_total_bytes");
            }
        }
    }

    let candidates: Vec<RetentionCandidate> = entries
        .iter()
        .enumerate()
        .filter(|(index, _)| !reasons[*index].is_empty())
        .map(|(index, entry)| RetentionCandidate {
            run_id: entry.run_id.clone(),
            path: entry.run_dir.clone(),
            size_bytes: entry.size_bytes,
            last_modified_ns: entry.last_modified_ns,
            run_timestamp_ns: run_timestamp_ns(&entry.run_id),
            age_days: ages[index],
            reasons: reasons[index].clone(),
        })
        .collect();

    let scanned_bytes = entries
        .iter()
        .map(|entry| entry.size_bytes)
        .fold(0u64, u64::saturating_add);
    RetentionReport {
        policy,
        policy_errors: parse.errors.clone(),
        scanned_runs: entries.len(),
        scanned_bytes,
        index_truncated,
        index_errors,
        candidates,
    }
}

// ── pagination cursors ─────────────────────────────────────────────────────

const CURSOR_PREFIX: &str = "v1:";

/// Opaque keyset cursor: base64url(`v1:<last run_id>`), newest-first keyset.
pub(crate) fn encode_cursor(run_id: &str) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(format!("{CURSOR_PREFIX}{run_id}"))
}

pub(crate) fn decode_cursor(cursor: &str) -> Option<String> {
    use base64::Engine as _;
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(cursor)
        .ok()?;
    let text = String::from_utf8(decoded).ok()?;
    let run_id = text.strip_prefix(CURSOR_PREFIX)?;
    if run_id.is_empty() || run_id.chars().any(char::is_control) {
        return None;
    }
    Some(run_id.to_string())
}

/// Diagnostics block shared by `/api/runs?limit=` responses.
pub(crate) fn index_diagnostics(
    total: usize,
    returned: usize,
    truncated: bool,
    cache_age_ms: u64,
    errors: u64,
) -> Value {
    json!({
        "total": total,
        "returned": returned,
        "truncated": truncated,
        "cache_age_ms": cache_age_ms,
        "errors": errors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(run_id: &str, size: u64, modified_ns: u64) -> RunsIndexEntry {
        RunsIndexEntry {
            run_id: run_id.to_string(),
            payload: json!({"run_id": run_id}),
            run_dir: PathBuf::from(format!("/runs/{run_id}")),
            size_bytes: size,
            last_modified_ns: modified_ns,
            search: format!("{run_id} agent model completed").to_lowercase(),
        }
    }

    fn now_at_ns(timestamp_ns: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_nanos(timestamp_ns)
    }

    #[test]
    fn cache_serves_stale_until_ttl_then_reloads() {
        let cache = RunsIndexCache::new(Duration::from_millis(2_000));
        let root = Path::new("/repo/env/runs");
        let t0 = Instant::now();
        let loads = std::cell::Cell::new(0);
        let view = cache.get_or_load_at(root, t0, || {
            loads.set(loads.get() + 1);
            RunsIndexData {
                root: root.to_path_buf(),
                entries: vec![entry("20260101-000000-a", 10, 1)],
                scanned: 1,
                errors: 0,
                truncated: false,
                read_error: None,
            }
        });
        assert_eq!(view.entries.len(), 1);
        assert_eq!(view.cache_age_ms, 0);
        assert_eq!(loads.get(), 1);

        // Within TTL: cached, even if a fresh loader would return other data.
        let view = cache.get_or_load_at(root, t0 + Duration::from_millis(1_999), || {
            loads.set(loads.get() + 1);
            RunsIndexData {
                root: root.to_path_buf(),
                entries: vec![],
                scanned: 0,
                errors: 0,
                truncated: false,
                read_error: None,
            }
        });
        assert_eq!(view.entries.len(), 1);
        assert_eq!(view.cache_age_ms, 1_999);
        assert_eq!(loads.get(), 1, "loads must be collapsed inside the TTL");

        // At/after TTL: reload.
        let view = cache.get_or_load_at(root, t0 + Duration::from_millis(2_001), || {
            loads.set(loads.get() + 1);
            RunsIndexData {
                root: root.to_path_buf(),
                entries: vec![entry("20260102-000000-b", 20, 2)],
                scanned: 1,
                errors: 0,
                truncated: false,
                read_error: None,
            }
        });
        assert_eq!(view.entries[0].run_id, "20260102-000000-b");
        assert_eq!(loads.get(), 2);
    }

    #[test]
    fn cache_reloads_when_the_runs_root_changes() {
        let cache = RunsIndexCache::new(Duration::from_secs(30));
        let t0 = Instant::now();
        for (root, run_id) in [
            ("/repo-a/env/runs", "20260101-000000-a"),
            ("/repo-b/env/runs", "20260102-000000-b"),
        ] {
            let root = Path::new(root);
            let view = cache.get_or_load_at(root, t0, || RunsIndexData {
                root: root.to_path_buf(),
                entries: vec![entry(run_id, 1, 1)],
                scanned: 1,
                errors: 0,
                truncated: false,
                read_error: None,
            });
            assert_eq!(view.entries[0].run_id, run_id);
        }
    }

    #[test]
    fn malformed_policy_values_are_reported_and_disabled() {
        let parse = policy_from_values(Some("abc"), Some("-3"), Some("12x"));
        assert_eq!(parse.policy, RetentionPolicy::default());
        assert_eq!(parse.errors.len(), 3);
        let parse = policy_from_values(Some("0"), Some(""), Some("  "));
        assert_eq!(parse.policy, RetentionPolicy::default());
        assert!(parse.errors.is_empty());
        let parse = policy_from_values(Some("10"), Some("7"), Some("1048576"));
        assert_eq!(
            parse.policy,
            RetentionPolicy {
                max_runs: Some(10),
                max_age_days: Some(7),
                max_bytes: Some(1_048_576)
            }
        );
    }

    #[test]
    fn max_runs_keeps_the_newest_entries() {
        let entries = vec![
            entry("20260103-000000-c", 1, 1),
            entry("20260102-000000-b", 1, 1),
            entry("20260101-000000-a", 1, 1),
        ];
        let parse = policy_from_values(Some("2"), None, None);
        let report = evaluate(&parse, &entries, now_at_ns(0), false, 0);
        assert_eq!(report.eligible_count(), 1);
        assert_eq!(report.candidates[0].run_id, "20260101-000000-a");
        assert_eq!(report.candidates[0].reasons, vec!["exceeds_max_run_count"]);
    }

    #[test]
    fn age_policy_uses_run_id_timestamp_and_reports_days() {
        let now = run_timestamp_ns("20260110-000000-now").unwrap();
        let entries = vec![
            entry("20260110-000000-now", 5, 0),
            entry("20260101-000000-old", 5, 0),
        ];
        let parse = policy_from_values(None, Some("3"), None);
        let report = evaluate(&parse, &entries, now_at_ns(now), false, 0);
        assert_eq!(report.eligible_count(), 1);
        let candidate = &report.candidates[0];
        assert_eq!(candidate.run_id, "20260101-000000-old");
        assert_eq!(candidate.age_days, Some(9));
        assert_eq!(candidate.reasons, vec!["older_than_max_age_days"]);
    }

    #[test]
    fn byte_policy_keeps_newest_within_budget_and_reports_reason() {
        let entries = vec![
            entry("20260103-000000-c", 100, 1),
            entry("20260102-000000-b", 100, 1),
            entry("20260101-000000-a", 100, 1),
        ];
        let parse = policy_from_values(None, None, Some("150"));
        let report = evaluate(&parse, &entries, now_at_ns(0), false, 0);
        // 100 (c) fits; 100+100 (b) overflows and is eligible together with a.
        assert_eq!(report.eligible_count(), 2);
        assert_eq!(report.candidates[0].run_id, "20260102-000000-b");
        assert_eq!(report.candidates[1].run_id, "20260101-000000-a");
        assert!(
            report
                .candidates
                .iter()
                .all(|candidate| candidate.reasons == vec!["exceeds_max_total_bytes"])
        );
    }

    #[test]
    fn combined_policies_collect_all_reasons() {
        let now = run_timestamp_ns("20260110-000000-now").unwrap();
        let entries = vec![
            entry("20260110-000000-now", 100, 0),
            entry("20260109-000000-b", 100, 0),
            entry("20251201-000000-old", 100, 0),
        ];
        let parse = policy_from_values(Some("1"), Some("3"), Some("150"));
        let report = evaluate(&parse, &entries, now_at_ns(now), true, 2);
        assert_eq!(report.eligible_count(), 2);
        let old = &report.candidates[1];
        assert_eq!(old.run_id, "20251201-000000-old");
        assert_eq!(
            old.reasons,
            vec![
                "older_than_max_age_days",
                "exceeds_max_run_count",
                "exceeds_max_total_bytes"
            ]
        );
        assert!(report.index_truncated);
        assert_eq!(report.index_errors, 2);
        let json = report.to_json(123, 456);
        assert_eq!(json["deletion_performed"], false);
        assert_eq!(json["dry_run"], true);
        assert_eq!(json["scanned"]["cache_age_ms"], 123);
        assert_eq!(json["policy"]["max_runs"], 1);
        assert_eq!(json["eligible"]["count"], 2);
        assert!(
            json["note"]
                .as_str()
                .unwrap()
                .contains("no files were deleted")
        );
    }

    #[test]
    fn disabled_policy_has_no_candidates() {
        let entries = vec![entry("20260101-000000-a", 1, 1)];
        let parse = policy_from_values(None, None, None);
        let report = evaluate(&parse, &entries, now_at_ns(0), false, 0);
        assert_eq!(report.eligible_count(), 0);
        let json = report.to_json(0, 0);
        assert_eq!(json["policy"]["enabled"], false);
        assert_eq!(json["deletion_performed"], false);
    }

    #[test]
    fn cursor_round_trips_and_rejects_malformed_values() {
        let cursor = encode_cursor("20260101-000000-a");
        assert_eq!(decode_cursor(&cursor).as_deref(), Some("20260101-000000-a"));
        assert!(decode_cursor("not-base64!!").is_none());
        assert!(decode_cursor("").is_none());
        use base64::Engine as _;
        let wrong_prefix = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode("v2:run");
        assert!(decode_cursor(&wrong_prefix).is_none());
        let empty_run = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode("v1:");
        assert!(decode_cursor(&empty_run).is_none());
    }

    #[test]
    fn run_id_timestamp_parses_and_rejects_bad_shapes() {
        assert_eq!(
            run_timestamp_ns("20260101-000000-a"),
            Some(1_767_225_600_000_000_000)
        );
        assert_eq!(run_timestamp_ns("20260101"), None);
        assert_eq!(run_timestamp_ns("20261301-000000-a"), None);
        assert_eq!(run_timestamp_ns("not-a-run"), None);
        assert_eq!(run_timestamp_ns("20260101-256000-a"), None);
    }

    #[test]
    fn directory_usage_is_bounded_and_counts_files() {
        let tempdir = tempfile::TempDir::new().unwrap();
        std::fs::write(tempdir.path().join("a.bin"), b"12345").unwrap();
        std::fs::create_dir_all(tempdir.path().join("nested")).unwrap();
        std::fs::write(tempdir.path().join("nested/b.bin"), b"123").unwrap();
        let (bytes, latest_ns, capped) = directory_usage(tempdir.path());
        assert_eq!(bytes, 8);
        assert!(latest_ns > 0);
        assert!(!capped);
    }

    #[test]
    fn the_module_contains_no_deletion_code() {
        let source = include_str!("retention.rs");
        // Split the needles so this test's own source cannot satisfy them.
        let needles = [
            format!("remove_{}", "file("),
            format!("remove_{}", "file"),
            format!("remove_dir_{}", "all("),
            format!("remove_dir_{}", "all"),
            format!("remove_{}", "dir("),
            format!("delete_{}", "run"),
        ];
        for forbidden in needles {
            assert!(
                !source.contains(&forbidden),
                "retention.rs must stay dry-run only; found `{forbidden}`"
            );
        }
    }
}

// SPDX-License-Identifier: Apache-2.0 OR MIT
//
// correlator_index.rs — incremental inverted index for EvidenceCorrelator (M2b).
//
// The streaming correlator used to scan (and clone) the whole counterpart
// buffer for every new intent/action. This module keeps the candidate set
// *exactly* the set of buffered items that could pass `try_correlate`, while
// touching only candidate buckets:
//
// 1. Process eligibility is exact and cheap: the caller passes the set of
//    counterpart pids for which `SignalSnapshot::can_correlate` holds (the
//    distinct pids are few, so this is O(#processes), not O(#items)).
// 2. Argument eligibility uses an inverted index whose keys are a *superset* of
//    the argument keys `argument_matcher` compares. If two arguments can match
//    at L1–L5, they share at least one inserted key:
//      path↔path  : raw, normalized, component prefix/suffix, basename,
//                   lowercased 8-grams (L5 needs >= 8 chars)
//      cmd↔cmd    : lowercased string + lowercased 3-grams (L5 needs >= 3)
//      cmd↔path   : lowercased 3-grams (both directions) + basename equality
//      url↔url    : lowercased host, 3-grams, port
//      cmd↔url    : lowercased 3-grams
//    Arguments whose strings are shorter than the matcher's minimum are marked
//    `fallback`: the caller then scans the eligible pid buckets for that event
//    (correctness over speed; an explicit counter records it).
// 3. Lineage matches share no argument. They are covered by per-pid "spawn
//    capable intent" buckets (spawn intents may match any descendant action)
//    and by inserting strict-ancestor/descendant candidates for spawn intents.
// 4. Ring/TTL eviction is handled lazily: sequence numbers are monotonic, stale
//    bucket entries are pruned when buckets are read, and the index rebuilds
//    from the live buffers when dead items outnumber live ones. Counters are
//    exposed through `diagnostics()` (no silent drop).

use super::correlator::intent_spawns_process;
use crate::responsibility::types::{Action, Intent, NormalizedArg, ProcessId};
use std::collections::{HashMap, HashSet, VecDeque};

/// Per-item key ceiling. An item that would exceed it is treated as `fallback`
/// instead of inserting a truncated key set (truncation would lose candidates).
pub(super) const MAX_KEYS_PER_ITEM: usize = 256;
/// Fallback (full eligible-pid scan) threshold is not a cap: short arguments
/// are rare in real tool traffic. The counter makes any regression visible.

// Key tags keep the same string text in different roles from colliding.
const TAG_PATH_RAW: u8 = 1;
const TAG_PATH_NORM: u8 = 2;
const TAG_PATH_EDGE: u8 = 3;
const TAG_PATH_BASE: u8 = 4;
const TAG_PATH_GRAM8: u8 = 5;
const TAG_PATH_GRAM3: u8 = 6;
const TAG_CMD_LOWER: u8 = 7;
const TAG_CMD_GRAM3: u8 = 8;
const TAG_URL_HOST: u8 = 9;
const TAG_URL_GRAM3: u8 = 10;
const TAG_URL_PORT: u8 = 11;

const MIN_COMMAND_LEN: usize = 3;
const MIN_PATH_SUBSTRING: usize = 8;

fn fnv1a(tag: u8, bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    hash ^= tag as u64;
    hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn add_key(keys: &mut Vec<u64>, tag: u8, text: &str) {
    keys.push(fnv1a(tag, text.as_bytes()));
}

fn add_grams(keys: &mut Vec<u64>, tag: u8, lower: &str, gram: usize) {
    let bytes = lower.as_bytes();
    if bytes.len() < gram {
        return;
    }
    for window in bytes.windows(gram) {
        keys.push(fnv1a(tag, window));
    }
}

/// Conservative index keys for one item's arguments.
#[derive(Debug, Default)]
pub(super) struct ArgKeys {
    /// Hashed inverted-index keys (superset of matcher-compatible args).
    pub(super) keys: Vec<u64>,
    /// True when the argument set could match a counterpart the keys do not
    /// represent (short strings). Callers must scan eligible pids instead.
    pub(super) fallback: bool,
    /// Intent-only: `intent_spawns_process` (lineage may match without args).
    pub(super) spawns: bool,
}

impl ArgKeys {
    fn finish(mut self) -> Self {
        self.keys.sort_unstable();
        self.keys.dedup();
        if self.keys.len() > MAX_KEYS_PER_ITEM {
            self.keys.clear();
            self.fallback = true;
        }
        self
    }
}

fn push_path_match_keys(keys: &mut Vec<u64>, fallback: &mut bool, path: &str) {
    add_key(keys, TAG_PATH_RAW, path);
    let normalized = normalize_path(path);
    add_key(keys, TAG_PATH_NORM, &normalized);
    // L3 path containment: the shorter path is a prefix/suffix of the longer at
    // a component boundary, so index both directions for every component edge.
    push_path_edges(keys, &normalized);
    let lower = path.to_lowercase();
    add_grams(keys, TAG_PATH_GRAM8, &lower, MIN_PATH_SUBSTRING);
    let basename = path_basename(path);
    if !basename.is_empty() {
        let basename_lower = basename.to_lowercase();
        add_key(keys, TAG_PATH_BASE, &basename_lower);
        if basename.chars().count() < MIN_COMMAND_LEN {
            // Command↔path L4 can match a 1–2 char basename against a longer
            // command; no 3-gram exists for it.
            *fallback = true;
        }
    }
    // Paths shorter than the L5 minimum can still match exactly/normalized/
    // basename; comments above show those keys exist. Nothing else to add.
    let _ = MIN_PATH_SUBSTRING;
}

/// Full index keys for a buffered path: match keys plus lowercased 3-grams,
/// which are queried only by Command items (command↔path L3/L4/L5). Path items
/// must not query these grams — a short common path prefix would otherwise put
/// every path in one bucket.
fn push_path_keys(keys: &mut Vec<u64>, fallback: &mut bool, path: &str) {
    push_path_match_keys(keys, fallback, path);
    add_grams(keys, TAG_PATH_GRAM3, &path.to_lowercase(), 3);
}

fn push_path_edges(keys: &mut Vec<u64>, normalized: &str) {
    let components: Vec<&str> = normalized
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    if components.is_empty() {
        return;
    }
    let mut prefix = String::new();
    for component in &components {
        prefix.push('/');
        prefix.push_str(component);
        add_key(keys, TAG_PATH_EDGE, &prefix);
    }
    let mut suffix = String::new();
    for component in components.iter().rev() {
        suffix.insert_str(0, &format!("/{component}"));
        add_key(keys, TAG_PATH_EDGE, &suffix);
    }
}

fn push_command_keys(keys: &mut Vec<u64>, fallback: &mut bool, command: &str) {
    if command.trim().is_empty() {
        return; // compare_commands/compare_command_to_path reject empty
    }
    let lower = command.to_lowercase();
    add_key(keys, TAG_CMD_LOWER, &lower);
    if lower.chars().count() < MIN_COMMAND_LEN {
        *fallback = true;
        return;
    }
    add_grams(keys, TAG_CMD_GRAM3, &lower, 3);
}

fn push_url_keys(keys: &mut Vec<u64>, fallback: &mut bool, host: &str, port: Option<u16>) {
    let lower = host.trim().to_lowercase();
    add_key(keys, TAG_URL_HOST, &lower);
    if let Some(port) = port {
        keys.push(fnv1a(TAG_URL_PORT, &port.to_le_bytes()));
    }
    if lower.chars().count() < MIN_COMMAND_LEN {
        // Same-containment/substring matches need a 3-gram; port/equality are
        // keyed above, but a short host could still be contained in a command.
        *fallback = true;
        return;
    }
    add_grams(keys, TAG_URL_GRAM3, &lower, 3);
}

fn push_arg_keys(keys: &mut Vec<u64>, fallback: &mut bool, arg: &NormalizedArg) {
    match arg {
        NormalizedArg::Path(path) => push_path_keys(keys, fallback, path),
        NormalizedArg::Command(command) => push_command_keys(keys, fallback, command),
        NormalizedArg::Url { host, port } => push_url_keys(keys, fallback, host, *port),
        NormalizedArg::Content(_)
        | NormalizedArg::OpenFlags(_)
        | NormalizedArg::PathCaptureIncomplete { .. } => {}
    }
}

/// Build keys for an intent's tool arguments.
pub(super) fn intent_arg_keys(intent: &Intent) -> ArgKeys {
    let mut keys = Vec::new();
    let mut fallback = false;
    for arg in &intent.tool_args {
        push_arg_keys(&mut keys, &mut fallback, arg);
    }
    ArgKeys {
        keys,
        fallback,
        spawns: intent_spawns_process(intent),
    }
    .finish()
}

/// Build keys for an action's normalized arguments.
pub(super) fn action_arg_keys(action: &Action) -> ArgKeys {
    let mut keys = Vec::new();
    let mut fallback = false;
    for arg in &action.normalized_args {
        push_arg_keys(&mut keys, &mut fallback, arg);
    }
    ArgKeys {
        keys,
        fallback,
        spawns: false,
    }
    .finish()
}

/// Query keys selected from a new item's argument mix. Different counterpart
/// argument types are reachable through different key families, so we query the
/// union of the families the matcher could compare against.
pub(super) fn query_keys(args: &[NormalizedArg]) -> ArgKeys {
    let mut keys = Vec::new();
    let mut fallback = false;
    for arg in args {
        match arg {
            NormalizedArg::Path(path) => {
                // Path↔path matching uses exact/normalized/edge/basename/8-gram
                // keys only; lowercased 3-grams are a cross-type key that would
                // otherwise match every path sharing a short prefix.
                push_path_match_keys(&mut keys, &mut fallback, path);
                // Path (new) vs buffered Command: L3/L4/L5 need a 3-gram of the
                // lowercased path. Buffered commands are indexed by C_GRAM3.
                let lower = path.to_lowercase();
                add_grams(&mut keys, TAG_CMD_GRAM3, &lower, 3);
                let basename = path_basename(path).to_lowercase();
                if !basename.is_empty() {
                    add_key(&mut keys, TAG_CMD_LOWER, &basename);
                }
            }
            NormalizedArg::Command(command) => {
                push_command_keys(&mut keys, &mut fallback, command);
                let lower = command.to_lowercase();
                // Command (new) vs buffered Path: L3/L4/L5 need a 3-gram of the
                // lowercased command; buffered paths carry P_GRAM3.
                add_grams(&mut keys, TAG_PATH_GRAM3, &lower, 3);
                add_key(&mut keys, TAG_PATH_BASE, &lower);
                // Command (new) vs buffered Url: host containment needs a
                // 3-gram of the lowercased command; urls carry U_GRAM3.
                add_grams(&mut keys, TAG_URL_GRAM3, &lower, 3);
            }
            NormalizedArg::Url { host, port } => {
                push_url_keys(&mut keys, &mut fallback, host, *port);
                let lower = host.trim().to_lowercase();
                // Url (new) vs buffered Command: host containment -> shared
                // 3-gram of the host; commands carry C_GRAM3.
                add_grams(&mut keys, TAG_CMD_GRAM3, &lower, 3);
            }
            NormalizedArg::Content(_)
            | NormalizedArg::OpenFlags(_)
            | NormalizedArg::PathCaptureIncomplete { .. } => {}
        }
    }
    ArgKeys {
        keys,
        fallback,
        spawns: false,
    }
    .finish()
}

// ─── Index ────────────────────────────────────────────────────────────

/// Incremental inverted index for one side of the correlator (intents or
/// actions). Entries are absolute buffer sequence numbers; stale prefix entries
/// are pruned lazily and the whole index rebuilds when dead items dominate.
#[derive(Debug, Default)]
pub(super) struct SideIndex {
    buckets: HashMap<(ProcessId, u64), VecDeque<u64>>,
    by_pid: HashMap<ProcessId, VecDeque<u64>>,
    spawn_by_pid: HashMap<ProcessId, VecDeque<u64>>,
    fallback_by_pid: HashMap<ProcessId, VecDeque<u64>>,
    bucket_entries: u64,
    live_items: u64,
    fallback_items: u64,
    dead_items: u64,
    last_front: u64,
    rebuilds: u64,
    fallback_queries: u64,
    max_candidates: usize,
    last_candidates: usize,
}

impl SideIndex {
    pub(super) fn new() -> Self {
        Self {
            last_candidates: 0,
            ..Self::default()
        }
    }

    /// Drop entries for items the buffer has already evicted.
    pub(super) fn observe_front(&mut self, front_seq: u64) {
        if front_seq >= self.last_front {
            let evicted = front_seq - self.last_front;
            self.dead_items = self.dead_items.saturating_add(evicted);
            self.live_items = self.live_items.saturating_sub(evicted);
            self.last_front = front_seq;
        } else {
            // Buffer was drained/reset behind our back: count everything dead so
            // the next call rebuilds from the live buffer.
            self.dead_items = self.dead_items.saturating_add(self.live_items);
            self.last_front = 0;
            self.rebuilds = self.rebuilds.saturating_add(1);
            self.live_items = 0;
            self.buckets.clear();
            self.by_pid.clear();
            self.spawn_by_pid.clear();
            self.fallback_by_pid.clear();
            self.bucket_entries = 0;
            self.fallback_items = 0;
        }
    }

    pub(super) fn should_rebuild(&self) -> bool {
        self.dead_items > 1024 && self.dead_items > self.live_items
    }

    pub(super) fn clear(&mut self) {
        self.buckets.clear();
        self.by_pid.clear();
        self.spawn_by_pid.clear();
        self.fallback_by_pid.clear();
        self.bucket_entries = 0;
        self.live_items = 0;
        self.fallback_items = 0;
        self.dead_items = 0;
        self.last_front = 0;
    }

    pub(super) fn reset_front(&mut self, front_seq: u64) {
        self.last_front = front_seq;
        self.dead_items = 0;
    }

    /// Count one full rebuild from the live buffer (diagnostics only).
    pub(super) fn mark_rebuilt(&mut self) {
        self.rebuilds = self.rebuilds.saturating_add(1);
    }

    pub(super) fn insert(&mut self, seq: u64, process_id: ProcessId, keys: &ArgKeys, spawns: bool) {
        self.live_items += 1;
        self.by_pid.entry(process_id).or_default().push_back(seq);
        if spawns {
            self.spawn_by_pid
                .entry(process_id)
                .or_default()
                .push_back(seq);
        }
        if keys.fallback {
            self.fallback_items += 1;
            self.fallback_by_pid
                .entry(process_id)
                .or_default()
                .push_back(seq);
            return;
        }
        for key in &keys.keys {
            self.buckets
                .entry((process_id, *key))
                .or_default()
                .push_back(seq);
            self.bucket_entries += 1;
        }
    }

    /// Distinct pids currently present (used for process-eligibility checks).
    pub(super) fn pids(&self) -> impl Iterator<Item = ProcessId> + '_ {
        self.by_pid.keys().copied()
    }

    /// True when at least one live item exists for one of `eligible`.
    pub(super) fn has_live_for(&mut self, eligible: &HashSet<ProcessId>, min_seq: u64) -> bool {
        for pid in eligible {
            let Some(bucket) = self.by_pid.get_mut(pid) else {
                continue;
            };
            while bucket.front().is_some_and(|seq| *seq < min_seq) {
                bucket.pop_front();
            }
            if !bucket.is_empty() {
                return true;
            }
        }
        false
    }

    fn extend_bucket(&mut self, pid: ProcessId, key: u64, min_seq: u64, out: &mut Vec<u64>) {
        let Some(bucket) = self.buckets.get_mut(&(pid, key)) else {
            return;
        };
        while bucket.front().is_some_and(|seq| *seq < min_seq) {
            bucket.pop_front();
            self.bucket_entries = self.bucket_entries.saturating_sub(1);
        }
        out.extend(bucket.iter().copied());
    }

    fn extend_pid_bucket(
        buckets: &mut HashMap<ProcessId, VecDeque<u64>>,
        pid: ProcessId,
        min_seq: u64,
        out: &mut Vec<u64>,
    ) {
        let Some(bucket) = buckets.get_mut(&pid) else {
            return;
        };
        while bucket.front().is_some_and(|seq| *seq < min_seq) {
            bucket.pop_front();
        }
        out.extend(bucket.iter().copied());
    }

    /// Candidate sequences: arg-key buckets for the new item's keys, fallback
    /// buckets for eligible counterparts with short args, and — when the new
    /// item can match by lineage — the spawn buckets of the strict
    /// ancestor/descendant pids.
    pub(super) fn candidates(
        &mut self,
        query: &ArgKeys,
        eligible_pids: &HashSet<ProcessId>,
        lineage_all_pids: &[ProcessId],
        lineage_spawn_pids: &[ProcessId],
        min_seq: u64,
    ) -> Vec<u64> {
        let mut out: Vec<u64> = Vec::new();
        if query.fallback {
            self.fallback_queries += 1;
            for pid in eligible_pids {
                Self::extend_pid_bucket(&mut self.by_pid, *pid, min_seq, &mut out);
            }
        } else {
            for pid in eligible_pids {
                for key in &query.keys {
                    self.extend_bucket(*pid, *key, min_seq, &mut out);
                }
                Self::extend_pid_bucket(&mut self.fallback_by_pid, *pid, min_seq, &mut out);
            }
        }
        // Lineage has no argument key: a spawn-capable intent may match any
        // descendant action, a spawn-capable intent may be matched by any
        // descendant action. `lineage_all_pids` covers the action side (every
        // action in those pids); `lineage_spawn_pids` covers the intent side
        // (only spawn-capable intents, tracked by `spawn_by_pid`).
        for pid in lineage_all_pids {
            Self::extend_pid_bucket(&mut self.by_pid, *pid, min_seq, &mut out);
        }
        for pid in lineage_spawn_pids {
            Self::extend_pid_bucket(&mut self.spawn_by_pid, *pid, min_seq, &mut out);
        }
        out.sort_unstable();
        out.dedup();
        self.last_candidates = out.len();
        self.max_candidates = self.max_candidates.max(out.len());
        out
    }

    pub(super) fn diagnostics(&self) -> serde_json::Value {
        serde_json::json!({
            "live_items": self.live_items,
            "bucket_entries": self.bucket_entries,
            "buckets": self.buckets.len(),
            "process_buckets": self.by_pid.len(),
            "fallback_items": self.fallback_items,
            "fallback_queries": self.fallback_queries,
            "dead_items": self.dead_items,
            "rebuilds": self.rebuilds,
            "last_candidates": self.last_candidates,
            "max_candidates": self.max_candidates,
        })
    }
}

// ─── Shared matcher helpers (kept in sync with argument_matcher) ───────

fn normalize_path(path: &str) -> String {
    let p = path.trim();
    let p = if p.starts_with("~/") {
        format!("/root/{}", &p[2..])
    } else if p == "~" {
        "/root".to_string()
    } else {
        p.to_string()
    };
    let p = p.strip_prefix("./").unwrap_or(&p).to_string();
    let mut result = String::with_capacity(p.len());
    let mut last_slash = false;
    for ch in p.chars() {
        if ch == '/' {
            if !last_slash {
                result.push('/');
            }
            last_slash = true;
        } else {
            result.push(ch);
            last_slash = false;
        }
    }
    if result.len() > 1 {
        while result.ends_with('/') {
            result.pop();
        }
    }
    // Resolve . and .. segments exactly like argument_matcher::normalize_path.
    let mut components: Vec<&str> = Vec::new();
    for segment in result.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                components.pop();
            }
            _ => components.push(segment),
        }
    }
    if components.is_empty() {
        return "/".to_string();
    }
    let mut resolved = String::new();
    for component in components {
        resolved.push('/');
        resolved.push_str(component);
    }
    resolved
}

fn path_basename(path: &str) -> String {
    let p = path.trim_end_matches('/');
    if let Some(pos) = p.rfind('/') {
        p[pos + 1..].to_string()
    } else {
        p.to_string()
    }
}

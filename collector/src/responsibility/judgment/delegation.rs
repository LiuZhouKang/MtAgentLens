// SPDX-License-Identifier: Apache-2.0 OR MIT
// Innovation B2: Team-Scale Responsibility Propagation — Delegation edge tracking.
//
// Detects cross-agent delegation by monitoring process parent-child
// relationships between different agents. When Agent A spawns a process
// that becomes Agent B, a delegation edge is created.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// Maximum entries in process_origins before oldest entries are evicted.
const MAX_PROCESS_ORIGINS: usize = 4096;

/// TTL for unclaimed process origins (30 seconds).
const PROCESS_ORIGIN_TTL: Duration = Duration::from_secs(30);

/// A delegation relationship between two agents via process spawning.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
/// An observed process-spawn handoff between two agents.
///
/// Named `Observation` to distinguish it from the persisted
/// `types::policy_types::DelegationRecord` (typed IDs, no comm); the runtime
/// converts one into the other when writing the delegation table.
pub struct DelegationObservation {
    pub delegation_id: String,
    pub from_agent_id: String,
    pub to_agent_id: String,
    pub parent_pid: u32,
    pub parent_start_time_ns: u64,
    pub child_pid: u32,
    pub child_start_time_ns: u64,
    pub timestamp_ns: u64,
    pub child_comm: String,
    pub confidence: f32,
}

pub(crate) struct ProcessOrigin {
    parent_pid: u32,
    parent_start_time_ns: u64,
    parent_agent_id: String,
    timestamp_ns: u64,
    child_start_time_ns: u64,
    child_comm: String,
    child_exe: String,
    recorded_at: Instant,
}

/// One observed process spawn.
///
/// Grouped instead of passed as seven positional arguments: two PIDs, two
/// start times, an agent id, a timestamp and a comm are easy to transpose.
pub struct SpawnObservation<'a> {
    pub parent_pid: u32,
    pub parent_start_time_ns: u64,
    pub child_pid: u32,
    pub child_start_time_ns: u64,
    pub parent_agent_id: &'a str,
    pub timestamp_ns: u64,
    pub child_comm: &'a str,
    pub child_exe: &'a str,
}

/// Tracks process parent-child relationships to detect delegation between agents.
///
/// When a known agent process spawns a child that is later resolved to a different
/// agent, a delegation edge is emitted. This captures subagent, agent-teams, and
/// other multi-agent work-sharing patterns.
pub struct DelegationTracker {
    /// pid → origin info (capped with TTL eviction to prevent memory leak).
    process_origins: HashMap<u32, ProcessOrigin>,
    /// agent_id → set of delegated agent_ids (O(1) dedup via HashSet).
    known_delegations: HashMap<String, HashSet<String>>,
}

impl Default for DelegationTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl DelegationTracker {
    pub fn new() -> Self {
        Self {
            process_origins: HashMap::new(),
            known_delegations: HashMap::new(),
        }
    }

    /// Record a process spawn: a parent pid created a child pid.
    /// `parent_agent_id` is the agent responsible for the parent process.
    pub fn record_spawn(&mut self, spawn: SpawnObservation<'_>) {
        let SpawnObservation {
            parent_pid,
            parent_start_time_ns,
            child_pid,
            child_start_time_ns,
            parent_agent_id,
            timestamp_ns,
            child_comm,
            child_exe,
        } = spawn;
        // Evict expired entries before inserting new ones.
        self.evict_expired();

        // Cap the map size: evict oldest entries if at capacity.
        if self.process_origins.len() >= MAX_PROCESS_ORIGINS {
            // Find and remove the oldest entry.
            let oldest = self
                .process_origins
                .iter()
                .min_by_key(|(_, o)| o.recorded_at)
                .map(|(k, _)| *k);
            if let Some(old_key) = oldest {
                self.process_origins.remove(&old_key);
            }
        }

        self.process_origins.insert(
            child_pid,
            ProcessOrigin {
                parent_pid,
                parent_start_time_ns,
                parent_agent_id: parent_agent_id.to_string(),
                timestamp_ns,
                child_start_time_ns,
                child_comm: child_comm.to_string(),
                child_exe: child_exe.to_string(),
                recorded_at: Instant::now(),
            },
        );
    }

    /// Check if a process was spawned by a different agent.
    /// Returns a DelegationRecord if `child_agent_id` differs from the parent agent.
    pub fn try_delegation(
        &mut self,
        child_pid: u32,
        child_agent_id: &str,
    ) -> Option<DelegationObservation> {
        self.try_delegation_with_parent(child_pid, child_agent_id, |origin| {
            origin.parent_agent_id.clone()
        })
    }

    /// Same as [`Self::try_delegation`] but lets the caller refresh the parent
    /// agent id. Live drain records a *provisional* parent id; the
    /// authoritative drain must rewrite it from the authoritative
    /// process→agent map, otherwise the persisted `from_agent` stays a
    /// provisional UUID and can even equal `to_agent` (ADR-0322).
    pub(crate) fn try_delegation_with_parent(
        &mut self,
        child_pid: u32,
        child_agent_id: &str,
        parent_agent_id: impl FnOnce(&ProcessOrigin) -> String,
    ) -> Option<DelegationObservation> {
        // Peek, do not remove: a rejected origin (tool child, self-delegation,
        // already-known pair) may become a valid delegation later under the
        // authoritative identity, when the same process tree is split into two
        // agents. Removing here dropped 166/166 spawns before finalize in a
        // real capture (ADR-0321).
        let origin = self.process_origins.get(&child_pid)?;

        // Only an agent process can be a delegation target. A tool child
        // (curl, git, python) that received a TLS event before its EXEC was
        // resolved can acquire a distinct provisional agent id; recording it
        // as a delegated agent produced false `DelegationRecord`s and false
        // "verified via process-spawn" boundaries.
        if !crate::responsibility::identity::union_find::is_agent_comm(&origin.child_comm)
            && !crate::framework::agents::is_agent_executable(&origin.child_exe)
        {
            return None;
        }

        let parent_agent_id = parent_agent_id(origin);

        // Self-delegation (same agent) is not a delegation.
        if parent_agent_id == child_agent_id {
            return None;
        }

        // O(1) dedup via HashSet instead of O(n) Vec scan.
        let seen = self
            .known_delegations
            .entry(parent_agent_id.clone())
            .or_default();
        if !seen.insert(child_agent_id.to_string()) {
            return None; // Already recorded this delegation pair.
        }

        let origin = self
            .process_origins
            .remove(&child_pid)
            .expect("peeked origin");
        Some(DelegationObservation {
            delegation_id: format!(
                "deleg-{}-{}-{}",
                parent_agent_id, child_agent_id, origin.timestamp_ns
            ),
            from_agent_id: parent_agent_id,
            to_agent_id: child_agent_id.to_string(),
            parent_pid: origin.parent_pid,
            parent_start_time_ns: origin.parent_start_time_ns,
            child_pid,
            child_start_time_ns: origin.child_start_time_ns,
            timestamp_ns: origin.timestamp_ns,
            child_comm: origin.child_comm,
            confidence: 0.85,
        })
    }

    /// Check all pending spawns for a given agent assignment.
    ///
    /// The caller supplies lookups for exactly the child pids the tracker
    /// holds, so the runtime never has to clone its whole identity map per
    /// event. At 10M process events the previous `pid -> agent` map build was
    /// O(identities) per event and dominated the run.
    /// Pids with a pending spawn origin, for pre-resolving agent ids into an
    /// owned map before the drain (the drain itself borrows the tracker and
    /// the caller may be mutating self).
    pub fn pending_pids(&self) -> Vec<u32> {
        self.process_origins.keys().copied().collect()
    }

    pub fn drain_delegations(
        &mut self,
        mut agent_for_pid: impl FnMut(u32) -> Option<String>,
    ) -> Vec<DelegationObservation> {
        let pids: Vec<u32> = self.process_origins.keys().copied().collect();
        let mut records = Vec::new();
        for child_pid in pids {
            if let Some(child_agent_id) = agent_for_pid(child_pid)
                && let Some(record) = self.try_delegation(child_pid, &child_agent_id)
            {
                records.push(record);
            }
        }
        records
    }

    /// Drain with an explicit parent-id resolver, so the authoritative pass can
    /// rewrite the provisional parent id from the authoritative map.
    pub(crate) fn drain_delegations_with_parent(
        &mut self,
        mut agent_for_pid: impl FnMut(u32) -> Option<String>,
        parent_agent_for_pid: impl Fn(u32) -> Option<String>,
    ) -> Vec<DelegationObservation> {
        let pids: Vec<u32> = self.process_origins.keys().copied().collect();
        let mut records = Vec::new();
        for child_pid in pids {
            if let Some(child_agent_id) = agent_for_pid(child_pid)
                && let Some(record) =
                    self.try_delegation_with_parent(child_pid, &child_agent_id, |origin| {
                        parent_agent_for_pid(origin.parent_pid)
                            .unwrap_or_else(|| origin.parent_agent_id.clone())
                    })
            {
                records.push(record);
            }
        }
        // Bound `known_delegations` by agent-pair count rather than by pending
        // origins. The previous prune removed a pair as soon as its spawn
        // origin was consumed, so the same delegation was re-emitted on every
        // later spawn and the graph accumulated duplicate edges.
        self.cap_known_delegations();
        records
    }

    /// Remove expired process origins (TTL-based eviction).
    fn evict_expired(&mut self) {
        let now = Instant::now();
        self.process_origins
            .retain(|_, origin| now.duration_since(origin.recorded_at) < PROCESS_ORIGIN_TTL);
    }

    /// Keep the dedup table bounded without reopening consumed pairs.
    fn cap_known_delegations(&mut self) {
        const MAX_KNOWN_DELEGATION_PAIRS: usize = 4096;
        let total: usize = self.known_delegations.values().map(HashSet::len).sum();
        if total > MAX_KNOWN_DELEGATION_PAIRS {
            // The cap is far above any real agent population; clearing is the
            // only bounded option and is preferable to unbounded growth.
            self.known_delegations.clear();
        }
    }

    /// Number of pending process origins (for diagnostics).
    pub fn pending_count(&self) -> usize {
        self.process_origins.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spawn<'a>(
        parent_pid: u32,
        parent_start_time_ns: u64,
        child_pid: u32,
        child_start_time_ns: u64,
        parent_agent_id: &'a str,
        timestamp_ns: u64,
        child_comm: &'a str,
        child_exe: &'a str,
    ) -> SpawnObservation<'a> {
        SpawnObservation {
            parent_pid,
            parent_start_time_ns,
            child_pid,
            child_start_time_ns,
            parent_agent_id,
            timestamp_ns,
            child_comm,
            child_exe,
        }
    }

    #[test]
    fn a_rejected_self_delegation_keeps_the_origin_for_a_later_distinct_agent() {
        let mut tracker = DelegationTracker::new();
        tracker.record_spawn(spawn(
            100,
            11,
            200,
            22,
            "agent-a",
            1000,
            "claude-a2",
            "/tmp/claude-a2",
        ));
        // Parent and child currently resolve to the same provisional agent.
        assert!(tracker.try_delegation(200, "agent-a").is_none());
        // After authoritative resolution splits the tree, the same origin must
        // still be present and become a real delegation.
        let record = tracker.try_delegation(200, "agent-b");
        assert!(record.is_some());
        assert_eq!(record.unwrap().to_agent_id.as_str(), "agent-b");
    }

    #[test]
    fn custom_named_agent_binary_is_recognized_by_executable_path() {
        let mut tracker = DelegationTracker::new();
        tracker.record_spawn(spawn(
            100,
            11,
            200,
            22,
            "agent-alpha",
            1000,
            "claude-a2",
            "/tmp/claude-a2",
        ));
        let record = tracker.try_delegation(200, "agent-beta");
        assert!(
            record.is_some(),
            "a custom-named agent binary must still match the claude profile"
        );
    }

    #[test]
    fn detects_cross_agent_delegation() {
        let mut tracker = DelegationTracker::new();
        tracker.record_spawn(spawn(
            100,
            11,
            200,
            22,
            "agent-alpha",
            1000,
            "claude",
            "/usr/bin/claude",
        ));
        let record = tracker.try_delegation(200, "agent-beta");
        assert!(record.is_some());
        let r = record.unwrap();
        assert_eq!(r.from_agent_id, "agent-alpha");
        assert_eq!(r.to_agent_id, "agent-beta");
        assert_eq!(r.child_pid, 200);
    }

    #[test]
    fn ignores_same_agent_spawn() {
        let mut tracker = DelegationTracker::new();
        tracker.record_spawn(spawn(
            100,
            11,
            200,
            22,
            "agent-alpha",
            1000,
            "bash",
            "/usr/bin/bash",
        ));
        let record = tracker.try_delegation(200, "agent-alpha");
        assert!(record.is_none());
    }

    /// A tool child can transiently resolve to a different agent id (TLS
    /// arrives before EXEC). Only an agent comm counts as a delegated agent.
    #[test]
    fn ignores_a_non_agent_child() {
        let mut tracker = DelegationTracker::new();
        tracker.record_spawn(spawn(
            100,
            11,
            200,
            22,
            "agent-alpha",
            1000,
            "curl",
            "/usr/bin/curl",
        ));
        assert!(
            tracker.try_delegation(200, "agent-beta").is_none(),
            "curl must not become a delegated agent"
        );
    }

    #[test]
    fn deduplicates_repeated_delegation() {
        let mut tracker = DelegationTracker::new();
        tracker.record_spawn(spawn(
            100,
            11,
            200,
            22,
            "agent-a",
            1000,
            "claude",
            "/usr/bin/claude",
        ));
        let r1 = tracker.try_delegation(200, "agent-b");
        assert!(r1.is_some());
        // Second check with same pair should not produce another record.
        tracker.record_spawn(spawn(
            100,
            11,
            200,
            22,
            "agent-a",
            2000,
            "claude",
            "/usr/bin/claude",
        ));
        let r2 = tracker.try_delegation(200, "agent-b");
        assert!(r2.is_none());
    }

    /// The previous pruning removed the dedup entry as soon as the spawn
    /// origin was consumed, so a later spawn re-emitted the same pair.
    #[test]
    fn drain_does_not_reeemit_a_consumed_pair() {
        let mut tracker = DelegationTracker::new();
        tracker.record_spawn(spawn(
            100,
            11,
            200,
            22,
            "agent-a",
            1000,
            "claude",
            "/usr/bin/claude",
        ));
        let lookup = |pid: u32| (pid == 200).then(|| "agent-b".to_string());
        assert_eq!(tracker.drain_delegations(lookup).len(), 1);

        tracker.record_spawn(spawn(
            100,
            11,
            200,
            22,
            "agent-a",
            2000,
            "claude",
            "/usr/bin/claude",
        ));
        assert!(
            tracker.drain_delegations(lookup).is_empty(),
            "the same (from, to) pair must not be emitted twice"
        );
    }

    #[test]
    fn drains_pending_delegations() {
        let mut tracker = DelegationTracker::new();
        tracker.record_spawn(spawn(
            100,
            11,
            200,
            22,
            "agent-a",
            1000,
            "claude",
            "/usr/bin/claude",
        ));
        tracker.record_spawn(spawn(
            100,
            11,
            300,
            33,
            "agent-a",
            2000,
            "claude",
            "/usr/bin/claude",
        ));

        let records = tracker.drain_delegations(|pid| match pid {
            200 => Some("agent-b".to_string()),
            300 => Some("agent-c".to_string()),
            _ => None,
        });
        assert_eq!(records.len(), 2);
    }

    /// The lookup must be asked only about pending child pids: an eager
    /// `pid -> agent` map clone per event was the 10M process bottleneck.
    #[test]
    fn drain_queries_only_pending_child_pids() {
        let mut tracker = DelegationTracker::new();
        tracker.record_spawn(spawn(
            100,
            11,
            200,
            22,
            "agent-a",
            1000,
            "claude",
            "/usr/bin/claude",
        ));

        let mut asked = Vec::new();
        let records = tracker.drain_delegations(|pid| {
            asked.push(pid);
            (pid == 200).then(|| "agent-b".to_string())
        });

        assert_eq!(asked, vec![200]);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].to_agent_id, "agent-b");
    }

    #[test]
    fn authoritative_drain_rewrites_the_provisional_parent_id() {
        let mut tracker = DelegationTracker::new();
        // Live spawn recorded under a provisional parent id.
        tracker.record_spawn(spawn(
            100,
            11,
            200,
            22,
            "prov-uuid-1",
            1000,
            "claude-a2",
            "/tmp/claude-a2",
        ));
        // Authoritative drain resolves both endpoints to real agent ids.
        let records = tracker.drain_delegations_with_parent(
            |pid| {
                if pid == 200 {
                    Some("agent-child".into())
                } else {
                    None
                }
            },
            |pid| {
                if pid == 100 {
                    Some("agent-parent".into())
                } else {
                    None
                }
            },
        );
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].from_agent_id.as_str(), "agent-parent");
        assert_eq!(records[0].to_agent_id.as_str(), "agent-child");
    }

    #[test]
    fn drain_after_a_live_self_reject_uses_the_new_agent_lookup() {
        let mut tracker = DelegationTracker::new();
        tracker.record_spawn(spawn(
            100,
            11,
            200,
            22,
            "agent-a",
            1000,
            "claude-a2",
            "/tmp/claude-a2",
        ));
        // Provisional live drain sees parent and child in one agent tree.
        assert!(tracker.try_delegation(200, "agent-a").is_none());
        // Authoritative drain (finalize) splits the tree: same origin must
        // still be present and now produce a delegation.
        let records = tracker.drain_delegations(|pid| {
            if pid == 200 {
                Some("agent-b".into())
            } else {
                None
            }
        });
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].to_agent_id.as_str(), "agent-b");
    }

    #[test]
    fn size_cap_evicts_oldest() {
        let mut tracker = DelegationTracker::new();
        // Fill past MAX_PROCESS_ORIGINS (4096)
        for i in 0..MAX_PROCESS_ORIGINS + 100 {
            tracker.record_spawn(spawn(
                100,
                11,
                (1000 + i) as u32,
                (2000 + i) as u64,
                "agent-a",
                i as u64,
                "bash",
                "/usr/bin/bash",
            ));
        }
        // Should not panic and should be capped at or below MAX_PROCESS_ORIGINS
        assert!(tracker.pending_count() <= MAX_PROCESS_ORIGINS);
    }
}

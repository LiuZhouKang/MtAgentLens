// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Bounded process-ancestry resolution against the static agent catalog.
//!
//! Input is OS evidence already captured in the events artifact: `EXEC` and
//! `PROCESS_SNAPSHOT` facts (`pid`, `ppid`, `filename`, `full_command`,
//! `start_time_ns`). Resolution never uses a model name, a hostname, a file
//! name in the payload, or a trace header. A result is a documented match
//! basis, not an authenticated identity; `None` stays `Unknown`.

use super::profile::{AgentProfile, MatchKind, ProfileSet};
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// Maximum ancestor hops before the lookup gives up. Bounded so a long-lived
/// process tree cannot turn one row into an unbounded walk.
pub const MAX_ANCESTRY_DEPTH: u8 = 8;

/// Maximum retained process facts per snapshot. The calls endpoint also caps
/// its artifact and observation count; this keeps the added memory bounded.
pub const MAX_PROCESS_RECORDS: usize = 50_000;

const MAX_RECORDS_PER_PID: usize = 8;

/// Which evidence produced an agent hint. All variants are inference from
/// observed process facts; none authenticates the product or a logical agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchBasis {
    /// The event's own process executable matched a profile rule.
    OwnExec,
    /// The event's own process `comm` matched a profile rule.
    OwnComm,
    /// An ancestor executable matched a profile rule.
    AncestorExec,
    /// An ancestor `comm` matched a profile rule.
    AncestorComm,
    /// No process facts were available; the event's own `comm` matched a rule.
    EventComm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FactMatch {
    Exec,
    Comm,
}

/// Serializable agent hint attached to a call-observation row. `depth` is the
/// ancestor distance (`0` for the event's own process).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentRef {
    pub id: String,
    pub display_name: String,
    pub basis: MatchBasis,
    pub depth: u8,
}

/// One process fact observed in the events artifact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessRecord {
    pub pid: u32,
    pub ppid: Option<u32>,
    pub comm: String,
    pub exe: Option<String>,
    pub argv: Option<String>,
    pub start_time_ns: Option<u64>,
    /// Time this fact was observed in the artifact. Used as a conservative
    /// lower bound when an older producer omitted `start_time_ns`; a fact
    /// observed after a row can never explain that row.
    pub observed_at_ns: u64,
    effective_start_ns: u64,
}

impl ProcessRecord {
    /// Earliest time this process is known to have existed, on the artifact's
    /// clock.
    ///
    /// `start_time_ns` is `task_struct.start_time` — nanoseconds since boot —
    /// while every other timestamp in the artifact has already been converted
    /// to epoch ns by `TimestampNormalizer`. Raw boot ns are always smaller
    /// than any epoch ns, so comparing them unmodified made every generation
    /// look infinitely old and silently disabled PID-reuse filtering.
    fn effective_start(&self) -> u64 {
        self.effective_start_ns
    }
}

/// Bounded, timestamp-aware process table built from one events artifact.
///
/// One PID can be reused, so records are kept per PID and resolved against the
/// observation timestamp: only a process whose start time is not later than the
/// observation may explain it.
#[derive(Debug, Default)]
pub struct ProcessTable {
    by_pid: HashMap<u32, Vec<ProcessRecord>>,
    total: usize,
    truncated: bool,
}

impl ProcessTable {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ingest one event. Returns `true` when the event contributed a usable
    /// process record. Non-process, non-lifecycle, malformed and overflowed
    /// events return `false`; overflow is recorded and visible via
    /// [`Self::is_truncated`].
    pub fn observe(&mut self, event: &Value) -> bool {
        if event.get("source").and_then(Value::as_str) != Some("process") {
            return false;
        }
        let Some(data) = event.get("data").and_then(Value::as_object) else {
            return false;
        };
        let lifecycle = data.get("event").and_then(Value::as_str);
        if !matches!(lifecycle, Some("EXEC") | Some("PROCESS_SNAPSHOT")) {
            return false;
        }
        let Some(pid) = data
            .get("pid")
            .and_then(Value::as_u64)
            .and_then(|pid| u32::try_from(pid).ok())
        else {
            return false;
        };
        let ppid = data
            .get("ppid")
            .and_then(Value::as_u64)
            .and_then(|ppid| u32::try_from(ppid).ok());
        let comm = data
            .get("comm")
            .or_else(|| event.get("comm"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let exe = non_empty(data.get("filename").and_then(Value::as_str));
        let argv = non_empty(data.get("full_command").and_then(Value::as_str));
        if exe.is_none() && argv.is_none() && comm.is_empty() {
            return false;
        }
        let start_time_ns = data.get("start_time_ns").and_then(Value::as_u64);
        let observed_at_ns = event
            .get("timestamp_ns")
            .and_then(Value::as_u64)
            .unwrap_or(0);

        let record = ProcessRecord {
            pid,
            ppid,
            comm,
            exe,
            argv,
            start_time_ns,
            observed_at_ns,
            effective_start_ns: start_time_ns.map_or(observed_at_ns, |start| {
                crate::framework::core::timestamp::process_start_on_capture_clock(
                    start,
                    observed_at_ns,
                    data.get("timestamp").and_then(Value::as_u64),
                )
            }),
        };

        let bucket = self.by_pid.entry(pid).or_default();
        // Same PID + same kernel start time can describe two different things:
        //  * a poorer snapshot of the same image (no filename/command); or
        //  * a new image after `execve` (re-exec keeps the kernel start time).
        // Enrich the existing record for the former; keep a new generation for
        // the latter so the image observed at the row's time wins.
        let same_start: Vec<usize> = bucket
            .iter()
            .enumerate()
            .filter(|(_, existing)| {
                existing.start_time_ns.is_some() && existing.start_time_ns == record.start_time_ns
            })
            .map(|(index, _)| index)
            .collect();
        if !same_start.is_empty() {
            let executable_new = record.exe.is_some() || record.argv.is_some();
            if !executable_new {
                let target = same_start
                    .iter()
                    .rev()
                    .find(|index| {
                        let existing = &bucket[**index];
                        existing.exe.is_some() || existing.argv.is_some()
                    })
                    .or_else(|| same_start.last())
                    .copied()
                    .unwrap_or(0);
                return merge_missing(&mut bucket[target], &record);
            }
            // Only an identical repetition of the *current* image is a
            // duplicate. A later return to an earlier image (A -> B -> A) is
            // a new observation and must be kept.
            if let Some(index) = same_start
                .iter()
                .max_by_key(|index| bucket[**index].observed_at_ns)
                && same_image(&bucket[*index], &record)
            {
                return false;
            }
        }

        if self.total >= MAX_PROCESS_RECORDS {
            // Global cap: make room only inside this PID's existing bucket.
            // A new PID is refused and the loss stays visible.
            if bucket.is_empty() {
                self.truncated = true;
                return false;
            }
            bucket.sort_by_key(|existing| existing.effective_start());
            bucket.remove(0);
            self.total -= 1;
            self.truncated = true;
        }
        if bucket.len() >= MAX_RECORDS_PER_PID {
            // Keep the newest records: drop the earliest start time. Bounded
            // memory matters more than reconstructing a PID that restarted
            // more than eight times in one artifact. The loss is visible.
            bucket.sort_by_key(|existing| existing.effective_start());
            bucket.remove(0);
            self.total -= 1;
            self.truncated = true;
        }
        bucket.push(record);
        bucket.sort_by_key(|existing| existing.effective_start());
        self.total += 1;
        true
    }

    pub fn is_truncated(&self) -> bool {
        self.truncated
    }

    /// Number of retained process facts (test and diagnostics only).
    pub fn len(&self) -> usize {
        self.total
    }

    pub fn is_empty(&self) -> bool {
        self.total == 0
    }

    /// Resolve an agent hint for one observation row.
    ///
    /// Order: own executable/argv, own comm (record then event), then ancestors
    /// nearest-first. The walk is depth-bounded and cycle-safe.
    pub fn resolve(
        &self,
        pid: u32,
        event_comm: &str,
        at_ns: u64,
        profiles: &ProfileSet,
    ) -> Option<AgentRef> {
        let own = self.latest(pid, at_ns);

        if let Some(record) = own {
            if let Some((profile, fact)) = best_profile_match(profiles, record) {
                let basis = match fact {
                    FactMatch::Exec => MatchBasis::OwnExec,
                    FactMatch::Comm => MatchBasis::OwnComm,
                };
                return Some(agent_ref(profile, basis, 0));
            }
        }

        // The event's own `comm` is a direct observation even when no process
        // table entry survived (e.g. the process started before capture).
        if let Some(profile) = comm_match(profiles, event_comm) {
            return Some(agent_ref(profile, MatchBasis::EventComm, 0));
        }
        if let Some(record) = own
            && record.comm != event_comm
            && let Some(profile) = comm_match(profiles, &record.comm)
        {
            return Some(agent_ref(profile, MatchBasis::EventComm, 0));
        }

        let own = own?;
        let mut parent = own.ppid;
        let mut visited: HashSet<u32> = HashSet::from([pid]);
        let mut depth: u8 = 1;
        // An ancestor cannot have started after its child. This bound rejects a
        // reused PID whose new process (and its own ancestors) belongs to a
        // different generation than the row being explained. When the child
        // has no kernel start time, its observation time is the conservative
        // lower bound: an ancestor observed later is not evidence for it.
        let mut bound = own.effective_start();
        while let Some(parent_pid) = parent {
            if depth > MAX_ANCESTRY_DEPTH || !visited.insert(parent_pid) {
                break;
            }
            let Some(record) = self.latest_ancestor(parent_pid, at_ns, bound) else {
                break;
            };
            if let Some((profile, fact)) = best_profile_match(profiles, record) {
                let basis = match fact {
                    FactMatch::Exec => MatchBasis::AncestorExec,
                    FactMatch::Comm => MatchBasis::AncestorComm,
                };
                return Some(agent_ref(profile, basis, depth));
            }
            bound = record.effective_start().min(bound);
            parent = record.ppid;
            depth += 1;
        }
        None
    }

    /// Most recent record for `pid` known to exist at `at_ns`.
    fn latest(&self, pid: u32, at_ns: u64) -> Option<&ProcessRecord> {
        self.by_pid
            .get(&pid)?
            .iter()
            .filter(|record| record.observed_at_ns <= at_ns)
            .filter(|record| record.effective_start() <= at_ns)
            .max_by_key(|record| (record.effective_start(), record.observed_at_ns))
    }

    /// Most recent ancestor record that provably existed before its child
    /// started. An undated record uses its observation time as the lower
    /// bound, so a snapshot observed after the child start is rejected.
    fn latest_ancestor(&self, pid: u32, at_ns: u64, child_start: u64) -> Option<&ProcessRecord> {
        self.by_pid
            .get(&pid)?
            .iter()
            .filter(|record| record.observed_at_ns <= at_ns)
            .filter(|record| record.effective_start() <= child_start)
            .max_by_key(|record| (record.effective_start(), record.observed_at_ns))
    }
}

/// Fill fields the older observation did not carry. Never overwrites a
/// non-empty value: a snapshot must not erase EXEC facts.
fn merge_missing(existing: &mut ProcessRecord, observed: &ProcessRecord) -> bool {
    let mut changed = false;
    if existing.comm.is_empty() && !observed.comm.is_empty() {
        existing.comm = observed.comm.clone();
        changed = true;
    }
    if existing.exe.is_none() && observed.exe.is_some() {
        existing.exe = observed.exe.clone();
        changed = true;
    }
    if existing.argv.is_none() && observed.argv.is_some() {
        existing.argv = observed.argv.clone();
        changed = true;
    }
    if existing.ppid.is_none() && observed.ppid.is_some() {
        existing.ppid = observed.ppid;
        changed = true;
    }
    changed
}

fn same_image(existing: &ProcessRecord, observed: &ProcessRecord) -> bool {
    existing.exe == observed.exe && existing.argv == observed.argv
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .filter(|value| !value.is_empty())
        .map(std::string::ToString::to_string)
}

fn agent_ref(profile: &AgentProfile, basis: MatchBasis, depth: u8) -> AgentRef {
    AgentRef {
        id: profile.id.clone(),
        display_name: profile.display_name.clone(),
        basis,
        depth,
    }
}

fn comm_match<'a>(profiles: &'a ProfileSet, comm: &str) -> Option<&'a AgentProfile> {
    if comm.is_empty() {
        return None;
    }
    profiles.profiles().iter().find(|profile| {
        profile
            .match_rules
            .iter()
            .any(|rule| rule.kind == MatchKind::Comm && rule.value == comm)
    })
}

fn best_profile_match<'a>(
    profiles: &'a ProfileSet,
    record: &ProcessRecord,
) -> Option<(&'a AgentProfile, FactMatch)> {
    let exe = record.exe.as_deref();
    let argv = record.argv.as_deref();
    let mut best: Option<(&AgentProfile, u8, FactMatch)> = None;
    for profile in profiles.profiles() {
        let mut profile_best: Option<(u8, FactMatch)> = None;
        for rule in &profile.match_rules {
            let (score, fact) = match rule.kind {
                MatchKind::ExePathContains => match exe {
                    Some(exe) if exe.contains(&rule.value) => (4, FactMatch::Exec),
                    _ => continue,
                },
                MatchKind::ExeBasename => match exe.and_then(basename) {
                    Some(name)
                        if name == rule.value
                            || name.starts_with(&format!("{}-", rule.value))
                            || name.starts_with(&format!("{}_", rule.value)) =>
                    {
                        (3, FactMatch::Exec)
                    }
                    _ => continue,
                },
                MatchKind::ArgvContains => match argv {
                    Some(argv) if argv.contains(&rule.value) => (2, FactMatch::Exec),
                    _ => continue,
                },
                MatchKind::Comm => {
                    if record.comm != rule.value {
                        continue;
                    }
                    (1, FactMatch::Comm)
                }
            };
            if profile_best.is_none_or(|(best_score, _)| score > best_score) {
                profile_best = Some((score, fact));
            }
        }
        if let Some((score, fact)) = profile_best
            && best.is_none_or(|(_, best_score, _)| score > best_score)
        {
            best = Some((profile, score, fact));
        }
    }
    best.map(|(profile, _, fact)| (profile, fact))
}

fn basename(path: &str) -> Option<&str> {
    path.rsplit('/').next().filter(|name| !name.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Observation clock (epoch ns), anchored above the real boot time.
    ///
    /// The producer emits `timestamp_ns` as epoch ns but `start_time_ns` as
    /// nanoseconds since boot, so a fixture whose observation time sits below
    /// the machine's boot time cannot represent a real artifact.
    fn ts() -> u64 {
        boot_ns() + 100_000_000_000
    }

    /// Nanoseconds since boot, as the producer reports them.
    fn boot_ns() -> u64 {
        crate::framework::core::timestamp::get_boot_time_ns()
    }

    /// Convert an epoch-ns intent into the boot-clock value the producer emits.
    fn as_boot_ns(epoch_ns: u64) -> u64 {
        epoch_ns.saturating_sub(boot_ns())
    }

    fn exec(pid: u32, ppid: u32, comm: &str, filename: &str, command: &str) -> Value {
        json!({
            "timestamp_ns": ts(),
            "pid": pid,
            "comm": comm,
            "source": "process",
            "data": {
                "event": "EXEC",
                "pid": pid,
                "ppid": ppid,
                "comm": comm,
                "filename": filename,
                "full_command": command,
                "start_time_ns": as_boot_ns(ts()).saturating_sub(1_000),
            }
        })
    }

    fn exec_at(
        pid: u32,
        ppid: u32,
        comm: &str,
        filename: &str,
        start_ns: u64,
        observed_ns: u64,
    ) -> Value {
        json!({
            "timestamp_ns": observed_ns,
            "pid": pid,
            "comm": comm,
            "source": "process",
            "data": {
                "event": "EXEC",
                "pid": pid,
                "ppid": ppid,
                "comm": comm,
                "filename": filename,
                "full_command": filename,
                "start_time_ns": start_ns,
            }
        })
    }

    fn snapshot(pid: u32, ppid: u32, comm: &str, start_ns: u64, observed_ns: u64) -> Value {
        json!({
            "timestamp_ns": observed_ns,
            "pid": pid,
            "comm": comm,
            "source": "process",
            "data": {
                "event": "PROCESS_SNAPSHOT",
                "pid": pid,
                "ppid": ppid,
                "comm": comm,
                "start_time_ns": start_ns,
            }
        })
    }

    fn table(events: &[Value]) -> ProcessTable {
        let mut table = ProcessTable::new();
        for event in events {
            table.observe(event);
        }
        table
    }

    /// `start_time_ns` comes from `task_struct.start_time` (nanoseconds since
    /// boot); `timestamp_ns` in the artifact has already been converted to
    /// epoch ns by `TimestampNormalizer`. Comparing them directly makes every
    /// generation look infinitely old, so the PID-reuse filter silently stops
    /// filtering.
    ///
    /// PID 700 is reused: generation A started 100s after boot, generation B
    /// started 10_000s after boot. A row observed at boot+200s can only be
    /// explained by A.
    #[test]
    fn pid_reuse_filter_compares_start_time_on_the_artifact_clock() {
        use crate::framework::core::timestamp::get_boot_time_secs;
        let boot_ns = crate::framework::core::timestamp::get_boot_time_ns();
        let gen_a_start = 100 * 1_000_000_000; // boot + 100s
        let gen_b_start = 10_000 * 1_000_000_000; // boot + 10_000s
        let observed_epoch = boot_ns + 200 * 1_000_000_000; // boot + 200s

        // Both facts are observed at the SAME artifact instant (a single
        // snapshot/EXEC pair in one batch). Only the kernel start time
        // separates the two generations, so `observed_at_ns <= at_ns` cannot
        // do the filtering — `effective_start` must.
        let table = table(&[
            exec_at(
                700,
                1,
                "claude",
                "/usr/local/bin/claude",
                gen_a_start,
                observed_epoch,
            ),
            exec_at(700, 1, "node", "/usr/bin/node", gen_b_start, observed_epoch),
        ]);

        // At the early observation only generation A existed. The artifact
        // clock (epoch) and the kernel start clock (boot) are different, so
        // this only holds once `effective_start` is normalized.
        let early = table.latest(700, observed_epoch).expect("early record");
        assert_eq!(
            early.comm, "claude",
            "a row observed at boot+200s cannot be explained by a process that \
             started at boot+10000s; start_time_ns must be compared on the \
             artifact's epoch clock, not the raw kernel boot clock"
        );

        // Once the observation time passes generation B's start, B wins
        // because it is the newer generation.
        let late = table
            .latest(700, boot_ns + 20_000 * 1_000_000_000)
            .expect("late record");
        assert_eq!(late.comm, "node");
    }

    #[test]
    fn custom_named_agent_binary_still_matches_the_profile() {
        let table = table(&[exec(77, 1, "claude-a2", "claude-a2", "claude-a2")]);
        let agent = table
            .resolve(77, "claude-a2", ts(), ProfileSet::embedded())
            .unwrap();
        assert_eq!(agent.id, "claude_code");
    }

    #[test]
    fn ancestor_executable_matches_nearest_first() {
        let table = table(&[
            exec(100, 1, "claude", "/usr/local/bin/claude", "claude"),
            exec(200, 100, "node", "/usr/bin/node", "node tool.js"),
        ]);
        let agent = table
            .resolve(200, "node", ts(), ProfileSet::embedded())
            .unwrap();
        assert_eq!(agent.id, "claude_code");
        assert_eq!(agent.basis, MatchBasis::AncestorExec);
        assert_eq!(agent.depth, 1);
    }

    #[test]
    fn event_comm_is_used_when_no_process_record_survived() {
        let table = ProcessTable::new();
        let agent = table
            .resolve(300, "claude", ts(), ProfileSet::embedded())
            .unwrap();
        assert_eq!(agent.id, "claude_code");
        assert_eq!(agent.basis, MatchBasis::EventComm);
    }

    #[test]
    fn generic_runtime_without_ancestor_stays_unknown() {
        let table = table(&[exec(200, 1, "node", "/usr/bin/node", "node server.js")]);
        assert!(
            table
                .resolve(200, "node", ts(), ProfileSet::embedded())
                .is_none()
        );
    }

    #[test]
    fn ancestry_walk_is_depth_bounded() {
        let mut events = vec![exec(1, 0, "init", "/sbin/init", "init")];
        let mut parent = 1;
        for pid in 2..=20 {
            events.push(exec(pid, parent, "node", "/usr/bin/node", "node"));
            parent = pid;
        }
        events.push(exec(1, 0, "claude", "/usr/local/bin/claude", "claude"));
        let table = table(&events);
        // PID 20 is more than MAX_ANCESTRY_DEPTH hops from the matching PID 1.
        assert!(
            table
                .resolve(20, "node", ts(), ProfileSet::embedded())
                .is_none()
        );
    }

    #[test]
    fn ancestor_cycle_terminates() {
        let table = table(&[
            exec(10, 11, "node", "/usr/bin/node", "node"),
            exec(11, 10, "node", "/usr/bin/node", "node"),
        ]);
        assert!(
            table
                .resolve(10, "node", ts(), ProfileSet::embedded())
                .is_none()
        );
    }

    #[test]
    fn pid_reuse_respects_the_observation_timestamp() {
        let mut first = exec(400, 1, "claude", "/usr/local/bin/claude", "claude");
        first["data"]["start_time_ns"] = json!(as_boot_ns(ts()) - 10_000);
        let mut second = exec(400, 1, "node", "/usr/bin/node", "node");
        second["data"]["start_time_ns"] = json!(as_boot_ns(ts()) + 10_000);
        second["timestamp_ns"] = json!(ts() + 10_000);
        let table = table(&[first, second]);

        let before = table
            .resolve(400, "node", ts(), ProfileSet::embedded())
            .unwrap();
        assert_eq!(before.id, "claude_code");
        assert!(
            table
                .resolve(400, "node", ts() + 20_000, ProfileSet::embedded())
                .is_none()
        );
    }

    #[test]
    fn an_ancestor_that_started_after_the_child_is_rejected() {
        // PID 100 was reused. Its new generation (start=5000) is not the
        // parent of PID 200 (start=2000), even though ppid still points at it.
        let table = table(&[
            exec_at(200, 100, "node", "/usr/bin/node", 2_000, ts()),
            exec_at(100, 150, "node", "/usr/bin/node", 5_000, ts()),
            exec_at(150, 1, "claude", "/usr/local/bin/claude", 4_000, ts()),
        ]);
        assert!(
            table
                .resolve(200, "node", ts() + 6_000, ProfileSet::embedded())
                .is_none(),
            "a later process generation cannot become the ancestor of an earlier row"
        );
    }

    #[test]
    fn a_fact_observed_after_the_row_cannot_explain_it() {
        let mut late = exec_at(42, 1, "codex", "/usr/bin/codex", 1_000, 9_000);
        late["data"]
            .as_object_mut()
            .unwrap()
            .remove("start_time_ns");
        let table = table(&[late]);
        assert!(
            table
                .resolve(42, "node", 1_000, ProfileSet::embedded())
                .is_none(),
            "an untimestamped fact observed after the row is not evidence for it"
        );
        assert!(
            table
                .resolve(42, "node", 9_000, ProfileSet::embedded())
                .is_some(),
            "the fact can explain rows observed at or after it"
        );
    }

    #[test]
    fn a_snapshot_does_not_shadow_executable_facts_for_the_same_process() {
        let table = table(&[
            exec_at(
                100,
                1,
                "claude",
                "/usr/local/bin/claude",
                as_boot_ns(ts()) - 1_000,
                ts(),
            ),
            snapshot(100, 1, "claude", as_boot_ns(ts()) - 1_000, ts() + 1),
        ]);
        let agent = table
            .resolve(100, "node", ts() + 2, ProfileSet::embedded())
            .unwrap();
        assert_eq!(agent.id, "claude_code");
        assert_eq!(agent.basis, MatchBasis::OwnExec);
    }

    #[test]
    fn re_exec_of_one_process_keeps_the_image_observed_at_the_row_time() {
        let mut re_exec = exec_at(800, 1, "node", "/usr/bin/node", 500, ts() + 1_000);
        re_exec["data"]["full_command"] = json!("node /opt/openclaw.mjs");
        let table = table(&[exec_at(800, 1, "bash", "/bin/bash", 500, ts()), re_exec]);
        assert!(
            table
                .resolve(800, "bash", ts() + 1, ProfileSet::embedded())
                .is_none(),
            "before the re-exec, the observed image is bash, not the agent runtime"
        );
        let agent = table
            .resolve(800, "node", ts() + 2_000, ProfileSet::embedded())
            .unwrap();
        assert_eq!(agent.id, "openclaw");
        assert_eq!(agent.basis, MatchBasis::OwnExec);
    }

    #[test]
    fn an_undated_child_cannot_borrow_a_later_undated_ancestor() {
        let mut child = exec_at(200, 100, "node", "/usr/bin/node", 2_000, ts());
        child["data"]
            .as_object_mut()
            .unwrap()
            .remove("start_time_ns");
        let mut parent = snapshot(100, 1, "claude", 5_000, ts() + 5_000);
        parent["data"]
            .as_object_mut()
            .unwrap()
            .remove("start_time_ns");
        let table = table(&[child, parent]);
        assert!(
            table
                .resolve(200, "node", ts() + 6_000, ProfileSet::embedded())
                .is_none(),
            "an ancestor observed after an undated child cannot be proven older"
        );
    }

    #[test]
    fn a_b_a_re_exec_returns_to_the_latest_image() {
        let mut second = exec_at(900, 1, "node", "/usr/bin/node", 500, ts() + 1_000);
        second["data"]["full_command"] = json!("node /opt/openclaw.mjs");
        let table = table(&[
            exec_at(900, 1, "bash", "/bin/bash", 500, ts()),
            second,
            exec_at(900, 1, "bash", "/bin/bash", 500, ts() + 2_000),
        ]);
        assert!(
            table
                .resolve(900, "bash", ts() + 3_000, ProfileSet::embedded())
                .is_none(),
            "the last exec returned to bash, so the row must not report the earlier agent image"
        );
    }

    #[test]
    fn an_undated_ancestor_observed_after_the_child_start_is_rejected() {
        let mut parent = snapshot(100, 1, "claude", 5_000, ts() + 4_000);
        parent["data"]
            .as_object_mut()
            .unwrap()
            .remove("start_time_ns");
        let table = table(&[
            exec_at(200, 100, "node", "/usr/bin/node", 2_000, ts()),
            parent,
        ]);
        assert!(
            table
                .resolve(200, "node", ts() + 6_000, ProfileSet::embedded())
                .is_none(),
            "an undated ancestor observed after the child start cannot be proven older"
        );
    }

    #[test]
    fn per_pid_eviction_is_reported_as_truncation() {
        let mut events = Vec::new();
        for generation in 0..9u64 {
            events.push(exec_at(
                500,
                1,
                "node",
                "/usr/bin/node",
                ts() + generation * 10,
                ts() + generation * 10,
            ));
        }
        let table = table(&events);
        assert!(table.is_truncated());
    }

    #[test]
    fn non_process_and_malformed_events_are_ignored() {
        let mut table = ProcessTable::new();
        assert!(!table.observe(&json!({"source":"ssl","pid":1,"data":{}})));
        assert!(
            !table
                .observe(&json!({"source":"process","pid":1,"data":{"event":"FILE_OPEN","pid":1}}))
        );
        assert!(!table.observe(&json!({"source":"process","data":{"event":"EXEC"}})));
        assert!(table.is_empty());
    }

    #[test]
    fn duplicate_snapshot_facts_are_retained_once() {
        let event = exec(100, 1, "claude", "/usr/local/bin/claude", "claude");
        let table = table(&[event.clone(), event]);
        assert_eq!(table.len(), 1);
    }
}

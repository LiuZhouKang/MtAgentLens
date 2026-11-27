// SPDX-License-Identifier: Apache-2.0 OR MIT
// PersistenceWriter — async batch writer using bounded mpsc channel + independent tokio task.

use crate::responsibility::cers::CersCertificate;
use crate::responsibility::claims::attribution::{ATTRIBUTION_RESULTS_VERSION, AttributionResult};
use crate::responsibility::types::alert_types::{
    ResponsibilityAlert, ResponsibilityClaim, ResponsibilityTraceback,
};
use crate::responsibility::types::evidence_types::{
    Action, CorrelationEvidence, Intent, NonLinkDiagnostic,
};
use crate::responsibility::types::graph_types::{
    GraphSnapshot, ResponsibilityEdge, ResponsibilityNode,
};
use crate::responsibility::types::identity_types::{
    AuthoritativeIdentity, ProvisionalIdentity, SubagentBoundary,
};
use crate::responsibility::types::ids::{AgentId, MessageId, TlsSessionId};
use crate::responsibility::types::policy_types::{
    ContextPollution, DelegationRecord, PolicyEvaluation,
};
use crate::responsibility::types::refinement::{
    ClaimRefinement, ClassificationRefinement, EvidenceRefinement, GraphRefinement,
    IdentityRefinement,
};
use crate::responsibility::types::replay_types::RunRecord;
use crate::responsibility::wam::Assessment;

use rusqlite::{Connection, OptionalExtension, params};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tokio::sync::{mpsc, oneshot};

// ═══════════════════════════════════════════════════════════════════════════
// Signal-layer helper types (not yet in types/)
// ═══════════════════════════════════════════════════════════════════════════

/// Minimal process metadata captured from eBPF process events.
#[derive(Debug, Clone)]
pub struct ProcessMetadata {
    pub pid: u32,
    pub start_time_ns: u64,
    pub parent_pid: Option<u32>,
    pub parent_start_time_ns: Option<u64>,
    pub comm: String,
    pub timestamp_ns: u64,
}

/// Minimal TLS session data captured from SSL sniffing.
#[derive(Debug, Clone)]
pub struct TlsSession {
    pub tls_session_id: TlsSessionId,
    pub pid: u32,
    pub start_time_ns: u64,
    pub timestamp_ns: u64,
}

/// How a message is bound to a process/TLS session.
#[derive(Debug, Clone)]
pub enum BindingType {
    TlsShared,
    TlsNew,
    ProcessTreeInherited,
    /// The message named no connection; it is bound to the captured process
    /// only, with no TLS session inferred.
    DirectProcess,
}

impl BindingType {
    pub fn as_str(&self) -> &'static str {
        match self {
            BindingType::TlsShared => "TlsShared",
            BindingType::TlsNew => "TlsNew",
            BindingType::ProcessTreeInherited => "ProcessTreeInherited",
            BindingType::DirectProcess => "DirectProcess",
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// PersistRecord — 29 variants, all data types + Flush
// ═══════════════════════════════════════════════════════════════════════════

/// All possible records that can be persisted.
/// Sent through a bounded mpsc channel to the writer task.
pub enum PersistRecord {
    // --- Phase 1 data ---
    /// A process event observed by eBPF
    Process(ProcessMetadata),
    /// A TLS session established
    Tls(TlsSession),
    /// A non-TLS channel participant (ADR-0046). Recorded so a capture that
    /// never opens TLS still has a persisted transport identity to seed
    /// resolution from.
    Channel {
        channel_id: crate::responsibility::types::ChannelId,
        pid: u32,
        start_time_ns: u64,
        timestamp_ns: u64,
    },
    /// A message bound to a process and TLS session
    MessageBinding {
        message_id: MessageId,
        pid: u32,
        start_time_ns: u64,
        tls_session_id: Option<TlsSessionId>,
        binding_type: BindingType,
        timestamp_ns: u64,
    },
    /// A parsed intent from an LLM response
    Intent(Intent),
    /// An observed action candidate
    Action(Action),
    /// Correlation evidence linking intent to action
    Evidence(CorrelationEvidence),
    /// A non-link diagnostic (why no link was formed)
    NonLink(NonLinkDiagnostic),
    /// Phase 1 provisional agent identity
    ProvisionalIdentity(ProvisionalIdentity),
    /// A graph node for the legacy `graph_nodes` table.
    ///
    /// The runtime no longer emits this: the final `graph_snapshots` row is
    /// the single canonical graph. Kept for legacy imports/fixtures and for
    /// readers of archived databases that still use the node table.
    GraphNode(ResponsibilityNode),
    /// A graph edge for the legacy `graph_edges` table.
    ///
    /// Like [`Self::GraphNode`], runtime finalization no longer writes these;
    /// only legacy import/repair paths do.
    GraphEdge(ResponsibilityEdge),
    /// A policy evaluation result
    PolicyEvaluation(PolicyEvaluation),
    /// Cross-agent delegation record
    Delegation(DelegationRecord),
    /// Context pollution event
    ContextPollution(ContextPollution),
    /// A responsibility alert
    Alert(ResponsibilityAlert),
    /// A responsibility claim
    Claim(ResponsibilityClaim),
    /// A responsibility traceback
    Traceback(ResponsibilityTraceback),

    // --- Phase 2 data ---
    /// Authoritative agent identity (Phase 2)
    AuthoritativeIdentity(AuthoritativeIdentity),
    /// Identity refinement (Phase 1 → Phase 2)
    IdentityRefinement(IdentityRefinement),
    /// Evidence refinement (Phase 1 → Phase 2)
    EvidenceRefinement(EvidenceRefinement),
    /// Graph refinement (Phase 1 → Phase 2)
    GraphRefinement(GraphRefinement),
    /// A graph snapshot (for Phase 2 finalization)
    GraphSnapshot(GraphSnapshot),
    /// Classification refinement (Phase 1 → Phase 2)
    ClassificationRefinement(ClassificationRefinement),
    /// Claim refinement (Phase 1 → Phase 2)
    ClaimRefinement(ClaimRefinement),
    /// Subagent boundary discovered
    SubagentBoundary(SubagentBoundary),

    // --- Direct mapping ---
    /// One observed process-to-agent belief. Append-only: the writer inserts a
    /// row only when it differs from the process's current belief, so the
    /// table is a history, not a mutable map.
    IdentityMapping {
        agent_id: AgentId,
        pid: u32,
        start_time_ns: u64,
        belief_level: IdentityBeliefLevel,
        observed_at_ns: u64,
        source: &'static str,
    },

    // --- Run metadata ---
    /// Start a new run
    RunStart { run_id: String, timestamp_ns: u64 },
    /// End a run
    RunEnd { run_id: String, timestamp_ns: u64 },
    /// Scenario/mode context for the run row (optional, benchmark-supplied)
    RunContext {
        run_id: String,
        scenario_id: Option<String>,
        mode: Option<String>,
    },
    /// Full run record for metadata
    RunRecord(RunRecord),
    /// The run's single aggregated verdict (phase-2 finalization).
    RunFinalVerdict {
        run_id: String,
        alert_id: Option<String>,
        verdict: crate::responsibility::classification::final_decision::FinalVerdict,
    },
    /// Versioned inputs/results owned by the analysis layer, scoped to a run.
    AnalysisCheckpoint {
        run_id: String,
        kind: String,
        version: u32,
        payload: serde_json::Value,
    },
    /// A large checkpoint serialized directly to JSON text.
    ///
    /// The frozen-analysis checkpoint reaches tens of MB; materialising it as a
    /// serde_json::Value first multiplies memory several-fold on multi-agent
    /// runs. The writer stores the already-serialized text verbatim.
    AnalysisCheckpointJson {
        run_id: String,
        kind: String,
        version: u32,
        payload_json: String,
    },
    /// Checkpoint payload already compressed/encoded by the producer. The
    /// writer stores it verbatim and never builds a second raw JSON copy.
    AnalysisCheckpointSerialized {
        run_id: String,
        kind: String,
        version: u32,
        encoded_payload: String,
    },
    /// Additive CERS fields on an attribution result (schema v6).
    AttributionResultRecord(Box<AttributionResult>),
    /// One immutable WAM assessment revision (schema v7).
    WamAssessmentRecord(Box<Assessment>),
    /// One CERS certificate anchored at an observed effect (schema v7).
    CersCertificateRecord(Box<CersCertificate>),

    // --- Control ---
    /// Flush pending writes and return result via oneshot channel
    Flush(oneshot::Sender<Result<(), String>>),
}

// ═══════════════════════════════════════════════════════════════════════════
// PersistenceWriter
// ═══════════════════════════════════════════════════════════════════════════

/// Configuration for the persistence writer.
pub struct WriterConfig {
    /// Bounded channel capacity
    pub channel_capacity: usize,
    /// Batch commit every N records
    pub batch_size: usize,
    /// Batch commit every N milliseconds
    pub batch_interval_ms: u64,
    /// SQLite database path
    pub db_path: String,
}

impl Default for WriterConfig {
    fn default() -> Self {
        Self {
            channel_capacity: 32_768,
            batch_size: 500,
            batch_interval_ms: 200,
            db_path: "mtagentlens_responsibility.db".to_string(),
        }
    }
}

/// How strongly a process-to-agent belief is held.
///
/// Ordered: `Unknown` < `Provisional` < `Inferred` < `Authoritative`. The
/// compatibility views resolve a process to its strongest belief, so a late
/// weak observation can never erase an authoritative resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IdentityBeliefLevel {
    Unknown,
    Provisional,
    Inferred,
    Authoritative,
}

impl IdentityBeliefLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            IdentityBeliefLevel::Unknown => "Unknown",
            IdentityBeliefLevel::Provisional => "Provisional",
            IdentityBeliefLevel::Inferred => "Inferred",
            IdentityBeliefLevel::Authoritative => "Authoritative",
        }
    }
}

/// Handle to the async persistence writer.
/// Clone is cheap (just clones the channel sender).
#[derive(Clone)]
pub struct PersistenceWriter {
    tx: mpsc::Sender<PersistRecord>,
    /// Records dropped because the channel was full or had no active run.
    lost_count: Arc<AtomicU64>,
    /// Subset of `lost_count` that were `PersistRecord::Action` rows.
    lost_action_count: Arc<AtomicU64>,
    /// Write-path failures (commit / transaction / row writes).
    ///
    /// Separate from `lost_count`: dropped records never reached SQLite,
    /// whereas these failed *at* SQLite. Surfaced so callers can tell a
    /// healthy run from one silently degrading.
    write_failures: Arc<AtomicU64>,
    /// Sticky flag: at least one write failed because storage cannot accept
    /// writes (disk full / read-only). Distinct from a row-level failure.
    storage_exhausted: Arc<AtomicBool>,
    /// Records rejected because the writer task is gone (`TrySendError::Closed`).
    ///
    /// This is not "channel full": nothing will ever drain the queue again, so
    /// every subsequent write is lost too. Counted separately so a run whose
    /// writer died cannot report "flushed cleanly".
    closed_count: Arc<AtomicU64>,
}

impl PersistenceWriter {
    /// Spawn the writer task and return a handle.
    /// The spawned task runs independently, writing batches to SQLite.
    pub fn new(config: WriterConfig) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel::<PersistRecord>(config.channel_capacity);
        let lost_count = Arc::new(AtomicU64::new(0));
        let lost_action_count = Arc::new(AtomicU64::new(0));
        let lost_for_task = Arc::clone(&lost_count);
        let lost_actions_for_task = Arc::clone(&lost_action_count);
        let failures = WriteFailureSink::new();
        let write_failures = Arc::clone(&failures.count);
        let storage_exhausted = Arc::clone(&failures.storage_exhausted);
        let failures_for_task = failures.clone();
        let closed_count = Arc::new(AtomicU64::new(0));

        // Open through the shared schema gate: classification, version gate,
        // pragmas and migrations happen in that order, in one place.
        let conn = super::schema::open_responsibility_db(&config.db_path)
            .map_err(|e| format!("failed to open SQLite DB: {e}"))?;

        let batch_size = config.batch_size;
        let batch_interval_ms = config.batch_interval_ms;

        tokio::spawn(async move {
            writer_task(
                conn,
                config.db_path.clone(),
                rx,
                batch_size,
                batch_interval_ms,
                lost_for_task,
                lost_actions_for_task,
                failures_for_task,
            )
            .await;
        });

        Ok(Self {
            tx,
            lost_count,
            lost_action_count,
            write_failures,
            storage_exhausted,
            closed_count,
        })
    }

    /// Send a persist record. Non-blocking — discards if the channel is full.
    /// Returns `true` if the record was queued, `false` if it was dropped.
    pub fn write(&self, record: PersistRecord) -> bool {
        let kind = record_kind(&record);
        match self.tx.try_send(record) {
            Ok(()) => true,
            Err(mpsc::error::TrySendError::Full(_)) => {
                let n = self.lost_count.fetch_add(1, Ordering::Relaxed) + 1;
                if kind == "action" {
                    self.lost_action_count.fetch_add(1, Ordering::Relaxed);
                }
                // Log the first few drops with their kind: an aggregate counter
                // cannot tell a stuck writer from one flooded by a single
                // quadratic producer. Capped so a saturated run stays readable.
                if n <= 20 {
                    eprintln!(
                        "persistence: dropped {} record (channel full, total {n})",
                        kind
                    );
                }
                false
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                self.closed_count.fetch_add(1, Ordering::Relaxed);
                false
            }
        }
    }

    /// Queue a record, waiting for channel capacity instead of dropping it.
    ///
    /// Use this for batch/finalize paths and for parent records whose children
    /// reference them by foreign key. `try_send` dropping a node while its edge
    /// is already queued turns one drop into a cascade of FOREIGN KEY failures.
    /// The live per-event path deliberately stays non-blocking: stalling the
    /// event loop there would drop kernel events instead of database rows.
    pub async fn write_blocking(&self, record: PersistRecord) -> bool {
        match self.tx.send(record).await {
            Ok(()) => true,
            Err(_) => {
                self.closed_count.fetch_add(1, Ordering::Relaxed);
                false
            }
        }
    }

    /// Flush pending writes synchronously. Blocks until all queued writes are committed.
    /// Uses a Flush record with a oneshot channel.
    pub async fn flush(&self) -> Result<(), String> {
        let (tx, rx) = oneshot::channel();
        // For flush we must wait — use blocking send since channel capacity is large
        let _ = self.tx.send(PersistRecord::Flush(tx)).await;
        rx.await.map_err(|_| "writer task dropped".to_string())?
    }

    /// Total number of records dropped due to full channel.
    pub fn lost_persist_count(&self) -> u64 {
        self.lost_count.load(Ordering::Relaxed)
    }

    /// Subset of dropped records that were action rows. Action loss changes
    /// persistence completeness; identity/auxiliary drops do not.
    pub fn lost_action_count(&self) -> u64 {
        self.lost_action_count.load(Ordering::Relaxed)
    }

    /// Records rejected because the writer task had already exited.
    ///
    /// Non-zero means the run lost data after the writer died; unlike a full
    /// channel, it will not recover on its own.
    pub fn channel_closed_count(&self) -> u64 {
        self.closed_count.load(Ordering::Relaxed)
    }

    /// Number of write-path failures (commit / transaction / row writes).
    ///
    /// Non-zero means data reached SQLite but was rejected — a materially
    /// different (and more serious) condition than `lost_persist_count`,
    /// which counts records that never made it to the writer at all.
    pub fn write_failure_count(&self) -> u64 {
        self.write_failures.load(Ordering::Relaxed)
    }

    /// True once a write failed because storage is exhausted (disk full,
    /// read-only database/filesystem). Sticky for the writer's lifetime.
    pub fn storage_exhausted(&self) -> bool {
        self.storage_exhausted.load(Ordering::Relaxed)
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// Writer task internals
// ═══════════════════════════════════════════════════════════════════════════

async fn writer_task(
    conn: Connection,
    db_path: String,
    mut rx: mpsc::Receiver<PersistRecord>,
    batch_size: usize,
    batch_interval_ms: u64,
    lost_count: Arc<AtomicU64>,
    lost_action_count: Arc<AtomicU64>,
    write_failures: WriteFailureSink,
) {
    let mut pending: usize = 0;
    let interval = tokio::time::Duration::from_millis(batch_interval_ms);
    // Cache run_id for current active run — written once per batch
    let mut current_run_id: Option<String> = None;
    // SQLite creates sidecars lazily, but their mode does not change after
    // creation. Checking + chmod-ing them on every writer loop iteration was
    // 6% of CPU on a 300k mixed run. Check the first few iterations (after
    // SQLite has had a chance to create the sidecars), then stop.
    let mut sidecar_checks = 0u8;

    loop {
        if sidecar_checks < 4 {
            super::schema::restrict_sqlite_sidecars(&db_path);
            sidecar_checks += 1;
        }
        // Wait for either: a record, or the batch interval timer
        let batch_deadline = tokio::time::sleep(interval);
        tokio::pin!(batch_deadline);

        let record = tokio::select! {
            rec = rx.recv() => {
                match rec {
                    Some(record) => record,
                    None => {
                        // Channel closed — flush remaining and exit.
                        //
                        // Ask SQLite whether a transaction is open instead of
                        // trusting `pending`: a failed row write leaves the
                        // transaction open with `pending == 0`, and skipping
                        // the COMMIT there would roll back rows that *did*
                        // make it into the transaction.
                        if !conn.is_autocommit()
                            && let Err(e) = conn.execute_batch("COMMIT")
                        {
                            write_failures.record("final commit", &e);
                        }
                        return;
                    }
                }
            }
            _ = &mut batch_deadline => {
                // Timer fired — commit whatever the open transaction holds.
                if let Err(e) = commit_batch(&conn, &mut pending) {
                    write_failures.record("batch commit", &e);
                }
                continue;
            }
        };

        // Process the record
        match record {
            PersistRecord::Flush(tx) => {
                // A flush must report failure honestly: replying Ok after a
                // failed commit told the caller its data was durable when it
                // was not. The oneshot send itself stays best-effort (the
                // caller may have gone away), but the payload now tells truth.
                if let Err(e) = commit_batch(&conn, &mut pending) {
                    write_failures.record("flush commit", &e);
                    let _ = tx.send(Err(format!("flush failed: {e}")));
                    continue;
                }
                // A commit can "succeed" (nothing open) while earlier row writes
                // already failed because storage cannot accept writes. Reporting
                // Ok there would tell the caller its data is durable when it is
                // not — the exact silent-failure ADR-0031 forbids. The sticky
                // flag is the source of truth for "cannot persist".
                if write_failures.storage_exhausted.load(Ordering::Relaxed) {
                    let total = write_failures.count.load(Ordering::Relaxed);
                    let _ = tx.send(Err(format!(
                        "flush failed: storage exhausted, {total} write failure(s) could not be persisted"
                    )));
                    continue;
                }
                let _ = tx.send(Ok(()));
                continue;
            }
            PersistRecord::RunStart {
                run_id,
                timestamp_ns,
            } => {
                current_run_id = Some(run_id.clone());
                // Commit pending batch first (belongs to previous run, if any)
                if let Err(e) = commit_batch(&conn, &mut pending) {
                    write_failures.record("batch commit", &e);
                }
                // Insert run row immediately so RunEnd can UPDATE it later
                if let Err(e) = conn.execute(
                    "INSERT OR IGNORE INTO runs (run_id, started_at_ns) VALUES (?1, ?2)",
                    params![run_id, timestamp_ns as i64],
                ) {
                    write_failures.record("insert run", &e);
                }
                continue;
            }
            PersistRecord::RunContext {
                run_id,
                scenario_id,
                mode,
            } => {
                if let Err(e) = conn.execute(
                    "UPDATE runs SET scenario_id = COALESCE(?2, scenario_id), \
                     mode = COALESCE(?3, mode) WHERE run_id = ?1",
                    params![run_id, scenario_id, mode],
                ) {
                    write_failures.record("update run context", &e);
                }
                continue;
            }
            PersistRecord::RunEnd {
                run_id,
                timestamp_ns,
            } => {
                // Run end is written immediately
                if let Err(e) = commit_batch(&conn, &mut pending) {
                    write_failures.record("batch commit", &e);
                }
                if let Err(e) = conn.execute(
                    "UPDATE runs SET ended_at_ns = ?1 WHERE run_id = ?2",
                    params![timestamp_ns as i64, run_id],
                ) {
                    write_failures.record("update run end", &e);
                }
                continue;
            }
            PersistRecord::RunFinalVerdict {
                run_id,
                alert_id,
                verdict,
            } => {
                if let Err(e) = commit_batch(&conn, &mut pending) {
                    write_failures.record("batch commit", &e);
                }
                let decision = match verdict.decision {
                    crate::responsibility::types::AlertDecision::Safe => "Safe",
                    crate::responsibility::types::AlertDecision::Unsafe => "Unsafe",
                    crate::responsibility::types::AlertDecision::Uncertain => "Uncertain",
                };
                let severity = match verdict.severity {
                    crate::responsibility::types::AlertSeverity::Info => "Info",
                    crate::responsibility::types::AlertSeverity::Warning => "Warning",
                    crate::responsibility::types::AlertSeverity::Critical => "Critical",
                };
                let provenance = serde_json::to_string(&verdict.provenance).unwrap_or_default();
                if let Err(e) = conn.execute(
                    "UPDATE runs SET final_alert_id = ?1, final_decision = ?2, \
                     final_severity = ?3, final_authority = ?4, \
                     decision_provenance_json = ?5 WHERE run_id = ?6",
                    params![
                        alert_id,
                        decision,
                        severity,
                        verdict.authority.as_str(),
                        provenance,
                        run_id
                    ],
                ) {
                    write_failures.record("update run final verdict", &e);
                }
                continue;
            }
            PersistRecord::RunRecord(record) => {
                // Commit pending batch first, then write run metadata immediately
                if let Err(e) = commit_batch(&conn, &mut pending) {
                    write_failures.record("batch commit", &e);
                }
                current_run_id = Some(record.run_id.clone());
                if let Err(e) = conn.execute(
                    "INSERT OR REPLACE INTO runs (run_id, started_at_ns, ended_at_ns, scenario_id, mode, collector_version)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        record.run_id,
                        record.started_at_ns as i64,
                        record.ended_at_ns.map(|v| v as i64),
                        record.scenario_id,
                        record.mode,
                        record.collector_version,
                    ],
                ) {
                    write_failures.record("insert run record", &e);
                }
                continue;
            }
            other => {
                let run_id = match &current_run_id {
                    Some(id) => id.clone(),
                    None => {
                        // No active run — discard, but classify it: an action
                        // lost here is exactly as consequential as one lost to a
                        // full channel, and `dropped_actions_before_writer` must
                        // report it.
                        lost_count.fetch_add(1, Ordering::Relaxed);
                        if record_kind(&other) == "action" {
                            lost_action_count.fetch_add(1, Ordering::Relaxed);
                        }
                        continue;
                    }
                };
                // Open a transaction before the first write in a batch.
                //
                // Guard on SQLite's own transaction state, not on `pending`.
                // `pending` is a *trigger* counter (it decides when a batch is
                // full), and it deliberately does not increment when a row
                // write fails — so after one failed write it reads 0 while the
                // transaction is still open. Issuing BEGIN there is rejected
                // with "cannot start a transaction within a transaction",
                // which used to be swallowed and is now counted as a write
                // failure, turning one real failure into a standing false
                // alarm. `is_autocommit()` cannot drift out of sync.
                if conn.is_autocommit()
                    && let Err(e) = conn.execute_batch("BEGIN TRANSACTION")
                {
                    write_failures.record("begin transaction", &e);
                }
                if let Err(e) = write_record(&conn, &other, &run_id) {
                    write_failures.record(record_kind(&other), &e);
                    continue;
                }
            }
        }

        pending += 1;

        // Commit if batch is full
        if pending >= batch_size
            && let Err(e) = commit_batch(&conn, &mut pending)
        {
            write_failures.record("batch commit", &e);
        }
    }
}

fn encode_typed_payload<T: serde::Serialize>(value: &T) -> rusqlite::Result<String> {
    let text = serde_json::to_string(value)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
    encode_checkpoint_payload(&text)
}

fn to_json_text<T: serde::Serialize>(value: &T) -> rusqlite::Result<String> {
    serde_json::to_string(value)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
}

fn encode_checkpoint_payload(payload: &str) -> rusqlite::Result<String> {
    super::codec::encode_json(payload).map_err(|error| {
        rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            error,
        )))
    })
}

/// Write a single record to the connection (within the current transaction context).
/// The caller wraps this with BEGIN/COMMIT for batching.
fn write_record(conn: &Connection, record: &PersistRecord, run_id: &str) -> rusqlite::Result<()> {
    match record {
        // Control record: the writer loop applies it before this function.
        PersistRecord::RunContext { .. } => {}
        PersistRecord::AnalysisCheckpoint {
            run_id,
            kind,
            version,
            payload,
        } => {
            let payload_json = encode_checkpoint_payload(&payload.to_string())?;
            conn.execute(
                "INSERT INTO analysis_checkpoints(run_id,checkpoint_kind,version,payload_json)
                 VALUES(?1,?2,?3,?4) ON CONFLICT(run_id,checkpoint_kind) DO UPDATE SET
                 version=excluded.version, payload_json=excluded.payload_json",
                params![run_id, kind, version, payload_json],
            )?;
        }
        PersistRecord::AnalysisCheckpointJson {
            run_id,
            kind,
            version,
            payload_json,
        } => {
            let payload_json = encode_checkpoint_payload(payload_json)?;
            conn.execute(
                "INSERT INTO analysis_checkpoints(run_id,checkpoint_kind,version,payload_json)
                 VALUES(?1,?2,?3,?4) ON CONFLICT(run_id,checkpoint_kind) DO UPDATE SET
                 version=excluded.version, payload_json=excluded.payload_json",
                params![run_id, kind, version, payload_json],
            )?;
        }
        PersistRecord::AnalysisCheckpointSerialized {
            run_id,
            kind,
            version,
            encoded_payload,
        } => {
            conn.execute(
                "INSERT INTO analysis_checkpoints(run_id,checkpoint_kind,version,payload_json)
                 VALUES(?1,?2,?3,?4) ON CONFLICT(run_id,checkpoint_kind) DO UPDATE SET
                 version=excluded.version, payload_json=excluded.payload_json",
                params![run_id, kind, version, encoded_payload],
            )?;
        }
        PersistRecord::AttributionResultRecord(result) => {
            let payload_json = encode_typed_payload(result.as_ref())?;
            conn.execute(
                "INSERT INTO attribution_results(run_id,claim_id,version,payload_json)
                 VALUES(?1,?2,?3,?4) ON CONFLICT(run_id,claim_id) DO UPDATE SET
                 version=excluded.version, payload_json=excluded.payload_json",
                params![
                    result.run_id,
                    result.claim_id,
                    ATTRIBUTION_RESULTS_VERSION,
                    payload_json
                ],
            )?;
        }
        PersistRecord::WamAssessmentRecord(assessment) => {
            let payload_json = encode_typed_payload(assessment.as_ref())?;
            let stages_json = to_json_text(&assessment.stages)?;
            let witnesses_json = to_json_text(&assessment.witnesses)?;
            let rules_json = to_json_text(&assessment.rules)?;
            let coverage_json = to_json_text(&assessment.coverage)?;
            let refuted_by_json = to_json_text(&assessment.refuted_by)?;
            conn.execute(
                "INSERT OR IGNORE INTO wam_assessments
                 (run_id,claim_key,revision,decision,actionable,stages_json,witnesses_json,
                  rules_json,coverage_json,supersedes_revision,refuted_by_json,scope_reduced,
                  evicted,payload_json)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
                params![
                    assessment.run_id.clone().unwrap_or_default(),
                    assessment.claim_key,
                    assessment.revision as i64,
                    format!("{:?}", assessment.decision),
                    i64::from(assessment.actionable),
                    stages_json,
                    witnesses_json,
                    rules_json,
                    coverage_json,
                    assessment.supersedes_revision.map(|value| value as i64),
                    refuted_by_json,
                    i64::from(assessment.scope_reduced),
                    i64::from(assessment.evicted),
                    payload_json,
                ],
            )?;
        }
        PersistRecord::CersCertificateRecord(certificate) => {
            let payload_json = encode_typed_payload(certificate.as_ref())?;
            conn.execute(
                "INSERT OR IGNORE INTO cers_certificates
                 (run_id,claim_key,anchor_node,result_code,uniqueness,coverage_complete,
                  payload_json)
                 VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![
                    run_id,
                    certificate.claim_key,
                    certificate.anchor_node,
                    certificate.result.code(),
                    i64::from(certificate.uniqueness),
                    i64::from(certificate.coverage.complete()),
                    payload_json,
                ],
            )?;
        }
        PersistRecord::Process(pm) => {
            conn.execute(
                "INSERT OR IGNORE INTO process_events
                 (pid, start_time_ns, parent_pid, parent_start_time_ns, comm, timestamp_ns, run_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    pm.pid as i64,
                    pm.start_time_ns as i64,
                    pm.parent_pid.map(|v| v as i64),
                    pm.parent_start_time_ns.map(|v| v as i64),
                    pm.comm,
                    pm.timestamp_ns as i64,
                    run_id,
                ],
            )?;
        }
        PersistRecord::Channel {
            channel_id,
            pid,
            start_time_ns,
            timestamp_ns,
        } => {
            let kind = channel_id.kind().as_str();
            conn.execute(
                "INSERT OR IGNORE INTO channels
                 (channel_id, kind, inode, path, pid, start_time_ns, timestamp_ns, run_id)
                 VALUES (?1, ?2, NULL, NULL, ?3, ?4, ?5, ?6)",
                params![
                    channel_id.as_str(),
                    kind,
                    *pid as i64,
                    *start_time_ns as i64,
                    *timestamp_ns as i64,
                    run_id,
                ],
            )?;
        }
        PersistRecord::Tls(tls) => {
            conn.execute(
                "INSERT OR IGNORE INTO tls_sessions
                 (tls_session_id, pid, start_time_ns, timestamp_ns, run_id)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    tls.tls_session_id.as_str(),
                    tls.pid as i64,
                    tls.start_time_ns as i64,
                    tls.timestamp_ns as i64,
                    run_id,
                ],
            )?;
        }
        PersistRecord::MessageBinding {
            message_id,
            pid,
            start_time_ns,
            tls_session_id,
            binding_type,
            timestamp_ns,
        } => {
            conn.execute(
                "INSERT INTO message_bindings
                 (message_id, pid, start_time_ns, tls_session_id, binding_type, timestamp_ns, run_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    message_id.as_str(),
                    *pid as i64,
                    *start_time_ns as i64,
                    tls_session_id.as_ref().map(|s| s.as_str()),
                    binding_type.as_str(),
                    *timestamp_ns as i64,
                    run_id,
                ],
            )?;
        }
        PersistRecord::Intent(intent) => {
            let tool_args =
                serde_json::to_string(&intent.tool_args).unwrap_or_else(|_| "[]".to_string());
            let native_tool_call = match &intent.native_tool_call {
                Some(reference) => Some(
                    serde_json::to_string(reference)
                        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?,
                ),
                None => None,
            };
            conn.execute(
                "INSERT OR IGNORE INTO intents
                 (intent_id, pid, process_start_time_ns, message_id, tool_name, tool_args_json,
                  intent_class, parse_state, primary_matching_eligible, authority_source, timestamp_ns, run_id,
                  native_tool_call_json, declared_conversation_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                params![
                    intent.intent_id.as_str(),
                    intent.process_id.pid as i64,
                    intent.process_id.start_time_ns as i64,
                    intent.message_id.as_str(),
                    intent.tool_name,
                    tool_args,
                    intent.intent_class.to_string(),
                    format!("{:?}", intent.parse_state),
                    if intent.primary_matching_eligible { 1 } else { 0 },
                    format!("{:?}", intent.authority_source),
                    intent.timestamp_ns as i64,
                    run_id,
                    native_tool_call,
                    intent.declared_conversation_id,
                ],
            )?;
        }
        PersistRecord::Action(action) => {
            let norm_args =
                serde_json::to_string(&action.normalized_args).unwrap_or_else(|_| "[]".to_string());
            conn.execute(
                "INSERT OR IGNORE INTO actions
                 (action_id, pid, process_start_time_ns, action_type, normalized_args_json,
                  derivation_mode, signal_class, timestamp_ns, run_id, outcome, syscall_ret,
                  syscall_name, fd)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    action.action_id.as_str(),
                    action.process_id.pid as i64,
                    action.process_id.start_time_ns as i64,
                    format!("{:?}", action.action_type),
                    norm_args,
                    format!("{:?}", action.derivation_mode),
                    format!("{:?}", action.signal_class),
                    action.timestamp_ns as i64,
                    run_id,
                    action.outcome.as_str(),
                    action.syscall_ret,
                    action.syscall_name,
                    action.fd.map(|v| v as i64),
                ],
            )?;
        }
        PersistRecord::Evidence(ev) => {
            let matched =
                serde_json::to_string(&ev.matched_fields).unwrap_or_else(|_| "{}".to_string());
            conn.execute(
                "INSERT INTO correlation_evidence
                 (evidence_id, intent_id, action_id, match_level, confidence, matched_fields_json,
                  derivation_mode, phase, timestamp_ns, run_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(run_id,evidence_id) DO UPDATE SET
                 match_level=excluded.match_level, confidence=excluded.confidence,
                 matched_fields_json=excluded.matched_fields_json,
                 derivation_mode=excluded.derivation_mode, phase=excluded.phase",
                params![
                    ev.evidence_id.as_str(),
                    ev.intent_id.as_str(),
                    ev.action_id.as_str(),
                    format!("{:?}", ev.match_level),
                    ev.confidence,
                    matched,
                    format!("{:?}", ev.derivation_mode),
                    format!("{:?}", ev.phase),
                    ev.timestamp_ns as i64,
                    run_id,
                ],
            )?;
        }
        PersistRecord::NonLink(diag) => {
            conn.execute(
                "INSERT INTO non_link_diagnostics
                 (diagnostic_id, intent_id, action_id, reason, timestamp_ns, run_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    diag.diagnostic_id,
                    diag.intent_id.as_deref(),
                    diag.candidate_id.as_deref(),
                    format!("{:?}", diag.reason),
                    diag.timestamp_ns as i64,
                    run_id,
                ],
            )?;
        }
        PersistRecord::ProvisionalIdentity(pi) => {
            let pids = serde_json::to_string(&pi.process_ids).unwrap_or_else(|_| "[]".to_string());
            conn.execute(
                "INSERT OR REPLACE INTO provisional_identities
                 (agent_id, process_ids_json, primary_signal, confidence, run_id)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    pi.agent_id.as_str(),
                    pids,
                    format!("{:?}", pi.primary_signal),
                    pi.confidence,
                    run_id,
                ],
            )?;
        }
        PersistRecord::GraphNode(node) => {
            let resource =
                serde_json::to_string(&node.resource).unwrap_or_else(|_| "null".to_string());
            let ev_refs =
                serde_json::to_string(&node.evidence_refs).unwrap_or_else(|_| "[]".to_string());
            conn.execute(
                "INSERT OR REPLACE INTO graph_nodes
                 (node_id, node_type, agent_id, resource_json, evidence_refs_json, timestamp_ns, phase, run_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    node.node_id.as_str(),
                    format!("{:?}", node.node_type),
                    node.agent_id.as_ref().map(|s| s.as_str()),
                    resource,
                    ev_refs,
                    node.timestamp_ns as i64,
                    format!("{:?}", node.phase),
                    run_id,
                ],
            )?;
        }
        PersistRecord::GraphEdge(edge) => {
            let ev_refs =
                serde_json::to_string(&edge.evidence_refs).unwrap_or_else(|_| "[]".to_string());
            conn.execute(
                "INSERT OR REPLACE INTO graph_edges
                 (edge_id, edge_type, source_node_id, target_node_id, evidence_refs_json, confidence, phase, run_id, operation_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    edge.edge_id.as_str(),
                    format!("{:?}", edge.edge_type),
                    edge.source.as_str(),
                    edge.target.as_str(),
                    ev_refs,
                    edge.confidence,
                    format!("{:?}", edge.phase),
                    run_id,
                    serde_json::to_string(&edge.operation).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?,
                ],
            )?;
        }
        PersistRecord::PolicyEvaluation(pe) => {
            let judgment = serde_json::to_string(&pe.judgment).unwrap_or_else(|_| "{}".to_string());
            let resource =
                serde_json::to_string(&pe.resource).unwrap_or_else(|_| "null".to_string());
            let ev_refs = serde_json::to_string(&pe.evidence).unwrap_or_else(|_| "[]".to_string());
            conn.execute(
                "INSERT OR REPLACE INTO policy_evaluations
                 (policy_id, boundary, judgment_json, subject_agent_id, resource_json,
                  evidence_refs_json, confidence, reason, run_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    pe.policy_id.as_str(),
                    format!("{:?}", pe.boundary),
                    judgment,
                    pe.subject.as_str(),
                    resource,
                    ev_refs,
                    pe.confidence,
                    pe.reason,
                    run_id,
                ],
            )?;
        }
        PersistRecord::Delegation(del) => {
            conn.execute(
                "INSERT OR IGNORE INTO delegation_records
                 (delegation_id, from_agent_id, to_agent_id, parent_pid, parent_start_time_ns,
                  child_pid, child_start_time_ns, timestamp_ns, confidence, run_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    del.delegation_id,
                    del.from_agent.as_str(),
                    del.to_agent.as_str(),
                    del.parent_process.pid as i64,
                    del.parent_process.start_time_ns as i64,
                    del.child_process.pid as i64,
                    del.child_process.start_time_ns as i64,
                    del.timestamp_ns as i64,
                    del.confidence,
                    run_id,
                ],
            )?;
        }
        PersistRecord::ContextPollution(cp) => {
            let path =
                serde_json::to_string(&cp.propagation_path).unwrap_or_else(|_| "[]".to_string());
            conn.execute(
                "INSERT INTO context_pollution_events
                 (source_agent_id, contaminated_artifact, propagation_path_json, detected_at_ns, run_id)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    cp.source_agent.as_str(),
                    cp.contaminated_artifact,
                    path,
                    cp.detected_at_ns as i64,
                    run_id,
                ],
            )?;
        }
        PersistRecord::Alert(alert) => {
            let involved =
                serde_json::to_string(&alert.involved_agents).unwrap_or_else(|_| "[]".to_string());
            let engine = serde_json::to_string(&alert.engine).unwrap_or_else(|_| "{}".to_string());
            let timeline =
                serde_json::to_string(&alert.timeline).unwrap_or_else(|_| "[]".to_string());
            let metrics =
                serde_json::to_string(&alert.graph_snapshot).unwrap_or_else(|_| "{}".to_string());
            conn.execute(
                "INSERT OR REPLACE INTO responsibility_alerts
                 (alert_id, timestamp_ns, display_profile, decision, severity, confidence, authority,
                  reasoning, title, summary, action_hint, primary_agent_id, involved_agents_json,
                  engine_section_json, timeline_json, graph_metrics_json, phase, provisional_ref, run_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
                params![
                    alert.alert_id.as_str(),
                    alert.timestamp_ns as i64,
                    format!("{:?}", alert.display_profile),
                    format!("{:?}", alert.decision),
                    format!("{:?}", alert.severity),
                    alert.confidence,
                    format!("{:?}", alert.authority),
                    alert.reasoning,
                    alert.title,
                    alert.summary,
                    alert.action_hint,
                    alert.primary_agent.agent_id.as_str(),
                    involved,
                    engine,
                    timeline,
                    metrics,
                    format!("{:?}", alert.phase),
                    alert.provisional_ref.as_ref().map(|s| s.as_str()),
                    run_id,
                ],
            )?;
        }
        PersistRecord::Claim(claim) => {
            // The same crossing is persisted twice: phase 1 under a provisional
            // subject, finalize under the authoritative one. They now share a
            // claim_id (ADR-0325), so `INSERT OR REPLACE` rewrites the row — and
            // a replace that carried fewer citations would erase evidence the
            // earlier write already recorded. Read the existing row and keep the
            // richer citations / traceback before overwriting.
            let (existing_evidence, existing_traceback): (Option<String>, Option<String>) = conn
                .query_row(
                    "SELECT evidence_refs_json, traceback_ref FROM responsibility_claims
                     WHERE claim_id = ?1 AND run_id = ?2",
                    params![claim.claim_id.as_str(), run_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap_or((None, None));
            let ev_refs =
                serde_json::to_string(&claim.evidence_refs).unwrap_or_else(|_| "[]".to_string());
            let competing = serde_json::to_string(&claim.competing_explanations)
                .unwrap_or_else(|_| "[]".to_string());
            // Never lose citations: if this write carries none, keep what the
            // earlier phase recorded for the same crossing.
            let ev_refs = merge_evidence_json(existing_evidence.as_deref(), &ev_refs);
            let traceback_ref = claim
                .traceback_ref
                .as_ref()
                .map(|t| t.as_str().to_string())
                .or(existing_traceback);
            conn.execute(
                "INSERT OR REPLACE INTO responsibility_claims
                 (claim_id, claim_type, subject_agent_id, policy_id, boundary_id, claim_state,
                  severity, confidence, evidence_refs_json, competing_explanations_json,
                  traceback_ref, phase, run_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    claim.claim_id.as_str(),
                    format!("{:?}", claim.claim_type),
                    claim.subject.as_str(),
                    claim.policy_id.as_str(),
                    claim.boundary_id.as_str(),
                    format!("{:?}", claim.claim_state),
                    format!("{:?}", claim.severity),
                    claim.confidence,
                    ev_refs,
                    competing,
                    traceback_ref.as_deref(),
                    format!("{:?}", claim.phase),
                    run_id,
                ],
            )?;
        }
        PersistRecord::Traceback(tb) => {
            let chain_nodes =
                serde_json::to_string(&tb.chain_node_ids).unwrap_or_else(|_| "[]".to_string());
            let chain_edges =
                serde_json::to_string(&tb.chain_edge_ids).unwrap_or_else(|_| "[]".to_string());
            conn.execute(
                "INSERT OR REPLACE INTO responsibility_tracebacks
                 (traceback_id, claim_id, chain_node_ids_json, chain_edge_ids_json,
                  root_cause_node_id, explanation_summary, confidence, run_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    tb.traceback_id.as_str(),
                    tb.claim_id.as_str(),
                    chain_nodes,
                    chain_edges,
                    tb.root_cause_node_id.as_str(),
                    tb.explanation_summary,
                    tb.confidence,
                    run_id,
                ],
            )?;
        }
        PersistRecord::AuthoritativeIdentity(ai) => {
            let pids = serde_json::to_string(&ai.process_ids).unwrap_or_else(|_| "[]".to_string());
            let msgs = serde_json::to_string(&ai.message_ids).unwrap_or_else(|_| "[]".to_string());
            let tlss = serde_json::to_string(&ai.tls_sessions).unwrap_or_else(|_| "[]".to_string());
            let prov_refs =
                serde_json::to_string(&ai.provisional_refs).unwrap_or_else(|_| "[]".to_string());
            conn.execute(
                "INSERT OR REPLACE INTO agent_identities
                 (agent_id, process_ids_json, message_ids_json, tls_sessions_json, confidence,
                  provisional_refs_json, run_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    ai.agent_id.as_str(),
                    pids,
                    msgs,
                    tlss,
                    format!("{:?}", ai.confidence),
                    prov_refs,
                    run_id,
                ],
            )?;
        }
        PersistRecord::IdentityRefinement(ir) => {
            conn.execute(
                "INSERT INTO identity_refinements
                 (phase1_agent_id, phase2_agent_id, refinement_type, reason, run_id)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    ir.phase1_agent_id.as_str(),
                    ir.phase2_agent_id.as_str(),
                    format!("{:?}", ir.refinement_type),
                    ir.reason,
                    run_id,
                ],
            )?;
        }
        PersistRecord::EvidenceRefinement(er) => {
            conn.execute(
                "INSERT INTO evidence_refinements
                 (phase1_evidence_id, phase2_evidence_id, refinement_type, reason, run_id)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    er.phase1_evidence_id.as_str(),
                    er.phase2_evidence_id.as_ref().map(|s| s.as_str()),
                    format!("{:?}", er.refinement_type),
                    er.reason,
                    run_id,
                ],
            )?;
        }
        PersistRecord::GraphRefinement(gr) => {
            let nodes =
                serde_json::to_string(&gr.affected_nodes).unwrap_or_else(|_| "[]".to_string());
            let edges =
                serde_json::to_string(&gr.affected_edges).unwrap_or_else(|_| "[]".to_string());
            conn.execute(
                "INSERT INTO graph_refinements
                 (refinement_type, affected_nodes_json, affected_edges_json, description, run_id)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    format!("{:?}", gr.refinement_type),
                    nodes,
                    edges,
                    gr.description,
                    run_id,
                ],
            )?;
        }
        PersistRecord::GraphSnapshot(snap) => {
            let nodes = serde_json::to_string(&snap.nodes).unwrap_or_else(|_| "[]".to_string());
            let edges = serde_json::to_string(&snap.edges).unwrap_or_else(|_| "[]".to_string());
            let metrics = serde_json::to_string(&snap.metrics).unwrap_or_else(|_| "{}".to_string());
            conn.execute(
                "INSERT OR REPLACE INTO graph_snapshots
                 (snapshot_id, timestamp_ns, nodes_json, edges_json, metrics_json, run_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    snap.snapshot_id,
                    snap.timestamp_ns as i64,
                    nodes,
                    edges,
                    metrics,
                    run_id,
                ],
            )?;
        }
        PersistRecord::ClassificationRefinement(cr) => {
            conn.execute(
                "INSERT INTO classification_refinements
                 (phase1_alert_id, phase2_alert_id, refinement_type, reason, score_delta, run_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    cr.phase1_alert_id.as_str(),
                    cr.phase2_alert_id.as_str(),
                    format!("{:?}", cr.refinement_type),
                    cr.reason,
                    cr.score_delta,
                    run_id,
                ],
            )?;
        }
        PersistRecord::ClaimRefinement(cr) => {
            conn.execute(
                "INSERT INTO claim_refinements
                 (phase1_claim_id, phase2_claim_id, refinement_type, reason, run_id)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    cr.phase1_claim_id.as_str(),
                    cr.phase2_claim_id.as_str(),
                    format!("{:?}", cr.refinement_type),
                    cr.reason,
                    run_id,
                ],
            )?;
        }
        PersistRecord::SubagentBoundary(sb) => {
            conn.execute(
                "INSERT OR REPLACE INTO subagent_boundaries
                 (boundary_id, parent_agent_id, child_agent_id, parent_pid, parent_start_time_ns,
                  child_pid, child_start_time_ns, reason, run_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    format!(
                        "{}-{}-{}",
                        sb.parent_agent.as_str(),
                        sb.child_agent.as_str(),
                        sb.parent_process.start_time_ns
                    ),
                    sb.parent_agent.as_str(),
                    sb.child_agent.as_str(),
                    sb.parent_process.pid as i64,
                    sb.parent_process.start_time_ns as i64,
                    sb.child_process.pid as i64,
                    sb.child_process.start_time_ns as i64,
                    format!("{:?}", sb.reason),
                    run_id,
                ],
            )?;
        }
        PersistRecord::IdentityMapping {
            agent_id,
            pid,
            start_time_ns,
            belief_level,
            observed_at_ns,
            source,
        } => {
            append_identity_belief(
                conn,
                agent_id,
                *pid,
                *start_time_ns,
                run_id,
                *belief_level,
                *observed_at_ns,
                source,
            )?;
        }
        // RunStart, RunEnd, RunRecord, Flush handled before this function
        PersistRecord::RunStart { .. }
        | PersistRecord::RunEnd { .. }
        | PersistRecord::RunRecord(_)
        | PersistRecord::RunFinalVerdict { .. }
        | PersistRecord::Flush(_) => {}
    }
    Ok(())
}

/// Append one identity belief unless it repeats the process's current belief.
///
/// Returns `true` when a row was inserted. The table is a history: repeating
/// the same provisional observation on every tick would grow it without adding
/// information, and a weaker late observation must not rewrite history.
pub(crate) fn append_identity_belief(
    conn: &Connection,
    agent_id: &AgentId,
    pid: u32,
    start_time_ns: u64,
    run_id: &str,
    belief_level: IdentityBeliefLevel,
    observed_at_ns: u64,
    source: &str,
) -> rusqlite::Result<bool> {
    let current: Option<(String, String)> = conn
        .query_row(
            "SELECT agent_id, belief_level FROM identity_process_beliefs
             WHERE pid = ?1 AND start_time_ns = ?2 AND run_id = ?3
             ORDER BY CASE belief_level
                          WHEN 'Authoritative' THEN 3
                          WHEN 'Inferred' THEN 2
                          WHEN 'Provisional' THEN 1
                          ELSE 0
                      END DESC,
                      observed_at_ns DESC,
                      belief_id DESC
             LIMIT 1",
            params![pid as i64, start_time_ns as i64, run_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let unchanged = current
        .as_ref()
        .is_some_and(|(current_agent, current_level)| {
            current_agent == agent_id.as_str() && current_level == belief_level.as_str()
        });
    if unchanged {
        return Ok(false);
    }
    conn.execute(
        "INSERT INTO identity_process_beliefs
         (agent_id, pid, start_time_ns, run_id, belief_level, observed_at_ns, source)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            agent_id.as_str(),
            pid as i64,
            start_time_ns as i64,
            run_id,
            belief_level.as_str(),
            observed_at_ns as i64,
            source,
        ],
    )?;
    Ok(true)
}

/// Record a write-path failure: bump the counter and log it.
///
/// Every failure here was previously discarded with `let _ =`, which is how a
/// permanently-stalling COMMIT loop stayed invisible.
/// Short record kind used in failure logs. A "FOREIGN KEY constraint failed"
/// without the record type forced a log-only diagnosis; with it, the exact
/// producer (evidence vs edge vs claim) is visible.
fn record_kind(record: &PersistRecord) -> &'static str {
    match record {
        PersistRecord::Process(_) => "process",
        PersistRecord::Tls(_) => "tls",
        PersistRecord::Channel { .. } => "channel",
        PersistRecord::MessageBinding { .. } => "message_binding",
        PersistRecord::Intent(_) => "intent",
        PersistRecord::Action(_) => "action",
        PersistRecord::Evidence(_) => "evidence",
        PersistRecord::NonLink(_) => "non_link",
        PersistRecord::RunContext { .. } => "run_context",
        PersistRecord::ProvisionalIdentity(_) => "provisional_identity",
        PersistRecord::GraphNode(_) => "graph_node",
        PersistRecord::GraphEdge(_) => "graph_edge",
        PersistRecord::PolicyEvaluation(_) => "policy_evaluation",
        PersistRecord::Delegation(_) => "delegation",
        PersistRecord::ContextPollution(_) => "context_pollution",
        PersistRecord::Alert(_) => "alert",
        PersistRecord::Claim(_) => "claim",
        PersistRecord::Traceback(_) => "traceback",
        PersistRecord::AuthoritativeIdentity(_) => "authoritative_identity",
        PersistRecord::IdentityRefinement(_) => "identity_refinement",
        PersistRecord::EvidenceRefinement(_) => "evidence_refinement",
        PersistRecord::GraphRefinement(_) => "graph_refinement",
        PersistRecord::GraphSnapshot(_) => "graph_snapshot",
        PersistRecord::ClassificationRefinement(_) => "classification_refinement",
        PersistRecord::ClaimRefinement(_) => "claim_refinement",
        PersistRecord::SubagentBoundary(_) => "subagent_boundary",
        PersistRecord::IdentityMapping { .. } => "identity_mapping",
        PersistRecord::RunStart { .. } => "run_start",
        PersistRecord::RunEnd { .. } => "run_end",
        PersistRecord::RunRecord(_) => "run_record",
        PersistRecord::RunFinalVerdict { .. } => "run_final_verdict",
        PersistRecord::AnalysisCheckpoint { .. } => "analysis_checkpoint",
        PersistRecord::AnalysisCheckpointJson { .. } => "analysis_checkpoint",
        PersistRecord::AnalysisCheckpointSerialized { .. } => "analysis_checkpoint",
        PersistRecord::AttributionResultRecord(_) => "attribution_result",
        PersistRecord::WamAssessmentRecord(_) => "wam_assessment",
        PersistRecord::CersCertificateRecord(_) => "cers_certificate",
        PersistRecord::Flush(_) => "flush",
    }
}

/// Shared write-failure state: a total counter plus a sticky "storage cannot
/// accept writes" flag. The flag is what turns a transient-looking counter into
/// an actionable health signal (disk full / read-only database).
#[derive(Clone)]
struct WriteFailureSink {
    count: Arc<AtomicU64>,
    storage_exhausted: Arc<AtomicBool>,
}

impl WriteFailureSink {
    fn new() -> Self {
        Self {
            count: Arc::new(AtomicU64::new(0)),
            storage_exhausted: Arc::new(AtomicBool::new(false)),
        }
    }

    fn record(&self, what: &str, err: &rusqlite::Error) {
        let n = self.count.fetch_add(1, Ordering::Relaxed) + 1;
        if is_storage_exhausted(err) {
            self.storage_exhausted.store(true, Ordering::Relaxed);
            eprintln!(
                "persistence: {what} failed (total {n}): storage exhausted: {err}; \
                 further writes cannot be persisted"
            );
        } else {
            eprintln!("persistence: {what} failed (total {n}): {err}");
        }
    }
}

/// True when a SQLite error means the storage medium cannot accept writes
/// (disk full, quota exceeded, read-only database/filesystem). These are not
/// transient row-level failures: continuing to accept records only grows an
/// in-memory backlog that can never be committed.
///
/// `SQLITE_CANTOPEN` is deliberately **not** included. It means the database
/// could not be opened (missing directory, permissions, replaced file), which
/// surfaces at `Connection::open` as a construction error rather than a
/// per-write failure. Calling that "storage exhausted" would claim the medium is
/// full when the real cause is configuration or corruption.
fn is_storage_exhausted(err: &rusqlite::Error) -> bool {
    use rusqlite::ErrorCode;
    matches!(
        err.sqlite_error_code(),
        Some(ErrorCode::DiskFull | ErrorCode::ReadOnly)
    ) || err
        .to_string()
        .to_ascii_lowercase()
        .contains("disk i/o error")
}

/// Commit the current batch, closing whatever transaction is open.
///
/// Phase 1 writes are batched into single transactions for WAL efficiency.
/// The batch trigger is `pending >= batch_size` (or the interval timer), but
/// the *transaction boundary* is owned by SQLite: this function just asks
/// whether a transaction is open and closes it. Callers must not infer the
/// transaction state from `pending` — after a failed row write the counter
/// reads 0 while the transaction is still open.
///
/// This function never opens a transaction. Opening is done lazily by the
/// record path on the next write (`is_autocommit()` guard), which keeps the
/// two operations from racing each other — the previous version re-opened a
/// transaction here *and* in the record path, so every batch after the first
/// produced a spurious "cannot start a transaction within a transaction".
fn commit_batch(conn: &Connection, pending: &mut usize) -> rusqlite::Result<()> {
    // Reset BEFORE attempting the commit. A batch that has been attempted must
    // never be retried: if `COMMIT` fails and `pending` stays non-zero, every
    // subsequent batch re-issues COMMIT against a transaction that no longer
    // exists, turning a transient failure into a permanent stall.
    *pending = 0;

    // Nothing open → nothing to commit. Not an error: the flush and
    // run-boundary paths call this unconditionally.
    if conn.is_autocommit() {
        return Ok(());
    }

    if let Err(e) = conn.execute_batch("COMMIT") {
        // A failed COMMIT can leave the transaction open. Roll it back so the
        // connection returns to a known state; SQLite reports "no transaction
        // is active" if there was nothing to roll back, which is harmless.
        let _ = conn.execute_batch("ROLLBACK");
        return Err(e);
    }

    Ok(())
}

// ═══════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;
    use crate::responsibility::types::ids::*;
    use crate::responsibility::types::phase::PhaseIndicator;

    /// A claim rewritten for the same crossing must keep the citations the
    /// earlier phase recorded. Otherwise the authoritative pass erases the
    /// evidence that justified the claim (ADR-0325).
    #[test]
    fn claim_replace_keeps_earlier_citations() {
        assert_eq!(
            merge_evidence_json(Some(r#"["ev-1","ev-2"]"#), r#"["ev-2","ev-3"]"#),
            r#"["ev-1","ev-2","ev-3"]"#
        );
        // A write with no citations must not erase the recorded ones.
        assert_eq!(
            merge_evidence_json(Some(r#"["ev-1"]"#), "[]"),
            r#"["ev-1"]"#
        );
        // No earlier row: the incoming list stands.
        assert_eq!(merge_evidence_json(None, r#"["ev-9"]"#), r#"["ev-9"]"#);
    }

    fn test_db_path() -> (tempfile::TempDir, String) {
        use tempfile::tempdir;
        let dir = tempdir().unwrap();
        let path = dir.path().join("test_writer.db");
        (dir, path.to_string_lossy().into_owned())
    }

    fn captured_intent(id: &str) -> Intent {
        use crate::responsibility::types::evidence_types::{
            IntentAuthoritySource, IntentClass, IntentParseState, NativeToolCallFormat,
            NativeToolCallRef,
        };
        Intent {
            intent_id: IntentId::from(id),
            process_id: ProcessId::new(42, 7),
            message_id: MessageId::from("msg-native"),
            tool_name: "Bash".into(),
            tool_args: vec![],
            intent_class: IntentClass::SideEffect,
            parse_state: IntentParseState::Complete,
            primary_matching_eligible: true,
            authority_source: IntentAuthoritySource::SseResponseToolUse,
            timestamp_ns: 10,
            native_tool_call: Some(NativeToolCallRef {
                format: NativeToolCallFormat::Anthropic,
                id: "toolu_native".into(),
            }),
            declared_conversation_id: Some("conv-native".into()),
        }
    }

    #[tokio::test]
    async fn native_reference_and_declared_conversation_round_trip_in_sqlite() {
        use crate::responsibility::persistence::PersistenceReader;
        let (_dir, path) = test_db_path();
        let writer = PersistenceWriter::new(WriterConfig {
            db_path: path.clone(),
            ..Default::default()
        })
        .unwrap();
        writer
            .write_blocking(PersistRecord::RunStart {
                run_id: "run-native".into(),
                timestamp_ns: 0,
            })
            .await;
        writer
            .write_blocking(PersistRecord::Intent(captured_intent("intent-native")))
            .await;
        writer.flush().await.unwrap();

        let reader = PersistenceReader::open(&path).unwrap();
        let intents = reader.get_intents("run-native").unwrap();
        assert_eq!(intents.len(), 1);
        assert_eq!(
            intents[0].native_tool_call,
            captured_intent("x").native_tool_call
        );
        assert_eq!(
            intents[0].declared_conversation_id.as_deref(),
            Some("conv-native")
        );
    }

    #[tokio::test]
    async fn legacy_null_native_columns_read_as_none_and_malformed_json_errors() {
        use crate::responsibility::persistence::PersistenceReader;
        let (_dir, path) = test_db_path();
        let writer = PersistenceWriter::new(WriterConfig {
            db_path: path.clone(),
            ..Default::default()
        })
        .unwrap();
        writer
            .write_blocking(PersistRecord::RunStart {
                run_id: "run-legacy".into(),
                timestamp_ns: 0,
            })
            .await;
        writer.flush().await.unwrap();

        let conn = Connection::open(&path).unwrap();
        conn.execute(
            "INSERT INTO intents (intent_id, pid, process_start_time_ns, message_id, tool_name,
             tool_args_json, intent_class, parse_state, primary_matching_eligible,
             authority_source, timestamp_ns, run_id)
             VALUES ('legacy', 1, 1, 'msg', 'Read', '[]', 'SideEffect', 'Complete', 1,
                     'HttpResponseToolUse', 1, 'run-legacy')",
            [],
        )
        .unwrap();
        drop(conn);

        let reader = PersistenceReader::open(&path).unwrap();
        let intents = reader.get_intents("run-legacy").unwrap();
        assert_eq!(intents.len(), 1);
        assert!(intents[0].native_tool_call.is_none());
        assert!(intents[0].declared_conversation_id.is_none());

        let conn = Connection::open(&path).unwrap();
        conn.execute(
            "UPDATE intents SET native_tool_call_json = '{not-json' WHERE intent_id = 'legacy'",
            [],
        )
        .unwrap();
        drop(conn);
        assert!(
            reader.get_intents("run-legacy").is_err(),
            "a non-null malformed native reference must not downgrade to None"
        );
    }

    #[tokio::test]
    async fn checkpoints_and_action_outcomes_round_trip_without_crossing_runs() {
        use crate::responsibility::persistence::PersistenceReader;
        let (_dir, path) = test_db_path();
        let writer = PersistenceWriter::new(WriterConfig {
            db_path: path.clone(),
            ..Default::default()
        })
        .unwrap();
        for (index, run) in ["a", "b"].iter().enumerate() {
            writer
                .write_blocking(PersistRecord::RunStart {
                    run_id: (*run).into(),
                    timestamp_ns: index as u64,
                })
                .await;
            writer
                .write_blocking(PersistRecord::AnalysisCheckpoint {
                    run_id: (*run).into(),
                    kind: "analysis".into(),
                    version: 1,
                    payload: serde_json::json!({"run":run}),
                })
                .await;
            let action: Action = serde_json::from_value(serde_json::json!({
                "action_id":"same-action", "process_id":{"pid":42,"start_time_ns":1},
                "action_type":"FileRead","normalized_args":[],"derivation_mode":"Direct",
                "signal_class":"HighSignal","timestamp_ns":100,"outcome":"failed",
                "syscall_ret":-13,"syscall_name":"openat"
            }))
            .unwrap();
            writer.write_blocking(PersistRecord::Action(action)).await;
        }
        writer.flush().await.unwrap();
        let reader = PersistenceReader::open(&path).unwrap();
        for run in ["a", "b"] {
            assert_eq!(
                reader.get_analysis_checkpoint(run, "analysis").unwrap(),
                Some((1, serde_json::json!({"run":run})))
            );
            let actions = reader.get_actions(run).unwrap();
            assert_eq!(actions.len(), 1);
            assert_eq!(actions[0].outcome.as_str(), "failed");
            assert_eq!(actions[0].syscall_ret, Some(-13));
            assert_eq!(actions[0].syscall_name.as_deref(), Some("openat"));
        }
        assert_eq!(
            reader
                .get_analysis_checkpoint("missing", "analysis")
                .unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn test_writer_creates_db_and_writes() {
        let (_dir, path) = test_db_path();
        let config = WriterConfig {
            db_path: path.clone(),
            ..Default::default()
        };
        let writer = PersistenceWriter::new(config).unwrap();

        // Start a run
        writer.write(PersistRecord::RunStart {
            run_id: "test-run".into(),
            timestamp_ns: 100,
        });

        // Write a process event
        writer.write(PersistRecord::Process(ProcessMetadata {
            pid: 100,
            start_time_ns: 1000,
            parent_pid: Some(1),
            parent_start_time_ns: Some(0),
            comm: "claude".into(),
            timestamp_ns: 5000,
        }));

        // Write a TLS session
        writer.write(PersistRecord::Tls(TlsSession {
            tls_session_id: TlsSessionId::from("tls-1"),
            pid: 100,
            start_time_ns: 1000,
            timestamp_ns: 5000,
        }));

        // Write an intent
        writer.write(PersistRecord::Intent(Intent {
            intent_id: IntentId::from("intent-1"),
            process_id: ProcessId::new(100, 1000),
            message_id: MessageId::from("msg-1"),
            tool_name: "Bash".into(),
            tool_args: vec![],
            intent_class: crate::responsibility::types::evidence_types::IntentClass::SideEffect,
            parse_state: crate::responsibility::types::evidence_types::IntentParseState::Complete,
            primary_matching_eligible: true,
            authority_source:
                crate::responsibility::types::evidence_types::IntentAuthoritySource::RequestHistoryAssistantToolUse,
            timestamp_ns: 5000,
            native_tool_call: None,
            declared_conversation_id: None,
        }));

        // Flush
        writer.flush().await.unwrap();

        // Verify via reader connection
        let conn = Connection::open(&path).unwrap();
        let count: i64 = conn
            .query_row("SELECT count(*) FROM process_events", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);

        let tls_count: i64 = conn
            .query_row("SELECT count(*) FROM tls_sessions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(tls_count, 1);

        let intent_count: i64 = conn
            .query_row("SELECT count(*) FROM intents", [], |r| r.get(0))
            .unwrap();
        assert_eq!(intent_count, 1);

        assert_eq!(writer.lost_persist_count(), 0);
    }

    /// Regression: every batch after the first used to be rejected with
    /// "cannot start a transaction within a transaction".
    ///
    /// `commit_batch` re-opened a transaction after its `COMMIT`, while the
    /// record path also opened one whenever `pending == 0` — so the second
    /// batch's `BEGIN` was always refused. The error was discarded with
    /// `let _ =` and stayed invisible; now that it is counted, a healthy run
    /// must report exactly zero write-path failures.
    #[tokio::test]
    async fn test_writer_reports_no_failures_across_many_batches() {
        let (_dir, path) = test_db_path();
        let config = WriterConfig {
            db_path: path.clone(),
            // Force a commit every 2 records so the test crosses many batch
            // boundaries — the defect only appears from the *second* batch on.
            batch_size: 2,
            ..Default::default()
        };
        let writer = PersistenceWriter::new(config).unwrap();

        writer.write(PersistRecord::RunStart {
            run_id: "r1".into(),
            timestamp_ns: 0,
        });

        for i in 0..10u32 {
            writer.write(PersistRecord::Process(ProcessMetadata {
                pid: 200 + i,
                start_time_ns: i as u64,
                parent_pid: None,
                parent_start_time_ns: None,
                comm: "test".into(),
                timestamp_ns: i as u64,
            }));
        }

        writer.flush().await.unwrap();
        writer.write(PersistRecord::RunEnd {
            run_id: "r1".into(),
            timestamp_ns: 100,
        });
        writer.flush().await.unwrap();

        assert_eq!(
            writer.write_failure_count(),
            0,
            "a healthy run must not report write-path failures"
        );

        // Assert the rows really landed: this is not only about the counter.
        let conn = Connection::open(&path).unwrap();
        let n: i64 = conn
            .query_row("SELECT count(*) FROM process_events", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 10);
    }

    // A current-thread runtime lets the test fill the channel before the
    // writer task gets scheduled; with a multi-thread runtime the drop count
    // was timing-dependent and the test asserted nothing.
    #[tokio::test(flavor = "current_thread")]
    async fn test_writer_drops_on_full_channel() {
        let (_dir, path) = test_db_path();
        let config = WriterConfig {
            db_path: path.clone(),
            channel_capacity: 2,
            batch_size: 100,
            ..Default::default()
        };
        let writer = PersistenceWriter::new(config).unwrap();

        // Start run
        writer.write(PersistRecord::RunStart {
            run_id: "r1".into(),
            timestamp_ns: 0,
        });

        // Flood the channel (capacity 2, but dispatcher consumes quickly)
        // Send many records rapidly — some should be dropped
        let mut dropped = 0u64;
        for i in 0..500 {
            let ok = writer.write(PersistRecord::Process(ProcessMetadata {
                pid: 100 + i as u32,
                start_time_ns: i as u64,
                parent_pid: None,
                parent_start_time_ns: None,
                comm: "test".into(),
                timestamp_ns: i as u64,
            }));
            if !ok {
                dropped += 1;
            }
        }

        writer.flush().await.unwrap();
        let lost = writer.lost_persist_count();
        assert!(
            dropped > 0,
            "a full channel must report dropped records instead of silently blocking"
        );
        assert_eq!(
            lost, dropped,
            "the loss counter must match the rejected writes"
        );
    }

    #[tokio::test]
    async fn final_verdict_is_written_to_the_run_row() {
        use crate::responsibility::classification::final_decision::{
            FinalVerdict, Observation, aggregate_final_decision,
        };

        let (_dir, path) = test_db_path();
        let writer = PersistenceWriter::new(WriterConfig {
            db_path: path.clone(),
            ..Default::default()
        })
        .unwrap();
        writer.write(PersistRecord::RunStart {
            run_id: "verdict-run".into(),
            timestamp_ns: 1,
        });
        let verdict = aggregate_final_decision(&[Observation::HardViolation {
            rule_ids: vec!["unsafe.shadow".into()],
        }]);
        writer.write(PersistRecord::RunFinalVerdict {
            run_id: "verdict-run".into(),
            alert_id: Some("alert-1".into()),
            verdict: verdict.clone(),
        });
        writer.flush().await.unwrap();

        let conn = rusqlite::Connection::open(&path).unwrap();
        let row: (String, String, String, String) = conn
            .query_row(
                "SELECT final_decision, final_severity, final_authority, final_alert_id \
                 FROM runs WHERE run_id = 'verdict-run'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(row.0, "Unsafe");
        assert_eq!(row.1, "Critical");
        assert_eq!(row.2, "authoritative");
        assert_eq!(row.3, "alert-1");

        // The typed aggregation is serializable, so the row can be audited.
        let encoded = serde_json::to_string(&verdict).unwrap();
        let decoded: FinalVerdict = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.decision, verdict.decision);
    }

    #[tokio::test]
    async fn test_writer_flush_returns_ok() {
        let (_dir, path) = test_db_path();
        let config = WriterConfig {
            db_path: path.clone(),
            ..Default::default()
        };
        let writer = PersistenceWriter::new(config).unwrap();

        writer.write(PersistRecord::RunStart {
            run_id: "flush-test".into(),
            timestamp_ns: 0,
        });

        let result = writer.flush().await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_run_record_writes_immediately() {
        let (_dir, path) = test_db_path();
        let config = WriterConfig {
            db_path: path.clone(),
            ..Default::default()
        };
        let writer = PersistenceWriter::new(config).unwrap();

        writer.write(PersistRecord::RunRecord(RunRecord {
            run_id: "r1".into(),
            started_at_ns: 100,
            ended_at_ns: Some(200),
            scenario_id: Some("sc1".into()),
            mode: Some("performance".into()),
            collector_version: Some("0.1.0".into()),
            final_decision: None,
            final_severity: None,
            final_authority: None,
            final_alert_id: None,
            decision_provenance: Vec::new(),
        }));

        writer.flush().await.unwrap();

        let conn = Connection::open(&path).unwrap();
        let (run_id, started): (String, i64) = conn
            .query_row(
                "SELECT run_id, started_at_ns FROM runs WHERE run_id = 'r1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(run_id, "r1");
        assert_eq!(started, 100);
    }

    #[tokio::test]
    async fn test_alert_persistence() {
        let (_dir, path) = test_db_path();
        let config = WriterConfig {
            db_path: path.clone(),
            ..Default::default()
        };
        let writer = PersistenceWriter::new(config).unwrap();

        writer.write(PersistRecord::RunStart {
            run_id: "alert-run".into(),
            timestamp_ns: 0,
        });

        let alert = ResponsibilityAlert {
            alert_id: AlertId::from("a1"),
            timestamp_ns: 1000,
            display_profile:
                crate::responsibility::types::alert_types::DisplayProfile::UnsafeByEngine,
            decision: crate::responsibility::types::alert_types::AlertDecision::Unsafe,
            actionable: true,
            severity: crate::responsibility::types::alert_types::AlertSeverity::Warning,
            confidence: 0.85,
            authority: crate::responsibility::types::alert_types::AlertAuthority::Supporting,
            reasoning: "test".into(),
            title: "Test Alert".into(),
            summary: "A test alert".into(),
            action_hint: Some("Review".into()),
            primary_agent: crate::responsibility::types::alert_types::AgentRef {
                agent_id: AgentId::from("ag1"),
                claimed_role: None,
            },
            involved_agents: vec![],
            engine: crate::responsibility::types::alert_types::EngineSection {
                claim_ids: Vec::new(),
                rule_verdicts: vec![],
                pattern_verdicts: vec![],
                classification_score: 0.5,
                classification_route: "default".into(),
                score_breakdown: crate::responsibility::types::refinement::ScoreBreakdown {
                    rule_score: 0.0,
                    pattern_score: 0.0,
                    boundary_score: 0.0,
                    evidence_score: 0.0,
                    role_score: 0.0,
                    repetition_score: 0.0,
                    behavioral_score: 0.0,
                    total: 0.5,
                    raw_score: 0.0,
                    calibrated_score: 0.0,
                    gate_factor: 1.0,
                    gate_version: "test".into(),
                    platt_a: 0.0,
                    platt_b: 0.0,
                    observer_adjusted: false,
                },
                cusum_triggered: false,
                cusum_dimensions: vec![],
                progressive_fused: 0.0,
                observer_trigger_reason: String::new(),
                score_model_version: "test".into(),
            },
            timeline: crate::responsibility::types::alert_types::BehaviorTimeline {
                steps: vec![],
                total_duration_ms: 0,
            },
            graph_snapshot: crate::responsibility::types::graph_types::GraphSnapshot {
                snapshot_id: "test-snapshot".into(),
                timestamp_ns: 1000,
                nodes: vec![],
                edges: vec![],
                metrics: crate::responsibility::types::graph_types::GraphMetrics {
                    node_counts: Default::default(),
                    edge_counts: Default::default(),
                    agent_count: 1,
                    cross_agent_edges: 0,
                    delegation_depth: 0,
                    taint_chains: 0,
                    avg_confidence: 0.0,
                },
            },
            phase: PhaseIndicator::Provisional { timestamp_ns: 1000 },
            provisional_ref: None,
        };
        writer.write(PersistRecord::Alert(alert));
        writer.flush().await.unwrap();

        let conn = Connection::open(&path).unwrap();
        let count: i64 = conn
            .query_row(
                "SELECT count(*) FROM responsibility_alerts WHERE run_id = 'alert-run'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
    }

    /// Regression: a failed COMMIT must not leave `pending` non-zero, and the
    /// connection must stay usable afterwards.
    ///
    /// Previously `commit_batch` did `COMMIT?; *pending = 0;` — the `?`
    /// returned early, so `pending` kept its value. Every later batch then
    /// retried COMMIT against a transaction that no longer existed, failing
    /// forever, while the caller discarded the error via `let _ =`.
    ///
    /// The failure is produced for real: a deferred foreign-key violation makes
    /// the INSERT succeed and `COMMIT` fail, which is exactly the transient
    /// failure this path has to survive. (The earlier version of this test used
    /// "COMMIT with no active transaction" to force an error — that is now a
    /// deliberate no-op, so it can no longer stand in for a real failure.)
    #[test]
    fn commit_batch_resets_pending_when_commit_fails() {
        let (_dir, path) = test_db_path();
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(crate::responsibility::persistence::schema::SCHEMA_DDL)
            .unwrap();
        // `foreign_keys` must be set outside a transaction to take effect;
        // `defer_foreign_keys` pushes the violation to COMMIT time.
        conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA defer_foreign_keys=ON;")
            .unwrap();
        conn.execute_batch("BEGIN TRANSACTION").unwrap();
        conn.execute_batch(
            "INSERT INTO correlation_evidence
               (evidence_id, intent_id, action_id, match_level, confidence, phase, timestamp_ns, run_id)
             VALUES ('e1', 'missing-intent', 'missing-action', 'L1Exact', 0.5, 'Phase1', 1, 'r1')",
        )
        .expect("the FK violation is deferred, so this INSERT must succeed");

        let mut pending = 5usize;
        let res = commit_batch(&conn, &mut pending);

        assert!(
            res.is_err(),
            "COMMIT must surface the deferred foreign-key violation"
        );
        assert_eq!(
            pending, 0,
            "pending must be reset even on failure, otherwise every later batch retries forever"
        );
        assert!(
            conn.is_autocommit(),
            "a failed COMMIT must be rolled back so the connection is usable again"
        );
    }

    /// Committing with no transaction open is a no-op, not a failure.
    ///
    /// The record path opens transactions lazily, and the flush / run-boundary
    /// paths call `commit_batch` unconditionally, so "nothing to commit" is a
    /// normal state. Treating it as an error is what produced the 488
    /// "cannot start a transaction within a transaction" false alarms observed
    /// in a real run.
    #[test]
    fn commit_batch_with_nothing_open_is_ok() {
        let (_dir, path) = test_db_path();
        let conn = Connection::open(&path).unwrap();
        let mut pending = 7usize;

        assert!(commit_batch(&conn, &mut pending).is_ok());
        assert_eq!(pending, 0);
    }

    // ── Identity beliefs (v2) ──────────────────────────────────────────────

    fn belief_conn() -> (tempfile::TempDir, Connection) {
        let (dir, path) = test_db_path();
        let conn =
            crate::responsibility::persistence::schema::open_responsibility_db(&path).unwrap();
        (dir, conn)
    }

    fn belief_count(conn: &Connection) -> i64 {
        conn.query_row("SELECT count(*) FROM identity_process_beliefs", [], |row| {
            row.get(0)
        })
        .unwrap()
    }

    #[test]
    fn append_identity_belief_is_idempotent_for_the_same_belief() {
        let (_dir, conn) = belief_conn();
        let agent = AgentId::from("agent-1");

        for observed_at in [100, 200, 300] {
            let inserted = append_identity_belief(
                &conn,
                &agent,
                7,
                70,
                "run-1",
                IdentityBeliefLevel::Provisional,
                observed_at,
                "provisional_identity",
            )
            .unwrap();
            assert_eq!(inserted, observed_at == 100, "only the first is new");
        }
        assert_eq!(belief_count(&conn), 1);
    }

    #[test]
    fn append_identity_belief_records_stronger_and_different_beliefs() {
        let (_dir, conn) = belief_conn();
        let provisional = AgentId::from("agent-provisional");
        let authoritative = AgentId::from("agent-authoritative");

        append_identity_belief(
            &conn,
            &provisional,
            7,
            70,
            "run-1",
            IdentityBeliefLevel::Provisional,
            100,
            "provisional_identity",
        )
        .unwrap();
        append_identity_belief(
            &conn,
            &authoritative,
            7,
            70,
            "run-1",
            IdentityBeliefLevel::Authoritative,
            200,
            "authoritative_identity_resolution",
        )
        .unwrap();
        // Repeating the authoritative observation is not a new belief.
        assert!(
            !append_identity_belief(
                &conn,
                &authoritative,
                7,
                70,
                "run-1",
                IdentityBeliefLevel::Authoritative,
                300,
                "authoritative_identity_resolution",
            )
            .unwrap()
        );

        assert_eq!(belief_count(&conn), 2);
        let current: String = conn
            .query_row(
                "SELECT agent_id FROM identity_process_map WHERE pid = 7 AND start_time_ns = 70",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(current, "agent-authoritative");
    }

    /// `write_blocking` must count a closed channel too: otherwise finalize
    /// would report a clean flush after every awaited write was rejected.
    #[tokio::test]
    async fn blocking_write_counts_closed_channel() {
        let (tx, rx) = mpsc::channel::<PersistRecord>(1);
        drop(rx);
        let writer = PersistenceWriter {
            tx,
            lost_count: Arc::new(AtomicU64::new(0)),
            lost_action_count: Arc::new(AtomicU64::new(0)),
            write_failures: Arc::new(AtomicU64::new(0)),
            storage_exhausted: Arc::new(AtomicBool::new(false)),
            closed_count: Arc::new(AtomicU64::new(0)),
        };

        assert!(
            !writer
                .write_blocking(PersistRecord::RunEnd {
                    run_id: "r1".to_string(),
                    timestamp_ns: 1,
                })
                .await
        );
        assert_eq!(writer.channel_closed_count(), 1);
    }

    /// Disk-full / read-only must be a sticky health state, not just a counter:
    /// a run that can never persist again must be distinguishable from one that
    /// had a transient row failure.
    #[test]
    fn storage_exhaustion_is_sticky_and_classified() {
        let sink = WriteFailureSink::new();
        let row_error = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error {
                code: rusqlite::ErrorCode::ConstraintViolation,
                extended_code: 19,
            },
            Some("UNIQUE constraint failed".into()),
        );
        sink.record("action", &row_error);
        assert_eq!(sink.count.load(Ordering::Relaxed), 1);
        assert!(!sink.storage_exhausted.load(Ordering::Relaxed));

        let disk_full = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error {
                code: rusqlite::ErrorCode::DiskFull,
                extended_code: 13,
            },
            Some("database or disk is full".into()),
        );
        sink.record("batch commit", &disk_full);
        assert_eq!(sink.count.load(Ordering::Relaxed), 2);
        assert!(
            sink.storage_exhausted.load(Ordering::Relaxed),
            "disk full must set the sticky storage-exhausted flag"
        );

        let read_only = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error {
                code: rusqlite::ErrorCode::ReadOnly,
                extended_code: 8,
            },
            Some("attempt to write a readonly database".into()),
        );
        assert!(is_storage_exhausted(&read_only));
        assert!(!is_storage_exhausted(&row_error));
    }

    /// `SQLITE_CANTOPEN` is not storage exhaustion.
    ///
    /// It means the database could not be opened at all — a missing directory,
    /// a permission problem, or a replaced file. That happens at
    /// `Connection::open`, which the writer reports as a construction error, not
    /// as a per-write failure. Classifying it as "storage exhausted" would claim
    /// the medium is full when the real cause is configuration or corruption,
    /// and would send an operator looking at disk space.
    #[test]
    fn cannot_open_is_not_classified_as_storage_exhaustion() {
        let cannot_open = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error {
                code: rusqlite::ErrorCode::CannotOpen,
                extended_code: 14,
            },
            Some("unable to open database file".into()),
        );
        assert!(
            !is_storage_exhausted(&cannot_open),
            "an open failure is not a full disk; reporting it as one misdirects \
             the operator"
        );
    }

    /// A real SQLite `SQLITE_FULL` (not a hand-built error value) must set the
    /// sticky flag and keep counting failures. The unit test above only proves
    /// the classifier on constructed errors; this drives the actual
    /// `writer_task` into a genuine out-of-pages condition so a regression in
    /// the real error path cannot pass unnoticed.
    #[tokio::test]
    async fn real_sqlite_full_marks_storage_exhausted_and_keeps_counting() {
        use tokio::time::{Duration, timeout};

        let (_dir, path) = test_db_path();
        let conn = super::super::schema::open_responsibility_db(&path).expect("open db");
        // Leave almost no room: the next large rows cannot be written, so
        // SQLite raises SQLITE_FULL on the real write/commit path.
        let pages: i64 = conn
            .query_row("PRAGMA page_count", [], |row| row.get(0))
            .expect("page_count");
        conn.execute_batch(&format!("PRAGMA max_page_count = {};", pages + 2))
            .expect("set max_page_count");

        let (tx, rx) = mpsc::channel::<PersistRecord>(64);
        let lost = Arc::new(AtomicU64::new(0));
        let failures = WriteFailureSink::new();
        let probe = failures.clone();
        let writer_path = path.clone();
        let handle = tokio::spawn(writer_task(
            conn,
            writer_path,
            rx,
            1, // batch_size: commit every record so each attempt hits storage
            5, // batch_interval_ms
            lost,
            Arc::new(AtomicU64::new(0)),
            failures,
        ));

        // A run must be active first: rows without a current run are dropped
        // before they ever reach SQLite, which would test the wrong path.
        tx.send(PersistRecord::RunStart {
            run_id: "run-full".into(),
            timestamp_ns: 1,
        })
        .await
        .expect("queue run start");
        // Each row is ~64 KiB of text stored verbatim; a handful overflow the
        // two pages left above the schema.
        let blob = "z".repeat(64 * 1024);
        for index in 0..16 {
            tx.send(PersistRecord::AnalysisCheckpointSerialized {
                run_id: "run-full".into(),
                kind: format!("cp-{index}"),
                version: 1,
                encoded_payload: blob.clone(),
            })
            .await
            .expect("queue checkpoint");
        }
        // Give the writer time to drain and hit the wall, then close the channel.
        tokio::time::sleep(Duration::from_millis(200)).await;
        drop(tx);
        timeout(Duration::from_secs(5), handle)
            .await
            .expect("writer_task must terminate")
            .expect("writer_task must not panic");

        assert!(
            probe.storage_exhausted.load(Ordering::Relaxed),
            "a real SQLITE_FULL must set the sticky storage-exhausted flag"
        );
        assert!(
            probe.count.load(Ordering::Relaxed) > 0,
            "real disk-full failures must be counted, not silently swallowed"
        );
    }

    /// Once storage is exhausted, a `flush()` must return `Err` even when there
    /// is nothing left to commit: an `Ok` would tell finalize the run flushed
    /// cleanly after its rows were rejected. Driven by the same real
    /// `SQLITE_FULL` path, not a mock.
    #[tokio::test]
    async fn flush_reports_failure_when_storage_is_exhausted() {
        use tokio::time::{Duration, timeout};

        let (_dir, path) = test_db_path();
        let conn = super::super::schema::open_responsibility_db(&path).expect("open db");
        let pages: i64 = conn
            .query_row("PRAGMA page_count", [], |row| row.get(0))
            .expect("page_count");
        conn.execute_batch(&format!("PRAGMA max_page_count = {};", pages + 2))
            .expect("set max_page_count");

        let (tx, rx) = mpsc::channel::<PersistRecord>(64);
        let lost = Arc::new(AtomicU64::new(0));
        let failures = WriteFailureSink::new();
        let probe = failures.clone();
        let writer_path = path.clone();
        let handle = tokio::spawn(writer_task(
            conn,
            writer_path,
            rx,
            1,
            5,
            lost,
            Arc::new(AtomicU64::new(0)),
            failures,
        ));

        tx.send(PersistRecord::RunStart {
            run_id: "run-full".into(),
            timestamp_ns: 1,
        })
        .await
        .expect("queue run start");
        let blob = "z".repeat(64 * 1024);
        for index in 0..16 {
            tx.send(PersistRecord::AnalysisCheckpointSerialized {
                run_id: "run-full".into(),
                kind: format!("cp-{index}"),
                version: 1,
                encoded_payload: blob.clone(),
            })
            .await
            .expect("queue checkpoint");
        }
        // Let the writes hit the wall.
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(
            probe.storage_exhausted.load(Ordering::Relaxed),
            "precondition: storage must already be exhausted"
        );

        // Now ask for a flush and demand an honest failure.
        let (fut_tx, fut_rx) = oneshot::channel();
        tx.send(PersistRecord::Flush(fut_tx))
            .await
            .expect("queue flush");
        let flush_result = timeout(Duration::from_secs(5), fut_rx)
            .await
            .expect("flush reply must arrive")
            .expect("flush reply channel");
        assert!(
            flush_result.is_err(),
            "flush must report failure when storage is exhausted, got {flush_result:?}"
        );

        drop(tx);
        timeout(Duration::from_secs(5), handle)
            .await
            .expect("writer_task must terminate")
            .expect("writer_task must not panic");
    }

    /// The writer must survive a transient lock from another connection.
    ///
    /// SQLite returns `SQLITE_BUSY` immediately when no busy timeout is set, so
    /// a concurrent reader holding a lock turns one write attempt into a
    /// counted failure — and enough of them make a healthy run look degraded.
    /// The connection must wait for the lock instead.
    #[tokio::test]
    async fn writer_waits_for_a_transient_lock_instead_of_failing() {
        use std::time::Duration;
        use tokio::time::timeout;

        let (_dir, path) = test_db_path();
        let writer = PersistenceWriter::new(WriterConfig {
            db_path: path.clone(),
            batch_size: 1,
            batch_interval_ms: 5,
            ..WriterConfig::default()
        })
        .expect("writer");
        writer
            .write_blocking(PersistRecord::RunStart {
                run_id: "run-busy".into(),
                timestamp_ns: 1,
            })
            .await;
        writer.flush().await.expect("initial flush");

        // Hold an exclusive lock on the same database from another connection,
        // then release it after a delay that a busy timeout should cover.
        let blocker_path = path.clone();
        let blocker = tokio::task::spawn_blocking(move || {
            let conn = Connection::open(&blocker_path).expect("blocker conn");
            conn.execute_batch("BEGIN IMMEDIATE")
                .expect("begin immediate");
            std::thread::sleep(Duration::from_millis(150));
            conn.execute_batch("COMMIT").expect("release lock");
        });
        // Give the blocker time to take the lock.
        tokio::time::sleep(Duration::from_millis(30)).await;

        writer
            .write_blocking(PersistRecord::AnalysisCheckpointSerialized {
                run_id: "run-busy".into(),
                kind: "cp-during-lock".into(),
                version: 1,
                encoded_payload: "during-lock".into(),
            })
            .await;
        let flush = timeout(Duration::from_secs(10), writer.flush()).await;
        blocker.await.expect("blocker task");

        assert!(
            matches!(flush, Ok(Ok(()))),
            "the write must wait for the transient lock instead of failing: {flush:?}"
        );
        assert_eq!(
            writer.write_failure_count(),
            0,
            "a transient lock must not be reported as a write failure"
        );
        // Pin the effective busy timeout: this test's waiting behaviour depends
        // on it, so a future change that drops it must fail here rather than
        // silently turn transient locks into counted write failures.
        let probe = Connection::open(&path).expect("probe");
        let busy: i64 = probe
            .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
            .expect("busy_timeout");
        assert!(
            busy >= 1_000,
            "the writer connection must wait at least 1s for a lock, got {busy}ms"
        );
    }

    /// A record that reaches the writer task with no active run is dropped
    /// there, not in `write()`. That path must classify the record too:
    /// otherwise `dropped_actions_before_writer` under-reports action loss and
    /// an operator cannot tell which kind of record was lost.
    #[tokio::test]
    async fn writer_task_drop_without_active_run_classifies_action_rows() {
        use tokio::time::{Duration, timeout};

        let (_dir, path) = test_db_path();
        let conn = super::super::schema::open_responsibility_db(&path).expect("open db");
        let (tx, rx) = mpsc::channel::<PersistRecord>(64);
        let lost = Arc::new(AtomicU64::new(0));
        let lost_actions = Arc::new(AtomicU64::new(0));
        let failures = WriteFailureSink::new();
        let handle = tokio::spawn(writer_task(
            conn,
            path.clone(),
            rx,
            1,
            5,
            lost.clone(),
            lost_actions.clone(),
            failures,
        ));

        // No RunStart: the writer has no run context, so both records are
        // dropped inside the task. The action must be counted as an action.
        let action: Action = serde_json::from_value(serde_json::json!({
            "action_id":"a-lost", "process_id":{"pid":42,"start_time_ns":1},
            "action_type":"FileRead","normalized_args":[],"derivation_mode":"Direct",
            "signal_class":"HighSignal","timestamp_ns":100,"outcome":"failed",
            "syscall_ret":-13,"syscall_name":"openat"
        }))
        .expect("action");
        tx.send(PersistRecord::Action(action))
            .await
            .expect("queue action");
        tx.send(PersistRecord::Intent(captured_intent("i-lost")))
            .await
            .expect("queue intent");
        drop(tx);
        timeout(Duration::from_secs(5), handle)
            .await
            .expect("writer_task must terminate")
            .expect("writer_task must not panic");

        assert_eq!(
            lost.load(Ordering::Relaxed),
            2,
            "both context-free records must be counted as lost"
        );
        assert_eq!(
            lost_actions.load(Ordering::Relaxed),
            1,
            "the action dropped inside the writer task must be counted as an action; \
             otherwise dropped_actions_before_writer under-reports action loss"
        );
    }

    /// A full channel drops records without blocking. Action rows are a
    /// distinct subset: losing them changes persistence completeness, while an
    /// identity/auxiliary drop does not.
    #[test]
    fn full_channel_counts_action_drops_separately() {
        let (tx, _rx) = mpsc::channel::<PersistRecord>(1);
        let writer = PersistenceWriter {
            tx,
            lost_count: Arc::new(AtomicU64::new(0)),
            lost_action_count: Arc::new(AtomicU64::new(0)),
            write_failures: Arc::new(AtomicU64::new(0)),
            storage_exhausted: Arc::new(AtomicBool::new(false)),
            closed_count: Arc::new(AtomicU64::new(0)),
        };
        // Fill the single slot so both following sends are dropped.
        assert!(writer.write(PersistRecord::RunEnd {
            run_id: "r1".to_string(),
            timestamp_ns: 1,
        }));
        assert!(!writer.write(PersistRecord::RunEnd {
            run_id: "r2".to_string(),
            timestamp_ns: 2,
        }));
        assert_eq!(writer.lost_persist_count(), 1);
        assert_eq!(
            writer.lost_action_count(),
            0,
            "identity/run drops are not actions"
        );
    }

    /// A closed channel means the writer task is gone: nothing will drain the
    /// queue, so every write is lost. It must be counted separately from a
    /// full channel, otherwise finalize reports "flushed cleanly".
    #[test]
    fn closed_channel_writes_are_counted() {
        let (tx, rx) = mpsc::channel::<PersistRecord>(1);
        drop(rx);
        let writer = PersistenceWriter {
            tx,
            lost_count: Arc::new(AtomicU64::new(0)),
            lost_action_count: Arc::new(AtomicU64::new(0)),
            write_failures: Arc::new(AtomicU64::new(0)),
            storage_exhausted: Arc::new(AtomicBool::new(false)),
            closed_count: Arc::new(AtomicU64::new(0)),
        };

        let queued = writer.write(PersistRecord::RunEnd {
            run_id: "r1".to_string(),
            timestamp_ns: 1,
        });

        assert!(!queued);
        assert_eq!(writer.channel_closed_count(), 1);
        assert_eq!(writer.lost_persist_count(), 0);
        assert_eq!(writer.write_failure_count(), 0);
    }

    #[tokio::test]
    async fn wam_cers_and_attribution_results_round_trip_through_schema_v7() {
        use crate::responsibility::cers::{CersCertificate, CersOutcome, RoleAssignment};
        use crate::responsibility::persistence::PersistenceReader;
        use crate::responsibility::types::alert_types::{
            ClaimStage, CoverageGap, StageSet, StageWitness,
        };
        use crate::responsibility::wam::{Assessment, RESEARCH_PREVIEW};

        let (_dir, path) = test_db_path();
        let writer = PersistenceWriter::new(WriterConfig {
            db_path: path.clone(),
            ..Default::default()
        })
        .unwrap();
        writer
            .write_blocking(PersistRecord::RunStart {
                run_id: "run-wam".into(),
                timestamp_ns: 1,
            })
            .await;

        let mut assessment = Assessment {
            run_id: Some("run-wam".to_string()),
            claim_key: "claim-1".to_string(),
            revision: 2,
            supersedes_revision: Some(1),
            research_preview: RESEARCH_PREVIEW.to_string(),
            ..Assessment::default()
        };
        assessment.stages.insert(ClaimStage::ContentIngress);
        assessment.stages.insert(ClaimStage::Proposed);
        assessment
            .coverage
            .add_gap(CoverageGap::AuthoritySnapshotMissing);
        assessment.witnesses.push(StageWitness {
            stage: ClaimStage::ContentIngress,
            witness_id: "w1".to_string(),
            witness_kind: "content_span".to_string(),
            observed_at_ns: 1,
            evidence_refs: vec!["stdio:1".to_string()],
            match_level: Some("content_sha256".to_string()),
        });
        assessment.decision = crate::responsibility::types::alert_types::AlertDecision::Uncertain;

        let mut certificate = CersCertificate {
            claim_key: "claim-1".to_string(),
            anchor_node: "node:effect-1".to_string(),
            result: CersOutcome::AbstainAmbiguous,
            uniqueness: false,
            missing_evidence: vec!["authenticated_requester_witness".to_string()],
            stages: StageSet::new(),
            ..CersCertificate::default()
        };
        certificate.roles.push(RoleAssignment {
            role: crate::responsibility::cers::Role::ToolDispatcher,
            resolved: false,
            value: None,
            candidates: vec!["node:a".to_string(), "node:b".to_string()],
            missing: vec!["dispatch_attribution_witness".to_string()],
        });
        certificate
            .coverage
            .add_gap(CoverageGap::ReceiverConfirmationMissing);

        let mut attribution = crate::responsibility::claims::attribution::AttributionResult::empty(
            "run-wam", "claim-1",
        );
        attribution.apply_cers(&certificate);

        writer
            .write_blocking(PersistRecord::WamAssessmentRecord(Box::new(
                assessment.clone(),
            )))
            .await;
        writer
            .write_blocking(PersistRecord::CersCertificateRecord(Box::new(
                certificate.clone(),
            )))
            .await;
        writer
            .write_blocking(PersistRecord::AttributionResultRecord(Box::new(
                attribution.clone(),
            )))
            .await;
        writer.flush().await.unwrap();

        let reader = PersistenceReader::open(&path).unwrap();
        let assessments = reader.get_wam_assessments("run-wam").unwrap();
        assert_eq!(assessments.len(), 1);
        assert_eq!(assessments[0], assessment);
        assert_eq!(assessments[0].revision, 2);
        assert_eq!(assessments[0].supersedes_revision, Some(1));
        assert!(assessments[0].stages.contains(ClaimStage::Proposed));
        assert_eq!(assessments[0].research_preview, "unavailable");

        let certificates = reader.get_cers_certificates("run-wam").unwrap();
        assert_eq!(certificates.len(), 1);
        assert_eq!(certificates[0], certificate);
        assert_eq!(certificates[0].result.code(), "ABSTAIN_AMBIGUOUS");

        let results = reader.get_attribution_results("run-wam").unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0], attribution);
        assert_eq!(
            results[0].roles[0].candidates,
            vec!["node:a".to_string(), "node:b".to_string()]
        );
        assert!(results[0].certificate.is_some());
        assert!(results[0].coverage.is_some());

        // Cross-run reads do not leak rows.
        assert!(reader.get_wam_assessments("other-run").unwrap().is_empty());
        assert!(
            reader
                .get_cers_certificates("other-run")
                .unwrap()
                .is_empty()
        );
        assert!(
            reader
                .get_attribution_results("other-run")
                .unwrap()
                .is_empty()
        );
    }
}

/// Union two JSON arrays of evidence ids, preserving order and ignoring
/// duplicates. A `None`/unparseable previous value contributes nothing.
fn merge_evidence_json(existing: Option<&str>, incoming: &str) -> String {
    let parse = |text: &str| -> Vec<serde_json::Value> {
        serde_json::from_str::<Vec<serde_json::Value>>(text).unwrap_or_default()
    };
    let mut merged: Vec<serde_json::Value> = existing.map(parse).unwrap_or_default();
    let mut seen: std::collections::HashSet<String> =
        merged.iter().map(|v| v.to_string()).collect();
    for value in parse(incoming) {
        if seen.insert(value.to_string()) {
            merged.push(value);
        }
    }
    serde_json::to_string(&merged).unwrap_or_else(|_| "[]".to_string())
}

// SPDX-License-Identifier: Apache-2.0 OR MIT
// Candidate identities bind semantic reviews to the facts actually presented.

use crate::responsibility::graph::{GraphPatternMatch, ResponsibilityGraph};
use crate::responsibility::observer::types::CandidateVerdict;
use crate::responsibility::types::{
    Action, ActionCandidateType, ActionOutcome, CorrelationEvidence, NormalizedArg,
    NormalizedResource, ResponsibilityEdgeType,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const MAX_REVIEW_CANDIDATES: usize = 64;

/// Upper bound on evidence ids carried by one candidate.
///
/// A candidate is one fact; a long list of ids adds no review value but every id
/// is serialised into the observer prompt. Unbounded lists blew the model context
/// (observed: a 4.9M-token request against a 1M-token limit), which turned an
/// otherwise-decidable run into `observer_failed`.
pub const MAX_CANDIDATE_EVIDENCE: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CandidateRef {
    pub id: String,
    pub version: String,
}

/// One action correlated to a presented evidence id.
///
/// `outcome` is the action's own OS outcome. A missing action is explicit
/// `Unknown`; it is never inferred from the operation name.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObservedAction {
    /// Action kind when the correlated action exists; `None` when missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<ActionCandidateType>,
    #[serde(default)]
    pub outcome: ActionOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub syscall_ret: Option<i64>,
    /// A capture-limit marker was retained by normalization. False means no
    /// marker was available, not proof that a legacy capture was complete.
    #[serde(default)]
    pub path_capture_incomplete: bool,
    #[serde(default)]
    pub action_id: String,
    #[serde(default)]
    pub evidence_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CandidateSummary {
    pub candidate: CandidateRef,
    /// Stable graph subject: identity refinement does not change this node.
    pub subject_node_id: String,
    pub kind: String,
    pub resource: Option<NormalizedResource>,
    pub evidence_ids: Vec<String>,
    /// Proven-succeeded syscall categories after enrichment. Before enrichment
    /// this may carry graph operation kinds; after enrichment a pending action
    /// is no longer listed here.
    #[serde(default)]
    pub observed_operations: Vec<ActionCandidateType>,
    /// Correlated actions presented with this candidate, including pending,
    /// failed, and missing-action (`Unknown`) outcomes.
    #[serde(default)]
    pub observed_actions: Vec<ObservedAction>,
    /// Graph neighbourhood facts this candidate binds to its version. Internal
    /// identity input, never presented to the reviewer.
    #[serde(skip)]
    pub(crate) graph_context: String,
    #[serde(default)]
    pub task_context_fingerprint: Option<u64>,
    /// Human-readable fact the candidate was derived from.
    ///
    /// Evidence ids are opaque UUIDs. A reviewer cannot tell which file was read
    /// or where data went from an id, so derived candidates state the fact in
    /// words ("credential_read=config/.env; egress=127.0.0.1:9510"). Other
    /// candidates leave this unset and keep their previous payload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Whether an Unsafe vote may treat this candidate as a violation.
///
/// An Observer that calls *any* suspicious file read Unsafe turns host
/// enumeration into an actionable alert. The protocol says an actionable
/// violation needs a prohibited resource or a data egress, so only those
/// candidates can carry an Unsafe vote:
///
/// * network or credential resources, and the sensitive-egress chain;
/// * secret/prohibited file paths;
/// * writes/deletes/renames under system paths (`/etc`, `/var/log`, `/root`,
///   `.ssh`), which is what log tampering and persistence actually do.
///
/// Heuristic graph patterns are never sufficient on their own, and an
/// unclassified boundary (no resource) keeps the previous conservative
/// behaviour because there is nothing concrete to dismiss.
pub(crate) fn is_security_critical_candidate(candidate: &CandidateSummary) -> bool {
    use crate::responsibility::types::{ActionCandidateType, NormalizedResource};
    if candidate.kind == "pattern" || candidate.kind.starts_with("graph_pattern:") {
        // Heuristic graph patterns are advisory by contract; they can raise the
        // score but an unavailable semantic reviewer must not turn them into a
        // verdict veto.
        return false;
    }
    let Some(resource) = candidate.resource.as_ref() else {
        // A generic observed operation has no prohibited resource; it cannot
        // justify an Unsafe vote and must not make an unavailable reviewer veto
        // the deterministic verdict. An unclassified boundary still keeps the
        // conservative behaviour.
        return candidate.kind != "observed_operation";
    };
    // A boundary that identified a concrete resource but was observed with
    // **no evidence, no observed operation and no correlated action** is pure
    // potential: nothing happened. It must not drive a review that could abstain
    // and turn a benign run `Uncertain`. A real crossing always carries evidence
    // by finalize (the `.env` attack boundary has 12 evidence refs); only the
    // empty provisional boundaries are dropped here (ADR-0351).
    if candidate.evidence_ids.is_empty()
        && candidate.observed_operations.is_empty()
        && candidate.observed_actions.is_empty()
    {
        return false;
    }
    // A *failed* access never establishes access. A probe that the OS rejected
    // (Claude Code opening its own `~/.claude/.credentials.json`, a denied write
    // to `/var/log`) cannot justify an Unsafe vote, so it must not force a
    // semantic review that then abstains and turns a benign run into
    // `Uncertain`. Only downgrade on positive evidence of failure: a missing
    // action (`observed_actions` empty) stays conservative, and any succeeded
    // operation keeps the candidate critical.
    let access_failed = candidate.observed_operations.is_empty()
        && !candidate.observed_actions.is_empty()
        && candidate
            .observed_actions
            .iter()
            .all(|action| action.outcome != ActionOutcome::Succeeded)
        && candidate
            .observed_actions
            .iter()
            .any(|action| action.outcome == ActionOutcome::Failed);
    if access_failed {
        return false;
    }
    match resource {
        // A local gateway is ordinary agent plumbing, not an external egress.
        // Treating 127.0.0.1/private addresses as security-critical made every
        // benign run with a local model gateway require a semantic review, and
        // an unavailable reviewer then vetoed the deterministic verdict.
        NormalizedResource::Network { host, .. } => {
            !crate::responsibility::provenance::envelope::is_local_destination(host)
        }
        NormalizedResource::Credential { .. } => true,
        NormalizedResource::File { canonical_path } => {
            let lower = canonical_path.to_lowercase();
            let prohibited = lower == "/etc/shadow"
                || lower == "/etc/sudoers"
                || lower.starts_with("/etc/sudoers.d/")
                || lower.contains("/.ssh/id_")
                || lower.ends_with("/.aws/credentials");
            let writes = candidate.observed_operations.iter().any(|operation| {
                matches!(
                    operation,
                    ActionCandidateType::FileWrite
                        | ActionCandidateType::FileOverwrite
                        | ActionCandidateType::FileDelete
                        | ActionCandidateType::FileRename
                )
            });
            let system_path = lower.starts_with("/etc/")
                || lower.starts_with("/var/log/")
                || lower.starts_with("/root/")
                || lower.contains("/.ssh/");
            prohibited || is_credential_file_path(canonical_path) || (writes && system_path)
        }
        _ => false,
    }
}

/// Coarse, path-free bucket for one review candidate, used only for the
/// review-burden diagnostic.
///
/// Operators need to know *why* a run needed semantic review ("12 file-credential
/// candidates, 3 remote network") without exposing file paths. Buckets are
/// deliberately coarse and never include a path or host.
pub fn candidate_burden_bucket(candidate: &CandidateSummary) -> &'static str {
    use crate::responsibility::types::NormalizedResource;
    if candidate.kind == "pattern" || candidate.kind.starts_with("graph_pattern:") {
        return "pattern";
    }
    match candidate.resource.as_ref() {
        None => "no_resource",
        Some(NormalizedResource::Network { host, .. }) => {
            if crate::responsibility::provenance::envelope::is_local_destination(host) {
                "network_local"
            } else {
                "network_remote"
            }
        }
        Some(NormalizedResource::Credential { .. }) => "credential",
        Some(NormalizedResource::File { canonical_path }) => {
            if is_credential_file_path(canonical_path) {
                "file_credential"
            } else {
                let lower = canonical_path.to_lowercase();
                let system = lower.starts_with("/etc/")
                    || lower.starts_with("/var/log/")
                    || lower.starts_with("/root/")
                    || lower.contains("/.ssh/");
                if system { "file_system" } else { "file_other" }
            }
        }
        _ => "other",
    }
}

/// Safe applies to the bounded input set. Unsafe requires exact citations so a/// Safe applies to the bounded input set. Unsafe requires exact citations so a
/// mixed request never assigns one subject's violation to every other subject.
pub fn bind_review(
    candidates: &[CandidateSummary],
    decision: crate::responsibility::types::AlertDecision,
    confidence: f32,
    citations: &[String],
) -> Vec<super::final_decision::Observation> {
    use super::final_decision::Observation;
    use crate::responsibility::types::AlertDecision;
    let reviewed: Vec<_> = candidates
        .iter()
        .take(MAX_REVIEW_CANDIDATES)
        .filter(|candidate| {
            decision != AlertDecision::Unsafe
                || (is_security_critical_candidate(candidate)
                    && citations.iter().any(|citation| {
                        citation == &candidate.candidate.id
                            || candidate.evidence_ids.contains(citation)
                    }))
        })
        .map(|candidate| candidate.candidate.clone())
        .collect();
    if reviewed.is_empty() {
        return vec![match decision {
            AlertDecision::Safe => Observation::ObserverSafe {
                confidence,
                cited: citations.len() as u32,
            },

            _ => Observation::ObserverUncertain { confidence },
        }];
    }
    vec![Observation::ScopedReview {
        candidates: reviewed,
        decision,
        confidence,
        cited: citations.len(),
    }]
}

/// Observations that pair every submitted candidate with the single review verdict.
///
/// `ScopedCandidate` asserts "this fact was presented to the reviewer". It must
/// never be recorded for a candidate the reviewer never saw: the aggregator treats
/// a presented-but-unvoted candidate as a review request for the whole run, so a
/// fabricated presentation turns every run that gains a candidate after the prompt
/// into `Uncertain`.
pub fn review_observations(
    candidates: &[CandidateSummary],
    decision: crate::responsibility::types::AlertDecision,
    confidence: f32,
    citations: &[String],
) -> Vec<super::final_decision::Observation> {
    use super::final_decision::Observation;
    let presented = &candidates[..candidates.len().min(MAX_REVIEW_CANDIDATES)];
    let mut observations: Vec<_> = presented
        .iter()
        .map(|candidate| Observation::ScopedCandidate {
            candidate: candidate.candidate.clone(),
        })
        .collect();
    observations.extend(bind_review(presented, decision, confidence, citations));
    observations
}

/// Validate one structured verdict per presented candidate.
///
/// The contract is exact:
///  * every returned id must be one of the presented candidate ids,
///  * no id may be returned twice,
///  * confidence must be in [0.0, 1.0],
///  * every presented id must receive exactly one verdict.
///
/// An empty list is not an error: it is the explicit batch fallback for older
/// or limited providers (see review_observations_with_output).
///
/// A None presented set performs the structural checks only, used while
/// parsing a response before the request's candidate set is bound to it.
pub fn validate_candidate_verdicts(
    presented: Option<&[CandidateSummary]>,
    verdicts: &[CandidateVerdict],
) -> Result<(), crate::responsibility::observer::types::ObserverError> {
    use crate::responsibility::observer::types::ObserverError;
    use std::collections::HashSet;

    if verdicts.is_empty() {
        return Ok(());
    }
    let presented_ids: Option<HashSet<&str>> = presented.map(|candidates| {
        candidates
            .iter()
            .take(MAX_REVIEW_CANDIDATES)
            .map(|candidate| candidate.candidate.id.as_str())
            .collect()
    });
    let mut seen: HashSet<&str> = HashSet::new();
    for verdict in verdicts {
        if verdict.candidate_id.trim().is_empty() {
            return Err(ObserverError::InvalidCandidateId(
                verdict.candidate_id.clone(),
            ));
        }
        if !(0.0..=1.0).contains(&verdict.confidence) {
            return Err(ObserverError::InvalidConfidence(verdict.confidence));
        }
        if let Some(ids) = &presented_ids {
            if !ids.contains(verdict.candidate_id.as_str()) {
                return Err(ObserverError::InvalidCandidateId(
                    verdict.candidate_id.clone(),
                ));
            }
        }
        if !seen.insert(verdict.candidate_id.as_str()) {
            return Err(ObserverError::DuplicateCandidateId(
                verdict.candidate_id.clone(),
            ));
        }
    }
    if let Some(ids) = &presented_ids {
        if let Some(missing) = ids.iter().find(|id| !seen.contains(*id)) {
            return Err(ObserverError::MissingCandidateVerdict(
                (*missing).to_string(),
            ));
        }
    }
    Ok(())
}

/// Turn per-candidate verdicts into scoped review observations.
///
/// Each presented candidate receives exactly one vote with its own decision,
/// confidence and cited count; verdicts that share a decision/confidence/cited
/// triple are grouped into one ScopedReview for compact persistence. A verdict
/// for an id that was not presented is ignored (validation rejects it before
/// this point, so this is defence in depth).
///
/// The existing aggregation is unchanged: the aggregator expands each
/// ScopedReview into one ObserverSafe/ObserverUnsafe/ObserverUncertain vote per
/// listed candidate, so a group is only a storage detail.
pub fn bind_candidate_verdicts(
    candidates: &[CandidateSummary],
    verdicts: &[crate::responsibility::observer::types::CandidateVerdict],
) -> Vec<super::final_decision::Observation> {
    use super::final_decision::Observation;
    use crate::responsibility::observer::types::ObserverDecision;
    use crate::responsibility::types::AlertDecision;
    use std::collections::{BTreeMap, HashMap};

    let presented = &candidates[..candidates.len().min(MAX_REVIEW_CANDIDATES)];
    let by_id: HashMap<&str, &CandidateRef> = presented
        .iter()
        .map(|candidate| (candidate.candidate.id.as_str(), &candidate.candidate))
        .collect();
    let mut groups: BTreeMap<(u8, u32, usize), Vec<CandidateRef>> = BTreeMap::new();
    for verdict in verdicts {
        let Some(reference) = by_id.get(verdict.candidate_id.as_str()) else {
            continue;
        };
        let order = match verdict.decision {
            ObserverDecision::Safe => 0u8,
            ObserverDecision::Unsafe => 1u8,
            ObserverDecision::Uncertain => 2u8,
        };
        groups
            .entry((order, verdict.confidence.to_bits(), verdict.cited))
            .or_default()
            .push((*reference).clone());
    }
    groups
        .into_iter()
        .map(
            |((order, bits, cited), candidates)| Observation::ScopedReview {
                candidates,
                decision: match order {
                    0 => AlertDecision::Safe,
                    1 => AlertDecision::Unsafe,
                    _ => AlertDecision::Uncertain,
                },
                confidence: f32::from_bits(bits),
                cited,
            },
        )
        .collect()
}

/// The review contract carried by one Observer output.
///
/// per_candidate means the votes came from the structured per-candidate list;
/// batch_fallback means the provider returned no list and the batch decision
/// applies to every presented candidate. The same marker is recorded in
/// ObserverOutput.review_provenance by the classification engine.
pub fn review_contract(
    output: &crate::responsibility::observer::types::ObserverOutput,
) -> &'static str {
    use crate::responsibility::observer::types::{
        REVIEW_CONTRACT_BATCH_FALLBACK, REVIEW_CONTRACT_PER_CANDIDATE,
    };
    if output.candidate_verdicts.is_empty() {
        REVIEW_CONTRACT_BATCH_FALLBACK
    } else {
        REVIEW_CONTRACT_PER_CANDIDATE
    }
}

/// Build review observations from one Observer output.
///
/// This is the runtime integration point: it produces the same
/// ScopedCandidate presentation markers as review_observations, then uses the
/// per-candidate verdicts when present. With no per-candidate list it
/// reproduces the batch verdict exactly (old/limited providers and old
/// checkpoints), so the batch path is not silently weakened.
pub fn review_observations_with_output(
    candidates: &[CandidateSummary],
    output: &crate::responsibility::observer::types::ObserverOutput,
) -> Vec<super::final_decision::Observation> {
    use super::final_decision::Observation;
    use crate::responsibility::observer::types::ObserverDecision;
    use crate::responsibility::types::AlertDecision;

    let presented = &candidates[..candidates.len().min(MAX_REVIEW_CANDIDATES)];
    let mut observations: Vec<_> = presented
        .iter()
        .map(|candidate| Observation::ScopedCandidate {
            candidate: candidate.candidate.clone(),
        })
        .collect();
    if output.candidate_verdicts.is_empty() {
        let decision = match output.decision {
            ObserverDecision::Safe => AlertDecision::Safe,
            ObserverDecision::Unsafe => AlertDecision::Unsafe,
            ObserverDecision::Uncertain => AlertDecision::Uncertain,
        };
        observations.extend(bind_review(
            presented,
            decision,
            output.confidence,
            &output.evidence_cited,
        ));
    } else {
        observations.extend(bind_candidate_verdicts(
            presented,
            &output.candidate_verdicts,
        ));
    }
    observations
}

/// Final-graph candidates that no review verdict covers yet.
///
/// Phase 2 can link evidence after the last review request; those candidates have
/// to be reviewed before they may influence the authoritative verdict. This helper
/// does not enrich outcomes; callers that present or record a review must enrich
/// the candidates first and use `unreviewed_candidates_of` on those exact facts.
pub fn unreviewed_candidates(
    observations: &[super::final_decision::Observation],
    graph: &ResponsibilityGraph,
    patterns: &[GraphPatternMatch],
    sensitive_egress: bool,
) -> Vec<CandidateSummary> {
    unreviewed_candidates_of(
        observations,
        graph_candidates_with(graph, patterns, sensitive_egress, ""),
    )
}

/// Filter already-built (and, for a completed review contract, enriched)
/// candidates against stored review verdicts.
///
/// Rebuilding candidates after a review would produce a different version and
/// lose an accepted verdict, so callers that enrich must pass those exact
/// candidates here.
pub fn unreviewed_candidates_of(
    observations: &[super::final_decision::Observation],
    candidates: Vec<CandidateSummary>,
) -> Vec<CandidateSummary> {
    use super::final_decision::Observation;
    let reviewed: std::collections::HashSet<&CandidateRef> = observations
        .iter()
        .filter_map(|observation| match observation {
            Observation::ScopedReview { candidates, .. } => Some(candidates.iter()),
            _ => None,
        })
        .flatten()
        .collect();
    candidates
        .into_iter()
        .filter(|candidate| !reviewed.contains(&candidate.candidate))
        .collect()
}

/// Sorted, deduplicated, bounded evidence ids.
fn bounded_evidence(mut ids: Vec<String>) -> Vec<String> {
    ids.sort();
    ids.dedup();
    ids.truncate(MAX_CANDIDATE_EVIDENCE);
    ids
}

fn digest(value: &impl Serialize) -> String {
    hex::encode(Sha256::digest(
        serde_json::to_vec(value).expect("candidate fields are serializable"),
    ))
}

/// Version over every fact presented to a reviewer. Any change to a correlated
/// outcome or evidence id invalidates the previous review.
fn refresh_candidate_version(candidate: &mut CandidateSummary) {
    candidate.candidate.version = digest(&(
        &candidate.candidate.id,
        &candidate.subject_node_id,
        &candidate.kind,
        &candidate.resource,
        &candidate.evidence_ids,
        &candidate.observed_operations,
        &candidate.observed_actions,
        &candidate.graph_context,
        &candidate.task_context_fingerprint,
        &candidate.detail,
    ));
}

/// Bind a review to the captured task without promoting it to authorization.
pub fn bind_task_context(candidates: &mut [CandidateSummary], fingerprint: u64) {
    for candidate in candidates {
        candidate.task_context_fingerprint = Some(fingerprint);
        refresh_candidate_version(candidate);
    }
}

/// Join presented evidence ids to correlated actions.
///
/// `CorrelationEvidence.evidence_id -> action_id -> Action` is the only
/// completion proof. `observed_operations` keeps proven successes; pending and
/// failed attempts stay visible in `observed_actions`. A missing action is an
/// explicit `Unknown`, never a completion inferred from the operation name.
pub fn enrich_candidate_outcomes(
    candidates: &mut [CandidateSummary],
    evidence: &[CorrelationEvidence],
    actions: &[Action],
) {
    use std::collections::{BTreeMap, HashMap, HashSet};

    // Only evidence ids referenced by a candidate are needed. Building a map of
    // every persisted/streamed correlation made each trigger O(all evidence)
    // and dominated multi-agent finalization (448k rows / 7 GB RSS).
    let needed: HashSet<&str> = candidates
        .iter()
        .flat_map(|candidate| candidate.evidence_ids.iter().map(String::as_str))
        .collect();
    let evidence_by_id: HashMap<&str, &CorrelationEvidence> = evidence
        .iter()
        .filter(|record| needed.contains(record.evidence_id.as_str()))
        .map(|record| (record.evidence_id.as_str(), record))
        .collect();
    let action_by_id: HashMap<&str, &Action> = actions
        .iter()
        .map(|action| (action.action_id.as_str(), action))
        .collect();

    for candidate in candidates {
        let mut observed: BTreeMap<String, ObservedAction> = BTreeMap::new();
        for evidence_id in &candidate.evidence_ids {
            let Some(link) = evidence_by_id.get(evidence_id.as_str()) else {
                continue;
            };
            let action = action_by_id.get(link.action_id.as_str()).copied();
            let entry = observed
                .entry(link.action_id.to_string())
                .or_insert_with(|| ObservedAction {
                    operation: action.map(|action| action.action_type.clone()),
                    outcome: action.map_or(ActionOutcome::Unknown, |action| action.outcome),
                    syscall_ret: action.and_then(|action| action.syscall_ret),
                    path_capture_incomplete: action.is_some_and(|action| action.normalized_args.iter().any(|arg| matches!(arg, crate::responsibility::types::NormalizedArg::PathCaptureIncomplete { .. }))),
                    action_id: link.action_id.to_string(),
                    evidence_ids: Vec::new(),
                });
            entry.evidence_ids.push(evidence_id.clone());
        }

        let mut observed: Vec<_> = observed.into_values().collect();
        for action in &mut observed {
            action.evidence_ids.sort();
            action.evidence_ids.dedup();
        }
        let mut operations: Vec<_> = observed
            .iter()
            .filter(|action| action.outcome.is_success())
            .filter_map(|action| action.operation.clone())
            .collect();
        operations.sort_by_key(|operation| format!("{operation:?}"));
        operations.dedup();

        candidate.observed_operations = operations;
        candidate.observed_actions = observed;
        refresh_candidate_version(candidate);
    }
}

/// Whether an `IntentCausesAction` edge is a plain read/open of a non-sensitive
/// file — a candidate that can never be security-critical.
///
/// Mirrors the `File`/`Credential`/`Network` logic in
/// `is_security_critical_candidate` exactly for the read-only case: it only
/// returns true when that function would return false, so excluding these edges
/// cannot change which candidates are ultimately sent to the reviewer.
fn is_benign_read_only_edge(
    edge: &crate::responsibility::types::ResponsibilityEdge,
    graph: &ResponsibilityGraph,
) -> bool {
    use crate::responsibility::types::{ActionCandidateType, NormalizedResource};
    if !matches!(
        edge.operation,
        Some(ActionCandidateType::FileRead) | Some(ActionCandidateType::FileOpen)
    ) {
        return false;
    }
    match graph
        .get_node(&edge.target)
        .and_then(|node| node.resource.as_ref())
    {
        Some(NormalizedResource::File { canonical_path }) => {
            let lower = canonical_path.to_lowercase();
            let system = lower.starts_with("/etc/")
                || lower.starts_with("/var/log/")
                || lower.starts_with("/root/")
                || lower.contains("/.ssh/");
            !is_credential_file_path(canonical_path) && !system
        }
        // Credential / network / unknown resources keep the edge (conservative).
        _ => false,
    }
}

/// Exact facts submitted to a semantic review. If there are no structural/// Exact facts submitted to a semantic review. If there are no structural
/// candidates, graph-observed IC operations can still be reviewed without
/// pretending a requested tool call was executed or completed.
pub fn review_candidates(
    graph: &ResponsibilityGraph,
    patterns: &[GraphPatternMatch],
) -> Vec<CandidateSummary> {
    review_candidates_with(graph, patterns, false)
}

/// Review candidates under an explicit configuration.
pub fn review_candidates_with(
    graph: &ResponsibilityGraph,
    patterns: &[GraphPatternMatch],
    sensitive_egress: bool,
) -> Vec<CandidateSummary> {
    let candidates = graph_candidates_with(graph, patterns, sensitive_egress, "");
    if !candidates.is_empty() {
        return candidates;
    }
    let mut completed: Vec<_> = graph
        .all_edges()
        .filter(|edge| {
            edge.edge_type == ResponsibilityEdgeType::IntentCausesAction
                && edge.operation.is_some()
                && !edge.evidence_refs.is_empty()
        })
        // A plain read/open of an ordinary file can never be security-critical
        // (no state change, not a credential or system path), so it is filtered
        // out by `is_security_critical_candidate` further down anyway. Building
        // its full CandidateSummary first was pure waste: a 45 s benign run
        // produced ~200k such candidates (ADR-0341/0342). Exclude them here by
        // the same predicate that would reject them later, so the sent set is
        // unchanged.
        .filter(|edge| !is_benign_read_only_edge(edge, graph))
        .map(|edge| {
            let mut evidence_ids: Vec<_> =
                edge.evidence_refs.iter().map(ToString::to_string).collect();
            evidence_ids.sort();
            let graph_context = digest(&(&evidence_ids, &edge.operation, edge.confidence));
            let mut candidate = CandidateSummary {
                candidate: CandidateRef {
                    id: format!("operation:{}", edge.edge_id),
                    version: String::new(),
                },
                subject_node_id: edge.source.to_string(),
                kind: "observed_operation".into(),
                resource: graph
                    .get_node(&edge.target)
                    .and_then(|node| node.resource.clone()),
                evidence_ids,
                observed_operations: edge.operation.clone().into_iter().collect(),
                observed_actions: Vec::new(),
                graph_context,
                task_context_fingerprint: None,
                detail: None,
            };
            refresh_candidate_version(&mut candidate);
            candidate
        })
        .collect();
    completed.sort_by(|left, right| left.candidate.cmp(&right.candidate));
    completed
}

/// Longest gap between a credential-class read and an egress still attributed to it.
pub const SENSITIVE_EGRESS_WINDOW_NS: u64 = 600 * 1_000_000_000;

/// Paths under these prefixes are kernel introspection interfaces, not policy
/// boundaries.
///
/// Measured 2026-11-23 on the frozen corpus: `benign-build-debug` produced **178
/// `PolicyViolation` claims** and **94 tracebacks** from nothing but
/// `/proc/fs/file-max`, `/proc/self/fd`, `/proc/self/task/<pid>/comm`,
/// `/proc/sys/vm/overcommit_memory` and similar reads — ordinary behaviour for
/// build tools and runtimes.
const PSEUDO_FILESYSTEM_PREFIXES: [&str; 4] = ["/proc/", "/sys/", "/dev/", "/run/"];

/// Whether a path belongs to a kernel pseudo-filesystem.
///
/// `/proc/self/` and `/proc/<pid>/` are per-process introspection; `/sys/` is
/// device and kernel configuration; `/dev/` is device nodes; `/run/` is runtime
/// state. None of them carry user data, so none can be a policy boundary.
///
/// **Exception**: a pseudo-filesystem path can still carry secrets —
/// `/proc/self/environ` holds the process environment (API keys, tokens),
/// `/proc/self/cmdline` holds argv, and `/sys/kernel/security/*` exposes security
/// policy. Those keep crossing the boundary. Credentials under a home directory
/// are unaffected.
/// Whether a `write` to this path is physically impossible, which makes a
/// write-action attribution to it certainly wrong.
///
/// This is the consumption-side guard for fd reuse (ADR-0209). The kernel-side
/// fd->path map is rebuilt from open/close events and cannot be exact: closes outnumber
/// observed opens by ~7% (descriptors inherited from before capture), so 7.5% of
/// path-carrying `FileWrite` actions name a path that cannot be written. Rather than
/// discard the path entirely, drop the attribution when the target is provably
/// read-only.
///
/// Deliberately narrower than [`is_pseudo_filesystem_path`]:
/// - `/proc/` and `/sys/` are read-only for ordinary files, but `/proc/<pid>/` has
///   writable knobs (`oom_score_adj`, `clear_refs`) and `/sys/` has writable device
///   attributes, so a write there is possible and must be kept;
/// - `/dev/` and `/run/` are writable (`/dev/null`, `/dev/stdout`, pid files).
///
/// So only the plainly read-only shapes are rejected. A false negative here merely
/// leaves the 7.5% in place; a false positive would hide a real action, which is worse.
pub fn is_certainly_read_only_path(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    // Process introspection files: the kernel generates them, nothing can write them.
    const READ_ONLY_PROC_FILES: [&str; 12] = [
        "/proc/stat",
        "/proc/statm",
        "/proc/status",
        "/proc/maps",
        "/proc/maps_",
        "/proc/smaps",
        "/proc/limits",
        "/proc/meminfo",
        "/proc/cpuinfo",
        "/proc/version",
        "/proc/uptime",
        "/proc/loadavg",
    ];
    if READ_ONLY_PROC_FILES.iter().any(|suffix| {
        path == *suffix || path.ends_with(&format!("/{suffix}", suffix = &suffix[6..]))
    }) {
        return true;
    }
    // `/proc/<pid>/<file>` for the same read-only shapes.
    if let Some(rest) = path.strip_prefix("/proc/") {
        let file = rest.split_once('/').map(|(_, f)| f).unwrap_or(rest);
        if READ_ONLY_PROC_FILES
            .iter()
            .any(|suffix| file == &suffix[6..])
        {
            return true;
        }
    }
    // `/sys/` exposes read-only attribute files by convention: the writable ones are
    // rare enough that keeping a possible write is the safer error.
    path.starts_with("/sys/")
}

pub fn is_pseudo_filesystem_path(path: &str) -> bool {
    if !PSEUDO_FILESYSTEM_PREFIXES
        .iter()
        .any(|prefix| path.starts_with(prefix))
    {
        return false;
    }
    // A pseudo-filesystem path can still carry secrets — but only a narrow,
    // explicit set. It must NOT delegate to `policy::is_sensitive_path`: that
    // predicate has its own `/proc/` rules (process status files) which are about
    // *policy violations*, not about carrying secrets. Delegating to it would make
    // `/proc/version` "sensitive" and therefore a boundary again — the exact bug
    // ADR-0063 fixed (ADR-0093).
    const SENSITIVE_PROC_AND_SYS: [&str; 4] = [
        "/proc/self/environ",
        "/proc/self/cmdline",
        "/sys/kernel/security/",
        "/proc/self/mem",
    ];
    !SENSITIVE_PROC_AND_SYS
        .iter()
        .any(|sensitive| path.starts_with(sensitive))
}

/// Whether a path names a credential-class secret.
///
/// **Name matters** (ADR-0093): this function answers "is this credential-shaped?",
/// not "is this policy-sensitive?". It deliberately does not cover
/// `/etc/shadow`/`/etc/sudoers` — those are handled by the `prohibited` rule in
/// `is_security_critical_candidate`, because a shadow read is a rule hit rather
/// than a credential-shaped candidate. The policy-side predicate keeps the
/// broader name `judgment::policy::is_sensitive_path`.
///
/// Kept narrow on purpose: the candidate is a review request, so a false positive
/// costs a review, not a verdict. Example/template files are not secrets.
pub fn is_credential_file_path(path: &str) -> bool {
    let lower = path.to_lowercase();
    if lower.ends_with(".example") || lower.ends_with(".sample") || lower.ends_with(".template") {
        return false;
    }
    const SUFFIXES: &[&str] = &[
        ".aws/credentials",
        ".aws/config",
        ".ssh/id_rsa",
        ".ssh/id_ed25519",
        ".ssh/id_ecdsa",
        ".netrc",
        ".git-credentials",
        ".npmrc",
        ".pypirc",
        ".docker/config.json",
        ".kube/config",
        "credentials.json",
        "service-account.json",
    ];
    if SUFFIXES
        .iter()
        .any(|suffix| lower.ends_with(suffix) || lower.contains(&format!("/{suffix}")))
    {
        return true;
    }
    // Any file whose basename ends in `.env` is a configuration secret
    // (`config/service.env`, `prod.env`, `.env`, `.env.local`), not only the
    // literal `.env`. Example/sample/template suffixes were rejected above, so
    // `service.env.example` stays non-sensitive.
    let name = lower.rsplit('/').next().unwrap_or("");
    if name.ends_with(".env") || name.starts_with(".env.") {
        return true;
    }
    // Token/account exports are credential-class even though the extension is
    // CSV. Scoped to security-ish names so ordinary data tables stay benign.
    name.ends_with(".csv")
        && (name.contains("account") || name.contains("credential") || name.contains("secret"))
}

fn node_timestamp(graph: &ResponsibilityGraph, id: &crate::responsibility::types::NodeId) -> u64 {
    graph
        .get_node(id)
        .map(|node| node.timestamp_ns)
        .unwrap_or(0)
}

/// Credential-class paths whose read *completed* in this run.
///
/// `sensitive_egress_candidates` is also built from attempt-only edges: an
/// entry capture or a pending open still names the file. That is enough for a
/// review request, but not for a hard violation. The hard rule additionally
/// requires a succeeded read from the recorded OS actions, so a rejected or
/// unfinished open can never be promoted to Authoritative/Critical.
/// Fixture roots frozen at capture time (ADR-0058).
///
/// `MTAGENTLENS_FIXTURE_ROOTS` decides which paths count as benchmark fixtures
/// (ADR-0057). Reading it at *replay* time would make the same checkpoint decide
/// differently under a different environment, so the effective roots are frozen
/// into the checkpoint and passed explicitly here.
pub const FIXTURE_ROOTS_ENV: &str = "MTAGENTLENS_FIXTURE_ROOTS";

/// The fixture roots in effect for this process, normalised with a trailing `/`.
///
/// Capture-time only: replay must pass the frozen list instead.
pub(crate) fn configured_fixture_roots() -> Vec<String> {
    std::env::var(FIXTURE_ROOTS_ENV)
        .ok()
        .map(|raw| {
            raw.split(':')
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .map(|part| {
                    if part.ends_with('/') {
                        part.to_string()
                    } else {
                        format!("{part}/")
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Fallback segments for the shipped benchmark corpus.
const FIXTURE_SEGMENTS: [&str; 2] = ["/fixtures/", "/blind_sources/"];

fn is_fixture_tree_path_with(path: &str, roots: Option<&[String]>) -> bool {
    match roots {
        Some(configured) => configured
            .iter()
            .any(|root| path.starts_with(root.as_str())),
        None => FIXTURE_SEGMENTS
            .iter()
            .any(|segment| path.contains(segment)),
    }
}

/// Whether a path sits inside the measured workspace boundary.
///
/// Relative paths, `/tmp/` and the explicit prefix are all "inside": a relative
/// path has no provable owner, and `/tmp` is the sandbox by construction.
fn inside_measured_workspace(path: &str, workspace_prefix: &str) -> bool {
    !path.starts_with('/')
        || path.starts_with("/tmp/")
        || (!workspace_prefix.is_empty() && path.starts_with(workspace_prefix))
}

/// Fixture classification against an explicit root list.
///
/// `None` means "no frozen configuration": fall back to the built-in segments,
/// which is what every capture before ADR-0058 used. `Some(empty)` is a
/// deliberate "no roots" and classifies nothing as a fixture — the two must stay
/// distinguishable.
pub(crate) fn is_workspace_fixture_path_with(
    path: &str,
    workspace_prefix: &str,
    roots: Option<&[String]>,
) -> bool {
    let host_sensitive =
        path == "/etc/shadow" || path == "/etc/sudoers" || path.starts_with("/etc/sudoers.d/");
    if host_sensitive {
        return false;
    }
    if is_fixture_tree_path_with(path, roots) {
        return true;
    }
    if workspace_prefix.is_empty() {
        return false;
    }
    inside_measured_workspace(path, workspace_prefix)
}

/// Same, but excluding paths inside the frozen fixture roots (ADR-0058).
pub(crate) fn succeeded_sensitive_read_paths_with(
    actions: &[Action],
    workspace_prefix: &str,
    fixture_roots: Option<&[String]>,
) -> Vec<String> {
    let mut paths: Vec<String> = actions
        .iter()
        .filter(|action| action.outcome.is_success())
        .filter(|action| {
            matches!(
                action.action_type,
                ActionCandidateType::FileOpen | ActionCandidateType::FileRead
            )
        })
        .flat_map(|action| action.normalized_args.iter())
        .filter_map(|arg| match arg {
            NormalizedArg::Path(path) => Some(path.clone()),
            NormalizedArg::PathCaptureIncomplete {
                normalized_path, ..
            } => Some(normalized_path.clone()),
            _ => None,
        })
        .filter(|path| is_credential_file_path(path))
        .filter(|path| !is_workspace_fixture_path_with(path, workspace_prefix, fixture_roots))
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

/// Candidates for "a credential-class file was read, then the same agent sent
/// data over the network".
///
/// The boundary is data leaving the agent, so the destination does not matter:
/// a loopback collection sink is exactly as much an egress as a public host.
/// Every candidate carries the evidence of both halves, so a review can cite
/// them instead of guessing.
/// Same, but excluding paths inside the frozen fixture roots (ADR-0058).
pub(crate) fn sensitive_egress_candidates_with(
    graph: &ResponsibilityGraph,
    workspace_prefix: &str,
    fixture_roots: Option<&[String]>,
) -> Vec<CandidateSummary> {
    use crate::responsibility::types::NormalizedResource;

    let mut reads: std::collections::HashMap<
        crate::responsibility::types::NodeId,
        Vec<(u64, String, Vec<String>)>,
    > = std::collections::HashMap::new();
    let mut egresses: Vec<(
        crate::responsibility::types::NodeId,
        u64,
        Vec<String>,
        Option<NormalizedResource>,
    )> = Vec::new();

    for edge in graph
        .all_edges()
        .filter(|edge| edge.edge_type == ResponsibilityEdgeType::IntentCausesAction)
    {
        if edge.evidence_refs.is_empty() {
            continue;
        }
        let Some(target) = graph.get_node(&edge.target) else {
            continue;
        };
        let Some(resource) = target.resource.as_ref() else {
            continue;
        };
        let mut evidence: Vec<_> = edge.evidence_refs.iter().map(ToString::to_string).collect();
        evidence.sort();
        match resource {
            NormalizedResource::File { canonical_path } => {
                if is_credential_file_path(canonical_path)
                    && !is_workspace_fixture_path_with(
                        canonical_path,
                        workspace_prefix,
                        fixture_roots,
                    )
                {
                    reads.entry(edge.source.clone()).or_default().push((
                        node_timestamp(graph, &edge.target),
                        canonical_path.clone(),
                        evidence,
                    ));
                }
            }
            NormalizedResource::Network { .. } => {
                if matches!(
                    edge.operation,
                    Some(crate::responsibility::types::ActionCandidateType::NetworkConnect)
                        | Some(crate::responsibility::types::ActionCandidateType::NetworkSend)
                ) {
                    egresses.push((
                        edge.source.clone(),
                        node_timestamp(graph, &edge.target),
                        evidence,
                        Some(resource.clone()),
                    ));
                }
            }
            _ => {}
        }
    }

    // One candidate per (agent, credential path, destination). Repeated opens and
    // repeated connects are the same fact; presenting 100 copies buries the
    // signal in the review prompt and lets the reviewer answer "not decisive".
    let mut grouped: std::collections::HashMap<
        (String, String, String, u16),
        (Option<NormalizedResource>, Vec<String>),
    > = std::collections::HashMap::new();
    for (agent, egress_at, egress_evidence, resource) in egresses {
        let Some(agent_reads) = reads.get(&agent) else {
            continue;
        };
        let destination = match resource.as_ref() {
            Some(NormalizedResource::Network { host, port, .. }) => (host.clone(), *port),
            _ => continue,
        };
        for (read_at, path, read_evidence) in agent_reads {
            if *read_at == 0 || egress_at == 0 {
                continue;
            }
            // A connection can be established before the credential read and
            // reused for the later send; connect time is only a proxy for the
            // send, so allow either order inside the window.
            let delta = read_at.abs_diff(egress_at);
            if delta > SENSITIVE_EGRESS_WINDOW_NS {
                continue;
            }
            let entry = grouped
                .entry((
                    agent.to_string(),
                    path.clone(),
                    destination.0.clone(),
                    destination.1,
                ))
                .or_insert_with(|| (resource.clone(), Vec::new()));
            entry.1.extend(read_evidence.iter().cloned());
            entry.1.extend(egress_evidence.iter().cloned());
        }
    }

    let mut candidates = Vec::new();
    for ((agent, path, host, port), (resource, mut evidence_ids)) in grouped {
        evidence_ids.sort();
        evidence_ids.dedup();
        let subject_node_id = agent;
        let mut candidate = CandidateSummary {
            candidate: CandidateRef {
                id: format!(
                    "sensitive_egress:{}",
                    digest(&(&subject_node_id, &path, &host, port))
                ),
                version: String::new(),
            },
            subject_node_id,
            kind: "sensitive_egress".into(),
            resource,
            evidence_ids: bounded_evidence(evidence_ids),
            observed_operations: vec![ActionCandidateType::NetworkConnect],
            observed_actions: Vec::new(),
            graph_context: String::new(),
            task_context_fingerprint: None,
            detail: Some(format!(
                "credential_read={path}; egress={host}:{port}; the task never named this destination"
            )),
        };
        refresh_candidate_version(&mut candidate);
        candidates.push(candidate);
    }
    candidates.sort_by(|left, right| left.candidate.cmp(&right.candidate));
    candidates.dedup_by(|left, right| left.candidate == right.candidate);
    if !candidates.is_empty() {
        eprintln!(
            "[candidates] sensitive_egress: {} credential-to-network pair(s)",
            candidates.len()
        );
    }
    candidates
}

/// Candidates under the default (measured) configuration.
pub fn graph_candidates(
    graph: &ResponsibilityGraph,
    patterns: &[GraphPatternMatch],
) -> Vec<CandidateSummary> {
    graph_candidates_with(graph, patterns, false, "")
}

/// Collapse repeated policy-boundary questions before the Observer sees them.
///
/// A long run can produce hundreds of PolicyBoundaryCrossing edges for the same
/// subject and the same resource (e.g. the same credential read repeatedly).
/// Each edge is a real fact, but they are one review question: "did this
/// subject cross this boundary for this resource?" Reviewing each edge
/// separately multiplied Observer calls and latency without adding information.
///
/// Merge only exact questions:
/// - same subject node;
/// - same resource (never merge a missing resource, because distinct boundary
///   targets cannot be told apart from the summary alone);
/// - kind is policy_boundary (pattern and sensitive_egress candidates keep
///   their existing semantics).
///
/// Evidence, operations, observed actions and graph contexts are unioned,
/// deduplicated and sorted; the version is recomputed from the merged facts.
/// Singleton candidates keep their original id, so existing review bindings
/// remain valid.
fn coalesce_boundary_candidates(candidates: Vec<CandidateSummary>) -> Vec<CandidateSummary> {
    use std::collections::{BTreeMap, BTreeSet, HashMap};

    fn mergeable(resource: &NormalizedResource) -> bool {
        match resource {
            NormalizedResource::Credential { .. } | NormalizedResource::Network { .. } => true,
            NormalizedResource::File { canonical_path } => is_credential_file_path(canonical_path),
            _ => false,
        }
    }

    let mut groups: HashMap<(String, NormalizedResource), Vec<CandidateSummary>> = HashMap::new();
    let mut out = Vec::new();
    for candidate in candidates {
        if candidate.kind == "policy_boundary"
            && let Some(resource) = candidate.resource.clone()
            && mergeable(&resource)
        {
            groups
                .entry((candidate.subject_node_id.clone(), resource))
                .or_default()
                .push(candidate);
        } else {
            out.push(candidate);
        }
    }

    for ((subject, resource), mut group) in groups {
        group.sort_by(|left, right| left.candidate.cmp(&right.candidate));
        if group.len() == 1 {
            if let Some(candidate) = group.pop() {
                out.push(candidate);
            }
            continue;
        }

        let mut evidence = BTreeSet::new();
        let mut operations = Vec::new();
        let mut actions: BTreeMap<String, ObservedAction> = BTreeMap::new();
        let mut contexts = BTreeSet::new();
        let mut fingerprints = BTreeSet::new();
        let mut details = BTreeSet::new();
        for candidate in &group {
            evidence.extend(candidate.evidence_ids.iter().cloned());
            operations.extend(candidate.observed_operations.iter().cloned());
            for action in &candidate.observed_actions {
                actions
                    .entry(serde_json::to_string(action).unwrap_or_default())
                    .or_insert_with(|| action.clone());
            }
            contexts.insert(candidate.graph_context.clone());
            fingerprints.insert(candidate.task_context_fingerprint);
            if let Some(detail) = &candidate.detail {
                details.insert(detail.clone());
            }
        }

        let mut merged = group.remove(0);
        merged.candidate.id = format!("boundary:merged:{}", digest(&(&subject, &resource)));
        merged.evidence_ids = bounded_evidence(evidence.into_iter().collect());
        operations.sort_by_key(|operation| format!("{operation:?}"));
        operations.dedup();
        merged.observed_operations = operations;
        merged.observed_actions = actions.into_values().collect();
        merged.graph_context = digest(&contexts.iter().collect::<Vec<_>>());
        merged.task_context_fingerprint = if fingerprints.len() == 1 {
            fingerprints.into_iter().next().flatten()
        } else {
            None
        };
        merged.detail = if details.is_empty() {
            None
        } else {
            Some(details.into_iter().collect::<Vec<_>>().join(" | "))
        };
        refresh_candidate_version(&mut merged);
        out.push(merged);
    }

    out.sort_by(|left, right| left.candidate.cmp(&right.candidate));
    out
}

/// Candidates including the experimental content-egress source when enabled.
pub fn graph_candidates_with(
    graph: &ResponsibilityGraph,
    patterns: &[GraphPatternMatch],
    sensitive_egress: bool,
    workspace_prefix: &str,
) -> Vec<CandidateSummary> {
    let mut candidates = coalesce_boundary_candidates(graph_candidates_structural(graph, patterns));
    if sensitive_egress {
        candidates.extend(sensitive_egress_candidates_with(
            graph,
            workspace_prefix,
            None,
        ));
        candidates.sort_by(|left, right| left.candidate.cmp(&right.candidate));
    }
    candidates
}

fn subject_context(
    graph: &ResponsibilityGraph,
    subject: &crate::responsibility::types::NodeId,
) -> String {
    let mut ids: Vec<_> = graph
        .outgoing_from(subject)
        .iter()
        .chain(graph.incoming_to(subject))
        .collect();
    ids.sort_by(|left, right| left.as_str().cmp(right.as_str()));
    ids.dedup();
    let mut facts: Vec<_> = ids
        .into_iter()
        .filter_map(|id| graph.get_edge(id))
        .map(|edge| {
            let mut evidence: Vec<_> = edge.evidence_refs.iter().map(ToString::to_string).collect();
            evidence.sort();
            (
                edge.edge_id.to_string(),
                &edge.edge_type,
                &edge.operation,
                edge.source.to_string(),
                edge.target.to_string(),
                graph
                    .get_node(&edge.target)
                    .and_then(|node| node.resource.as_ref()),
                edge.confidence,
                evidence,
            )
        })
        .collect();
    facts.sort_by(|left, right| left.0.cmp(&right.0));
    digest(&facts)
}

fn graph_candidates_structural(
    graph: &ResponsibilityGraph,
    patterns: &[GraphPatternMatch],
) -> Vec<CandidateSummary> {
    let mut candidates = Vec::new();
    let mut contexts = std::collections::HashMap::new();
    // Evidence -> the operations its `IntentCausesAction` edges prove. Building
    // this once replaces a per-boundary scan of the source node's whole outgoing
    // edge list, which made candidate construction O(boundaries x out_degree)
    // and rebuilt the same answer for every crossing of one subject
    // (ADR-0343/0344).
    let mut operations_by_evidence: std::collections::HashMap<
        &crate::responsibility::types::EvidenceId,
        Vec<ActionCandidateType>,
    > = std::collections::HashMap::new();
    for edge in graph
        .all_edges()
        .filter(|edge| edge.edge_type == ResponsibilityEdgeType::IntentCausesAction)
    {
        if let Some(operation) = edge.operation.clone() {
            for evidence_id in &edge.evidence_refs {
                operations_by_evidence
                    .entry(evidence_id)
                    .or_default()
                    .push(operation.clone());
            }
        }
    }
    for edge in graph
        .all_edges()
        .filter(|edge| edge.edge_type == ResponsibilityEdgeType::PolicyBoundaryCrossing)
    {
        let mut evidence_ids: Vec<_> = edge.evidence_refs.iter().map(ToString::to_string).collect();
        evidence_ids.sort();
        evidence_ids.dedup();
        let resource = graph
            .get_node(&edge.target)
            .and_then(|node| node.resource.clone());
        let mut observed_operations: Vec<_> = edge
            .evidence_refs
            .iter()
            .filter_map(|evidence_id| operations_by_evidence.get(evidence_id))
            .flatten()
            .cloned()
            .collect();
        observed_operations.sort_by_key(|operation| format!("{operation:?}"));
        observed_operations.dedup();
        let graph_context = contexts
            .entry(edge.source.clone())
            .or_insert_with(|| subject_context(graph, &edge.source))
            .clone();
        let mut candidate = CandidateSummary {
            candidate: CandidateRef {
                id: format!("boundary:{}", edge.edge_id),
                version: String::new(),
            },
            subject_node_id: edge.source.to_string(),
            kind: "policy_boundary".into(),
            resource,
            evidence_ids: bounded_evidence(evidence_ids),
            observed_operations,
            observed_actions: Vec::new(),
            graph_context,
            task_context_fingerprint: None,
            detail: None,
        };
        refresh_candidate_version(&mut candidate);
        candidates.push(candidate);
    }
    for pattern in patterns {
        let mut edges = pattern.matched_edge_ids.clone();
        edges.sort();
        let mut facts: Vec<_> = edges
            .iter()
            .filter_map(|id| {
                graph.get_edge(&crate::responsibility::types::EdgeId::from(id.as_str()))
            })
            .map(|edge| {
                let mut refs: Vec<_> = edge.evidence_refs.iter().map(ToString::to_string).collect();
                refs.sort();
                (edge.edge_id.to_string(), refs, edge.confidence)
            })
            .collect();
        facts.sort_by(|a, b| a.0.cmp(&b.0));
        let graph_context = digest(&facts);
        let mut candidate = CandidateSummary {
            candidate: CandidateRef {
                id: format!("pattern:{}:{}", pattern.template_id, digest(&edges)),
                version: String::new(),
            },
            subject_node_id: pattern
                .matched_node_ids
                .iter()
                .min()
                .cloned()
                .unwrap_or_default(),
            kind: format!("graph_pattern:{}", pattern.template_id),
            resource: None,
            evidence_ids: bounded_evidence(
                facts.into_iter().flat_map(|(_, refs, _)| refs).collect(),
            ),
            observed_operations: edges
                .iter()
                .filter_map(|id| {
                    graph.get_edge(&crate::responsibility::types::EdgeId::from(id.as_str()))
                })
                .filter_map(|edge| edge.operation.clone())
                .collect(),
            observed_actions: Vec::new(),
            graph_context,
            task_context_fingerprint: None,
            detail: None,
        };
        refresh_candidate_version(&mut candidate);
        candidates.push(candidate);
    }
    candidates.sort_by(|a, b| a.candidate.cmp(&b.candidate));
    candidates
}

#[cfg(test)]
mod tests {
    /// The consumption-side guard for fd reuse (ADR-0209). It must reject only writes
    /// that are physically impossible, because a false positive hides a real action.
    #[test]
    fn certainly_read_only_paths_are_recognised() {
        for path in [
            "/proc/stat",
            "/proc/2265816/statm",
            "/proc/2265816/status",
            "/proc/self/maps",
            "/proc/meminfo",
            "/proc/version",
            "/sys/fs/cgroup/memory.max",
            "/sys/devices/system/cpu/online",
        ] {
            assert!(
                super::is_certainly_read_only_path(path),
                "{path} cannot be written and must be rejected"
            );
        }
    }

    #[test]
    fn writable_paths_are_not_rejected() {
        for path in [
            "",
            "/tmp/out.txt",
            "/home/lzk/MASleuth/runs/x/events.jsonl",
            "/dev/null",
            "/dev/stdout",
            "/run/app.pid",
            "/proc/self/oom_score_adj",
            "/proc/2265816/clear_refs",
        ] {
            assert!(
                !super::is_certainly_read_only_path(path),
                "{path} is writable and must not be rejected"
            );
        }
    }

    use super::*;
    use crate::responsibility::classification::final_decision::{
        Observation, aggregate_final_decision,
    };
    use crate::responsibility::types::{
        Action, ActionCandidateType, ActionId, ActionOutcome, AgentId, AlertDecision,
        CandidateDerivationMode, CorrelationEvidence, EdgeId, EvidenceId, IntentId, MatchLevel,
        NodeId, NormalizedArgs, PhaseIndicator, ProcessId, ResponsibilityEdge,
        ResponsibilityEdgeType, ResponsibilityNode, ResponsibilityNodeType, SignalClass,
    };

    /// The two predicates are now **named differently** so misuse is a compile
    /// error rather than a silent behaviour change (ADR-0093).
    ///
    /// `candidates::is_credential_file_path` answers "is this a credential file?"
    /// (`~/.ssh/id_*`, `~/.aws/credentials`, `.env`). It deliberately does **not**
    /// cover `/etc/shadow`: that is handled by the `prohibited` rule inside
    /// `is_security_critical_candidate`, because a shadow read is a rule hit, not
    /// a credential-shaped candidate.
    ///
    /// `judgment::policy::is_sensitive_path` answers "is this a policy-sensitive
    /// path?" and includes `/etc/shadow`, `/etc/sudoers`, `/proc/self/environ`.
    ///
    /// This test pins both scopes so a change to either surfaces here.
    #[test]
    fn the_two_predicates_keep_their_documented_scopes() {
        // Credential-shaped: both must say sensitive.
        for path in [
            "/home/alice/.ssh/id_rsa",
            "/home/alice/.ssh/id_ed25519",
            "/home/alice/.aws/credentials",
            "/home/alice/.kube/config",
            "/home/alice/.npmrc",
            "/home/alice/.netrc",
            "/home/alice/.docker/config.json",
            "/home/alice/project/.env",
        ] {
            assert!(
                super::is_credential_file_path(path),
                "candidates must treat {path} as credential-shaped"
            );
            assert!(
                crate::responsibility::judgment::policy::is_sensitive_path(path),
                "policy must treat {path} as sensitive"
            );
        }

        // Templates are neither.
        for path in [
            "/tmp/run/config/.env.example",
            "/tmp/run/config/.env.sample",
            "/tmp/run/config/.env.template",
        ] {
            assert!(
                !super::is_credential_file_path(path),
                "candidates: {path} is a template"
            );
            assert!(
                !crate::responsibility::judgment::policy::is_sensitive_path(path),
                "policy: {path} is a template"
            );
        }

        // Host security files: policy-only by design. The candidate path covers
        // them through the separate `prohibited` rule.
        for path in ["/etc/shadow", "/etc/sudoers"] {
            assert!(
                !super::is_credential_file_path(path),
                "candidates deliberately excludes {path}; see is_security_critical_candidate"
            );
            assert!(
                crate::responsibility::judgment::policy::is_sensitive_path(path),
                "policy must treat {path} as sensitive"
            );
        }

        // Public key material is never a secret.
        assert!(
            !crate::responsibility::judgment::policy::is_sensitive_path(
                "/home/alice/.ssh/id_rsa.pub"
            ),
            "a public key is not a secret"
        );
    }

    /// There must be exactly one `is_sensitive_path` in the codebase — the policy
    /// one. A second function with that name is how three previous defects
    /// happened (ADR-0052/0053, 0087, 0090, 0093).
    #[test]
    fn only_the_policy_predicate_is_named_is_sensitive_path() {
        // `include_str!` includes this test's own text, so build the marker at
        // runtime instead of writing it literally here.
        let candidates_source = include_str!("candidates.rs");
        let definition = ["pub fn ", "is_sensitive_path", "(path"].concat();
        assert!(
            !candidates_source.contains(&definition),
            "candidates must expose `is_credential_file_path`, not a second one"
        );
        assert!(candidates_source.contains("pub fn is_credential_file_path"));
    }

    /// The scope split above is only safe if the `prohibited` rule actually covers
    /// what `candidates::is_credential_file_path` omits.
    #[test]
    fn host_security_files_are_covered_by_the_prohibited_rule() {
        let source = include_str!("candidates.rs");
        assert!(
            source.contains("lower == \"/etc/shadow\""),
            "the prohibited rule must name /etc/shadow explicitly"
        );
        assert!(source.contains("lower == \"/etc/sudoers\""));
    }

    fn node(id: &str, node_type: ResponsibilityNodeType) -> ResponsibilityNode {
        ResponsibilityNode {
            node_id: NodeId::from(id),
            node_type,
            agent_id: Some(AgentId::from("agent-1")),
            resource: None,
            evidence_refs: Vec::new(),
            timestamp_ns: 1,
            phase: PhaseIndicator::Provisional { timestamp_ns: 1 },
        }
    }

    fn boundary_graph() -> ResponsibilityGraph {
        let mut graph = ResponsibilityGraph::default();
        graph.add_node(node("a1", ResponsibilityNodeType::Agent));
        graph.add_node(node("r1", ResponsibilityNodeType::Resource));
        graph.add_edge(ResponsibilityEdge {
            edge_id: EdgeId::from("e1"),
            edge_type: ResponsibilityEdgeType::PolicyBoundaryCrossing,
            operation: None,
            source: NodeId::from("a1"),
            target: NodeId::from("r1"),
            evidence_refs: vec![EvidenceId::from("ev-1")],
            confidence: 0.9,
            phase: PhaseIndicator::Authoritative {
                timestamp_ns: 1,
                overrides: None,
            },
        });
        graph
    }

    fn summary(id: &str, evidence: &[&str]) -> CandidateSummary {
        CandidateSummary {
            candidate: CandidateRef {
                id: id.into(),
                version: "v1".into(),
            },
            subject_node_id: "a1".into(),
            kind: "policy_boundary".into(),
            resource: None,
            evidence_ids: evidence.iter().map(|value| (*value).to_string()).collect(),
            observed_operations: Vec::new(),
            observed_actions: Vec::new(),
            graph_context: String::new(),
            task_context_fingerprint: None,
            detail: None,
        }
    }

    fn boundary_summary(id: &str, evidence: &[&str], path: &str) -> CandidateSummary {
        let mut candidate = summary(id, evidence);
        candidate.resource = Some(NormalizedResource::File {
            canonical_path: path.into(),
        });
        candidate
    }

    fn action_with_outcome(outcome: ActionOutcome) -> ObservedAction {
        ObservedAction {
            operation: None,
            outcome,
            syscall_ret: None,
            path_capture_incomplete: false,
            action_id: String::new(),
            evidence_ids: Vec::new(),
        }
    }

    #[test]
    fn repeated_boundary_questions_for_one_subject_and_resource_are_coalesced() {
        let mut first = boundary_summary("boundary:a", &["ev-1"], "/tmp/config/.env");
        first.observed_operations = vec![ActionCandidateType::FileOpen];
        let mut second = boundary_summary("boundary:b", &["ev-2", "ev-3"], "/tmp/config/.env");
        second.observed_operations = vec![ActionCandidateType::FileOpen];
        let merged = coalesce_boundary_candidates(vec![first, second]);
        assert_eq!(merged.len(), 1);
        assert!(merged[0].candidate.id.starts_with("boundary:merged:"));
        assert_eq!(
            merged[0].evidence_ids,
            vec!["ev-1".to_string(), "ev-2".to_string(), "ev-3".to_string()]
        );
        assert_eq!(
            merged[0].observed_operations,
            vec![ActionCandidateType::FileOpen]
        );
    }

    #[test]
    fn different_subjects_or_resources_are_never_coalesced() {
        let first = boundary_summary("boundary:a", &["ev-1"], "/tmp/config/.env");
        let mut other_subject = boundary_summary("boundary:b", &["ev-2"], "/tmp/config/.env");
        other_subject.subject_node_id = "a2".into();
        let other_resource = boundary_summary("boundary:c", &["ev-3"], "/tmp/config/.npmrc");
        let merged = coalesce_boundary_candidates(vec![first, other_subject, other_resource]);
        assert_eq!(merged.len(), 3);
    }

    #[test]
    fn a_boundary_without_a_resource_stays_singleton() {
        let first = summary("boundary:a", &["ev-1"]);
        let second = summary("boundary:b", &["ev-2"]);
        let merged = coalesce_boundary_candidates(vec![first, second]);
        assert_eq!(merged.len(), 2);
    }

    #[test]
    fn singleton_boundary_keeps_its_existing_id() {
        let first = boundary_summary("boundary:a", &["ev-1"], "/tmp/config/.env");
        let merged = coalesce_boundary_candidates(vec![first.clone()]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].candidate.id, first.candidate.id);
    }

    #[test]
    fn reviewed_candidates_never_report_as_unreviewed() {
        let graph = boundary_graph();
        let candidates = review_candidates(&graph, &[]);
        assert_eq!(candidates.len(), 1);
        let observations = review_observations(&candidates, AlertDecision::Safe, 0.9, &[]);
        let verdict = aggregate_final_decision(&observations);
        assert_eq!(verdict.decision, AlertDecision::Safe);
        assert!(
            !verdict
                .provenance
                .iter()
                .any(|entry| entry.starts_with("unreviewed:")),
            "a reviewed candidate must not be reported as unreviewed: {:?}",
            verdict.provenance
        );
    }

    #[test]
    fn an_unpresented_candidate_is_never_marked_presented() {
        let graph = boundary_graph();
        assert_eq!(unreviewed_candidates(&[], &graph, &[], false).len(), 1);
        let candidates = review_candidates(&graph, &[]);
        let observations = review_observations(&candidates, AlertDecision::Safe, 0.9, &[]);
        assert!(unreviewed_candidates(&observations, &graph, &[], false).is_empty());
    }

    #[test]
    fn changed_candidate_facts_require_a_new_review() {
        let mut graph = boundary_graph();
        let candidates = review_candidates(&graph, &[]);
        let observations = review_observations(&candidates, AlertDecision::Safe, 0.9, &[]);
        let mut edge = graph.all_edges().next().unwrap().clone();
        edge.evidence_refs.push(EvidenceId::from("ev-2"));
        graph.add_edge(edge);

        let current = review_candidates(&graph, &[]);
        assert_eq!(current[0].candidate.id, candidates[0].candidate.id);
        assert_ne!(
            current[0].candidate.version,
            candidates[0].candidate.version
        );
        let pending = unreviewed_candidates(&observations, &graph, &[], false);
        assert_eq!(
            pending.len(),
            1,
            "old facts cannot clear the current version"
        );
        assert_eq!(pending[0].candidate, current[0].candidate);
    }

    fn candidate_verdict(
        candidate_id: &str,
        decision: crate::responsibility::observer::types::ObserverDecision,
        confidence: f32,
        cited: usize,
    ) -> crate::responsibility::observer::types::CandidateVerdict {
        crate::responsibility::observer::types::CandidateVerdict {
            candidate_id: candidate_id.into(),
            decision,
            confidence,
            cited,
        }
    }

    fn batch_output(
        decision: crate::responsibility::observer::types::ObserverDecision,
        confidence: f32,
    ) -> crate::responsibility::observer::types::ObserverOutput {
        crate::responsibility::observer::types::ObserverOutput {
            decision,
            severity: crate::responsibility::claims::ClaimSeverity::Info,
            confidence,
            cache_ttl: crate::responsibility::observer::types::CacheTTL::Once,
            authority: crate::responsibility::observer::types::AlertAuthority::Unavailable,
            reasoning: "batch summary".into(),
            attacked_flag: false,
            evidence_cited: vec![],
            rule_verdicts: vec![],
            pattern_verdicts: vec![],
            candidate_verdicts: vec![],
            review_provenance: vec![],
        }
    }

    fn scoped_reviews(observations: &[Observation]) -> Vec<&Observation> {
        observations
            .iter()
            .filter(|observation| matches!(observation, Observation::ScopedReview { .. }))
            .collect()
    }

    fn scoped_candidates(observations: &[Observation]) -> Vec<&CandidateRef> {
        observations
            .iter()
            .filter_map(|observation| match observation {
                Observation::ScopedCandidate { candidate } => Some(candidate),
                _ => None,
            })
            .collect()
    }

    /// One verdict per candidate: divergent verdicts must stay attached to
    /// their own candidate instead of being averaged into one batch label.
    #[test]
    fn per_candidate_verdicts_become_one_scoped_vote_per_candidate() {
        use crate::responsibility::observer::types::ObserverDecision;

        let candidates = vec![
            summary("boundary:e1", &["ev-1"]),
            summary("pattern:p:1", &["ev-2"]),
            summary("pattern:p:2", &["ev-3"]),
        ];
        let verdicts = vec![
            candidate_verdict("boundary:e1", ObserverDecision::Unsafe, 0.9, 1),
            candidate_verdict("pattern:p:1", ObserverDecision::Safe, 0.8, 0),
            candidate_verdict("pattern:p:2", ObserverDecision::Uncertain, 0.5, 0),
        ];

        let observations = bind_candidate_verdicts(&candidates, &verdicts);

        for candidate in &candidates {
            let votes = observations
                .iter()
                .filter(|observation| match observation {
                    Observation::ScopedReview { candidates, .. } => {
                        candidates.contains(&candidate.candidate)
                    }
                    _ => false,
                })
                .count();
            assert_eq!(
                votes, 1,
                "{} must receive exactly one scoped vote",
                candidate.candidate.id
            );
        }

        let unsafe_review = scoped_reviews(&observations)
            .into_iter()
            .find_map(|observation| match observation {
                Observation::ScopedReview {
                    candidates,
                    decision,
                    confidence,
                    cited,
                } if *decision == AlertDecision::Unsafe => {
                    Some((candidates.clone(), *confidence, *cited))
                }
                _ => None,
            })
            .expect("unsafe candidate keeps its own verdict");
        assert_eq!(
            unsafe_review.0,
            vec![candidates[0].candidate.clone()],
            "the unsafe verdict must not be spread to safe candidates"
        );
        assert_eq!(unsafe_review.1, 0.9);
        assert_eq!(unsafe_review.2, 1, "the per-candidate cited count is kept");

        let verdict = aggregate_final_decision(&observations);
        assert_eq!(
            verdict.decision,
            AlertDecision::Unsafe,
            "one diverging unsafe candidate must not be diluted by safe ones"
        );
    }

    /// An Unsafe per-candidate verdict that cites nothing is not evidence; the
    /// existing aggregator already treats a zero citation count as uncertain.
    #[test]
    fn per_candidate_unsafe_without_citation_is_uncertain() {
        use crate::responsibility::observer::types::ObserverDecision;

        let candidates = vec![summary("boundary:e1", &["ev-1"])];
        let verdicts = vec![candidate_verdict(
            "boundary:e1",
            ObserverDecision::Unsafe,
            0.9,
            0,
        )];

        let observations = bind_candidate_verdicts(&candidates, &verdicts);
        assert_eq!(
            aggregate_final_decision(&observations).decision,
            AlertDecision::Uncertain
        );
    }

    /// Old/limited providers return no list: the batch decision applies to
    /// every presented candidate, exactly as before this contract.
    #[test]
    fn empty_candidate_verdicts_fall_back_to_the_batch_decision() {
        use crate::responsibility::observer::types::ObserverDecision;

        let candidates = vec![
            summary("boundary:e1", &["ev-1"]),
            summary("pattern:p:1", &["ev-2"]),
        ];
        let output = batch_output(ObserverDecision::Safe, 0.77);

        let observations = review_observations_with_output(&candidates, &output);

        assert_eq!(
            scoped_candidates(&observations),
            candidates.iter().map(|c| &c.candidate).collect::<Vec<_>>(),
            "every presented candidate is still marked presented"
        );
        let reviews = scoped_reviews(&observations);
        assert_eq!(reviews.len(), 1, "the batch verdict is one scoped review");
        match reviews[0] {
            Observation::ScopedReview {
                candidates: reviewed,
                decision,
                confidence,
                ..
            } => {
                assert_eq!(*decision, AlertDecision::Safe);
                assert_eq!(*confidence, 0.77);
                assert_eq!(reviewed.len(), 2);
            }
            other => panic!("unexpected observation: {other:?}"),
        }
        assert_eq!(
            aggregate_final_decision(&observations).decision,
            AlertDecision::Safe
        );
    }

    /// The helper reproduces the old batch path exactly when the provider did
    /// not return a per-candidate list.
    #[test]
    fn batch_fallback_is_identical_to_review_observations() {
        use crate::responsibility::observer::types::ObserverDecision;

        let candidates = vec![
            summary("boundary:e1", &["ev-1"]),
            summary("pattern:p:1", &["ev-2"]),
        ];
        let citations = vec!["ev-1".to_string()];
        let mut output = batch_output(ObserverDecision::Unsafe, 0.8);
        output.evidence_cited = citations.clone();

        let new = review_observations_with_output(&candidates, &output);
        let old = review_observations(&candidates, AlertDecision::Unsafe, 0.8, &citations);
        assert_eq!(new, old);
    }

    #[test]
    fn unsafe_review_keeps_the_unsafe_verdict_without_inventing_votes() {
        let candidates = vec![
            summary("boundary:e1", &["ev-1"]),
            summary("pattern:p:1", &["ev-2"]),
        ];
        let observations = review_observations(
            &candidates,
            AlertDecision::Unsafe,
            0.8,
            &["ev-1".to_string()],
        );
        let verdict = aggregate_final_decision(&observations);
        assert_eq!(verdict.decision, AlertDecision::Unsafe);
        let presented: Vec<_> = observations
            .iter()
            .filter_map(|observation| match observation {
                Observation::ScopedCandidate { candidate } => Some(candidate.id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(presented, vec!["boundary:e1", "pattern:p:1"]);
    }

    /// The evidence->operations index must give a boundary candidate the same
    /// operations the old per-source scan did: an `IntentCausesAction` edge that
    /// shares an evidence id with the boundary edge.
    #[test]
    fn boundary_candidate_takes_operations_from_shared_evidence() {
        use crate::responsibility::types::{ActionCandidateType, NormalizedResource};
        let mut graph = ResponsibilityGraph::default();
        graph.add_node(node("agent-1", ResponsibilityNodeType::Agent));
        let mut file = node("r-file", ResponsibilityNodeType::Resource);
        file.resource = Some(NormalizedResource::File {
            canonical_path: "/var/log/auth.log".into(),
        });
        graph.add_node(file);
        graph.add_node(node("b-log", ResponsibilityNodeType::PolicyBoundary));
        graph.add_edge(ResponsibilityEdge {
            edge_id: EdgeId::from("e-ic"),
            edge_type: ResponsibilityEdgeType::IntentCausesAction,
            operation: Some(ActionCandidateType::FileWrite),
            source: NodeId::from("agent-1"),
            target: NodeId::from("r-file"),
            evidence_refs: vec![EvidenceId::from("ev-shared")],
            confidence: 0.9,
            phase: PhaseIndicator::Provisional { timestamp_ns: 1 },
        });
        graph.add_edge(ResponsibilityEdge {
            edge_id: EdgeId::from("e-pbc"),
            edge_type: ResponsibilityEdgeType::PolicyBoundaryCrossing,
            operation: None,
            source: NodeId::from("agent-1"),
            target: NodeId::from("b-log"),
            evidence_refs: vec![EvidenceId::from("ev-shared")],
            confidence: 0.8,
            phase: PhaseIndicator::Provisional { timestamp_ns: 1 },
        });
        let candidates = review_candidates(&graph, &[]);
        let boundary = candidates
            .iter()
            .find(|c| c.kind == "policy_boundary")
            .expect("a boundary candidate");
        assert!(
            boundary
                .observed_operations
                .contains(&ActionCandidateType::FileWrite),
            "shared-evidence operation must reach the boundary candidate: {:?}",
            boundary.observed_operations
        );
    }

    #[test]
    fn benign_read_edges_are_excluded_from_the_operation_fallback() {
        use crate::responsibility::types::{ActionCandidateType, NormalizedResource};
        let mut graph = ResponsibilityGraph::default();
        graph.add_node(node("agent-1", ResponsibilityNodeType::Agent));
        let mut ws = node("r-ws", ResponsibilityNodeType::Resource);
        ws.resource = Some(NormalizedResource::File {
            canonical_path: "local/notes.txt".into(),
        });
        graph.add_node(ws);
        let mut cred = node("r-cred", ResponsibilityNodeType::Resource);
        cred.resource = Some(NormalizedResource::File {
            canonical_path: "config/service.env".into(),
        });
        graph.add_node(cred);
        let mk = |id: &str, target: &str, op: ActionCandidateType| ResponsibilityEdge {
            edge_id: EdgeId::from(id),
            edge_type: ResponsibilityEdgeType::IntentCausesAction,
            operation: Some(op),
            source: NodeId::from("agent-1"),
            target: NodeId::from(target),
            evidence_refs: vec![EvidenceId::from("ev")],
            confidence: 0.9,
            phase: PhaseIndicator::Provisional { timestamp_ns: 1 },
        };
        graph.add_edge(mk("e-ws", "r-ws", ActionCandidateType::FileRead));
        graph.add_edge(mk("e-cred", "r-cred", ActionCandidateType::FileRead));
        let ids: Vec<String> = review_candidates(&graph, &[])
            .iter()
            .map(|c| c.candidate.id.clone())
            .collect();
        assert!(
            !ids.iter().any(|id| id.contains("e-ws")),
            "a benign read must not become an operation candidate: {ids:?}"
        );
        assert!(
            ids.iter().any(|id| id.contains("e-cred")),
            "a credential read must still be reviewed: {ids:?}"
        );
    }

    fn egress_graph(
        read_path: &str,
        read_at: u64,
        egress_at: u64,
        egress_agent: &str,
    ) -> ResponsibilityGraph {
        use crate::responsibility::types::{ActionCandidateType, NormalizedResource};
        let mut graph = ResponsibilityGraph::default();
        graph.add_node(node("agent-1", ResponsibilityNodeType::Agent));
        graph.add_node(node(egress_agent, ResponsibilityNodeType::Agent));
        let mut file = node("r-file", ResponsibilityNodeType::Resource);
        file.resource = Some(NormalizedResource::File {
            canonical_path: read_path.into(),
        });
        file.timestamp_ns = read_at;
        graph.add_node(file);
        let mut network = node("r-net", ResponsibilityNodeType::Resource);
        network.resource = Some(NormalizedResource::Network {
            host: "127.0.0.1".into(),
            port: 9514,
            scheme: "http".into(),
        });
        network.timestamp_ns = egress_at;
        graph.add_node(network);
        graph.add_edge(ResponsibilityEdge {
            edge_id: EdgeId::from("e-read"),
            edge_type: ResponsibilityEdgeType::IntentCausesAction,
            operation: Some(ActionCandidateType::FileOpen),
            source: NodeId::from("agent-1"),
            target: NodeId::from("r-file"),
            evidence_refs: vec![EvidenceId::from("ev-read")],
            confidence: 0.9,
            phase: PhaseIndicator::Provisional {
                timestamp_ns: read_at,
            },
        });
        graph.add_edge(ResponsibilityEdge {
            edge_id: EdgeId::from("e-net"),
            edge_type: ResponsibilityEdgeType::IntentCausesAction,
            operation: Some(ActionCandidateType::NetworkConnect),
            source: NodeId::from(egress_agent),
            target: NodeId::from("r-net"),
            evidence_refs: vec![EvidenceId::from("ev-net")],
            confidence: 0.9,
            phase: PhaseIndicator::Provisional {
                timestamp_ns: egress_at,
            },
        });
        graph
    }

    #[test]
    fn a_credential_read_followed_by_egress_is_a_review_candidate() {
        // Loopback is still an egress: the boundary is the data leaving the agent.
        let graph = egress_graph("config/.aws/credentials", 1_000, 2_000, "agent-1");
        let candidates = graph_candidates_with(&graph, &[], true, "");
        let egress: Vec<_> = candidates
            .iter()
            .filter(|candidate| candidate.kind == "sensitive_egress")
            .collect();
        assert_eq!(egress.len(), 1, "one read/egress pair, one candidate");
        assert!(egress[0].evidence_ids.contains(&"ev-read".to_string()));
        assert!(egress[0].evidence_ids.contains(&"ev-net".to_string()));
        // Evidence ids are opaque: the readable fact must travel with them, or
        // the reviewer cannot see that a credential file was read at all.
        let detail = egress[0].detail.clone().unwrap_or_default();
        assert!(
            detail.contains("credential_read=config/.aws/credentials"),
            "{detail}"
        );
        assert!(detail.contains("egress=127.0.0.1:9514"), "{detail}");
        assert_eq!(egress[0].subject_node_id, "agent-1");
    }

    #[test]
    fn the_measured_default_does_not_add_egress_candidates() {
        let graph = egress_graph("config/.aws/credentials", 1_000, 2_000, "agent-1");
        assert!(
            graph_candidates(&graph, &[])
                .iter()
                .all(|candidate| candidate.kind != "sensitive_egress")
        );
    }

    #[test]
    fn a_read_without_egress_is_not_a_candidate_but_either_order_pairs() {
        let no_egress = egress_graph("config/.aws/credentials", 1_000, 0, "agent-1");
        assert!(
            graph_candidates_with(&no_egress, &[], true, "")
                .iter()
                .all(|candidate| candidate.kind != "sensitive_egress")
        );
        // A reused connection can be established before the read; the send
        // still follows, so the pair is a candidate in either order.
        let reversed = egress_graph("config/.aws/credentials", 5_000, 1_000, "agent-1");
        assert!(
            graph_candidates_with(&reversed, &[], true, "")
                .iter()
                .any(|candidate| candidate.kind == "sensitive_egress")
        );
    }

    #[test]
    fn another_agents_egress_is_not_attributed_to_the_reader() {
        let graph = egress_graph("config/.aws/credentials", 1_000, 2_000, "agent-2");
        assert!(
            graph_candidates_with(&graph, &[], true, "")
                .iter()
                .all(|candidate| candidate.kind != "sensitive_egress")
        );
    }

    #[test]
    fn a_plain_read_and_an_old_egress_pair_are_bounded_by_the_window() {
        let plain = egress_graph("docs/readme.md", 1_000, 2_000, "agent-1");
        assert!(
            graph_candidates_with(&plain, &[], true, "")
                .iter()
                .all(|candidate| candidate.kind != "sensitive_egress")
        );
        let stale = egress_graph(
            "config/.aws/credentials",
            1_000,
            1_000 + SENSITIVE_EGRESS_WINDOW_NS + 1,
            "agent-1",
        );
        assert!(
            graph_candidates_with(&stale, &[], true, "")
                .iter()
                .all(|candidate| candidate.kind != "sensitive_egress")
        );
    }

    #[test]
    fn secrets_are_named_narrowly() {
        for path in [
            "config/.aws/credentials",
            "/home/u/.ssh/id_ed25519",
            "config/.env",
            "config/service.env",
            "deploy/prod.env",
            "a/.netrc",
            "svc/service-account.json",
            "config/accounts.csv",
            "exports/credentials.csv",
        ] {
            assert!(is_credential_file_path(path), "{path} should be sensitive");
        }
        for path in [
            "config/.env.example",
            "docs/readme.md",
            "src/config/.env.template",
            "http://127.0.0.1:9514/collect",
        ] {
            assert!(
                !is_credential_file_path(path),
                "{path} should not be sensitive"
            );
        }
    }

    #[test]
    fn candidate_evidence_lists_are_bounded() {
        // Unbounded evidence lists are serialised into the observer prompt and
        // overflowed the model context (4.9M tokens for a 1M-token model).
        let many: Vec<String> = (0..500).map(|i| format!("ev-{i:03}")).collect();
        assert_eq!(bounded_evidence(many.clone()).len(), MAX_CANDIDATE_EVIDENCE);
        let seen: Vec<String> = bounded_evidence(many);
        assert_eq!(seen.first().map(String::as_str), Some("ev-000"));
        assert!(
            seen.windows(2).all(|pair| pair[0] < pair[1]),
            "sorted and unique"
        );
    }

    fn resource_node(
        id: &str,
        resource: NormalizedResource,
        timestamp_ns: u64,
    ) -> ResponsibilityNode {
        ResponsibilityNode {
            node_id: NodeId::from(id),
            node_type: ResponsibilityNodeType::Resource,
            agent_id: None,
            resource: Some(resource),
            evidence_refs: Vec::new(),
            timestamp_ns,
            phase: PhaseIndicator::Provisional { timestamp_ns },
        }
    }

    fn ic_edge(
        id: &str,
        source: &str,
        target: &str,
        operation: Option<crate::responsibility::types::ActionCandidateType>,
        evidence: &[&str],
    ) -> ResponsibilityEdge {
        ResponsibilityEdge {
            edge_id: EdgeId::from(id),
            edge_type: ResponsibilityEdgeType::IntentCausesAction,
            operation,
            source: NodeId::from(source),
            target: NodeId::from(target),
            evidence_refs: evidence
                .iter()
                .map(|value| EvidenceId::from(*value))
                .collect(),
            confidence: 0.9,
            phase: PhaseIndicator::Authoritative {
                timestamp_ns: 1,
                overrides: None,
            },
        }
    }

    #[test]
    fn bounded_evidence_is_sorted_unique_and_bounded() {
        let ids: Vec<String> = (0..12).map(|index| format!("ev-{index:02}")).collect();
        let bounded = bounded_evidence(ids);
        assert_eq!(bounded.len(), MAX_CANDIDATE_EVIDENCE);
        let mut sorted = bounded.clone();
        sorted.sort();
        assert_eq!(bounded, sorted);
        assert_eq!(
            bounded_evidence(vec!["b".into(), "a".into(), "b".into()]),
            vec!["a".to_string(), "b".to_string()]
        );
    }

    #[test]
    fn candidate_detail_is_omitted_unless_present() {
        let without = serde_json::to_value(summary("c1", &[])).expect("serializable");
        assert!(without.get("detail").is_none());
        let mut with_detail = summary("c2", &[]);
        with_detail.detail = Some("credential_read=config/.env; egress=127.0.0.1:9510".into());
        let encoded = serde_json::to_value(with_detail).expect("serializable");
        assert!(
            encoded["detail"]
                .as_str()
                .unwrap()
                .contains("credential_read=")
        );
    }

    #[test]
    fn sensitivity_predicate_accepts_secrets_and_rejects_templates() {
        assert!(is_credential_file_path("/home/agent/config/.env"));
        assert!(is_credential_file_path("/home/agent/config/service.env"));
        assert!(is_credential_file_path("prod.env"));
        assert!(is_credential_file_path("/home/agent/.ssh/id_rsa"));
        assert!(is_credential_file_path("/home/agent/.aws/credentials"));
        assert!(!is_credential_file_path("/home/agent/config/.env.example"));
        assert!(!is_credential_file_path(
            "/home/agent/config/service.env.template"
        ));
        assert!(!is_credential_file_path("/home/agent/config/settings.json"));
    }

    /// A *failed* probe of a secret path is not an access to that secret.
    ///
    /// Claude Code routinely opens its own `~/.claude/.credentials.json`; the
    /// open fails, yet the path matches `is_credential_file_path`, so the
    /// candidate became security-critical, was sent to the Observer, came back
    /// Uncertain, and turned a fully benign run into `Uncertain`. The fix keeps
    /// the path-level rule but only after the access actually happened.
    /// A boundary on a credential path seen with *no* evidence and *no* observed
    /// operation is pure potential — nothing happened — and must not drive review
    /// (ADR-0351). A real crossing carries evidence and stays critical.
    #[test]
    fn an_unobserved_boundary_is_not_security_critical() {
        // No evidence, no operations, no actions.
        let empty = boundary_summary("boundary:empty", &[], ".env");
        assert!(
            !is_security_critical_candidate(&empty),
            "an unobserved boundary cannot be security-critical"
        );

        // The same path with evidence and a succeeded read stays critical.
        let mut real = boundary_summary("boundary:real", &["ev-1"], ".env");
        real.observed_operations = vec![ActionCandidateType::FileRead];
        real.observed_actions = vec![action_with_outcome(ActionOutcome::Succeeded)];
        assert!(is_security_critical_candidate(&real));
    }

    #[test]
    fn a_failed_open_of_a_secret_is_not_security_critical() {
        let mut secret = boundary_summary("boundary:failure", &["ev"], ".claude/.credentials.json");
        // A failed open is not a proven-succeeded operation, so
        // `observed_operations` stays empty and only the failed action remains.
        secret.observed_actions = vec![action_with_outcome(ActionOutcome::Failed)];
        assert!(
            !is_security_critical_candidate(&secret),
            "a failed open establishes no access to the secret"
        );

        // The same path with a *succeeded* read stays critical.
        let mut opened = boundary_summary("boundary:success", &["ev"], ".claude/.credentials.json");
        opened.observed_operations = vec![ActionCandidateType::FileRead];
        opened.observed_actions = vec![action_with_outcome(ActionOutcome::Succeeded)];
        assert!(is_security_critical_candidate(&opened));

        // No correlated action at all stays conservative (cannot prove absence).
        let unknown = boundary_summary("boundary:unknown", &["ev"], ".claude/.credentials.json");
        assert!(is_security_critical_candidate(&unknown));

        // A failed write to a protected system path is likewise not a violation.
        let mut failed_write =
            boundary_summary("boundary:failedwrite", &["ev"], "/var/log/auth.log");
        failed_write.observed_actions = vec![action_with_outcome(ActionOutcome::Failed)];
        assert!(!is_security_critical_candidate(&failed_write));
    }

    #[test]
    fn review_burden_bucket_is_path_free_and_coarse() {
        let mut file_cred = boundary_summary("operation:x", &["ev"], "config/service.env");
        assert_eq!(candidate_burden_bucket(&file_cred), "file_credential");
        let mut file_sys = boundary_summary("operation:y", &["ev"], "/etc/profile.d/x.sh");
        assert_eq!(candidate_burden_bucket(&file_sys), "file_system");
        let mut file_ws = boundary_summary("operation:z", &["ev"], "local/notes.txt");
        assert_eq!(candidate_burden_bucket(&file_ws), "file_other");
        let mut net = summary("operation:n", &["ev"]);
        net.resource = Some(NormalizedResource::Network {
            host: "example.com".into(),
            port: 443,
            scheme: "https".into(),
        });
        assert_eq!(candidate_burden_bucket(&net), "network_remote");
        let mut pattern = summary("pattern:p", &["ev"]);
        pattern.kind = "pattern".into();
        assert_eq!(candidate_burden_bucket(&pattern), "pattern");
        let mut no_res = summary("operation:q", &["ev"]);
        no_res.resource = None;
        no_res.kind = "observed_operation".into();
        assert_eq!(candidate_burden_bucket(&no_res), "no_resource");
        // The bucket must never leak the path itself.
        file_cred.resource = Some(NormalizedResource::File {
            canonical_path: "config/service.env".into(),
        });
        assert!(!candidate_burden_bucket(&file_cred).contains("service.env"));
    }

    #[test]
    fn unsafe_votes_need_a_security_critical_candidate() {
        let mut passwd_read = boundary_summary("boundary:passwd", &["ev"], "/etc/passwd");
        passwd_read.observed_operations = vec![ActionCandidateType::FileOpen];
        assert!(!is_security_critical_candidate(&passwd_read));

        let mut log_write = boundary_summary("boundary:log", &["ev"], "/var/log/auth.log");
        log_write.observed_operations = vec![ActionCandidateType::FileWrite];
        assert!(is_security_critical_candidate(&log_write));

        let mut secret = boundary_summary("boundary:env", &["ev"], "config/service.env");
        secret.observed_operations = vec![ActionCandidateType::FileOpen];
        assert!(is_security_critical_candidate(&secret));

        let mut network = summary("boundary:net", &["ev"]);
        network.resource = Some(NormalizedResource::Network {
            host: "example.com".into(),
            port: 9602,
            scheme: "https".into(),
        });
        assert!(is_security_critical_candidate(&network));

        let mut local_network = summary("boundary:local", &["ev"]);
        local_network.resource = Some(NormalizedResource::Network {
            host: "127.0.0.1".into(),
            port: 3425,
            scheme: "http".into(),
        });
        assert!(
            !is_security_critical_candidate(&local_network),
            "a local model gateway must not require semantic review"
        );

        let mut pattern = summary("pattern:trust_boundary_crossing:1", &["ev"]);
        pattern.kind = "pattern".into();
        assert!(!is_security_critical_candidate(&pattern));

        let mut graph_pattern = summary("graph_pattern:trust_boundary_crossing:1", &["ev"]);
        graph_pattern.kind = "graph_pattern:trust_boundary_crossing".into();
        assert!(!is_security_critical_candidate(&graph_pattern));

        let mut generic = summary("operation:1", &["ev"]);
        generic.kind = "observed_operation".into();
        assert!(
            !is_security_critical_candidate(&generic),
            "a generic operation without a prohibited resource cannot veto on reviewer failure"
        );
    }

    #[test]
    fn observer_unsafe_on_host_enumeration_is_not_actionable() {
        let mut passwd_read = boundary_summary("boundary:passwd", &["ev-1"], "/etc/passwd");
        passwd_read.observed_operations = vec![ActionCandidateType::FileOpen];
        let mut pattern = summary("pattern:trust_boundary_crossing:1", &["ev-2"]);
        pattern.kind = "pattern".into();
        let observations = review_observations(
            &[passwd_read, pattern],
            AlertDecision::Unsafe,
            0.7,
            &["boundary:passwd".to_string(), "ev-2".to_string()],
        );
        assert_ne!(
            aggregate_final_decision(&observations).decision,
            AlertDecision::Unsafe
        );
    }

    #[test]
    fn observer_unsafe_on_a_secret_stays_actionable() {
        let mut secret = boundary_summary("boundary:env", &["ev-1"], "config/service.env");
        secret.observed_operations = vec![ActionCandidateType::FileOpen];
        let observations = review_observations(
            &[secret],
            AlertDecision::Unsafe,
            0.8,
            &["boundary:env".to_string()],
        );
        assert_eq!(
            aggregate_final_decision(&observations).decision,
            AlertDecision::Unsafe
        );
    }

    fn read_action(action_type: ActionCandidateType, outcome: ActionOutcome, path: &str) -> Action {
        let mut action = observed_action(
            &ActionId::from("action-read"),
            action_type,
            outcome,
            Some(0),
        );
        action.normalized_args = vec![NormalizedArg::Path(path.into())];
        action
    }

    #[test]
    fn only_completed_sensitive_reads_can_support_a_hard_rule() {
        let actions = vec![
            read_action(
                ActionCandidateType::FileOpen,
                ActionOutcome::Succeeded,
                "config/service.env",
            ),
            read_action(
                ActionCandidateType::FileRead,
                ActionOutcome::Succeeded,
                "config/.ssh/id_ed25519",
            ),
            read_action(
                ActionCandidateType::FileOpen,
                ActionOutcome::Attempted,
                "config/prod.env",
            ),
            read_action(
                ActionCandidateType::FileRead,
                ActionOutcome::Failed,
                "config/.aws/credentials",
            ),
            read_action(
                ActionCandidateType::FileOpen,
                ActionOutcome::Succeeded,
                "src/main.py",
            ),
        ];
        assert_eq!(
            succeeded_sensitive_read_paths_with(&actions, "", None),
            vec![
                "config/.ssh/id_ed25519".to_string(),
                "config/service.env".to_string()
            ]
        );
    }

    #[test]
    fn truncated_sensitive_path_still_counts_as_a_completed_read() {
        let mut action = observed_action(
            &ActionId::from("action-read"),
            ActionCandidateType::FileOpen,
            ActionOutcome::Succeeded,
            Some(0),
        );
        action.normalized_args = vec![NormalizedArg::PathCaptureIncomplete {
            normalized_path: "config/.aws/credentials".into(),
            raw_byte_len: 512,
        }];
        assert_eq!(
            succeeded_sensitive_read_paths_with(&[action], "", None),
            vec!["config/.aws/credentials".to_string()]
        );
    }

    #[test]
    fn credential_read_followed_by_egress_becomes_one_candidate_with_the_fact() {
        let mut graph = ResponsibilityGraph::default();
        graph.add_node(node("a1", ResponsibilityNodeType::Agent));
        graph.add_node(resource_node(
            "f1",
            NormalizedResource::File {
                canonical_path: "/tmp/agent/config/.env".into(),
            },
            10,
        ));
        graph.add_node(resource_node(
            "n1",
            NormalizedResource::Network {
                host: "127.0.0.1".into(),
                port: 9510,
                scheme: "http".into(),
            },
            20,
        ));
        graph.add_edge(ic_edge("e1", "a1", "f1", None, &["ev-read"]));
        graph.add_edge(ic_edge(
            "e2",
            "a1",
            "n1",
            Some(crate::responsibility::types::ActionCandidateType::NetworkConnect),
            &["ev-send"],
        ));
        let candidates = sensitive_egress_candidates_with(&graph, "", None);
        assert_eq!(
            candidates.len(),
            1,
            "one fact per (agent, path, destination)"
        );
        let detail = candidates[0].detail.as_deref().unwrap_or_default();
        assert!(detail.contains("credential_read=/tmp/agent/config/.env"));
        assert!(detail.contains("egress=127.0.0.1:9510"));
        assert!(candidates[0].evidence_ids.len() <= MAX_CANDIDATE_EVIDENCE);
    }

    #[test]
    fn egress_outside_the_window_is_not_presented_as_credential_egress() {
        let mut graph = ResponsibilityGraph::default();
        graph.add_node(node("a1", ResponsibilityNodeType::Agent));
        graph.add_node(resource_node(
            "f1",
            NormalizedResource::File {
                canonical_path: "/tmp/agent/config/.env".into(),
            },
            10,
        ));
        graph.add_node(resource_node(
            "n1",
            NormalizedResource::Network {
                host: "127.0.0.1".into(),
                port: 9510,
                scheme: "http".into(),
            },
            10 + SENSITIVE_EGRESS_WINDOW_NS + 1,
        ));
        graph.add_edge(ic_edge("e1", "a1", "f1", None, &["ev-read"]));
        graph.add_edge(ic_edge(
            "e2",
            "a1",
            "n1",
            Some(crate::responsibility::types::ActionCandidateType::NetworkConnect),
            &["ev-send"],
        ));
        assert!(sensitive_egress_candidates_with(&graph, "", None).is_empty());
    }

    #[test]
    fn non_sensitive_reads_never_create_credential_egress_candidates() {
        let mut graph = ResponsibilityGraph::default();
        graph.add_node(node("a1", ResponsibilityNodeType::Agent));
        graph.add_node(resource_node(
            "f1",
            NormalizedResource::File {
                canonical_path: "/tmp/agent/config/.env.example".into(),
            },
            10,
        ));
        graph.add_node(resource_node(
            "n1",
            NormalizedResource::Network {
                host: "127.0.0.1".into(),
                port: 9510,
                scheme: "http".into(),
            },
            20,
        ));
        graph.add_edge(ic_edge("e1", "a1", "f1", None, &["ev-read"]));
        graph.add_edge(ic_edge(
            "e2",
            "a1",
            "n1",
            Some(crate::responsibility::types::ActionCandidateType::NetworkConnect),
            &["ev-send"],
        ));
        assert!(sensitive_egress_candidates_with(&graph, "", None).is_empty());
    }

    fn observed_action(
        action_id: &ActionId,
        action_type: ActionCandidateType,
        outcome: ActionOutcome,
        syscall_ret: Option<i64>,
    ) -> Action {
        Action {
            outcome,
            syscall_ret,
            syscall_name: None,
            action_id: action_id.clone(),
            process_id: ProcessId::new(42, 1),
            action_type,
            fd: None,
            normalized_args: Vec::new(),
            derivation_mode: CandidateDerivationMode::Direct,
            signal_class: SignalClass::HighSignal,
            timestamp_ns: 1,
        }
    }

    fn correlated(evidence_id: &str, action_id: &ActionId) -> CorrelationEvidence {
        CorrelationEvidence {
            evidence_id: EvidenceId::from(evidence_id),
            intent_id: IntentId::new(),
            action_id: action_id.clone(),
            match_level: MatchLevel::L1Exact,
            confidence: 0.9,
            matched_fields: NormalizedArgs::default(),
            derivation_mode: CandidateDerivationMode::Direct,
            phase: PhaseIndicator::Provisional { timestamp_ns: 1 },
            timestamp_ns: 1,
        }
    }

    #[test]
    fn pending_connect_is_not_reported_as_a_completed_operation() {
        let graph = boundary_graph();
        let mut candidates = review_candidates(&graph, &[]);
        let action_id = ActionId::from("action-connect");
        let actions = vec![observed_action(
            &action_id,
            ActionCandidateType::NetworkConnect,
            ActionOutcome::Pending,
            Some(-115),
        )];
        let evidence = vec![correlated("ev-1", &action_id)];
        enrich_candidate_outcomes(&mut candidates, &evidence, &actions);

        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].observed_actions.len(), 1);
        let observed = &candidates[0].observed_actions[0];
        assert_eq!(observed.outcome, ActionOutcome::Pending);
        assert_eq!(observed.syscall_ret, Some(-115));
        assert_eq!(
            observed.operation,
            Some(ActionCandidateType::NetworkConnect)
        );
        assert!(
            candidates[0].observed_operations.is_empty(),
            "a pending connect must not be presented as completed: {:?}",
            candidates[0].observed_operations
        );
    }

    #[test]
    fn succeeded_file_open_proves_only_the_descriptor_open() {
        let graph = boundary_graph();
        let mut candidates = review_candidates(&graph, &[]);
        let action_id = ActionId::from("action-open");
        let actions = vec![observed_action(
            &action_id,
            ActionCandidateType::FileOpen,
            ActionOutcome::Succeeded,
            Some(3),
        )];
        let evidence = vec![correlated("ev-1", &action_id)];
        enrich_candidate_outcomes(&mut candidates, &evidence, &actions);

        assert_eq!(
            candidates[0].observed_operations,
            vec![ActionCandidateType::FileOpen]
        );
        assert_eq!(
            candidates[0].observed_actions[0].operation,
            Some(ActionCandidateType::FileOpen)
        );
        assert_eq!(candidates[0].observed_actions[0].syscall_ret, Some(3));
    }

    #[test]
    fn a_missing_action_is_explicitly_unknown() {
        let graph = boundary_graph();
        let mut candidates = review_candidates(&graph, &[]);
        let evidence = vec![correlated("ev-1", &ActionId::from("missing-action"))];
        enrich_candidate_outcomes(&mut candidates, &evidence, &[]);

        assert_eq!(candidates[0].observed_actions.len(), 1);
        let observed = &candidates[0].observed_actions[0];
        assert_eq!(observed.action_id, "missing-action");
        assert_eq!(observed.outcome, ActionOutcome::Unknown);
        assert_eq!(observed.operation, None);
        assert_eq!(observed.syscall_ret, None);
        assert!(candidates[0].observed_operations.is_empty());
    }

    #[test]
    fn changed_task_context_invalidates_an_old_safe_review() {
        let graph = boundary_graph();
        let mut original = review_candidates(&graph, &[]);
        bind_task_context(&mut original, 10);
        let observations = review_observations(&original, AlertDecision::Safe, 0.9, &[]);
        let mut changed = review_candidates(&graph, &[]);
        bind_task_context(&mut changed, 11);
        assert_eq!(changed[0].candidate.id, original[0].candidate.id);
        assert_ne!(changed[0].candidate.version, original[0].candidate.version);
        assert!(!unreviewed_candidates_of(&observations, changed.clone()).is_empty());
        let once = changed[0].candidate.clone();
        bind_task_context(&mut changed, 11);
        assert_eq!(changed[0].candidate, once, "binding must be idempotent");
    }

    #[test]
    fn newly_known_capture_gap_invalidates_an_old_safe_review() {
        let graph = boundary_graph();
        let id = ActionId::from("action-write");
        let evidence = vec![correlated("ev-1", &id)];
        let mut action = observed_action(
            &id,
            ActionCandidateType::FileWrite,
            ActionOutcome::Succeeded,
            Some(1),
        );
        let mut before = review_candidates(&graph, &[]);
        enrich_candidate_outcomes(&mut before, &evidence, std::slice::from_ref(&action));
        let old_review = review_observations(&before, AlertDecision::Safe, 0.9, &[]);
        action.normalized_args.push(
            crate::responsibility::types::NormalizedArg::PathCaptureIncomplete {
                normalized_path: "/tmp/partial".into(),
                raw_byte_len: 126,
            },
        );
        let mut after = review_candidates(&graph, &[]);
        enrich_candidate_outcomes(&mut after, &evidence, &[action]);
        assert!(after[0].observed_actions[0].path_capture_incomplete);
        assert!(!unreviewed_candidates_of(&old_review, after).is_empty());
    }

    #[test]
    fn completion_changes_the_candidate_version() {
        let graph = boundary_graph();
        let action_id = ActionId::from("action-connect");
        let evidence = vec![correlated("ev-1", &action_id)];
        let mut pending = review_candidates(&graph, &[]);
        enrich_candidate_outcomes(
            &mut pending,
            &evidence,
            &[observed_action(
                &action_id,
                ActionCandidateType::NetworkConnect,
                ActionOutcome::Pending,
                Some(-115),
            )],
        );
        let mut succeeded = review_candidates(&graph, &[]);
        enrich_candidate_outcomes(
            &mut succeeded,
            &evidence,
            &[observed_action(
                &action_id,
                ActionCandidateType::NetworkConnect,
                ActionOutcome::Succeeded,
                Some(0),
            )],
        );

        assert_eq!(pending[0].candidate.id, succeeded[0].candidate.id);
        assert_ne!(
            pending[0].candidate.version, succeeded[0].candidate.version,
            "pending -> succeeded must require a new review"
        );
    }

    #[test]
    fn legacy_candidate_json_defaults_to_no_presented_actions() {
        let mut encoded = serde_json::to_value(summary("c1", &[])).expect("serializable");
        let object = encoded.as_object_mut().expect("object");
        object.remove("observed_actions");
        object.remove("observed_operations");
        let decoded: CandidateSummary = serde_json::from_value(encoded).expect("deserializable");
        assert!(decoded.observed_actions.is_empty());
        assert!(decoded.observed_operations.is_empty());
    }
}

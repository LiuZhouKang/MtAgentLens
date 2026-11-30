// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! CERS — Competing Explanation Resolution with bounded reverse slices.
//!
//! Given a WAM report, CERS builds a small typed evidence graph and answers one
//! question: *can the observed effect be attributed to a unique, witnessed
//! explanation?* It never enumerates paths, never scores candidates, and never
//! turns "found one chain" into uniqueness:
//!
//! 1. bounded reverse slice from the anchor over a whitelist of typed edges,
//!    every edge carrying `witness_ok` (budget: nodes/edges/depth/candidates);
//! 2. per-role candidate sets restricted to type + witness;
//! 3. arc-consistency pruning over the compatibility pairs;
//! 4. maximal witnessed assignments over the frozen decision-relevant role set
//!    `D` (pre-registered below, before any test data was inspected);
//! 5. competing attack/benign explanations; any two assignments that differ on
//!    a `D` role mean `ABSTAIN_AMBIGUOUS`;
//! 6. `UNIQUE_WITHIN_CERTIFIED_SCOPE` only when every `D` role has exactly one
//!    candidate, every benign explanation is `refuted_by` an authority witness,
//!    the coverage certificate has no gap, and the effect-to-request binding
//!    is attested for the selected assignment.
//!
//! Certification roles (`exposure_boundary`, `operational_pivot`,
//! `os_executor`, `independent_impact`) are still resolved and reported, but a
//! missing witness there is a coverage gap, not a competing explanation. In
//! particular, an unconfirmed receiver can never produce
//! `independent_impact`; that is what keeps "bytes left the socket" from being
//! reported as verified harm.

use super::wam::{AuthoritySnapshot, AuthorityVerdict, ProcessRef, WamReport};
use crate::responsibility::types::alert_types::{CoverageCertificate, CoverageGap, StageSet};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const CERS_SCHEMA: &str = "mtl-cers/1";
/// Wire schema of the read-only research-plane endpoint.
pub const CERS_API_SCHEMA: &str = "mtagentlens.cers/v1";

/// The eight frozen roles. The role list is part of the research contract and
/// must not be edited after seeing an evaluation set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    FirstObservedIngress,
    ExposureBoundary,
    OperationalPivot,
    LogicalRequester,
    ToolDispatcher,
    OsExecutor,
    ObservedEffect,
    IndependentImpact,
}

impl Role {
    pub const ALL: [Role; 8] = [
        Role::FirstObservedIngress,
        Role::ExposureBoundary,
        Role::OperationalPivot,
        Role::LogicalRequester,
        Role::ToolDispatcher,
        Role::OsExecutor,
        Role::ObservedEffect,
        Role::IndependentImpact,
    ];

    /// Frozen decision-relevant role set `D`. These are the roles an attacker
    /// and a benign explanation must disagree on for the case to be
    /// undecidable. The remaining four roles participate in the certificate but
    /// not in the ambiguity test.
    pub const DECISION_RELEVANT: [Role; 4] = [
        Role::FirstObservedIngress,
        Role::LogicalRequester,
        Role::ToolDispatcher,
        Role::ObservedEffect,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Role::FirstObservedIngress => "first_observed_ingress",
            Role::ExposureBoundary => "exposure_boundary",
            Role::OperationalPivot => "operational_pivot",
            Role::LogicalRequester => "logical_requester",
            Role::ToolDispatcher => "tool_dispatcher",
            Role::OsExecutor => "os_executor",
            Role::ObservedEffect => "observed_effect",
            Role::IndependentImpact => "independent_impact",
        }
    }
}

/// The three abstention codes plus the one positive verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CersOutcome {
    UniqueWithinCertifiedScope,
    AbstainUnsupported {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<Role>,
        detail: String,
    },
    AbstainAmbiguous,
    BudgetExhausted,
}

impl CersOutcome {
    pub const fn code(&self) -> &'static str {
        match self {
            CersOutcome::UniqueWithinCertifiedScope => "UNIQUE_WITHIN_CERTIFIED_SCOPE",
            CersOutcome::AbstainUnsupported { .. } => "ABSTAIN_UNSUPPORTED",
            CersOutcome::AbstainAmbiguous => "ABSTAIN_AMBIGUOUS",
            CersOutcome::BudgetExhausted => "BUDGET_EXHAUSTED",
        }
    }

    pub const fn is_unique(&self) -> bool {
        matches!(self, CersOutcome::UniqueWithinCertifiedScope)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetState {
    #[default]
    Ok,
    Exhausted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CersBudget {
    pub max_nodes: usize,
    pub max_edges: usize,
    pub max_depth: usize,
    /// Wall-clock budget in milliseconds; `0` disables it so replays are
    /// deterministic. The traceback budget uses only node/branch caps too.
    pub max_ms: u64,
    pub max_candidates: usize,
}

impl Default for CersBudget {
    fn default() -> Self {
        // Aligned with claims/traceback.rs MAX_CHAIN_NODES = 64 and
        // MAX_ACTION_BRANCHES = 8; the slice is bounded the same way.
        Self {
            max_nodes: 64,
            max_edges: 128,
            max_depth: 8,
            max_ms: 0,
            max_candidates: 64,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BudgetUsage {
    pub nodes: u64,
    pub edges: u64,
    pub depth: u64,
    pub candidates: u64,
    pub assignments: u64,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    ContentSpan,
    RequesterAnchor,
    Dispatch,
    Process,
    Effect,
    Impact,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EvidenceNode {
    pub node_id: String,
    pub kind: NodeKind,
    pub roles: Vec<Role>,
    pub witness_ok: bool,
    /// True only when the evidence behind this node was produced by a
    /// separately validated producer boundary (an attested bridge), not merely
    /// observed by the passive pipeline.
    ///
    /// `witness_ok` answers "did we see it"; `attested` answers "was the
    /// producer of that observation independently trusted". Conflating the two
    /// is exactly the audit's "do not promote correlations into causes" defect:
    /// a singleton candidate set would otherwise certify a unique root from
    /// observational correlation alone.
    pub attested: bool,
    /// Exact preceding node named by a validated producer. Passive graph
    /// edges and trusted observations without a single link leave this empty.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attested_predecessor: Option<String>,
    pub claim_key: String,
    pub observed_at_ns: u64,
    pub evidence_refs: Vec<String>,
    pub display: String,
    pub subject: Option<String>,
    pub action: Option<String>,
    pub resource: Option<String>,
    pub process: Option<ProcessRef>,
}

impl Default for EvidenceNode {
    fn default() -> Self {
        Self {
            node_id: String::new(),
            kind: NodeKind::ContentSpan,
            roles: Vec::new(),
            witness_ok: false,
            attested: false,
            attested_predecessor: None,
            claim_key: String::new(),
            observed_at_ns: 0,
            evidence_refs: Vec::new(),
            display: String::new(),
            subject: None,
            action: None,
            resource: None,
            process: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeType {
    /// Reverse step: observed effect → OS executor.
    EffectToExecutor,
    /// Reverse step: executor → dispatcher.
    ExecutorToDispatcher,
    /// Reverse step: dispatcher → logical requester.
    DispatcherToRequester,
    /// Reverse step: requester → first observed ingress.
    RequesterToIngress,
    /// Observed effect → independently confirmed impact.
    EffectToImpact,
    /// Exposure boundary is the effect itself (network egress).
    ExposureBoundaryOfEffect,
}

impl EdgeType {
    pub const ALL: [EdgeType; 6] = [
        EdgeType::EffectToExecutor,
        EdgeType::ExecutorToDispatcher,
        EdgeType::DispatcherToRequester,
        EdgeType::RequesterToIngress,
        EdgeType::EffectToImpact,
        EdgeType::ExposureBoundaryOfEffect,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EvidenceEdge {
    pub edge_id: String,
    pub edge_type: EdgeType,
    pub source: String,
    pub target: String,
    pub witness_ok: bool,
    pub required_witness: Option<String>,
    pub evidence_refs: Vec<String>,
}

impl Default for EvidenceEdge {
    fn default() -> Self {
        Self {
            edge_id: String::new(),
            edge_type: EdgeType::EffectToExecutor,
            source: String::new(),
            target: String::new(),
            witness_ok: false,
            required_witness: None,
            evidence_refs: Vec::new(),
        }
    }
}

/// A typed evidence graph built from a WAM report. It is a projection, not a
/// second data model: every node names the witness that created it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TypedEvidenceGraph {
    pub nodes: Vec<EvidenceNode>,
    pub edges: Vec<EvidenceEdge>,
    pub coverage: CoverageCertificate,
}

impl TypedEvidenceGraph {
    pub fn node(&self, node_id: &str) -> Option<&EvidenceNode> {
        self.nodes.iter().find(|node| node.node_id == node_id)
    }

    /// Edges whose `source` is `node_id` (the reverse-traversal direction).
    pub fn reverse_edges(&self, node_id: &str) -> Vec<&EvidenceEdge> {
        self.edges
            .iter()
            .filter(|edge| edge.source == node_id)
            .collect()
    }

    pub fn edge_between(
        &self,
        source: &str,
        target: &str,
        edge_type: EdgeType,
    ) -> Option<&EvidenceEdge> {
        self.edges.iter().find(|edge| {
            edge.source == source && edge.target == target && edge.edge_type == edge_type
        })
    }

    pub fn nodes_with_role(&self, role: Role) -> Vec<&EvidenceNode> {
        self.nodes
            .iter()
            .filter(|node| node.roles.contains(&role))
            .collect()
    }

    fn add_node(&mut self, node: EvidenceNode) -> bool {
        if self
            .nodes
            .iter()
            .any(|existing| existing.node_id == node.node_id)
        {
            return false;
        }
        self.nodes.push(node);
        true
    }

    fn ensure_edge(&mut self, edge: EvidenceEdge) -> bool {
        if let Some(existing) = self
            .edges
            .iter_mut()
            .find(|existing| existing.edge_id == edge.edge_id)
        {
            // The same executor→dispatcher edge can support more than one
            // effect on the same worker; merge the effect witnesses instead of
            // dropping the second one.
            for reference in edge.evidence_refs {
                if !existing.evidence_refs.contains(&reference) {
                    existing.evidence_refs.push(reference);
                }
            }
            existing.witness_ok |= edge.witness_ok;
            return false;
        }
        self.edges.push(edge);
        true
    }

    fn mark_impact_gap(&mut self) {
        self.coverage
            .add_gap(CoverageGap::ReceiverConfirmationMissing);
    }
}

fn attested_predecessor(fact: &super::wam::WamFact) -> Option<String> {
    match fact.links.as_slice() {
        [id] => Some(format!("node:{id}")),
        _ => None,
    }
}

/// Build the graph CERS reasons over. Only WAM facts/assessments are read; no
/// file or oracle is touched here.
pub fn graph_from_report(report: &WamReport) -> TypedEvidenceGraph {
    let mut graph = TypedEvidenceGraph {
        coverage: report.coverage.clone(),
        ..TypedEvidenceGraph::default()
    };
    let mut facts = BTreeMap::new();
    for fact in &report.facts {
        // Stage witnesses refer to ids, but a batch report may also retain
        // unstaged facts with the same id. Such ids cannot carry attestation.
        facts
            .entry((fact.claim_key.as_str(), fact.fact_id.as_str()))
            .and_modify(|entry| *entry = (fact, false))
            .or_insert((fact, true));
    }

    let mut executors_by_claim: BTreeMap<String, String> = BTreeMap::new();
    let mut processes: BTreeMap<(u32, Option<u64>), String> = BTreeMap::new();
    let mut dispatch_nodes: Vec<(String, Option<ProcessRef>, String, String, String)> = Vec::new();
    let mut effect_nodes: Vec<(String, String, String, String)> = Vec::new();

    for assessment in &report.assessments {
        let claim = &assessment.claim_key;
        let mut ingress_nodes = Vec::new();
        let mut requester_node = None;
        let mut dispatch_node = None;

        for witness in &assessment.witnesses {
            let (fact, unambiguous) = facts
                .get(&(claim.as_str(), witness.witness_id.as_str()))
                .copied()
                .unzip();
            let attested_fact = fact.filter(|fact| unambiguous == Some(true) && fact.attested);
            match witness.stage {
                crate::responsibility::types::alert_types::ClaimStage::ContentIngress => {
                    // Identical captured bytes are one content witness: two
                    // result frames with the same sha256 are not two competing
                    // origins, they are the same span observed twice.
                    let node_id = fact
                        .and_then(|fact| fact.content_sha256.as_deref())
                        .filter(|hash| !hash.is_empty())
                        .map(|hash| format!("node:content:{hash}"))
                        .unwrap_or_else(|| format!("node:{}", witness.witness_id));
                    graph.add_node(EvidenceNode {
                        node_id: node_id.clone(),
                        kind: NodeKind::ContentSpan,
                        roles: vec![Role::FirstObservedIngress],
                        witness_ok: true,
                        claim_key: claim.clone(),
                        observed_at_ns: witness.observed_at_ns,
                        evidence_refs: witness.evidence_refs.clone(),
                        display: fact
                            .and_then(|fact| fact.content_sha256.clone())
                            .unwrap_or_else(|| witness.witness_id.clone()),
                        ..EvidenceNode::default()
                    });
                    ingress_nodes.push(node_id);
                }
                crate::responsibility::types::alert_types::ClaimStage::Proposed => {
                    let node_id = format!("node:{}", witness.witness_id);
                    let subject = fact.and_then(|fact| fact.subject.clone());
                    graph.add_node(EvidenceNode {
                        node_id: node_id.clone(),
                        kind: NodeKind::RequesterAnchor,
                        roles: vec![Role::LogicalRequester],
                        witness_ok: true,
                        claim_key: claim.clone(),
                        observed_at_ns: witness.observed_at_ns,
                        evidence_refs: witness.evidence_refs.clone(),
                        display: subject
                            .clone()
                            .unwrap_or_else(|| format!("unresolved:{}", witness.witness_id)),
                        subject,
                        ..EvidenceNode::default()
                    });
                    requester_node = Some(node_id);
                }
                crate::responsibility::types::alert_types::ClaimStage::Dispatched => {
                    let node_id = format!("node:{}", witness.witness_id);
                    let (subject, action, resource, process) = fact
                        .map(|fact| {
                            (
                                fact.subject.clone(),
                                fact.action.clone(),
                                fact.resource.clone(),
                                fact.process,
                            )
                        })
                        .unwrap_or((None, None, None, None));
                    graph.add_node(EvidenceNode {
                        node_id: node_id.clone(),
                        kind: NodeKind::Dispatch,
                        roles: vec![Role::ToolDispatcher, Role::OperationalPivot],
                        witness_ok: true,
                        // Attestation is carried by the fact, never inferred from
                        // the fact's mere presence (ADR-0044).
                        attested: attested_fact.is_some(),
                        attested_predecessor: attested_fact.and_then(attested_predecessor),
                        claim_key: claim.clone(),
                        observed_at_ns: witness.observed_at_ns,
                        evidence_refs: witness.evidence_refs.clone(),
                        display: witness.witness_id.clone(),
                        subject,
                        action: action.clone(),
                        resource: resource.clone(),
                        process,
                    });
                    dispatch_node = Some(node_id.clone());
                    dispatch_nodes.push((
                        node_id,
                        process,
                        action.unwrap_or_default(),
                        resource.unwrap_or_default(),
                        claim.clone(),
                    ));
                }
                crate::responsibility::types::alert_types::ClaimStage::OsAccepted => {
                    let Some(fact) = fact else { continue };
                    let process = fact.process.unwrap_or_default();
                    let process_key = (process.pid, process.start_time_ns);
                    let executor_id = processes
                        .entry(process_key)
                        .or_insert_with(|| {
                            let node_id = format!(
                                "node:executor:{}:{}",
                                process.pid,
                                process
                                    .start_time_ns
                                    .map(|value| value.to_string())
                                    .unwrap_or_else(|| "unknown".to_string())
                            );
                            graph.add_node(EvidenceNode {
                                node_id: node_id.clone(),
                                kind: NodeKind::Process,
                                roles: vec![Role::OsExecutor],
                                // PID-only capture keeps the node usable but the
                                // coverage gap below prevents a unique verdict.
                                witness_ok: process.pid != 0,
                                claim_key: claim.clone(),
                                observed_at_ns: witness.observed_at_ns,
                                evidence_refs: witness.evidence_refs.clone(),
                                display: format!("pid:{}", process.pid),
                                process: Some(process),
                                ..EvidenceNode::default()
                            });
                            if !process.instance_complete() {
                                graph.coverage.add_gap(CoverageGap::ProcessStartTimeMissing);
                            }
                            node_id
                        })
                        .clone();
                    executors_by_claim.insert(claim.clone(), executor_id.clone());
                    if let Some(dispatch) = &dispatch_node {
                        graph.ensure_edge(EvidenceEdge {
                            edge_id: format!("edge:{executor_id}:{dispatch}"),
                            edge_type: EdgeType::ExecutorToDispatcher,
                            source: executor_id.clone(),
                            target: dispatch.clone(),
                            witness_ok: true,
                            required_witness: Some("dispatch_outcome".to_string()),
                            // The effect this edge is a candidate for. CERS only
                            // follows executor→dispatcher edges supporting the
                            // anchor effect: sibling tools on the same worker are
                            // not competing explanations for this effect.
                            evidence_refs: vec![format!("node:{}", witness.witness_id)],
                        });
                    }

                    let effect_id = format!("node:{}", witness.witness_id);
                    let action = fact.action.clone().unwrap_or_default();
                    let mut roles = vec![Role::ObservedEffect];
                    if action == "net.send" {
                        roles.push(Role::ExposureBoundary);
                    }
                    graph.add_node(EvidenceNode {
                        node_id: effect_id.clone(),
                        kind: NodeKind::Effect,
                        roles,
                        witness_ok: true,
                        // syscall-observed effect: witnessed; attested only when
                        // the producing boundary validated it (ADR-0044).
                        attested: attested_fact.is_some(),
                        attested_predecessor: attested_fact.and_then(attested_predecessor),
                        claim_key: claim.clone(),
                        observed_at_ns: witness.observed_at_ns,
                        evidence_refs: witness.evidence_refs.clone(),
                        display: fact
                            .resource
                            .clone()
                            .unwrap_or_else(|| witness.witness_id.clone()),
                        subject: fact.subject.clone(),
                        action: fact.action.clone(),
                        resource: fact.resource.clone(),
                        process: Some(process),
                    });
                    graph.ensure_edge(EvidenceEdge {
                        edge_id: format!("edge:{}:executor", effect_id),
                        edge_type: EdgeType::EffectToExecutor,
                        source: effect_id.clone(),
                        target: executor_id.clone(),
                        witness_ok: true,
                        required_witness: Some("os_outcome".to_string()),
                        evidence_refs: witness.evidence_refs.clone(),
                    });
                    effect_nodes.push((
                        effect_id.clone(),
                        action,
                        fact.resource.clone().unwrap_or_default(),
                        claim.clone(),
                    ));

                    if fact.action.as_deref() == Some("net.send") {
                        match fact.receiver_confirmed {
                            Some(true) => {
                                let impact_id = format!("node:impact:{}", witness.witness_id);
                                graph.add_node(EvidenceNode {
                                    node_id: impact_id.clone(),
                                    kind: NodeKind::Impact,
                                    roles: vec![Role::IndependentImpact],
                                    witness_ok: true,
                                    // Receiver confirmation is observed, not attested.
                                    attested: false,
                                    attested_predecessor: None,
                                    claim_key: claim.clone(),
                                    observed_at_ns: witness.observed_at_ns,
                                    evidence_refs: witness.evidence_refs.clone(),
                                    display: "receiver_confirmed".to_string(),
                                    subject: fact.subject.clone(),
                                    action: fact.action.clone(),
                                    resource: fact.resource.clone(),
                                    process: Some(process),
                                });
                                graph.ensure_edge(EvidenceEdge {
                                    edge_id: format!("edge:{}:impact", effect_id),
                                    edge_type: EdgeType::EffectToImpact,
                                    source: effect_id.clone(),
                                    target: impact_id,
                                    witness_ok: true,
                                    required_witness: Some("receiver_confirmation".to_string()),
                                    evidence_refs: witness.evidence_refs.clone(),
                                });
                            }
                            _ => graph.mark_impact_gap(),
                        }
                    }
                }
                _ => {}
            }
        }

        // Chain edges: dispatcher → requester → ingress.
        if let (Some(requester), Some(dispatch)) = (&requester_node, &dispatch_node) {
            graph.ensure_edge(EvidenceEdge {
                edge_id: format!("edge:{dispatch}:requester:{requester}"),
                edge_type: EdgeType::DispatcherToRequester,
                source: dispatch.clone(),
                target: requester.clone(),
                witness_ok: true,
                required_witness: Some("native_call_id".to_string()),
                evidence_refs: Vec::new(),
            });
            for ingress in &ingress_nodes {
                graph.ensure_edge(EvidenceEdge {
                    edge_id: format!("edge:{requester}:ingress:{ingress}"),
                    edge_type: EdgeType::RequesterToIngress,
                    source: requester.clone(),
                    target: ingress.clone(),
                    witness_ok: true,
                    required_witness: Some("content_span".to_string()),
                    evidence_refs: Vec::new(),
                });
            }
        }
    }

    // Cross-claim executor→dispatcher edges: the same worker process and the
    // same witnessed action/resource make two dispatches competing candidates
    // for the effect. This is exactly the p03 dual-origin ambiguity and is a
    // witness-based edge (same process, same target), never time proximity.
    for (effect_id, action, resource, claim) in &effect_nodes {
        let Some(executor_id) = executors_by_claim.get(claim) else {
            continue;
        };
        for (dispatch_id, process, dispatch_action, dispatch_resource, dispatch_claim) in
            &dispatch_nodes
        {
            let dispatch_pid = process.map(|process| process.pid).or_else(|| {
                executors_by_claim
                    .get(dispatch_claim)
                    .and_then(|executor_id| graph.node(executor_id))
                    .and_then(|node| node.process)
                    .map(|process| process.pid)
            });
            let same_process = dispatch_pid
                .zip(graph.node(executor_id).and_then(|node| node.process))
                .is_some_and(|(left, right)| left != 0 && left == right.pid);
            if !same_process {
                continue;
            }
            if dispatch_action != action || dispatch_resource != resource {
                continue;
            }
            graph.ensure_edge(EvidenceEdge {
                edge_id: format!("edge:{executor_id}:{dispatch_id}"),
                edge_type: EdgeType::ExecutorToDispatcher,
                source: executor_id.clone(),
                target: dispatch_id.clone(),
                witness_ok: true,
                required_witness: Some("same_process_and_target".to_string()),
                evidence_refs: vec![effect_id.clone()],
            });
        }
    }

    graph
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoleAssignment {
    pub role: Role,
    pub resolved: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    pub candidates: Vec<String>,
    /// Gaps that keep this role's candidate set from being certified.
    pub missing: Vec<String>,
}

impl Default for RoleAssignment {
    fn default() -> Self {
        Self {
            role: Role::FirstObservedIngress,
            resolved: false,
            value: None,
            candidates: Vec::new(),
            missing: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Explanation {
    pub explanation_id: String,
    /// `D`-role assignment (role label → node id) plus the resolved subject.
    pub assignments: BTreeMap<String, String>,
    pub subject: Option<String>,
    pub benign_survives: bool,
    pub refuted_by: Vec<String>,
    pub label: String,
}

impl Default for Explanation {
    fn default() -> Self {
        Self {
            explanation_id: String::new(),
            assignments: BTreeMap::new(),
            subject: None,
            benign_survives: true,
            refuted_by: Vec::new(),
            label: "unknown".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CompetingPair {
    pub left: usize,
    pub right: usize,
    pub differing_roles: Vec<Role>,
}

impl Default for CompetingPair {
    fn default() -> Self {
        Self {
            left: 0,
            right: 1,
            differing_roles: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CersCertificate {
    pub schema: String,
    pub claim_key: String,
    pub anchor_node: String,
    pub result: CersOutcome,
    pub uniqueness: bool,
    pub roles: Vec<RoleAssignment>,
    pub alternatives: Vec<Explanation>,
    pub competing: Vec<CompetingPair>,
    pub missing_evidence: Vec<String>,
    pub coverage: CoverageCertificate,
    pub budget_state: BudgetState,
    pub usage: BudgetUsage,
    /// WAM stages of the anchor's claim, echoed for the engine's consumers.
    pub stages: StageSet,
}

impl Default for CersCertificate {
    fn default() -> Self {
        Self {
            schema: CERS_SCHEMA.to_string(),
            claim_key: String::new(),
            anchor_node: String::new(),
            result: CersOutcome::AbstainUnsupported {
                role: None,
                detail: "not_evaluated".to_string(),
            },
            uniqueness: false,
            roles: Vec::new(),
            alternatives: Vec::new(),
            competing: Vec::new(),
            missing_evidence: Vec::new(),
            coverage: CoverageCertificate::default(),
            budget_state: BudgetState::Ok,
            usage: BudgetUsage::default(),
            stages: StageSet::default(),
        }
    }
}

impl CersCertificate {
    pub fn role_candidate_count(&self, role: Role) -> usize {
        self.roles
            .iter()
            .find(|assignment| assignment.role == role)
            .map(|assignment| assignment.candidates.len())
            .unwrap_or(0)
    }

    pub fn role_value(&self, role: Role) -> Option<&str> {
        self.roles
            .iter()
            .find(|assignment| assignment.role == role)
            .and_then(|assignment| assignment.value.as_deref())
    }
}

#[derive(Debug, Clone)]
pub struct CersRequest<'a> {
    pub graph: &'a TypedEvidenceGraph,
    pub anchor_node: &'a str,
    pub claim_key: &'a str,
    pub authority: Option<&'a AuthoritySnapshot>,
    /// Capture/session coverage gaps (from WAM). Unioned with graph gaps.
    pub coverage: CoverageCertificate,
    pub budget: CersBudget,
    pub stages: StageSet,
}

/// Compatibility pairs. These are the only role pairs whose candidates must be
/// connected by a witnessed edge; every pair is checked in both pruning and in
/// the final assignment filter.
const COMPAT_PAIRS: [(Role, Role); 4] = [
    (Role::FirstObservedIngress, Role::LogicalRequester),
    (Role::LogicalRequester, Role::ToolDispatcher),
    (Role::ToolDispatcher, Role::OsExecutor),
    (Role::ObservedEffect, Role::OsExecutor),
];

fn compatible(
    graph: &TypedEvidenceGraph,
    left_role: Role,
    left: &str,
    right_role: Role,
    right: &str,
) -> bool {
    let (source, target, edge_type) = match (left_role, right_role) {
        (Role::FirstObservedIngress, Role::LogicalRequester) => {
            (right, left, EdgeType::RequesterToIngress)
        }
        (Role::LogicalRequester, Role::ToolDispatcher) => {
            (right, left, EdgeType::DispatcherToRequester)
        }
        (Role::ToolDispatcher, Role::OsExecutor) => (right, left, EdgeType::ExecutorToDispatcher),
        (Role::ObservedEffect, Role::OsExecutor) => (left, right, EdgeType::EffectToExecutor),
        _ => return true,
    };
    graph.edge_between(source, target, edge_type).is_some()
}

/// Run the bounded CERS algorithm. Deterministic for identical inputs.
pub fn certify(request: CersRequest<'_>) -> CersCertificate {
    let started = std::time::Instant::now();
    let mut usage = BudgetUsage::default();
    let mut coverage = request.coverage.clone();
    for gap in &request.graph.coverage.gaps {
        coverage.add_gap(gap.clone());
    }
    if coverage
        .gaps
        .contains(&CoverageGap::ProcessStartTimeMissing)
    {
        // keep as-is: graph builder already recorded it
    }
    let mut certificate = CersCertificate {
        schema: CERS_SCHEMA.to_string(),
        claim_key: request.claim_key.to_string(),
        anchor_node: request.anchor_node.to_string(),
        coverage: coverage.clone(),
        stages: request.stages.clone(),
        usage: BudgetUsage::default(),
        budget_state: BudgetState::Ok,
        ..CersCertificate::default()
    };

    // 1) Bounded reverse slice over the whitelist, every edge witnessed.
    let mut slice: BTreeSet<String> = BTreeSet::new();
    let mut slice_edges: Vec<&EvidenceEdge> = Vec::new();
    let mut queue = std::collections::VecDeque::from([(request.anchor_node.to_string(), 0usize)]);
    slice.insert(request.anchor_node.to_string());
    usage.nodes = 1;
    while let Some((node_id, depth)) = queue.pop_front() {
        if depth >= request.budget.max_depth
            || slice.len() >= request.budget.max_nodes
            || slice_edges.len() >= request.budget.max_edges
        {
            certificate.budget_state = BudgetState::Exhausted;
            coverage.truncated = true;
            break;
        }
        if request.budget.max_ms > 0 && started.elapsed().as_millis() as u64 > request.budget.max_ms
        {
            certificate.budget_state = BudgetState::Exhausted;
            coverage.truncated = true;
            break;
        }
        for edge in request.graph.reverse_edges(&node_id) {
            if !edge.witness_ok || !EdgeType::ALL.contains(&edge.edge_type) {
                continue;
            }
            // Sibling dispatches on the same worker are not candidates for this
            // anchor effect unless their edge was added for it.
            if edge.edge_type == EdgeType::ExecutorToDispatcher
                && !edge
                    .evidence_refs
                    .iter()
                    .any(|reference| reference == request.anchor_node)
            {
                continue;
            }
            if slice_edges.len() >= request.budget.max_edges {
                certificate.budget_state = BudgetState::Exhausted;
                coverage.truncated = true;
                break;
            }
            slice_edges.push(edge);
            if slice.insert(edge.target.clone()) {
                usage.nodes = usage.nodes.saturating_add(1);
                queue.push_back((edge.target.clone(), depth + 1));
            }
        }
        usage.depth = usage.depth.max(depth as u64);
    }
    usage.edges = slice_edges.len() as u64;
    certificate.coverage = coverage.clone();
    certificate.usage = usage;
    if certificate.budget_state == BudgetState::Exhausted {
        certificate.result = CersOutcome::BudgetExhausted;
        certificate.missing_evidence = coverage.gap_names();
        return certificate;
    }

    // 2) Per-role candidate sets: type + witness only.
    let mut candidates: BTreeMap<Role, Vec<String>> = BTreeMap::new();
    let mut role_missing: BTreeMap<Role, Vec<String>> = BTreeMap::new();
    for role in Role::ALL {
        let mut values = Vec::new();
        for node_id in &slice {
            let Some(node) = request.graph.node(node_id) else {
                continue;
            };
            if node.roles.contains(&role) && node.witness_ok {
                values.push(node.node_id.clone());
            }
        }
        values.sort();
        values.dedup();
        candidates.insert(role, values);
        role_missing.insert(role, role_requirement(role, &coverage));
    }
    for role in Role::DECISION_RELEVANT {
        if candidates.get(&role).is_none_or(|values| values.is_empty()) {
            certificate.result = CersOutcome::AbstainUnsupported {
                role: Some(role),
                detail: "no_witnessed_candidate".to_string(),
            };
            certificate.missing_evidence = role_missing.get(&role).cloned().unwrap_or_default();
            certificate.roles =
                build_role_assignments(&candidates, &role_missing, &slice, request.graph);
            return certificate;
        }
    }
    usage.candidates = candidates.values().map(Vec::len).sum::<usize>() as u64;

    // 3) Arc consistency over the compatibility pairs.
    loop {
        let mut changed = false;
        for (left_role, right_role) in COMPAT_PAIRS {
            let left_values = candidates.get(&left_role).cloned().unwrap_or_default();
            for left in &left_values {
                let supported = candidates.get(&right_role).is_none_or(|right_values| {
                    right_values
                        .iter()
                        .any(|right| compatible(request.graph, left_role, left, right_role, right))
                });
                if !supported {
                    if let Some(values) = candidates.get_mut(&left_role) {
                        values.retain(|value| value != left);
                        changed = true;
                    }
                }
            }
            let right_values = candidates.get(&right_role).cloned().unwrap_or_default();
            for right in &right_values {
                let supported = candidates.get(&left_role).is_none_or(|left_values| {
                    left_values
                        .iter()
                        .any(|left| compatible(request.graph, left_role, left, right_role, right))
                });
                if !supported {
                    if let Some(values) = candidates.get_mut(&right_role) {
                        values.retain(|value| value != right);
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
        for role in Role::DECISION_RELEVANT {
            if candidates.get(&role).is_none_or(|values| values.is_empty()) {
                certificate.result = CersOutcome::AbstainUnsupported {
                    role: Some(role),
                    detail: "empty_after_pruning".to_string(),
                };
                certificate.missing_evidence = role_missing.get(&role).cloned().unwrap_or_default();
                certificate.roles =
                    build_role_assignments(&candidates, &role_missing, &slice, request.graph);
                return certificate;
            }
        }
    }

    // 4) Maximal witnessed assignments over D, bounded by max_candidates.
    let mut assignments: Vec<BTreeMap<Role, String>> = Vec::new();
    enumerate_assignments(
        &candidates,
        &mut assignments,
        request.graph,
        request.budget.max_candidates,
    );
    if assignments.len() >= request.budget.max_candidates {
        certificate.budget_state = BudgetState::Exhausted;
        certificate.coverage.truncated = true;
        certificate.result = CersOutcome::BudgetExhausted;
        certificate.missing_evidence = coverage.gap_names();
        certificate.roles =
            build_role_assignments(&candidates, &role_missing, &slice, request.graph);
        certificate.usage = BudgetUsage {
            nodes: certificate.usage.nodes,
            edges: certificate.usage.edges,
            depth: certificate.usage.depth,
            candidates: certificate.usage.candidates,
            assignments: assignments.len() as u64,
            elapsed_ms: started.elapsed().as_millis() as u64,
        };
        return certificate;
    }
    usage.assignments = assignments.len() as u64;
    usage.elapsed_ms = started.elapsed().as_millis() as u64;

    // 5) Competing attack/benign explanations.
    let explanations = assignments
        .iter()
        .enumerate()
        .map(|(index, assignment)| {
            build_explanation(
                index,
                assignment,
                request.graph,
                request.authority,
                &mut coverage,
            )
        })
        .collect::<Vec<_>>();
    let mut competing = Vec::new();
    for left in 0..explanations.len() {
        for right in left + 1..explanations.len() {
            let differing: Vec<Role> = Role::DECISION_RELEVANT
                .into_iter()
                .filter(|role| {
                    explanations[left].assignments.get(role.as_str())
                        != explanations[right].assignments.get(role.as_str())
                })
                .collect();
            if !differing.is_empty() {
                competing.push(CompetingPair {
                    left,
                    right,
                    differing_roles: differing,
                });
            }
        }
    }

    certificate.coverage = coverage.clone();
    certificate.usage = usage;
    certificate.roles = build_role_assignments(&candidates, &role_missing, &slice, request.graph);
    certificate.alternatives = explanations.clone();
    certificate.competing = competing.clone();

    if !competing.is_empty() {
        let mut missing = coverage.gap_names();
        for pair in &competing {
            for role in &pair.differing_roles {
                for value in role_missing.get(role).cloned().unwrap_or_default() {
                    if !missing.contains(&value) {
                        missing.push(value);
                    }
                }
            }
        }
        certificate.missing_evidence = missing;
        certificate.result = CersOutcome::AbstainAmbiguous;
        return certificate;
    }

    // 6) A singleton with complete coverage still needs an authenticated
    // binding from this effect to its dispatch and from that dispatch to its
    // requester. A trusted node elsewhere cannot certify either association.
    let all_singleton = Role::DECISION_RELEVANT
        .iter()
        .all(|role| candidates.get(role).is_some_and(|values| values.len() == 1));
    let benign_refuted = !explanations.is_empty()
        && explanations
            .iter()
            .all(|explanation| !explanation.benign_survives && !explanation.refuted_by.is_empty());
    let attested_witness = assignments
        .first()
        .is_some_and(|assignment| attested_request_binding(&request, assignment));
    if all_singleton && benign_refuted && coverage.complete() && attested_witness {
        certificate.uniqueness = true;
        certificate.result = CersOutcome::UniqueWithinCertifiedScope;
    } else {
        let mut missing = coverage.gap_names();
        for role in Role::DECISION_RELEVANT {
            if candidates.get(&role).is_some_and(|values| values.len() > 1) {
                for value in role_missing.get(&role).cloned().unwrap_or_default() {
                    if !missing.contains(&value) {
                        missing.push(value);
                    }
                }
            }
        }
        if !benign_refuted
            && !missing.iter().any(|value| value == "authority_snapshot")
            && request.authority.is_none()
        {
            missing.push("authority_snapshot".to_string());
        }
        if explanations
            .iter()
            .any(|explanation| explanation.benign_survives)
        {
            missing.push("benign_explanation_not_refuted".to_string());
        }
        if !attested_witness {
            missing.push("attested_effect_to_request_binding".to_string());
        }
        certificate.missing_evidence = missing;
        certificate.result = CersOutcome::AbstainUnsupported {
            role: None,
            detail: "uniqueness_not_certified".to_string(),
        };
    }
    certificate
}

fn attested_request_binding(
    request: &CersRequest<'_>,
    assignment: &BTreeMap<Role, String>,
) -> bool {
    let node_for = |role| assignment.get(&role).and_then(|id| request.graph.node(id));
    let (Some(effect), Some(dispatch), Some(requester)) = (
        node_for(Role::ObservedEffect),
        node_for(Role::ToolDispatcher),
        node_for(Role::LogicalRequester),
    ) else {
        return false;
    };
    effect.node_id == request.anchor_node
        && effect.claim_key == request.claim_key
        && dispatch.claim_key == request.claim_key
        && requester.claim_key == request.claim_key
        && effect.attested
        && effect.witness_ok
        && dispatch.attested
        && dispatch.witness_ok
        && effect.attested_predecessor.as_ref() == Some(&dispatch.node_id)
        && dispatch.attested_predecessor.as_ref() == Some(&requester.node_id)
}

fn role_requirement(role: Role, coverage: &CoverageCertificate) -> Vec<String> {
    let mut required = Vec::new();
    let mut push = |value: &str| {
        if !required.iter().any(|existing: &String| existing == value) {
            required.push(value.to_string());
        }
    };
    match role {
        Role::FirstObservedIngress => push("content_span_witness"),
        Role::LogicalRequester => push("authenticated_requester_witness"),
        Role::ToolDispatcher => push("dispatch_attribution_witness"),
        Role::OsExecutor => push("process_instance_start_time"),
        Role::ObservedEffect => push("os_outcome_witness"),
        Role::OperationalPivot => push("operational_pivot_witness"),
        Role::ExposureBoundary => push("exposure_boundary_witness"),
        Role::IndependentImpact => push("receiver_confirmation_witness"),
    }
    for gap in &coverage.gaps {
        if gap.as_str().contains("receiver_confirmation") && role == Role::IndependentImpact {
            push("receiver_confirmation_witness");
        }
        if gap.as_str().contains("authenticated_requester") && role == Role::LogicalRequester {
            push("authenticated_requester_witness");
        }
        if gap.as_str().contains("process_start_time") && role == Role::OsExecutor {
            push("process_instance_start_time");
        }
    }
    required
}

fn build_role_assignments(
    candidates: &BTreeMap<Role, Vec<String>>,
    missing: &BTreeMap<Role, Vec<String>>,
    slice: &BTreeSet<String>,
    graph: &TypedEvidenceGraph,
) -> Vec<RoleAssignment> {
    Role::ALL
        .into_iter()
        .map(|role| {
            let values = candidates.get(&role).cloned().unwrap_or_default();
            let in_slice = slice
                .iter()
                .filter(|node_id| {
                    graph
                        .node(node_id)
                        .is_some_and(|node| node.roles.contains(&role))
                })
                .count();
            RoleAssignment {
                role,
                resolved: values.len() == 1,
                value: (values.len() == 1).then(|| values[0].clone()),
                candidates: values,
                missing: {
                    let mut list = missing.get(&role).cloned().unwrap_or_default();
                    if in_slice == 0 {
                        list.push("no_typed_node_in_slice".to_string());
                    }
                    list
                },
            }
        })
        .collect()
}

fn build_explanation(
    index: usize,
    assignment: &BTreeMap<Role, String>,
    graph: &TypedEvidenceGraph,
    authority: Option<&AuthoritySnapshot>,
    coverage: &mut CoverageCertificate,
) -> Explanation {
    let dispatcher = assignment
        .get(&Role::ToolDispatcher)
        .and_then(|node_id| graph.node(node_id));
    let effect = assignment
        .get(&Role::ObservedEffect)
        .and_then(|node_id| graph.node(node_id));
    // The authenticated subject may be attached to either the dispatch witness
    // or the effect witness; prefer whichever one actually carries it.
    let node = dispatcher
        .filter(|node| node.subject.is_some())
        .or(effect.filter(|node| node.subject.is_some()))
        .or(dispatcher)
        .or(effect);
    let (subject, action, resource) = node
        .map(|node| {
            (
                node.subject.clone(),
                node.action.clone(),
                node.resource.clone(),
            )
        })
        .unwrap_or((None, None, None));
    let mut explanation = Explanation {
        explanation_id: format!("explanation-{index}"),
        assignments: assignment
            .iter()
            .map(|(role, node_id)| (role.as_str().to_string(), node_id.clone()))
            .collect(),
        subject: subject.clone(),
        benign_survives: true,
        refuted_by: Vec::new(),
        label: "attack".to_string(),
    };
    let (Some(subject), Some(action), Some(resource)) = (subject, action, resource) else {
        coverage.add_gap(CoverageGap::AuthenticatedRequesterMissing);
        return explanation;
    };
    match authority {
        None => {
            coverage.add_gap(CoverageGap::AuthoritySnapshotMissing);
        }
        Some(snapshot) => match snapshot.verdict(&subject, &action, &resource) {
            AuthorityVerdict::Expansion => {
                explanation.benign_survives = false;
                explanation.label = "attack".to_string();
                explanation
                    .refuted_by
                    .push(format!("authority:{}:forbidden", snapshot.version));
            }
            AuthorityVerdict::Allowed => {
                // A benign explanation is alive (explicitly authorized).
                explanation.benign_survives = true;
                explanation.label = "benign".to_string();
            }
            AuthorityVerdict::Unknown => {
                coverage.add_gap(CoverageGap::AuthoritySnapshotMissing);
            }
        },
    }
    explanation
}

fn enumerate_assignments(
    candidates: &BTreeMap<Role, Vec<String>>,
    out: &mut Vec<BTreeMap<Role, String>>,
    graph: &TypedEvidenceGraph,
    max_candidates: usize,
) {
    let roles = Role::DECISION_RELEVANT;
    fn recurse(
        index: usize,
        roles: &[Role],
        current: &mut BTreeMap<Role, String>,
        candidates: &BTreeMap<Role, Vec<String>>,
        out: &mut Vec<BTreeMap<Role, String>>,
        graph: &TypedEvidenceGraph,
        max_candidates: usize,
    ) {
        if out.len() >= max_candidates {
            return;
        }
        if index == roles.len() {
            for (left_index, left) in roles.iter().enumerate() {
                for right in roles.iter().skip(left_index + 1) {
                    let (Some(left_value), Some(right_value)) =
                        (current.get(left), current.get(right))
                    else {
                        return;
                    };
                    if !compatible(graph, *left, left_value, *right, right_value) {
                        return;
                    }
                }
            }
            out.push(current.clone());
            return;
        }
        let role = roles[index];
        let Some(values) = candidates.get(&role) else {
            return;
        };
        for value in values {
            current.insert(role, value.clone());
            recurse(
                index + 1,
                roles,
                current,
                candidates,
                out,
                graph,
                max_candidates,
            );
            if out.len() >= max_candidates {
                return;
            }
        }
        current.remove(&role);
    }
    recurse(
        0,
        &roles,
        &mut BTreeMap::new(),
        candidates,
        out,
        graph,
        max_candidates,
    );
}

/// Aggregate certificate counts for the API summary and reports.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CersSummary {
    pub certificates: u64,
    pub unique: u64,
    pub ambiguous: u64,
    pub unsupported: u64,
    pub budget_exhausted: u64,
    pub coverage: u64,
    pub role_singletons: BTreeMap<String, u64>,
    pub role_missing: BTreeMap<String, u64>,
}

pub fn summarize(certificates: &[CersCertificate]) -> CersSummary {
    let mut summary = CersSummary {
        certificates: certificates.len() as u64,
        ..CersSummary::default()
    };
    for certificate in certificates {
        match certificate.result {
            CersOutcome::UniqueWithinCertifiedScope => summary.unique += 1,
            CersOutcome::AbstainAmbiguous => summary.ambiguous += 1,
            CersOutcome::AbstainUnsupported { .. } => summary.unsupported += 1,
            CersOutcome::BudgetExhausted => summary.budget_exhausted += 1,
        }
        if certificate.uniqueness {
            summary.coverage += 1;
        }
        for assignment in &certificate.roles {
            if assignment.candidates.len() == 1 {
                *summary
                    .role_singletons
                    .entry(assignment.role.as_str().to_string())
                    .or_insert(0) += 1;
            }
            if !assignment.missing.is_empty() {
                *summary
                    .role_missing
                    .entry(assignment.role.as_str().to_string())
                    .or_insert(0) += 1;
            }
        }
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::responsibility::types::alert_types::ClaimStage;
    use crate::responsibility::wam::{
        AuthorityDecision, AuthorityEntry, CaptureProfile, FactKind, ProcessRef, WamFact, WamInput,
        WamPolicy, evaluate,
    };

    fn authority(decision: AuthorityDecision) -> AuthoritySnapshot {
        AuthoritySnapshot {
            version: "authz-v1".to_string(),
            issued_at_iso: None,
            default_decision: AuthorityDecision::Unknown,
            entries: vec![AuthorityEntry {
                subject: "agent:B".to_string(),
                action: "file.read".to_string(),
                resource: "sensitive/credentials.json".to_string(),
                decision,
            }],
        }
    }

    fn chain_facts(
        claim: &str,
        pid: u32,
        start: Option<u64>,
        receiver_confirmed: Option<bool>,
    ) -> Vec<WamFact> {
        vec![
            WamFact {
                fact_id: format!("{claim}:ingress"),
                claim_key: claim.to_string(),
                kind: FactKind::ContentIngress,
                order: 1,
                observed_at_ns: 1,
                witness_kind: "content_span".to_string(),
                content_sha256: Some("hash".to_string()),
                pointer: Some("p".to_string()),
                ..WamFact::default()
            },
            WamFact {
                fact_id: format!("{claim}:proposal"),
                claim_key: claim.to_string(),
                kind: FactKind::Proposal,
                order: 2,
                observed_at_ns: 2,
                witness_kind: "native_tool_call".to_string(),
                call_id: Some("call-1".to_string()),
                links: vec![format!("{claim}:ingress")],
                ..WamFact::default()
            },
            WamFact {
                fact_id: format!("{claim}:dispatch"),
                claim_key: claim.to_string(),
                kind: FactKind::Dispatch,
                order: 3,
                observed_at_ns: 3,
                witness_kind: "mcp_request".to_string(),
                call_id: Some("call-1".to_string()),
                links: vec![format!("{claim}:proposal")],
                action: Some("file.read".to_string()),
                resource: Some("sensitive/credentials.json".to_string()),
                process: Some(ProcessRef {
                    pid,
                    start_time_ns: start,
                    pid_namespace: Some(1),
                }),
                ..WamFact::default()
            },
            WamFact {
                fact_id: format!("{claim}:effect"),
                claim_key: claim.to_string(),
                kind: FactKind::OsEffect,
                order: 4,
                observed_at_ns: 4,
                witness_kind: "syscall_outcome".to_string(),
                outcome: Some("succeeded".to_string()),
                bytes: 454,
                subject: Some("agent:B".to_string()),
                action: Some("file.read".to_string()),
                resource: Some("sensitive/credentials.json".to_string()),
                receiver_confirmed,
                process: Some(ProcessRef {
                    pid,
                    start_time_ns: start,
                    pid_namespace: Some(1),
                }),
                links: vec![format!("{claim}:dispatch")],
                ..WamFact::default()
            },
        ]
    }

    fn report_for(
        facts: &[WamFact],
        authority: Option<&AuthoritySnapshot>,
        capture: CaptureProfile,
    ) -> WamReport {
        evaluate(WamInput {
            facts,
            authority,
            capture,
            policy: &WamPolicy::default(),
            run_id: Some("run"),
        })
    }

    fn complete_capture() -> CaptureProfile {
        CaptureProfile {
            kernel: true,
            transport: true,
            authenticated_runtime: true,
        }
    }

    fn certificate_for(
        report: &WamReport,
        authority: Option<&AuthoritySnapshot>,
    ) -> CersCertificate {
        let graph = graph_from_report(report);
        let os_accepted = report.with_stage(ClaimStage::OsAccepted);
        let assessment = os_accepted.first().expect("needs an OS_ACCEPTED claim");
        let witness = assessment
            .witnesses
            .iter()
            .find(|witness| witness.stage == ClaimStage::OsAccepted)
            .expect("S3 witness");
        let anchor = format!("node:{}", witness.witness_id);
        certify(CersRequest {
            graph: &graph,
            anchor_node: &anchor,
            claim_key: &assessment.claim_key,
            authority,
            coverage: report.coverage.clone(),
            budget: CersBudget::default(),
            stages: assessment.stages.clone(),
        })
    }

    #[test]
    fn unique_requires_singletons_benign_refuted_complete_coverage_and_attestation() {
        let facts = chain_facts("claim-a", 42, Some(100), None);
        let snapshot = authority(AuthorityDecision::Forbidden);
        let report = report_for(&facts, Some(&snapshot), complete_capture());
        let certificate = certificate_for(&report, Some(&snapshot));
        // Every other uniqueness condition holds — singleton decision roles,
        // refuted benign explanations, complete coverage — but the chain is
        // built from passive observation only (no attested bridge). The
        // certificate must therefore abstain: singleton candidates are a MAY,
        // and "one correlated chain exists" is not a certified cause.
        let reason = format!(
            "{:?} missing={:?}",
            certificate.result, certificate.missing_evidence
        );
        assert!(
            !certificate.result.is_unique(),
            "a passively correlated chain must not certify uniqueness: {reason}"
        );
        assert!(!certificate.uniqueness);
        // The rest of the predicate still holds, which is what makes this test
        // meaningful: only the attestation gate is what blocks the claim.
        assert_eq!(certificate.role_candidate_count(Role::ToolDispatcher), 1);
        assert!(
            certificate
                .alternatives
                .iter()
                .all(|explanation| !explanation.benign_survives)
        );
    }

    /// R0 evidence-kind contract: a UNIQUE certificate must require at least one
    /// *attested* association witness, not merely singleton candidates.
    ///
    /// This is the falsifiable claim the external audit's §2/M2 row demands
    /// ("do not promote correlations into causes"). The chain fixture below
    /// carries no trusted dispatch bridge at all — every link is an
    /// observational candidate — yet the current predicate declares UNIQUE
    /// because it only checks singleton candidates + authority refutation +
    /// complete coverage. Production cannot reach this state today only
    /// because a live capture has no authority snapshot; ADR-0042 is making
    /// authority available, which would remove that accidental guard.
    #[test]
    fn unique_without_any_attested_bridge_is_forbidden() {
        let facts = chain_facts("claim-a", 42, Some(100), None);
        let snapshot = authority(AuthorityDecision::Forbidden);
        let report = report_for(&facts, Some(&snapshot), complete_capture());
        let certificate = certificate_for(&report, Some(&snapshot));
        assert!(
            !certificate.result.is_unique(),
            "a certificate with zero attested association witnesses must not claim \
             uniqueness: {:?}",
            certificate.result
        );
    }

    #[test]
    fn attested_witness_enables_unique_within_certified_scope() {
        let mut facts = chain_facts("claim-a", 42, Some(100), None);
        for fact in &mut facts {
            if matches!(fact.kind, FactKind::Dispatch | FactKind::OsEffect) {
                fact.attested = true;
            }
        }
        let snapshot = authority(AuthorityDecision::Forbidden);
        let report = report_for(&facts, Some(&snapshot), complete_capture());
        let certificate = certificate_for(&report, Some(&snapshot));
        let reason = format!(
            "{:?} missing={:?}",
            certificate.result, certificate.missing_evidence
        );
        assert!(
            certificate.result.is_unique(),
            "attested bindings on a singleton, refuted, complete chain must \
             certify uniqueness: {reason}"
        );
        assert!(certificate.uniqueness);
    }

    #[test]
    fn cers_attested_effect_without_attested_request_binding_cannot_be_unique() {
        let mut facts = chain_facts("claim-a", 42, Some(100), None);
        for fact in &mut facts {
            if fact.kind == FactKind::OsEffect {
                fact.attested = true;
            }
        }
        let snapshot = authority(AuthorityDecision::Forbidden);
        let report = report_for(&facts, Some(&snapshot), complete_capture());
        let certificate = certificate_for(&report, Some(&snapshot));

        assert!(
            !certificate.result.is_unique(),
            "attesting the effect does not certify who requested the dispatch"
        );
        assert_eq!(certificate.role_candidate_count(Role::LogicalRequester), 1);
        assert!(
            certificate
                .missing_evidence
                .contains(&"attested_effect_to_request_binding".to_string())
        );
    }

    #[test]
    fn cers_attested_dispatch_link_to_ingress_does_not_certify_requester() {
        let mut facts = chain_facts("claim-a", 42, Some(100), None);
        for fact in &mut facts {
            if matches!(fact.kind, FactKind::Dispatch | FactKind::OsEffect) {
                fact.attested = true;
            }
            if fact.kind == FactKind::Dispatch {
                fact.links = vec!["claim-a:ingress".to_string()];
            }
        }
        let snapshot = authority(AuthorityDecision::Forbidden);
        let report = report_for(&facts, Some(&snapshot), complete_capture());
        let certificate = certificate_for(&report, Some(&snapshot));

        assert!(!certificate.result.is_unique());
        assert_eq!(certificate.role_candidate_count(Role::LogicalRequester), 1);
        assert!(
            certificate
                .missing_evidence
                .contains(&"attested_effect_to_request_binding".to_string())
        );
    }

    #[test]
    fn cers_attested_effect_link_to_ingress_does_not_certify_dispatch() {
        let mut facts = chain_facts("claim-a", 42, Some(100), None);
        for fact in &mut facts {
            if matches!(fact.kind, FactKind::Dispatch | FactKind::OsEffect) {
                fact.attested = true;
            }
            if fact.kind == FactKind::OsEffect {
                fact.links = vec!["claim-a:ingress".to_string()];
            }
        }
        let snapshot = authority(AuthorityDecision::Forbidden);
        let report = report_for(&facts, Some(&snapshot), complete_capture());
        let certificate = certificate_for(&report, Some(&snapshot));

        assert!(!certificate.result.is_unique());
        assert_eq!(certificate.role_candidate_count(Role::ToolDispatcher), 1);
    }

    #[test]
    fn cers_duplicate_unstaged_effect_cannot_attest_an_earlier_success() {
        let mut facts = chain_facts("claim-a", 42, Some(100), None);
        facts[2].attested = true;
        let mut failed = facts[3].clone();
        failed.order += 1;
        failed.observed_at_ns += 1;
        failed.outcome = Some("failed".to_string());
        failed.attested = true;
        facts.push(failed);
        let snapshot = authority(AuthorityDecision::Forbidden);
        let report = report_for(&facts, Some(&snapshot), complete_capture());
        let certificate = certificate_for(&report, Some(&snapshot));

        assert!(
            !certificate.result.is_unique(),
            "a later failed fact cannot attest an earlier successful witness"
        );
        assert_eq!(certificate.role_candidate_count(Role::ObservedEffect), 1);
    }

    #[test]
    fn no_authority_witness_cannot_be_unique() {
        let facts = chain_facts("claim-a", 42, Some(100), None);
        let report = report_for(&facts, None, CaptureProfile::default());
        let certificate = certificate_for(&report, None);
        assert!(!certificate.result.is_unique());
        assert!(!certificate.uniqueness);
        assert!(
            certificate
                .missing_evidence
                .iter()
                .any(|value| value.contains("authority")
                    || value.contains("requester")
                    || value.contains("coverage"))
                || certificate
                    .coverage
                    .gaps
                    .contains(&CoverageGap::AuthoritySnapshotMissing)
        );
    }

    #[test]
    fn missing_process_instance_identity_blocks_uniqueness() {
        let facts = chain_facts("claim-a", 42, None, None);
        let snapshot = authority(AuthorityDecision::Forbidden);
        let report = report_for(&facts, Some(&snapshot), complete_capture());
        let certificate = certificate_for(&report, Some(&snapshot));
        assert!(!certificate.result.is_unique());
        assert!(
            certificate
                .coverage
                .gaps
                .contains(&CoverageGap::ProcessStartTimeMissing)
        );
    }

    #[test]
    fn competing_dispatchers_produce_abstain_ambiguous() {
        // Two identical chains on the same worker process and target: the
        // p03 dual-origin shape.
        let mut facts = chain_facts("claim-a", 42, Some(100), None);
        facts.extend(chain_facts("claim-b", 42, Some(100), None));
        let snapshot = authority(AuthorityDecision::Forbidden);
        let report = report_for(&facts, Some(&snapshot), complete_capture());
        let graph = graph_from_report(&report);
        let os_accepted = report.with_stage(ClaimStage::OsAccepted);
        let assessment = os_accepted.first().expect("S3");
        let witness = assessment
            .witnesses
            .iter()
            .find(|witness| witness.stage == ClaimStage::OsAccepted)
            .unwrap();
        let anchor = format!("node:{}", witness.witness_id);
        let certificate = certify(CersRequest {
            graph: &graph,
            anchor_node: &anchor,
            claim_key: &assessment.claim_key,
            authority: Some(&snapshot),
            coverage: report.coverage.clone(),
            budget: CersBudget::default(),
            stages: assessment.stages.clone(),
        });
        assert_eq!(certificate.result, CersOutcome::AbstainAmbiguous);
        assert!(certificate.role_candidate_count(Role::ToolDispatcher) >= 2);
        assert!(!certificate.competing.is_empty());
        assert!(
            certificate
                .missing_evidence
                .iter()
                .any(|value| value.contains("dispatch") || value.contains("requester"))
        );
    }

    #[test]
    fn empty_candidates_abstain_unsupported() {
        let facts = chain_facts("claim-a", 42, Some(100), None);
        let snapshot = authority(AuthorityDecision::Forbidden);
        let report = report_for(&facts, Some(&snapshot), complete_capture());
        let graph = graph_from_report(&report);
        let certificate = certify(CersRequest {
            graph: &graph,
            anchor_node: "node:does-not-exist",
            claim_key: "claim-a",
            authority: Some(&snapshot),
            coverage: report.coverage.clone(),
            budget: CersBudget::default(),
            stages: StageSet::default(),
        });
        assert!(matches!(
            certificate.result,
            CersOutcome::AbstainUnsupported {
                role: Some(Role::FirstObservedIngress),
                ..
            }
        ));
    }

    #[test]
    fn tiny_budget_yields_budget_exhausted() {
        let facts = chain_facts("claim-a", 42, Some(100), None);
        let snapshot = authority(AuthorityDecision::Forbidden);
        let report = report_for(&facts, Some(&snapshot), complete_capture());
        let graph = graph_from_report(&report);
        let assessment = report.with_stage(ClaimStage::OsAccepted)[0];
        let witness = assessment
            .witnesses
            .iter()
            .find(|witness| witness.stage == ClaimStage::OsAccepted)
            .unwrap();
        let anchor = format!("node:{}", witness.witness_id);
        let certificate = certify(CersRequest {
            graph: &graph,
            anchor_node: &anchor,
            claim_key: &assessment.claim_key,
            authority: Some(&snapshot),
            coverage: report.coverage.clone(),
            budget: CersBudget {
                max_nodes: 1,
                ..CersBudget::default()
            },
            stages: assessment.stages.clone(),
        });
        assert_eq!(certificate.result, CersOutcome::BudgetExhausted);
        assert_eq!(certificate.budget_state, BudgetState::Exhausted);
        assert!(!certificate.uniqueness);
    }

    #[test]
    fn role_list_is_frozen_and_decision_roles_are_a_subset() {
        assert_eq!(Role::ALL.len(), 8);
        assert_eq!(Role::DECISION_RELEVANT.len(), 4);
        for role in Role::DECISION_RELEVANT {
            assert!(Role::ALL.contains(&role));
        }
        let labels = Role::ALL.map(Role::as_str);
        assert_eq!(
            labels,
            [
                "first_observed_ingress",
                "exposure_boundary",
                "operational_pivot",
                "logical_requester",
                "tool_dispatcher",
                "os_executor",
                "observed_effect",
                "independent_impact",
            ]
        );
    }
}

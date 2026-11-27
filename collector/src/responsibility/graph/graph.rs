// SPDX-License-Identifier: Apache-2.0 OR MIT
//
// graph.rs — ResponsibilityGraph: the central in-memory graph data structure.
//
// Maintains nodes and edges with six indexes for efficient lookup by:
//   1. Agent → nodes
//   2. Agent → edges
//   3. Source node → outgoing edges
//   4. Target node → incoming edges
//   5. Node type → nodes
//   6. Edge type → edges
//
// Supports traversal (bfs_from, walk_backward, connected_agents), node/edge
// lifecycle (merge, remove, evict), and metrics reporting.

use crate::responsibility::graph::config::GraphConfig;
use crate::responsibility::types::{
    AgentId, EdgeId, EvidenceId, GraphMetrics, NodeId, ResponsibilityEdge, ResponsibilityEdgeType,
    ResponsibilityNode, ResponsibilityNodeType,
};
use std::collections::{HashMap, HashSet};

// ─── ResponsibilityGraph ───────────────────────────────────────────────────

/// The central in-memory responsibility graph.
///
/// Nodes represent agents, resources, and policy boundaries.
/// Edges represent causal relationships: intent→action, delegation,
/// context flow, taint propagation, and policy-boundary crossings.
#[derive(Debug, Clone)]
pub struct ResponsibilityGraph {
    // ── Primary storage ───────────────────────────────────────────────
    nodes: HashMap<NodeId, ResponsibilityNode>,
    edges: HashMap<EdgeId, ResponsibilityEdge>,

    // ── Six indexes ───────────────────────────────────────────────────
    /// Index 1: AgentId → nodes owned by that agent.
    agent_nodes: HashMap<AgentId, Vec<NodeId>>,
    /// Index 2: AgentId → edges incident on that agent's nodes.
    agent_edges: HashMap<AgentId, Vec<EdgeId>>,
    /// Index 3: Source NodeId → outgoing edges.
    outgoing_edges: HashMap<NodeId, Vec<EdgeId>>,
    /// Index 4: Target NodeId → incoming edges.
    incoming_edges: HashMap<NodeId, Vec<EdgeId>>,
    /// Index 5: Node type → nodes of that type.
    nodes_by_type: HashMap<ResponsibilityNodeType, Vec<NodeId>>,
    /// `resource repr` -> node id, so repeated evidence does not rescan and
    /// re-format every resource node (ADR-0153).
    resource_nodes: HashMap<String, NodeId>,
    /// Index 6: Edge type → edges of that type.
    edges_by_type: HashMap<ResponsibilityEdgeType, Vec<EdgeId>>,
    /// Evidence id -> edges citing it. The phase-2 idempotent replay used to
    /// scan every edge per duplicate pair (O(pairs x edges), measured as a
    /// multi-minute finalize stall); this index makes it O(edges per evidence).
    edges_by_evidence: HashMap<EvidenceId, Vec<EdgeId>>,

    // ── Insertion order (for FIFO eviction) ───────────────────────────
    node_order: std::collections::VecDeque<NodeId>,
    /// Number of ids in `node_order` whose node is already gone (lazy removal).
    node_order_dead: usize,
    edge_order: std::collections::VecDeque<EdgeId>,
    /// Number of ids in `edge_order` whose edge is already gone. Compaction is
    /// amortized so removal stays O(1).
    edge_order_dead: usize,
    /// While set, `add_edge` skips the per-insert eviction sweep. Bulk
    /// reconstruction (`graph_from_snapshot`) inserts a graph that is known to
    /// fit its own limits; enforcing per insert made each call walk the
    /// eviction path and finalize stalled for minutes on a 100k-edge graph.
    bulk_insert: bool,

    // ── Configuration ─────────────────────────────────────────────────
    config: GraphConfig,
}

impl ResponsibilityGraph {
    /// Create a new, empty graph with the given configuration.
    pub fn new(config: GraphConfig) -> Self {
        Self {
            nodes: HashMap::new(),
            edges: HashMap::new(),
            agent_nodes: HashMap::new(),
            agent_edges: HashMap::new(),
            outgoing_edges: HashMap::new(),
            incoming_edges: HashMap::new(),
            nodes_by_type: HashMap::new(),
            resource_nodes: HashMap::new(),
            edges_by_type: HashMap::new(),
            edges_by_evidence: HashMap::new(),
            node_order: std::collections::VecDeque::new(),
            node_order_dead: 0,
            edge_order: std::collections::VecDeque::new(),
            edge_order_dead: 0,
            bulk_insert: false,
            config,
        }
    }

    /// Create a new graph with default configuration.
    pub fn with_default_config() -> Self {
        Self::new(GraphConfig::default())
    }

    // ── Node operations ───────────────────────────────────────────────

    /// Add a node to the graph. Returns the NodeId.
    pub fn add_node(&mut self, node: ResponsibilityNode) -> NodeId {
        let node_id = node.node_id.clone();
        let agent_id = node.agent_id.clone();
        let node_type = node.node_type.clone();

        // Index resource nodes by their repr so lookups stay O(1) (ADR-0153).
        if node_type == ResponsibilityNodeType::Resource
            && let Some(resource) = node.resource.as_ref()
        {
            self.resource_nodes
                .insert(format!("{:?}", resource), node_id.clone());
        }
        // Update primary storage.
        self.nodes.insert(node_id.clone(), node);

        // Update indexes.
        if let Some(ref agent) = agent_id {
            self.agent_nodes
                .entry(agent.clone())
                .or_default()
                .push(node_id.clone());
        }
        self.nodes_by_type
            .entry(node_type)
            .or_default()
            .push(node_id.clone());

        // Track insertion order.
        self.node_order.push_back(node_id.clone());

        // Enforce hard limit (skipped during bulk reconstruction).
        if !self.bulk_insert {
            self.enforce_node_limit();
        }

        node_id
    }

    /// Get a node by ID.
    pub fn get_node(&self, node_id: &NodeId) -> Option<&ResponsibilityNode> {
        self.nodes.get(node_id)
    }

    /// Check if a node exists.
    pub fn has_node(&self, node_id: &NodeId) -> bool {
        self.nodes.contains_key(node_id)
    }

    /// Update an existing node (replaces in-place).
    /// Returns the old node if it existed, None otherwise.

    /// Insert many edges without per-insert eviction, then enforce once.
    ///
    /// `graph_from_snapshot` rebuilds a graph whose size is known up front, so
    /// the per-insert sweep could never evict anything — yet it walked the
    /// eviction path on every edge and blocked finalize for minutes on a
    /// 100k-edge graph.
    pub fn add_edges_bulk(&mut self, edges: impl IntoIterator<Item = ResponsibilityEdge>) {
        self.bulk_insert = true;
        for edge in edges {
            self.add_edge(edge);
        }
        self.bulk_insert = false;
        self.enforce_edge_limit();
    }

    /// Insert many nodes without per-insert eviction, then enforce once.
    pub fn add_nodes_bulk(&mut self, nodes: impl IntoIterator<Item = ResponsibilityNode>) {
        self.bulk_insert = true;
        for node in nodes {
            self.add_node(node);
        }
        self.bulk_insert = false;
        self.enforce_node_limit();
    }

    /// Reassign many nodes at once, rebuilding the agent index in one pass.
    ///
    /// Phase-2 remap reassigns every agent node, so calling
    /// [`Self::reassign_agent`] per node costs O(nodes x per-agent-list) and
    /// blocked finalize for minutes on a real multi-agent capture. A batch
    /// rebuild is O(nodes).
    pub fn reassign_agents(&mut self, assignments: &[(NodeId, AgentId)]) {
        if assignments.is_empty() {
            return;
        }
        for (node_id, target) in assignments {
            if let Some(node) = self.nodes.get_mut(node_id) {
                node.agent_id = Some(target.clone());
            }
        }
        // Rebuild the index from the authoritative per-node value: every node
        // appears exactly once, so no stale entry can survive.
        self.agent_nodes.clear();
        for (node_id, node) in &self.nodes {
            if let Some(agent) = &node.agent_id {
                self.agent_nodes
                    .entry(agent.clone())
                    .or_default()
                    .push(node_id.clone());
            }
        }
    }

    /// Reassign a node's agent while keeping the agent index consistent.
    ///
    /// Phase 2 resolves authoritative identities, but the graph was built with
    /// phase-1 provisional ids. Without this remap, claims and alerts name an
    /// agent that does not exist in `agent_identities`, so responsibility can
    /// never be joined to the identity table.
    pub fn reassign_agent(&mut self, node_id: &NodeId, new_agent: &AgentId) {
        let Some(node) = self.nodes.get_mut(node_id) else {
            return;
        };
        let old_agent = node.agent_id.clone();
        node.agent_id = Some(new_agent.clone());
        // Both sides are O(1). The previous version ran `retain` over the old
        // agent's whole node list and `contains` over the new one for every
        // reassignment; phase-2 remap reassigns every node, so the remap was
        // O(nodes²) and blocked finalize for minutes (gdb: reassign_agent ->
        // Vec<NodeId>::retain). A node belongs to exactly one agent, so its
        // position can be swapped out directly.
        if let Some(old) = old_agent
            && old != *new_agent
            && let Some(ids) = self.agent_nodes.get_mut(&old)
            && let Some(position) = ids.iter().position(|id| id == node_id)
        {
            ids.swap_remove(position);
        }
        let ids = self.agent_nodes.entry(new_agent.clone()).or_default();
        ids.push(node_id.clone());
    }

    /// Remove a node and all its incident edges.
    /// Returns the removed node and all removed edge IDs.
    pub fn remove_node(&mut self, node_id: NodeId) -> RemovedNode {
        let removed_node = self.nodes.remove(&node_id);

        // Collect all incident edge IDs once.
        let outgoing = self.outgoing_edges.remove(&node_id).unwrap_or_default();
        let incoming = self.incoming_edges.remove(&node_id).unwrap_or_default();
        let incident: HashSet<EdgeId> = outgoing.iter().chain(incoming.iter()).cloned().collect();

        // Remove incident edges from primary storage, collecting the index keys
        // they touch. The previous version ran a `retain` over the whole
        // `agent_edges`/`edges_by_type`/`edges_by_evidence` list once per
        // incident edge (O(incident x list)); eviction on a large attack graph
        // then hung finalize for minutes (gdb: enforce_edge_limit ->
        // remove_edge -> remove_node -> Vec::retain). Batch to one pass per
        // affected list.
        let mut removed_edge_ids = Vec::new();
        let mut touched_types: HashSet<ResponsibilityEdgeType> = HashSet::new();
        let mut touched_evidence: HashSet<crate::responsibility::types::EvidenceId> =
            HashSet::new();
        for edge_id in &incident {
            if let Some(edge) = self.edges.remove(edge_id) {
                removed_edge_ids.push(edge.edge_id.clone());
                touched_types.insert(edge.edge_type);
                for evidence_id in &edge.evidence_refs {
                    touched_evidence.insert(evidence_id.clone());
                }
            }
        }
        if let Some(ref agent) = removed_node.as_ref().and_then(|node| node.agent_id.clone()) {
            if let Some(agent_edge_list) = self.agent_edges.get_mut(agent) {
                agent_edge_list.retain(|edge_id| !incident.contains(edge_id));
            }
        }
        for edge_type in &touched_types {
            if let Some(type_list) = self.edges_by_type.get_mut(edge_type) {
                type_list.retain(|edge_id| !incident.contains(edge_id));
            }
        }
        for evidence_id in &touched_evidence {
            if let Some(list) = self.edges_by_evidence.get_mut(evidence_id) {
                list.retain(|edge_id| !incident.contains(edge_id));
            }
        }

        // Clean up node indexes.
        if let Some(ref node) = removed_node {
            if let Some(ref agent) = node.agent_id
                && let Some(agent_node_list) = self.agent_nodes.get_mut(agent)
            {
                agent_node_list.retain(|n| n != &node_id);
            }
            if let Some(resource) = node.resource.as_ref() {
                let repr = format!("{:?}", resource);
                if self.resource_nodes.get(&repr) == Some(&node_id) {
                    self.resource_nodes.remove(&repr);
                }
            }
            if let Some(type_list) = self.nodes_by_type.get_mut(&node.node_type) {
                type_list.retain(|n| n != &node_id);
            }
        }

        // Insertion order is cleaned lazily (see `edge_order`).
        self.node_order_dead += 1;
        self.edge_order_dead = self.edge_order_dead.saturating_add(removed_edge_ids.len());

        RemovedNode {
            node: removed_node,
            removed_edges: removed_edge_ids,
        }
    }

    /// Evict the oldest nodes until the node count reaches `target_count`.
    ///
    /// Nodes are evicted in FIFO order (oldest first). Each evicted node
    /// also removes its incident edges.
    pub fn evict_oldest(&mut self, target_count: usize) -> Vec<RemovedNode> {
        let current = self.nodes.len();
        if current <= target_count {
            return Vec::new();
        }

        let to_remove = (current - target_count).min(self.config.eviction_batch_size);
        let mut removed = Vec::with_capacity(to_remove);

        // Skipping a dead id must not consume one of the `to_remove` slots:
        // the quota counts live nodes, and a lazy tombstone is not a node.
        while removed.len() < to_remove {
            let Some(oldest) = self.node_order.front().cloned() else {
                break;
            };
            if !self.nodes.contains_key(&oldest) {
                self.node_order.pop_front();
                self.node_order_dead = self.node_order_dead.saturating_sub(1);
                continue;
            }
            removed.push(self.remove_node(oldest));
        }

        removed
    }

    /// Merge two nodes: reassign all edges from `remove` to `keep`,
    /// then remove `remove`.

    // ── Edge operations ───────────────────────────────────────────────

    /// Add an edge to the graph. Returns the EdgeId.
    pub fn add_edge(&mut self, edge: ResponsibilityEdge) -> EdgeId {
        let edge_id = edge.edge_id.clone();
        let source = edge.source.clone();
        let target = edge.target.clone();
        let edge_type = edge.edge_type.clone();
        let evidence_refs = edge.evidence_refs.clone();

        // Update primary storage.
        self.edges.insert(edge_id.clone(), edge);
        for evidence_id in evidence_refs {
            self.edges_by_evidence
                .entry(evidence_id)
                .or_default()
                .push(edge_id.clone());
        }

        // Update indexes (clone before move into entry).
        self.outgoing_edges
            .entry(source.clone())
            .or_default()
            .push(edge_id.clone());
        self.incoming_edges
            .entry(target.clone())
            .or_default()
            .push(edge_id.clone());
        self.edges_by_type
            .entry(edge_type)
            .or_default()
            .push(edge_id.clone());

        // Update agent_edges: find the agent for source and target nodes.
        let source_agent = self.get_node(&source).and_then(|n| n.agent_id.clone());
        let target_agent = self.get_node(&target).and_then(|n| n.agent_id.clone());

        if let Some(agent) = source_agent {
            self.agent_edges
                .entry(agent)
                .or_default()
                .push(edge_id.clone());
        }
        if let Some(agent) = target_agent {
            // Only add if different from source agent to avoid double-counting.
            if source_agent_incoming_different(&self.agent_edges, &agent, &edge_id) {
                self.agent_edges
                    .entry(agent)
                    .or_default()
                    .push(edge_id.clone());
            }
        }

        // Track insertion order.
        self.edge_order.push_back(edge_id.clone());

        // Enforce hard limit (skipped during a bulk reconstruction that is
        // already sized to its input).
        if !self.bulk_insert {
            self.enforce_edge_limit();
        }

        edge_id
    }

    /// Get an edge by ID.
    pub fn get_edge(&self, edge_id: &EdgeId) -> Option<&ResponsibilityEdge> {
        self.edges.get(edge_id)
    }

    /// Get a mutable reference to an edge by ID.
    pub fn get_edge_mut(&mut self, edge_id: &EdgeId) -> Option<&mut ResponsibilityEdge> {
        self.edges.get_mut(edge_id)
    }

    /// Remove an edge by ID.
    pub fn remove_edge(&mut self, edge_id: &EdgeId) -> Option<ResponsibilityEdge> {
        let removed = self.edges.remove(edge_id);

        if let Some(ref edge) = removed {
            // Clean up outgoing_edges.
            if let Some(out_list) = self.outgoing_edges.get_mut(&edge.source) {
                out_list.retain(|e| e != edge_id);
            }
            // Clean up incoming_edges.
            if let Some(in_list) = self.incoming_edges.get_mut(&edge.target) {
                in_list.retain(|e| e != edge_id);
            }
            // Clean up edges_by_type.
            if let Some(type_list) = self.edges_by_type.get_mut(&edge.edge_type) {
                type_list.retain(|e| e != edge_id);
            }
            for evidence_id in &edge.evidence_refs {
                if let Some(list) = self.edges_by_evidence.get_mut(evidence_id) {
                    list.retain(|e| e != edge_id);
                }
            }
            // Clean up agent_edges for the two agents this edge actually
            // touched. The previous version walked EVERY agent's edge list on
            // every removal, which is O(agents x edges) per call; `add_edge`
            // re-inserts on conflict, so a run with tens of thousands of edges
            // spent minutes here (gdb backtrace: GraphBuilder::handle ->
            // add_edge -> remove_edge -> agent_edges retain).
            let source_agent = self
                .nodes
                .get(&edge.source)
                .and_then(|n| n.agent_id.clone());
            let target_agent = self
                .nodes
                .get(&edge.target)
                .and_then(|n| n.agent_id.clone());
            for agent in [source_agent, target_agent].into_iter().flatten() {
                if let Some(agent_list) = self.agent_edges.get_mut(&agent) {
                    agent_list.retain(|e| e != edge_id);
                }
            }
            // Insertion order is cleaned lazily: a linear `retain` here made
            // every removal O(edges), and `enforce_edge_limit` calls it in a
            // loop. Dead ids are skipped when the order is read instead.
            self.edge_order_dead += 1;
        }

        removed
    }

    // ── Traversal (per spec §10.6) ────────────────────────────────────

    /// Breadth-first traversal from a start node.
    ///
    /// Returns layers: each layer is a vector of (node_id, edge_id_that_led_here).
    /// The first layer contains only the start node with no incoming edge.

    /// Walk backward from a node, following incoming edges.
    ///
    /// Returns a list of (node_id, edge_id) pairs in reverse causal order
    /// (most recent first, root cause last).

    /// Find all agents connected to the given agent via any edge path.
    ///
    /// Performs a BFS following both outgoing and incoming edges to discover
    /// all agents reachable from the given agent's nodes.

    // ── Query helpers ─────────────────────────────────────────────────

    /// Get all nodes for a given agent.

    /// Get all edges incident on a given agent's nodes.
    pub fn edges_for_agent(&self, agent: &AgentId) -> &[EdgeId] {
        self.agent_edges
            .get(agent)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    /// Get outgoing edges from a node.
    pub fn outgoing_from(&self, node_id: &NodeId) -> &[EdgeId] {
        self.outgoing_edges
            .get(node_id)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    /// Get incoming edges to a node.
    pub fn incoming_to(&self, node_id: &NodeId) -> &[EdgeId] {
        self.incoming_edges
            .get(node_id)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    /// Get all nodes of a specific type.
    pub fn nodes_of_type(&self, node_type: &ResponsibilityNodeType) -> &[NodeId] {
        self.nodes_by_type
            .get(node_type)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    /// Get all edges of a specific type.
    pub fn edges_of_type(&self, edge_type: &ResponsibilityEdgeType) -> &[EdgeId] {
        self.edges_by_type
            .get(edge_type)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    /// Edges that cite a specific evidence id (indexed; never a full scan).
    pub fn edges_for_evidence(&self, evidence_id: &EvidenceId) -> &[EdgeId] {
        self.edges_by_evidence
            .get(evidence_id)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    /// Find a node by agent ID. Returns the first matching Agent node.
    pub fn find_agent_node(&self, agent: &AgentId) -> Option<&ResponsibilityNode> {
        self.agent_nodes
            .get(agent)
            .and_then(|node_ids| node_ids.first())
            .and_then(|nid| self.nodes.get(nid))
    }

    /// Find or return None for a Resource node by its resource.
    pub fn find_resource_node(&self, resource_repr: &str) -> Option<&ResponsibilityNode> {
        self.resource_nodes
            .get(resource_repr)
            .and_then(|node_id| self.nodes.get(node_id))
    }

    // ── Metrics ───────────────────────────────────────────────────────

    /// Compute graph metrics.
    pub fn metrics(&self) -> GraphMetrics {
        let mut node_counts: HashMap<String, usize> = HashMap::new();
        let mut edge_counts: HashMap<String, usize> = HashMap::new();

        for (nt, nodes) in &self.nodes_by_type {
            node_counts.insert(format!("{:?}", nt), nodes.len());
        }
        for (et, edges) in &self.edges_by_type {
            edge_counts.insert(format!("{:?}", et), edges.len());
        }

        let agent_count = self.agent_nodes.len();

        let cross_agent_edges = self
            .edges
            .values()
            .filter(|e| {
                let src_agent = self.nodes.get(&e.source).and_then(|n| n.agent_id.as_ref());
                let tgt_agent = self.nodes.get(&e.target).and_then(|n| n.agent_id.as_ref());
                src_agent.is_some() && tgt_agent.is_some() && src_agent != tgt_agent
            })
            .count();

        let delegation_depth = self.compute_max_delegation_depth();
        let taint_chains = self
            .edges_by_type
            .get(&ResponsibilityEdgeType::TaintPropagatesTo)
            .map(|e| e.len())
            .unwrap_or(0);

        let avg_confidence = if self.edges.is_empty() {
            0.0
        } else {
            let total: f32 = self.edges.values().map(|e| e.confidence).sum();
            total / self.edges.len() as f32
        };

        GraphMetrics {
            node_counts,
            edge_counts,
            agent_count,
            cross_agent_edges,
            delegation_depth,
            taint_chains,
            avg_confidence,
        }
    }

    // ── Accessors ─────────────────────────────────────────────────────

    /// Total number of nodes.
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Total number of edges.
    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }

    /// All nodes (read-only iterator).
    pub fn all_nodes(&self) -> impl Iterator<Item = &ResponsibilityNode> {
        self.nodes.values()
    }

    /// All edges (read-only iterator).
    pub fn all_edges(&self) -> impl Iterator<Item = &ResponsibilityEdge> {
        self.edges.values()
    }

    /// Snapshot: collect all nodes and edges.
    pub fn collect_nodes(&self) -> Vec<ResponsibilityNode> {
        self.nodes.values().cloned().collect()
    }

    /// Snapshot: collect all edges.
    pub fn collect_edges(&self) -> Vec<ResponsibilityEdge> {
        self.edges.values().cloned().collect()
    }

    /// Get the configuration.
    pub fn config(&self) -> &GraphConfig {
        &self.config
    }

    // ── Internal ───────────────────────────────────────────────────────

    /// Enforce the hard node limit by evicting oldest nodes.
    fn enforce_node_limit(&mut self) {
        while self.nodes.len() > self.config.hard_max_nodes {
            let Some(oldest) = self.node_order.front().cloned() else {
                break;
            };
            // Skip ids whose node is already gone (lazy removal); `pop_front`
            // is O(1) whereas `Vec::remove(0)` shifted the whole order.
            if !self.nodes.contains_key(&oldest) {
                self.node_order.pop_front();
                self.node_order_dead = self.node_order_dead.saturating_sub(1);
                continue;
            }
            self.remove_node(oldest);
        }
    }

    /// Enforce the hard edge limit by evicting the oldest edges in one batch.
    ///
    /// The previous version called `remove_edge` once per insert past the
    /// limit; each call ran `retain` over the whole `edges_by_type` /
    /// `edges_by_evidence` / `agent_edges` list, so a large attack graph spent
    /// O(evictions x list-length) and hung finalize for minutes (gdb:
    /// add_edge -> enforce_edge_limit -> remove_edge -> Vec::retain). Collect
    /// the victim set first, then do one `retain` per affected list.
    fn enforce_edge_limit(&mut self) {
        let limit = self.config.hard_max_edges;
        if self.edges.len() <= limit {
            return;
        }
        let to_evict = self.edges.len() - limit;
        // Drop tombstones at the front BEFORE scanning, so the victim scan does
        // not walk an ever-growing run of dead ids on every steady-state insert
        // (that turned per-add cost into O(dead)).
        while let Some(front) = self.edge_order.front() {
            if self.edges.contains_key(front) {
                break;
            }
            self.edge_order.pop_front();
            self.edge_order_dead = self.edge_order_dead.saturating_sub(1);
        }
        let mut victims: Vec<EdgeId> = Vec::with_capacity(to_evict);
        let mut scanned = 0usize;
        while victims.len() < to_evict && scanned < self.edge_order.len() {
            let Some(id) = self.edge_order.get(scanned).cloned() else {
                break;
            };
            scanned += 1;
            if self.edges.contains_key(&id) {
                victims.push(id);
            }
        }
        if victims.is_empty() {
            return;
        }
        // Steady-state eviction removes one edge per insert; a SipHash set lookup
        // per element of every affected index list dominated the profile (gdb:
        // enforce_edge_limit -> Vec::retain -> SipHash). For a tiny victim set a
        // linear compare beats hashing; only larger batches build a set.
        let victim_set: Option<HashSet<EdgeId>> = if victims.len() > 8 {
            Some(victims.iter().cloned().collect())
        } else {
            None
        };
        let is_victim = |edge_id: &EdgeId| match &victim_set {
            Some(set) => set.contains(edge_id),
            None => victims.iter().any(|victim| victim == edge_id),
        };
        let mut touched_types: HashSet<ResponsibilityEdgeType> = HashSet::new();
        let mut touched_evidence: HashSet<crate::responsibility::types::EvidenceId> =
            HashSet::new();
        let mut touched_agents: HashSet<AgentId> = HashSet::new();
        for id in &victims {
            if let Some(edge) = self.edges.remove(id) {
                touched_types.insert(edge.edge_type);
                for evidence_id in &edge.evidence_refs {
                    touched_evidence.insert(evidence_id.clone());
                }
                if let Some(agent) = self
                    .nodes
                    .get(&edge.source)
                    .and_then(|n| n.agent_id.clone())
                {
                    touched_agents.insert(agent);
                }
                if let Some(agent) = self
                    .nodes
                    .get(&edge.target)
                    .and_then(|n| n.agent_id.clone())
                {
                    touched_agents.insert(agent);
                }
            }
        }
        for edge_type in &touched_types {
            if let Some(list) = self.edges_by_type.get_mut(edge_type) {
                list.retain(|edge_id| !is_victim(edge_id));
            }
        }
        for evidence_id in &touched_evidence {
            if let Some(list) = self.edges_by_evidence.get_mut(evidence_id) {
                list.retain(|edge_id| !is_victim(edge_id));
            }
        }
        for agent in &touched_agents {
            if let Some(list) = self.agent_edges.get_mut(agent) {
                list.retain(|edge_id| !is_victim(edge_id));
            }
        }
        self.edge_order_dead = self.edge_order_dead.saturating_add(victims.len());
        // Drop tombstones now exposed at the front so the order does not grow
        // unbounded between sweeps.
        while let Some(front) = self.edge_order.front() {
            if self.edges.contains_key(front) {
                break;
            }
            self.edge_order.pop_front();
            self.edge_order_dead = self.edge_order_dead.saturating_sub(1);
        }
    }

    /// Compute the maximum delegation depth (longest chain of AgentDelegatesTo edges).
    fn compute_max_delegation_depth(&self) -> usize {
        let delegation_edges = self
            .edges_by_type
            .get(&ResponsibilityEdgeType::AgentDelegatesTo);

        let edge_set: HashSet<&EdgeId> = match delegation_edges {
            Some(edges) => edges.iter().collect(),
            None => return 0,
        };

        // Build adjacency for delegation edges only.
        let mut adj: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
        for edge_id in &edge_set {
            if let Some(edge) = self.edges.get(edge_id) {
                adj.entry(edge.source.clone())
                    .or_default()
                    .push(edge.target.clone());
            }
        }

        // Find longest path in the delegation DAG.
        let mut memo: HashMap<NodeId, usize> = HashMap::new();
        let mut max_depth = 0;

        for node_id in adj.keys() {
            let depth = self.delegation_dfs(node_id, &adj, &mut memo, &mut HashSet::new());
            max_depth = max_depth.max(depth);
        }

        max_depth
    }

    fn delegation_dfs(
        &self,
        node: &NodeId,
        adj: &HashMap<NodeId, Vec<NodeId>>,
        memo: &mut HashMap<NodeId, usize>,
        visiting: &mut HashSet<NodeId>,
    ) -> usize {
        if let Some(&cached) = memo.get(node) {
            return cached;
        }
        if !visiting.insert(node.clone()) {
            return 0; // Cycle detected.
        }

        let mut max_child = 0;
        if let Some(children) = adj.get(node) {
            for child in children {
                let child_depth = self.delegation_dfs(child, adj, memo, visiting);
                max_child = max_child.max(child_depth);
            }
        }

        visiting.remove(node);
        let depth = if adj.contains_key(node) {
            1 + max_child
        } else {
            0
        };
        memo.insert(node.clone(), depth);
        depth
    }
}

impl Default for ResponsibilityGraph {
    fn default() -> Self {
        Self::with_default_config()
    }
}

// ─── RemovedNode ───────────────────────────────────────────────────────────

/// Result of removing a node from the graph.
#[derive(Debug, Clone)]
pub struct RemovedNode {
    /// The removed node (None if it didn't exist).
    pub node: Option<ResponsibilityNode>,
    /// Edge IDs that were removed because they were incident on this node.
    pub removed_edges: Vec<EdgeId>,
}

// ─── Helper ────────────────────────────────────────────────────────────────

/// Check whether we should add an agent-edge entry for the target agent.
/// Returns true if the edge_id isn't already in the target agent's list
/// (avoiding double-counting when source == target agent).
fn source_agent_incoming_different(
    agent_edges: &HashMap<AgentId, Vec<EdgeId>>,
    agent: &AgentId,
    edge_id: &EdgeId,
) -> bool {
    agent_edges
        .get(agent)
        .map(|edges| !edges.contains(edge_id))
        .unwrap_or(true)
}

// ─── Tests ─────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    /// Resource lookup must be indexed, not a linear scan that formats each
    /// candidate (ADR-0153).
    ///
    /// `find_resource_node` walked every resource node and called
    /// `format!("{:?}", r)` per candidate, while `ensure_resource_node` also
    /// formatted the key before the call — so building 20,000 evidence items cost
    /// O(n^2) formatting. A probe measured 5,295 ms in `ensure_resource_node`
    /// alone, 29% of an 18.6 s trigger.
    #[test]
    fn resource_lookup_is_indexed() {
        use crate::responsibility::types::{
            NormalizedResource, PhaseIndicator, ResponsibilityNode, ResponsibilityNodeType,
        };
        let mut graph = ResponsibilityGraph::new(Default::default());
        let mut ids = Vec::new();
        for port in 0..16u16 {
            let resource = NormalizedResource::Network {
                host: "127.0.0.1".to_string(),
                port,
                scheme: String::new(),
            };
            let repr = format!("{:?}", resource);
            let node = ResponsibilityNode {
                node_id: crate::responsibility::types::NodeId::new(),
                node_type: ResponsibilityNodeType::Resource,
                agent_id: None,
                resource: Some(resource),
                evidence_refs: vec![],
                timestamp_ns: 1,
                phase: PhaseIndicator::Provisional { timestamp_ns: 1 },
            };
            let node_id = graph.add_node(node);
            ids.push((node_id, repr));
        }
        for (node_id, repr) in &ids {
            let found = graph
                .find_resource_node(repr)
                .expect("every inserted resource must resolve");
            assert_eq!(&found.node_id, node_id);
        }
        assert!(
            graph.find_resource_node("no-such-resource").is_none(),
            "an unknown repr must not match"
        );
    }

    use super::*;
    use crate::responsibility::types::{PhaseIndicator, ResponsibilityNodeType};

    fn make_node(
        id: &str,
        node_type: ResponsibilityNodeType,
        agent: Option<&str>,
    ) -> ResponsibilityNode {
        ResponsibilityNode {
            node_id: NodeId::from(id),
            node_type,
            agent_id: agent.map(|a| AgentId::from(a)),
            resource: None,
            evidence_refs: Vec::new(),
            timestamp_ns: 1000,
            phase: PhaseIndicator::Provisional { timestamp_ns: 1000 },
        }
    }

    fn make_edge(
        id: &str,
        edge_type: ResponsibilityEdgeType,
        source: &str,
        target: &str,
    ) -> ResponsibilityEdge {
        ResponsibilityEdge {
            edge_id: EdgeId::from(id),
            edge_type,
            operation: None,
            source: NodeId::from(source),
            target: NodeId::from(target),
            evidence_refs: Vec::new(),
            confidence: 0.8,
            phase: PhaseIndicator::Provisional { timestamp_ns: 1000 },
        }
    }

    /// Phase-2 remap reassigns every node; a per-node call was O(nodes²) and
    /// blocked finalize for minutes. The batch form must produce exactly the
    /// same index as one-at-a-time reassignment, with no stale entries.
    /// Bulk reconstruction must produce the same graph as per-item insertion.
    /// The bulk path skips the per-insert eviction sweep, so this pins that the
    /// final state is identical (no edge silently evicted by a stale limit).
    #[test]
    fn bulk_insert_matches_individual_insert() {
        let nodes: Vec<ResponsibilityNode> = (0..8u32)
            .map(|index| make_node(&format!("n{index}"), ResponsibilityNodeType::Agent, None))
            .collect();
        let edges: Vec<ResponsibilityEdge> = (0..16u32)
            .map(|index| {
                make_edge(
                    &format!("e{index}"),
                    ResponsibilityEdgeType::IntentCausesAction,
                    "n0",
                    "n1",
                )
            })
            .collect();
        let mut bulk = ResponsibilityGraph::with_default_config();
        bulk.add_nodes_bulk(nodes.clone());
        bulk.add_edges_bulk(edges.clone());

        let mut one_by_one = ResponsibilityGraph::with_default_config();
        for node in nodes {
            one_by_one.add_node(node);
        }
        for edge in edges {
            one_by_one.add_edge(edge);
        }

        assert_eq!(bulk.node_count(), one_by_one.node_count());
        assert_eq!(bulk.edge_count(), one_by_one.edge_count());
        assert_eq!(bulk.edge_count(), 16, "bulk insert must not evict anything");
    }

    #[test]
    fn batch_reassign_matches_individual_reassign() {
        use crate::responsibility::types::PhaseIndicator;
        let build = || {
            let mut g = ResponsibilityGraph::with_default_config();
            for index in 0..64u32 {
                let mut node = make_node(
                    &format!("n{index}"),
                    ResponsibilityNodeType::Agent,
                    Some(if index % 2 == 0 { "old-a" } else { "old-b" }),
                );
                node.phase = PhaseIndicator::Provisional { timestamp_ns: 1 };
                g.add_node(node);
            }
            g
        };
        let mut batched = build();
        let assignments: Vec<(NodeId, AgentId)> = (0..64u32)
            .map(|index| {
                let target = if index < 32 { "new-a" } else { "new-b" };
                (NodeId::from(format!("n{index}")), AgentId::from(target))
            })
            .collect();
        batched.reassign_agents(&assignments);

        let mut individual = build();
        for (node_id, target) in &assignments {
            individual.reassign_agent(node_id, target);
        }

        for agent in ["old-a", "old-b", "new-a", "new-b"] {
            let id = AgentId::from(agent);
            let mut left: Vec<String> = batched
                .nodes_of_type(&ResponsibilityNodeType::Agent)
                .iter()
                .filter(|node_id| {
                    batched
                        .get_node(node_id)
                        .and_then(|n| n.agent_id.clone())
                        .is_some_and(|a| a == id)
                })
                .map(|node_id| node_id.as_str().to_string())
                .collect();
            let mut right: Vec<String> = individual
                .nodes_of_type(&ResponsibilityNodeType::Agent)
                .iter()
                .filter(|node_id| {
                    individual
                        .get_node(node_id)
                        .and_then(|n| n.agent_id.clone())
                        .is_some_and(|a| a == id)
                })
                .map(|node_id| node_id.as_str().to_string())
                .collect();
            left.sort();
            right.sort();
            assert_eq!(left, right, "index for {agent} must match");
        }
    }

    /// Eviction with a large victim batch (> 8, the hashed branch) must still
    /// remove exactly the oldest edges and cap at the limit.
    #[test]
    fn large_batch_eviction_respects_limit_and_removes_oldest() {
        let mut config = GraphConfig::default();
        config.hard_max_edges = 10;
        let mut g = ResponsibilityGraph::new(config);
        g.add_node(make_node(
            "a",
            ResponsibilityNodeType::Agent,
            Some("agent-1"),
        ));
        g.add_node(make_node("b", ResponsibilityNodeType::Resource, None));
        for index in 0..60u32 {
            g.add_edge(make_edge(
                &format!("e{index:03}"),
                ResponsibilityEdgeType::IntentCausesAction,
                "a",
                "b",
            ));
        }
        assert!(
            g.edge_count() <= 10,
            "edge count must stay within the limit"
        );
        assert!(
            g.get_edge(&EdgeId::from("e000")).is_none(),
            "the oldest edge must have been evicted"
        );
        assert!(
            g.get_edge(&EdgeId::from("e059")).is_some(),
            "the newest edge must survive"
        );
    }

    #[test]
    fn evidence_edge_index_tracks_add_and_remove() {
        use crate::responsibility::types::EvidenceId;
        let mut g = ResponsibilityGraph::with_default_config();
        g.add_node(make_node(
            "n1",
            ResponsibilityNodeType::Agent,
            Some("agent-1"),
        ));
        g.add_node(make_node("n2", ResponsibilityNodeType::Resource, None));
        let mut edge = make_edge("e1", ResponsibilityEdgeType::IntentCausesAction, "n1", "n2");
        edge.evidence_refs = vec![EvidenceId::from("ev-1")];
        let edge_id = g.add_edge(edge);
        assert_eq!(
            g.edges_for_evidence(&EvidenceId::from("ev-1")),
            std::slice::from_ref(&edge_id)
        );
        g.remove_edge(&edge_id);
        assert!(g.edges_for_evidence(&EvidenceId::from("ev-1")).is_empty());
    }

    #[test]
    fn test_add_and_get_node() {
        let mut g = ResponsibilityGraph::with_default_config();
        let node = make_node("n1", ResponsibilityNodeType::Agent, Some("agent-1"));
        let nid = g.add_node(node);
        assert_eq!(nid, NodeId::from("n1"));
        assert!(g.get_node(&NodeId::from("n1")).is_some());
    }

    #[test]
    fn test_node_indexes() {
        let mut g = ResponsibilityGraph::with_default_config();
        g.add_node(make_node("n1", ResponsibilityNodeType::Agent, Some("a1")));
        g.add_node(make_node(
            "n2",
            ResponsibilityNodeType::Resource,
            Some("a1"),
        ));

        assert_eq!(g.nodes_of_type(&ResponsibilityNodeType::Agent).len(), 1);
        assert_eq!(g.nodes_of_type(&ResponsibilityNodeType::Resource).len(), 1);
    }

    #[test]
    fn test_add_and_get_edge() {
        let mut g = ResponsibilityGraph::with_default_config();
        g.add_node(make_node("n1", ResponsibilityNodeType::Agent, Some("a1")));
        g.add_node(make_node(
            "n2",
            ResponsibilityNodeType::Resource,
            Some("a1"),
        ));

        let edge = make_edge("e1", ResponsibilityEdgeType::IntentCausesAction, "n1", "n2");
        g.add_edge(edge);

        assert_eq!(g.outgoing_from(&NodeId::from("n1")).len(), 1);
        assert_eq!(g.incoming_to(&NodeId::from("n2")).len(), 1);
        assert_eq!(
            g.edges_of_type(&ResponsibilityEdgeType::IntentCausesAction)
                .len(),
            1
        );
    }

    #[test]
    fn test_metrics() {
        let mut g = ResponsibilityGraph::with_default_config();
        g.add_node(make_node("n1", ResponsibilityNodeType::Agent, Some("a1")));
        g.add_node(make_node("n2", ResponsibilityNodeType::Agent, Some("a2")));
        g.add_edge(make_edge(
            "e1",
            ResponsibilityEdgeType::AgentDelegatesTo,
            "n1",
            "n2",
        ));

        let metrics = g.metrics();
        assert_eq!(metrics.agent_count, 2);
        assert!(metrics.cross_agent_edges >= 1);
    }

    #[test]
    fn test_evict_oldest() {
        let mut g = ResponsibilityGraph::new(GraphConfig {
            hard_max_nodes: 10,
            ..GraphConfig::default()
        });

        for i in 0..5 {
            g.add_node(make_node(
                &format!("n{}", i),
                ResponsibilityNodeType::Resource,
                None,
            ));
        }

        assert_eq!(g.node_count(), 5);
        g.evict_oldest(2);
        assert_eq!(g.node_count(), 2);
    }

    #[test]
    fn test_remove_node_cleans_edges() {
        let mut g = ResponsibilityGraph::with_default_config();
        g.add_node(make_node("n1", ResponsibilityNodeType::Agent, Some("a1")));
        g.add_node(make_node(
            "n2",
            ResponsibilityNodeType::Resource,
            Some("a1"),
        ));
        g.add_edge(make_edge(
            "e1",
            ResponsibilityEdgeType::IntentCausesAction,
            "n1",
            "n2",
        ));

        let removed = g.remove_node(NodeId::from("n1"));
        assert!(removed.node.is_some());
        assert!(!removed.removed_edges.is_empty());
        // n2 should still exist.
        assert!(g.has_node(&NodeId::from("n2")));
        // But e1 should be gone.
        assert!(g.get_edge(&EdgeId::from("e1")).is_none());
    }
}

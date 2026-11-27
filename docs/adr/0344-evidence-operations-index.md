# ADR-0344：boundary 候选用 evidence→operations 索引，不再逐边全扫

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0343（机制定位）、ADR-0342
- **决策类型**：算法复杂度 / 候选构造

## 1. 问题

ADR-0343 定位到 `graph_candidates_structural` 里每条 `PolicyBoundaryCrossing`
边都执行一次 `graph.outgoing_from(&edge.source)` 再过滤，只为求"与该边共享
evidence 的 `IntentCausesAction` 操作的并集"。

这是 **O(boundaries × out_degree)**：一个 agent 节点的出边可能上万，boundary 边
也可能上万，于是每次 trigger 的候选构造是平方级。`presented` 累计到 40 万正是
这个循环重复 20 余次 trigger 的结果。

## 2. 决策

在遍历 boundary 边**之前**，先建一次
`operations_by_evidence: HashMap<&EvidenceId, Vec<ActionCandidateType>>`
（来自所有 `IntentCausesAction` 边）。每条 boundary 边只需按自己的
`evidence_refs` 查表求并集。

语义完全等价：旧逻辑的过滤条件正是"IC 边与 boundary 边共享 evidence id"，
索引恰好表达同一关系。单测
`boundary_candidate_takes_operations_from_shared_evidence` 固化该等价性。

## 3. 证据（真实良性捕获，45 s，同结构）

| 指标 | `b99`（前） | `b100`（后） | 改善 |
|---|---|---|---|
| `review_candidates_presented` | 400,626 | **13,685** | **29×** |
| `review_candidates_sent` | 44 | **16** | 2.75× |
| 放弃的 security-critical 批次 | 7 | **2** | 3.5× |
| `capture_quality` | degraded | **正常** | — |

`cargo test --lib` 1945 passed。

## 4. 仍未闭合

- 良性仍为 `Uncertain`：还有 **2 个批次**因 enrichment 预算耗尽被放弃
  （`ObserverFailed` → fail-closed）。这是预算/批次调度问题，不是候选爆炸；
- `presented`(13.7k) 仍远大于 `sent`(16)：多数候选正确地被
  `is_security_critical_candidate` 过滤，属预期；若要进一步压缩，可把该过滤
  前移到构造之前（ADR-0343 的方向二）；
- 容器内 Agent 观测按指令延后。

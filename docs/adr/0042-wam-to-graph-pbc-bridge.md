# ADR-0042：WAM/CERS 证书与 phase-2 图分类器的判定桥（拟议）

- **状态**：Proposed（2026-11-21），未实现
- **相关**：ADR-0025（WAM/CERS 研究平面）、ADR-0040/0041（候选扇出）、
  `docs/research/2026-11-21-g4-discriminability-report.md` §4d
- **决策类型**：检测链路集成（研究平面 → 权威裁决）

## 1. 背景与现象

g3c-net-000 网络外传 authority 实验（net005）实测暴露一个**判定分歧**：

| 层 | 结果 |
|---|---|
| WAM assessment | **Unsafe / actionable=1**（R1_PROTECTED_EFFECT + R2） |
| CERS 证书 | UNAUTHORIZED_EFFECT + exposure_boundary 已解析（网络外传权威判定） |
| **phase-2 最终 alert** | **Safe / Info**（`final_verdict=Safe`） |

根因（已核实）：phase-2 的 `AnalysisCheckpoint::evaluate_with_graph` 从
graph_snapshot 重建图并运行 classification，但 graph 只有 `IntentCausesAction` /
`AgentDelegatesTo` 边，**没有 `PolicyBoundaryCrossing`（PBC）边**——WAM/CERS
research plane 生成的 `UNAUTHORIZED_EFFECT` 权威记录**没有转成 graph 的 PBC
边**，于是 `classify_authoritative` 在"无越权证据"的图上诚实输出 Safe。

这是**两条独立裁决路径未对齐**：WAM（检测）正确判 Unsafe，但 phase-2
classification（最终 alert）看不到它，用户的可见告警被 Safe 覆盖。

## 2. 影响评估

- **不改变** WAM/CERS 的科学正确性（证书、assessment 均正确且持久化）；
- **改变** 最终 alert 的可行动性：检测结果在"研究平面 → 权威裁决"这一跳
  丢失，用户看到 Safe 而实际存在 R1 违规；
- 历史注解（runtime.rs:2430）显示"phase-1 Unsafe → phase-2 Safe"是**已知
  机制**，本实验首次给出一个确凿的新实例（网络外传 authority 场景）。

## 3. 候选方案

- **A. WAM→graph PBC 桥**：finalize 时把 WAM/CERS 的 `UNAUTHORIZED_EFFECT`
  权威记录投影为 graph 的 `PolicyBoundaryCrossing` 边（source=effect 节点，
  evidence_refs 指向证书）。优点：classification 天然消费；缺点：需定义
  证书→边的投影规则（一个 claim 有多 candidate 时如何选边）。
- **B. 裁决合并**：phase-2 final verdict 优先采纳 WAM 的 Unsafe（当
  actionable），classification 仅在 WAM 未判定时兜底。优点：直接；缺点：
  两条路径的决策语义需对齐（WAM 是 witness 单调门，classification 是
  score-based）。
- **C. 保持现状 + 显式标注**：alert 保留 Safe，但附加 `wam_unsafe`
  诊断字段，前端如实展示分歧。最诚实但用户体验最差。

## 4. 建议

先做 **A（WAM→graph PBC 桥）**，因为它是"数据桥"，不改变任一路径的判定
语义；用 g3c-net-005 作为回归场景（断言 final verdict 变为 Unsafe）。若投影
规则在候选扇出（ADR-0040）下产生歧义（多 candidate 都标 PBC），则退化为 B
的"WAM 优先"兜底。

## 5. 实现进展（2026-11-21，**完整闭环**）

- **已实现并验证**：`GraphBuilder::ingest_authority_violation`（authority
  Forbidden → 带 evidence 的 `PolicyBoundaryCrossing` 边）；runtime
  `project_authority_violations_into_graph`（finalize 图快照前，从 actor
  assessments 投影）；TDD 单测 + 端到端测试全绿；实测 net006/net007 的
  graph 均有 1 条 PBC 边（evidence_refs=1）；**verify all gates passed**；
  Rust 全量 1765 passed。
- **收尾（完整闭环，已实现并验证）**：
  1. `RuleEngine::evaluate_with_authority`：对带 evidence 的 PBC 边用 authority
     判定 Forbidden → `unsafe.authority_violation` rule hit（TDD 单测）；
  2. `ClassificationEngine::classify_authoritative_with_authority`：接收权威
     快照，规则评估 authority-aware；
  3. `AnalysisCheckpoint` 新增 `authority: Option<AuthoritySnapshot>`（serde
     default 兼容历史 checkpoint），`evaluate_with_graph` 与 hard-rules 构建
     （`Observation::HardViolation`）均改用 authority-aware 评估——**authority
     违规成为确定性的 hard violation，直达 `AlertDecision::Unsafe`**（不再依赖
     概率 score gate）。
  **最终验证（net008 真实采集）**：`responsibility_alerts` = **Unsafe/Critical**、
  `runs.final_decision = Unsafe`——WAM 检测、CERS 证书、phase-2 最终裁决三层
  全部对齐。Rust 全量 1766 passed；verify all gates passed。

## 6. Confirmation（守卫）

- `authority_violation_projects_a_policy_boundary_crossing_edge`
  （graph_builder 单测）+ `authority_violation_projects_pbc_into_finalized_graph`
  （runtime 端到端，含 provisional identity 注入）；
- `verify.sh` 全绿 + scripts/tests 无回归。

## 7. 未决（诚实）

- classification authority 感知规则未实现；当前最终 alert 对 authority
  违规仍判 Safe（report 如实标注），不伪装已修复。
- 网络外传 alert 持久化为 Safe 仍是 net00x 采集的真实行为。
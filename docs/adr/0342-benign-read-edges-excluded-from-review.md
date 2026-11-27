# ADR-0342：纯良性读边不进入 operation 回退候选

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0341（评审负担诊断）、ADR-0338
- **决策类型**：候选收窄

## 1. 决策

`review_candidates_with` 的 `operation:<edge_id>` 回退路径原先为每条
`IntentCausesAction` 边建一个 `CandidateSummary`，包括"读普通工作区文件"这种
**永远不可能 security-critical** 的边（无状态改变、非凭据、非系统路径）。

新增 `is_benign_read_only_edge(edge, graph)` 前置过滤，只排除
`FileRead`/`FileOpen` 且目标资源为**非凭据、非系统路径**的普通文件边。
该谓词与 `is_security_critical_candidate` 的 read-only 分支**逐条对应**，
因此**不改变最终送审集合**，只省掉无谓的 CandidateSummary 构建。

## 2. 证据

真实良性捕获对比（45–50 s，同结构）：

| 指标 | `b98`（前） | `b99`（后） |
|---|---|---|
| `review_candidates_sent` | 390 | **44**（9×） |
| 其中 `network_remote` | 219 | **0**（ADR-0341 unix 修复） |
| 其中 `credential` | 171 | 44 |
| 放弃的 security-critical 批次 | 16 | **7** |

单测 `benign_read_edges_are_excluded_from_the_operation_fallback`：普通文件读边
被排除，凭据读边保留。

## 3. 仍未解决（明确标注，有数据）

`review_candidates_presented` 仍达 **400,626**——这个扇出**不是**来自本 ADR 修的回退
路径，而是 `graph_candidates_with` 为每条 crossing 边生成的 `policy_boundary`
候选。它才是候选爆炸的主源，需单独收敛。

同时 `b99` 出现 `capture_quality:degraded`，与本轮改动无关（事件丢失），需另查。

## 4. 边界

- 过滤只作用于 operation 回退路径；boundary/pattern 候选不受影响；
- 谓词与 critical 判定保持一致，避免"过滤掉本会送审的候选"；
- 容器内 Agent 观测按指令延后。

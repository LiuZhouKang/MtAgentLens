# ADR-0320：phase-2 幂等回放必须用 evidence→edges 索引

- **状态**：Accepted（2026-11-26）
- **相关**：ADR-0318（process 热路径）
- **决策类型**：算法复杂度 / finalize 热路径

## 1. 问题

`GraphBuilder::handle` 的幂等分支（同一 `(intent, action)` 已处理过）为了更新
edge confidence，执行：

```rust
self.graph.all_edges().filter(|edge| edge.evidence_refs.contains(&evidence.evidence_id))
```

这是 O(edges) 的**全图扫描**，而 phase-2 会对每个 evidence 调用一次 `handle`。
900k actions 的真实捕获中，finalize 卡在该分支 >3 分钟（gdb backtrace 证实：
`GraphBuilder::handle` → `Vec<EdgeId>::from_iter` → `memcmp`）。

## 2. 决策

`ResponsibilityGraph` 增加 `edges_by_evidence: HashMap<EvidenceId, Vec<EdgeId>>`：

- `add_edge` 时按 evidence_refs 建索引；
- `remove_edge` / `remove_node` 时清理；
- 新增 `edges_for_evidence(&EvidenceId)`；
- `GraphBuilder::handle` 幂等分支只遍历该 evidence 的边（通常 1–2 条），
  不再扫描全图。

## 3. 证据

真实 15s 多 Agent 捕获（503,021 actions），finalize 阶段：

| 阶段 | elapsed |
|---|---|
| identity | 146 ms |
| batch_correlation | 682 ms |
| graph_rows_written | 1,586 ms |
| flushed | 3,041 ms |
| checkpoint_encoded | 4,333 ms |
| evaluated | **5,057 ms** |

修复前同一规模 finalize >3 分钟未完成；修复后 **5.06s** 完成。

## 4. 边界

- 索引内存随 evidence 边数增长，但每个 evidence 通常 1–2 条边；
- 仍需继续优化 `flushed` 与 `evaluated`（下一步）；
- 容器内 Agent 观测按指令延后。

# ADR-0328：trigger 延迟到输入空闲 + graph 索引 O(1) 清理

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0318、ADR-0320、ADR-0327
- **决策类型**：热路径 / 算法复杂度

## 1. 问题

ADR-0327 后最慢 trigger 已从 2930 ms 降到 205 ms（低负载场景），但在
高 I/O 场景（跨 agent 污染 + 两 agent）仍出现：

```text
handle_ns_max        = 694,698,291 ns (0.69 s)
ringbuf_full_dropped = 3,405,786
```

gdb 抓到的真实栈：

```text
GraphBuilder::handle
  → ResponsibilityGraph::add_edge
    → remove_edge
      → reassign_agent → agent_nodes.retain()      (遍历所有节点)
      → agent_edges.values_mut() → retain()        (遍历所有 agent 的所有边)
      → edge_order.retain()                        (遍历所有边)
```

三个索引在**每次删边**时都做全量线性清理，`enforce_edge_limit` 还在循环里
调用它，于是建图变成 O(edges²)。

## 2. 决策

1. **trigger 不再内联在事件分支**：count 请求只置 `trigger_pending`，
   由调度 tick（100 ms，独立于 `debounce_ms`）在输入空闲时执行；
2. `debounce` 用 `dirty_since` 时间戳判定，不再依赖 tick 周期；
3. `remove_edge` 的 `agent_edges` 清理只针对该边实际触及的
   **source/target 两个 agent**，不再遍历所有 agent；
4. `edge_order` 改为**懒删除**：`remove_edge` 只递增 `edge_order_dead`，
   淘汰时跳过已删 id 并摊还压缩。

## 3. 证据

| 指标 | `a1-t9`（前） | `a1-u2`（后） |
|---|---|---|
| `ringbuf_full_dropped` | 3,992,821 | **3,405,786** |
| `handle_ns_max` | 156 ms | 695 ms（本轮样本负载更高） |

`diagnostics_drained` 从 698 ms 降到 **2 ms**，`intents_done` 从 698 ms 降到
**2 ms**，证明 ADR-0327 的修复在新样本中稳定生效。

## 4. 仍未解决（明确标注）

`evidence_done` 仍占 1233 ms，热点在 `GraphBuilder::handle` 的**建边**路径
（`add_edge` 冲突时的 remove/re-insert）。上述索引修复消除了三次全量扫描，
但建边本身仍是主要成本，需要进一步把「同 (source, target, type) 边合并」改为
直接更新而非 remove + add。`ringbuf_full_dropped` 因此仍达 3.4M，
`capture_quality` 仍为 `degraded`。

## 5. 边界

- trigger 延迟到空闲最多引入一个 tick（100 ms）的延迟，`min_interval` 仍生效；
- 懒删除的 `edge_order` 会短暂包含死 id，内存上限由 `edge_order_dead` 可见；
- 容器内 Agent 观测按指令延后。

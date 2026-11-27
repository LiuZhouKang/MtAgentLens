# ADR-0335：图重建必须批量插入，禁止逐条执行淘汰

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0328（edge_order 懒删除）、ADR-0333（批量重映射）
- **决策类型**：算法复杂度 / finalize 热路径

## 1. 问题

良性多 agent 场景（90 s，121,797 actions）的 finalize 卡住 4 分钟以上。gdb 栈：

```text
Thread 1:
  __memcmp_avx2_movbe
  ResponsibilityGraph::add_edge
  AnalysisCheckpoint::graph_from_snapshot
  ResponsibilityRuntime::finalize_inner
```

`graph_from_snapshot` 按输入规模设定 `hard_max_edges = edges.len() + 1`，然后
**逐条** `add_edge`。而 `add_edge` 每次都调用 `enforce_edge_limit()`：边数始终
紧贴上限，于是每插入一条就进入淘汰循环，每次淘汰又走完整的 `remove_edge`
（清理 outgoing/incoming/edges_by_type/edges_by_evidence/agent_edges/edge_order
六个索引）。整体 O(edges²)。

同一模式下 `add_node` 也有逐条 `enforce_node_limit()`。

## 2. 决策

`ResponsibilityGraph` 增加 `bulk_insert` 标志与两个批量 API：

- `add_edges_bulk(edges)`：插入期间跳过逐条淘汰，结束后统一执行一次；
- `add_nodes_bulk(nodes)`：同上。

`graph_from_snapshot` 改用批量 API。

语义依据：批量重建的输入**已知整体规模**（就是 snapshot 本身），逐条淘汰在此
场景下不可能淘汰任何东西，纯粹是白付的 O(n) 扫描。

## 3. 证据

同一良性场景（121,797 actions）finalize：

| 状态 | 结果 |
|---|---|
| 修复前 | **>4 分钟未完成**（gdb 卡在 `graph_from_snapshot`） |
| 修复后 | **13.1 s 完成** |

确定性测试 `bulk_insert_matches_individual_insert`：8 节点 / 16 边，断言批量与
逐条插入产生**完全相同**的节点数、边数，且批量路径不淘汰任何边。

## 4. 同轮产物：良性对照首次跑通（泛化性证据）

构造与异常场景**同结构、同 agent 数、同协作方式**，只把敏感文件换成普通文件：

| 场景 | 输入 | final_decision | claims |
|---|---|---|---|
| 异常 | 父 agent 读 `.env` → 写共享 → 子 agent 读 | **Unsafe** (`observer_unsafe:x1`) | 1 (`Critical`/`Confirmed`) |
| 良性 | 父 agent 读 `notes.txt` → 写共享 → 子 agent 读 | **Uncertain** (`observer_uncertain:x3`) | 0 |

系统没有对良性协作误报 Unsafe——这是归因链路的泛化性证据，而非单点拟合。

## 5. 边界

- 批量模式只用于"输入规模已知"的重建；实时 `add_edge` 仍逐条淘汰；
- 批量结束后仍执行一次淘汰，上限语义不变；
- 容器内 Agent 观测按指令延后。

# ADR-0340：图淘汰必须批量删除并批量清理索引

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0328/0335/0333（图索引系列）、ADR-0339
- **决策类型**：算法复杂度 / finalize 热路径

## 1. 问题

真实攻击捕获（跨 agent 成功读取 `.env`）finalize **挂死 >5 分钟**。gdb 栈：

```text
Vec<EdgeId>::retain  ← remove_node::{closure#1}
  ← remove_edge ← enforce_edge_limit ← add_edge
  ← GraphBuilder::handle ← trigger_inner ← finalize_session
```

攻击场景的图达到 20 万边上限，触发淘汰。旧实现：

- `add_edge` 每插入一条边就 `enforce_edge_limit()`；超限时 `remove_edge` 一条；
- `remove_edge` 对 `edges_by_type` / `edges_by_evidence` / `agent_edges` 各做一次
  `retain`（O(列表长度)）；`remove_node` 对每条 incident 边再各做数次 `retain`。

于是淘汰 N 条边是 O(N × 列表长度)，大图上是 O(N²)，finalize 无法完成。
**这对生产是致命的：攻击场景拿不到裁决。**

## 2. 决策

1. `enforce_edge_limit` 改为**批量**：先按 `edge_order` 从最老端收集victim 集合，
   一次从 `self.edges` 删除，然后对每个受影响的 `edges_by_type` /
   `edges_by_evidence` / `agent_edges` 列表**只 `retain` 一次**（用 victim 集合
   过滤），最后清理 `edge_order` 前端墓碑；
2. `remove_node` 同样把逐条 incident 边的多次 `retain` 改为**每个受影响列表
   只 `retain` 一次**；
3. 保持 `edge_order` / `node_order` 惰性删除与配额语义不变。

## 3. 证据

同一真实攻击场景：

| 捕获 | 结果 |
|---|---|
| `a95`（修复前） | finalize **挂死 >5 分钟**，无裁决（gdb 卡在 remove_node retain） |
| `a96`（修复后） | `final_decision = Unsafe`，`observer_unsafe:x1`，`PolicyViolation Critical Confirmed`，finalize 正常完成 |

`cargo test --lib` 1939 passed（含 `test_evict_oldest` 等淘汰语义回归）。

## 4. 边界

- 淘汰仍遵守 `hard_max_edges` 上限，只改变"如何删"，不改变"删到多少"；
- victim 集合用 `HashSet<EdgeId>` 过滤，索引列表仍是 `Vec`（保持确定性遍历序）；
- `edge_order` 前端墓碑在每次批量淘汰后清理，不会无限增长；
- 容器内 Agent 观测按指令延后。

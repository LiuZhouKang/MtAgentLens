# ADR-0336：WAM 弃权不等于 Observer 弃权

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0335（批量插入）、ADR-0333
- **决策类型**：语义一致性 / 可诊断性

## 1. 问题

良性对照捕获（`benign-v3`）出现自相矛盾的 provenance：

```text
final_decision = Uncertain
provenance = ["observer_uncertain:x3", "triage:low"]
observer_calls = 0        ← Observer 从未被调用
```

`observer_uncertain:x3` 声称 Observer 三次不确定，但 runtime 的 Observer
调用计数为 0。

根因在 `aggregate_final_decision`：

```rust
Observation::WamReviewed { actionable: false, .. } => {
    uncertain_verdicts += 1;      // ← WAM 弃权被记成 Observer 弃权
}
```

`Observation::WamReviewed` 的文档明确写着「只记录、不抬升裁决」，但实现把
研究平面（WAM/CERS）的弃权混入了 Observer 的弃权计数。两个**不同子系统**的
证据被合并成一个数字，于是 provenance 指向了错误的子系统。

## 2. 决策

1. 新增独立计数 `wam_abstentions`，`WamReviewed{actionable:false}` 只递增它；
2. provenance 新增 `wam_reviewed:xN` 标签，与 `observer_uncertain:xN` 并列；
3. WAM 弃权仍会让 run 进入 review 分支（它是"证据不足"的真实信号），但
   **理由文本改为指向研究平面**，不再描述成 Observer 的裁决。

## 3. 证据

同一良性场景（同结构、同 agent 数）：

| 捕获 | provenance |
|---|---|
| `benign-v3`（修复前） | `["observer_uncertain:x3", "triage:low"]`，而 `observer_calls=0` |
| `benign-v5`（修复后） | `["observer_uncertain:x2", "triage:low"]`（真实 Observer 弃权） |

确定性测试 `wam_abstention_is_not_reported_as_observer_uncertain`：
两条 WAM 弃权 ⇒ provenance **不得**出现 `observer_uncertain`，**必须**出现
`wam_reviewed`。

## 4. 同轮修复：`node_order` 的 O(n²)

良性场景 finalize 再次卡住 >5 分钟。gdb 栈：

```text
Vec<EdgeId>::retain → remove_node → remove_edge
  → enforce_edge_limit → add_edge → GraphBuilder::handle
```

ADR-0335 让 `graph_from_snapshot` 走批量插入，但 `trigger` 路径仍逐条
`add_edge`，而 `enforce_edge_limit` / `enforce_node_limit` 在循环里调用
`remove_node`，`remove_node` 又对 `node_order` 做 `retain`（O(nodes)）——
整体 O(n²)。

修复：`node_order` 改为 `VecDeque` + 惰性删除（与 ADR-0328 的 `edge_order`
同构），淘汰时 `pop_front` 跳过墓碑，且**墓碑不占淘汰配额**（首版实现让墓碑
占配额，被 `test_evict_oldest` 抓到并修正）。

效果：良性场景 finalize 从 >5 分钟卡死变为 **14.5 s 完成**。

## 5. 边界

- WAM 弃权仍触发 review（不改变裁决保守性），只改变归因标签；
- 惰性删除的墓碑由 `node_order_dead` 计数，淘汰时摊还清理；
- 容器内 Agent 观测按指令延后。

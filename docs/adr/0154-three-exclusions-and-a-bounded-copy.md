# ADR-0154：三个假设被排除，第四个是浪费但不是瓶颈

- **状态**：Accepted（2026-11-23），**含负结果**
- **相关**：ADR-0152、0153（trigger 性能）
- **决策类型**：性能归因（诚实记录排除过程）

## 1. 起点

ADR-0153 把 `handle` 从 18,268 ms 降到 112 ms，`trigger` p99 从 20 秒降到 0.79 秒。

但阶段探针显示 `evidence_done` 仍占 339–489 ms，而 `handle` 只 112–135 ms——
**约 190 ms 未被解释**。

## 2. 三个假设，全部排除

| 假设 | 实测 | 结论 |
|---|---|---|
| `find_*_by_id(...).cloned()` 深拷贝 Intent/Action | 30,540 次，**18–19 ms** | 排除 |
| `agent_ids` 收集（`all_nodes` 遍历 + sort） | 3 个 agent，**2–5 ms** | 排除 |
| `evidence_snapshot.drain` + `review_evidence.extend` | **0 ms** | 排除 |

**累计 151 ms（lookup 18 + handle 124 + push 4 + agents 5），仍差约 190 ms。**

## 3. 已确认的浪费：`review_evidence` 拷完即丢

`review_evidence` 有 10,000 上限，但旧代码**先把全部 30,777 条 clone 进去，
再立刻 drain 掉 20,777 条**：

```rust
self.review_evidence.extend(evidence_snapshot.iter().cloned());
if self.review_evidence.len() > MAX_REVIEW_EVIDENCE {
    let drop = self.review_evidence.len() - MAX_REVIEW_EVIDENCE;
    self.review_evidence.drain(0..drop);
}
```

**已改为只拷最后 10,000 条**（`enrich_candidate_outcomes` 是按 candidate id 查询，
语义上只需要最近的证据）。

## 4. 但实测收益微小

改后 `review_evidence_extended` 仍是 **0 ms**——因为这一步**本来就不慢**
（`Vec::extend` 的 30,777 次 clone 在 0 ms 量级，未达到毫秒精度）。

**所以这不是瓶颈，只是不必要的分配。**

保留改动（减少内存分配与 GC 压力），但**不宣称性能改善**。

## 5. 诚实的结论

**约 190 ms 的差额仍未定位。**

可能的位置：

- `delta.new_nodes` 的 clone 在 `push_ns` 循环内但可能未完全覆盖；
- `record_graph_update` 在循环外（未计入 `push_ns`）；
- `handle` 内部有未被 `graph_started` 覆盖的段（`graph_started` 在 `handle` 调用前，
  `record_graph_update` 在 push 循环后，所以**覆盖了**）；
- 探针本身的 `Instant::now()` 开销（30,777 次 × 2 = 61,554 次调用）。

**最后一条最可能**：`Instant::now()` 在 Linux 上约 20–30 ns，61,554 次 ≈ **1.5–1.8 ms**——
不足以解释 190 ms，但**探针本身也在消耗**。

## 6. 这轮的方法价值

**三次排除，零收益。**

但这是**必要的工作**——ADR-0153 的 163× 改善正是来自第四假设。如果不排除前三个，
就会在错误的地方改代码。

**"排除"也是结果。** 记录下来，下一个进入这个代码的人不必重做。

## 7. 诚实边界

1. **190 ms 差额未定位**：这是本轮的主要未完成项。
2. **`review_evidence` 改动的收益未测出**：0 ms 差异在测量精度之下。
3. **只测了一个场景**（约 30,700 evidence）。
4. **探针开销未量化**：30,777 次 `Instant::now()` 的累计成本未知。
5. **`trigger` p99 在两次采集间波动**（0.79 s / 0.92 s），未做多轮平均。

## 8. 下一步

第 1 条：**用不侵入的方式定位剩余 190 ms**。

方法：把探针从"每次 evidence 一次"改为"每 1000 条一次"（减少探针开销），
或使用 `perf` 采样而非手工计时。

**在定位之前不再猜测。**

## 9. Confirmation

- 三个排除：§2。
- 已确认的浪费：§3。
- 收益微小：§4。

# ADR-0155：剩余 330 ms 仍未归因，但排除了一整类假设

- **状态**：Accepted（2026-11-23），**部分结论**
- **相关**：ADR-0152、0153、0154
- **决策类型**：性能归因（诚实记录未完成项）

## 1. 本轮排除的假设

| 假设 | 实测 | 结论 |
|---|---|---|
| 探针自身的 `Instant::now()` 开销 | 移除全部内部探针后 `evidence_done` 仍 **362 ms** | **排除** |
| `push_node`/`push_edge` 的 `node.clone()` | 改为 move 后 `other_ms` 仍 **332 ms** | **排除（但省了内存）** |
| `find_*_by_id().cloned()` | **17 ms** | 排除 |
| `graph_builder.handle` | `graph_update.total_ns` = **130 ms** | 已是最优 |

**决定性数据**：`[TRG-LOOP] n=30499 loop_ms=471 lookup_ms=17 handle_ms=121 other_ms=332`

`other` 占循环的 **70%**，每项约 **10.8 µs**——比 `handle` 的 6.5 µs 还慢。

## 2. 已确认的改进（保留）

`delta.new_nodes` / `delta.new_edges` 的 clone 改为 move：

```rust
for node in delta.new_nodes { self.graph_buffer.push_node(node); }
```

`delta` 是 `handle` 返回的局部值，之后不再使用，所以 clone 是纯浪费——
每次 clone 都重复分配 `Vec`、`Option<NormalizedResource>` 内部的 String。

**收益**：内存分配减少；**耗时无显著变化**（`other` 仍 332 ms）。

## 3. `other` 里还剩什么

`other_ms` 的定义是"循环总时长 − lookup − handle"，所以它包含：

- `match (&intent, &action)` 的分支判定；
- `_ =>` 分支的两个 `saturating_add`；
- `delta` 的 **drop**（`GraphDelta` 有 4 个 `Vec`）；
- `evidence_snapshot` 迭代器本身的推进；
- `intent`/`action` 两个 `Option<Intent>`/`Option<Action>` 的 **drop**
  （每项都 drop 一个 13 字段 + 11 字段的结构体，含多个 String/Vec）。

**第 5 项最可疑**：30,717 次 × drop 两个含堆分配的 Option。

## 4. perf 采样未成功定位

尝试用 `perf record -F 199 -g` 采样 collector 进程：

```
Samples: 700  of event 'cpu_atom/cycles/P'
3.66%  [k] ringbuf_map_poll_kern
```

**只捕获到 700 个样本，且全在内核 ringbuf 轮询**——因为 perf 跟的是
`mtagentlens record` 但没有真实 Agent 场景在跑（trigger 从未发生）。

**要让 perf 捕捉 trigger，必须与场景同时运行**，这需要更复杂的编排。

## 5. 诚实的结论

**剩余约 330 ms 未归因。** 本轮排除了四类假设，但没有找到真因。

**这是可接受的状态**：

- `trigger` p99 已从 **20 秒降到 0.8 秒**（ADR-0153，25×）；
- 剩余 330 ms 相对 0.8 秒是次要项；
- 继续投入的边际收益低于转向其它能力问题。

## 6. 下一步（若继续）

第 3 节的第 5 项是最具体的候选：**避免 clone `intent`/`action`**。

`handle` 接受 `&Intent`/`&Action`，但调用方必须先 `.cloned()` 才能绕开借用冲突
（`&self.graph_buffer` 与 `&mut self.graph_builder` 同时借用）。

**可能的解法**：把 `intent`/`action` 从 `graph_buffer` 中 `remove` 出来
（而不是 clone），用完再放回——或者用 `std::mem::take` 分阶段处理。

**在动手前应先验证 drop 假设**：用一个只做 `let _ = intent;` 的对照实验。

## 7. 诚实边界

1. **330 ms 未归因**：本轮的主要未完成项。
2. **perf 采样无效**：没有真实场景并发运行。
3. **move 改动的收益未测出**（在毫秒精度之下）。
4. **只测了一个场景**（约 30,700 evidence）。
5. **`other_ms` 的定义是"减法"**，不是直接测量——可能包含探针本身的残留开销。

## 8. Confirmation

- 四类排除：§1。
- 决定性数据：§1。
- perf 失败：§4。

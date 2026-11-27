# ADR-0327：trigger 热路径禁止同步阻塞 IO 与整对象克隆

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0318（process 消费者停顿）、ADR-0320（evidence 索引）
- **决策类型**：热路径 / 吞吐

## 1. 问题

真实捕获（`a1-t8`，两 agent，跨 agent 污染场景）：

```text
slowest_trigger_ms = 2930
phases: diagnostics_drained=698  evidence_done=2465  classified=2864
handle_ns_max      = 2,007,674,506 ns  (2.0 s)
ringbuf_full_dropped = 12,587,844
```

两个具体缺陷：

1. **`drain_diagnostics` 用 `write_blocking().await` 逐个同步写库**
   （698 ms）。trigger 运行在事件 drain 循环内，等待写库期间完全不消费
   ringbuf；
2. **evidence 循环对每条 evidence 克隆整个 Intent 和 Action**
   （`.cloned()`，1767 ms）。该循环每条 evidence 执行一次，克隆把
   `Vec`/`Option<NormalizedResource>` 全部复制一遍。

## 2. 决策

1. `NonLink` 诊断改为**非阻塞** `write`：诊断是解释性数据，不承载任何 claim，
   写满时可丢，由 `lost_persist_count` 报告；热路径不得等待写库；
2. evidence 循环**借用** buffer 中的 Intent/Action，不再 `.cloned()`；
3. 新增有界诊断字段（不随 trigger 次数增长）：
   `trigger_phases_total_ms`（最慢 trigger 总时长）、`trigger_intent_content_ms`、
   `trigger_intent_pbc_ms`、`trigger_phases`（仅保留最慢一次的阶段分布）。

## 3. 证据

同一场景真实捕获对比：

| 指标 | 修复前 `a1-t8` | 修复后 `a1-t9` | 改善 |
|---|---|---|---|
| 最慢 trigger | 2930 ms | **205 ms** | 14× |
| `diagnostics_drained` | 698 ms | **11 ms** | 63× |
| `evidence_done` | 2465 ms | **67 ms** | 37× |
| `handle_ns_max` | 2008 ms | **156 ms** | 13× |
| `ringbuf_full_dropped` | 12,587,844 | **3,992,821** | 3.2× |

## 4. 仍未解决（明确标注）

修复后仍丢 3.99M 事件、`handle_ns_max=156 ms`。剩余停顿在 `classified`
阶段（137 ms）与更底层的每事件处理，需要把 trigger 整体移出事件 drain
循环（独立 worker + 有界队列），这是 ADR-0318 §2 的既定方向，尚未实施。

因此 `capture_quality` 在这些高 I/O 场景下仍为 `degraded`。

## 5. 边界

- 诊断数据可丢，claim/evidence/alert 仍走阻塞写；
- 容器内 Agent 观测按指令延后。

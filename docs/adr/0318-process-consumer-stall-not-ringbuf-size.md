# ADR-0318：process probe 丢事件是消费者停顿，不是 ringbuf 太小

- **状态**：Accepted（2026-11-26）
- **相关**：ADR-0195（ringbuf 尺寸）、真实 Claude Code 跨进程多 Agent 捕获
- **决策类型**：热路径 / 性能

## 1. 实测

真实捕获 `claude-a1,claude-a2`（75s，两个 Claude Code 进程）：

```text
ringbuf_full_dropped = 2,990,787
handle_calls         = 5,291,487
handle_ns_avg        = 3,920 ns
handle_ns_max        = 3,058,502,187 ns  (3.06 s)
flush_ns_max         = 612,166 ns
peak_fine_per_s      = 3,867,560
```

ringbuf 已经是 **512 MiB**（`process.bpf.c`），继续加大不能解决单次 3.06s 的停顿：
在停顿期间消费端完全不 drain，按 3.8M events/s 的峰值可丢数百万事件。

## 2. 决策

1. **不做有损采样**（例如每 N 个 read 丢一个）来换绿灯；那会把"观测完整性"变成近似值，
   且无法与 claims/root cause 的确定性要求兼容。
2. 下一阶段必须把 **ResponsibilityRuntime 的同步触发/图更新/分类** 从 process event
   drain 热路径移出（独立 worker + 有界队列），保证 `handle_event` 不阻塞 3s。
3. 在移出之前，保留现有 `handle_ns_max` / `ringbuf_full_dropped` 诊断，作为回归门；
   任何新的 inline 工作都必须有明确的延迟预算。
4. run-metrics 新增 `trigger_phases`（每个 `__trg!` 阶段的 elapsed ms），
   下一次真实捕获可直接定位是 graph、evidence、claims 还是 persist 阶段造成停顿。

## 3. 证据

- `/tmp/a1-real-spawn2/record.log` 的 `PROCESS_RINGBUF_STATS`；
- 同一捕获 `agent_identities=2`，说明多 Agent 识别本身工作，但 delegation 记录受丢事件影响。

## 4. 已定位并修复：phase-1 alert 的 graph snapshot clone

`trigger_phases` 显示 `claims_built` 仅 48ms，但 trigger 总耗时 3.8s；停顿在
`AlertBuilder::compose_with_context` 的 **整图 clone**（`graph.all_nodes()/edges()`）。
phase-1 provisional alert 不需要完整 snapshot（UI 有独立 graph，phase-2 会写 canonical graph）。

修复：`ComposeContext.include_graph_snapshot`，phase-1 为 false（只保留 metrics），
phase-2 仍为 true。

真实 light 多 Agent 捕获前后：

| 指标 | 修复前 | 修复后 |
|---|---|---|
| `handle_ns_max` | 3,892,586,313 ns | **128,263,252 ns** |
| `ringbuf_full_dropped` | 2,596,377 | **0** |
| `capture_quality` | degraded | **healthy** |

## 5. 边界

- 容器内 Agent 观测按指令延后；
- 512 MiB ringbuf 是当前上限，不通过继续扩大掩盖停顿；
- 该 ADR 只定义问题与方向，不宣称已修复。

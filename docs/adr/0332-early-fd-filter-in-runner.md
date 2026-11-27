# ADR-0332：无路径读必须在 runner 层丢弃（首次实现零丢事件）

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0331（Rust 侧无路径读过滤）、ADR-0193（内核不做 fd→path）
- **决策类型**：吞吐 / 分层位置

## 1. 问题

ADR-0331 在 `dispatch_event` 丢弃无路径 read，`actions_produced` 从 195,694 降到
35,433。但真实捕获仍显示：

```text
capture.log 中 FILE_READ = 136,376，全部无路径
pathless_reads_dropped = 1,130,622
ringbuf_full_dropped = 389,846
```

即：**过滤发生得太晚**。事件已经穿过 ringbuf、被 userspace 读取、解析成 JSON、
构造 Event、进入 analyzer 链，才在 dispatch 处被丢弃。ringbuf 与 JSON 解析的成本
已经付出。

## 2. 决策

把过滤前移到 `ProcessRunner::run()` 的 `filter_map`，**在构造 Event 之前**：

- runner 维护 `FdOpenIndex`（有界，只存 `(pid, fd)` 数字，**不存路径**，
  遵守 ADR-0193 内核不做 fd→path 的边界）；
- `FILE_OPEN` 登记，`FILE_CLOSE` 注销；
- `FILE_READ` 且该 `(pid, fd)` 未登记 ⇒ 直接丢弃，不构造 Event。

保守性约束：**只有当该 pid 已观察到至少一次 open 时才启用丢弃**。若某进程的
open 全部丢失，它的 read 仍会被转发，避免把合法访问误丢。

## 3. 证据

同一场景真实捕获对比：

| 指标 | `a1-v2`（dispatch 过滤） | `a1-v3`（runner 过滤） | 改善 |
|---|---|---|---|
| `ringbuf_full_dropped` | 389,846 | **0** | **归零** |
| `handle_calls` | 6,489,841 | **2,422,481** | 2.7× |
| 最慢 trigger | 341 ms | **92 ms** | 3.7× |
| `capture_quality` | degraded | **不再降级** | — |
| capture.log 中 FILE_READ | 136,376 | **3,228** | 42× |

`decision_provenance` 只剩 `observer_failed`（Observer 是 mock）与 `triage:low`，
不再有 `capture_quality:degraded`。

**这是本项目首次在高 I/O 多 agent 真实捕获中实现零 ringbuf 丢事件。**

确定性测试 `fd_index_drops_reads_on_unopened_descriptors_only` 覆盖：
未观测 open 的 pid 不丢、已 open 的 fd 不丢、未 open 的 fd 丢、close 后重新丢、
写永不丢、跨 pid 隔离。

## 4. 边界

- 只丢「读 + 未观测 open」：不丢写、不丢有路径读、不丢网络/进程事件；
- fd 集合上限 65,536 条，超出后停止登记（退化为不过滤，安全方向）；
- fd 复用场景下 close→open 顺序若乱序，可能误丢一次读，方向保守；
- 容器内 Agent 观测按指令延后。

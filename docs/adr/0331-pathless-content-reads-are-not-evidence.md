# ADR-0331：无路径的内容读不是证据

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0330（agent 边界）、ADR-0327/0328（热路径）
- **决策类型**：分层错位 / 吞吐

## 1. 问题

ADR-0330 修好归因后，`ringbuf_full_dropped` 仍有 3,087,534。逐层统计后：

```text
actions = 195,694
  其中 FileRead = 180,084 (92%)
capture.log 中 FILE_READ = 147,674 条，全部 filepath 为空（只有 fd）
evidence = 150（其中无一条来自这些 read）
```

即：**92% 的 action 预算花在了对归因零贡献的读操作上**。它们连资源路径都没有，
无法支撑任何 claim，却要走完整的 classify → buffer → persist → correlation 链路。

这是分层错位：把"系统调用日志"当成了"行为证据"。读操作不改变系统状态，
没有路径时连"读了什么"都不知道。

## 2. 决策

在 `dispatch_event` 的 action 创建处加守卫：

- 事件是 `FILE_READ`；
- 且该 fd 在 fd→path 映射里**没有非空路径**；
- ⇒ 不产生 action，计入新诊断 `pathless_reads_dropped`。

保留的读：**有路径的读**（`/etc/passwd`、凭据文件等正是归因对象）。
保留的写：`FILE_WRITE` 即使无路径也保留——写改变状态。

## 3. 证据

同一场景真实捕获对比：

| 指标 | `a1-v1`（前） | `a1-v2`（后） | 改善 |
|---|---|---|---|
| `actions_produced` | 195,694 | **35,433** | 5.5× |
| `ringbuf_full_dropped` | 3,087,534 | **389,846** | **7.9×** |
| `pathless_reads_dropped` | — | 1,130,622 | 新增诊断 |

`capture_quality` 的降级条件之一是 `lost > 0`，本次仍为 389,846，因此仍是
`degraded`，但丢事件量已下降 87%。

## 4. 为什么不满足于此

仍有 38.9 万事件丢失，说明消费端吞吐仍不足（`handle_calls=6.49M`，
`handle_ns_max=345ms`）。剩余丢事件来自每事件固定成本与 trigger 共享线程，
需要 trigger 独立 worker 才能根治（ADR-0318 §2 既定方向）。

## 5. 边界

- 只丢"无路径 + 读"：不丢有路径读、不丢写、不丢网络/进程事件；
- fd 复用导致路径暂缺时，该次读被丢弃而非错误归因（保守方向）；
- 容器内 Agent 观测按指令延后。

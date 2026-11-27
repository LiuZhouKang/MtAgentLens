# ADR-0321：delegation 必须 peek 而非移除，权威阶段二次 drain

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0319（delegation 需要 EXEC 见证）、ADR-0316（同进程 subagent）
- **决策类型**：归因正确性 / finalize 时序

## 1. 问题

真实跨进程捕获（`claude-a1` → bash → `claude-a2`）：
`delegation_spawn_recorded=57` 但 `delegation_drain_records=0`，
`delegation_records` 表始终为空。

根因（两处）：

1. `DelegationTracker::try_delegation` **无条件先移除** origin（第 141 行
   `process_origins.remove`），即使非 agent / self-delegation 分支返回 None，
   origin 也已永久丢失；
2. live drain 用 **provisional** 身份：跨进程父子树在 provisional 阶段被归并
   为同一个 agent（self-delegation），全部被拒绝并移除；而 finalize 的**权威**
   解析本可以拆分出两个 agent，却从不做二次 drain。

## 2. 决策

1. `try_delegation` 改为 **peek**（`get`），只有真正产出 delegation 时才
   `remove`：被拒绝的 origin 保留，等待权威阶段拆分；
2. finalize 权威解析完成后，用权威 process→agent 映射执行**二次 drain**；
3. 新增诊断计数器：`delegation_exec_seen` / `spawn_recorded` / `drain_records`
   / `parent_unresolved`，让"没有 spawn"与"spawn 被丢弃"可区分。

## 3. 证据

真实捕获（15s，两 agent）：

```text
修复前：spawn_recorded=57, drain_records=0, delegation_records=0
修复后：spawn_recorded=57, drain_records=1, delegation_records=1
        (parent_pid=1825701 → child_pid=1825785)
```

确定性测试：

- `a_rejected_self_delegation_keeps_the_origin_for_a_later_distinct_agent`
- `drain_after_a_live_self_reject_uses_the_new_agent_lookup`

## 4. 边界

- `known_delegations` 去重在 finalize 前已记录的 pair 不会二次产出；
- 权威解析不拆分树时（单 agent），origin 保留后最终仍无记录，诊断可区分；
- 容器内 Agent 观测按指令延后。

---
status: accepted
date: 2026-11-18
---

# 0030 — WAM 有界 pending 窗口不把未关联 action 当作事实灌入 actor

## Context

`ResponsibilityRuntime` 维护 `wam_pending_actions`（上限 512），用于等待
correlation witness 把 Action 与 Intent 关联。旧实现在窗口溢出时把最旧
Action 以 `ingest_wam_action(action, None)` 灌入 actor，生成 `action:<id>`
的 dispatch/effect facts，并在注释中明确“never staged”。

实测证据（2026-11-18）：

- 10M process 合成负载的保留 DB 中 `wam_assessments=0`、
  `cers_certificates=0`、`attribution_results=0`；这些 action-only facts
  没有产生任何 assessment/certificate。
- 同一 2M process A/B（同 binary，`MTL_WAM_INGEST_UNLINKED_ACTIONS` on/off，
  6 对交替）：off 的 wall 中位数约 **11.3s vs 14.9s（−24%）**，
  route **约 246k vs 180k ev/s（+36%）**，peak RSS **约 288MB vs 357MB**。
- 10M on/off：**76.1s → 59.7s（−21.6%）**，route **175.7k → 224.6k ev/s
  （+27.9%）**，peak 906→830MB；DB 均为 1.899GB。

action-only facts 在 kernel 中不会形成 staged claim；被逐出 pending 窗口的
Action 之后即使收到 witness 也无法重新关联，因此继续为它生成 facts 只是
CPU/内存成本，不是可行动证据。

## Decision

1. `wam_pending_actions` 溢出时**不再**调用 `ingest_wam_action(action, None)`；
   每个被丢弃的未关联 action 计入 `wam_unlinked_actions_dropped`（m0 metrics
   与 `wam_report`）。
2. 保留 opt-in 回退：`MTL_WAM_INGEST_UNLINKED_ACTIONS=1` 恢复旧行为，便于
   对照或诊断。
3. 关联路径不变：有 witness 的 Action 仍通过 `ingest_wam_action(action, Some(intent))`
   进入 actor；G2/G0 的 linked 路径和 assessment 不受影响。

这是有界覆盖损失的显式化，不是“丢弃证据”：计数、report 字段和失败原因都能
看到；没有新增第二套 WAM 路径。

## Confirmation

- `runtime::tests::unlinked_pending_overflow_is_counted_when_ingest_disabled`
  断言溢出时计数增加、不会静默丢弃；
- `live_wam_failed_action_never_reaches_os_accepted` 与 G2/WAM smoke 继续断言
  linked action 的 DISPATCHED/OS_ACCEPTED 证据链；
- 2M/10M A/B 数字保留在 `docs/research/2026-11-16-realtime-slo.md` §31；
- `MTL_WAM_INGEST_UNLINKED_ACTIONS=1` 可完整回退到旧行为。

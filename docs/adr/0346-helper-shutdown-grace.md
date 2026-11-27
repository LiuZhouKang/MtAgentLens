# ADR-0346：helper 关停宽限从 2s 改为可配置 5s

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0249（tee/转换）、capture_quality 判定
- **决策类型**：关停正确性 / 误判降级

## 1. 问题定位

`b101` 的 `capture_quality: degraded` 根因是 **Process helper `forced_kill: true`、
`final_stats_seen: false`、`exit_status: null`**。关停协议是
「SIGTERM → 等 **2 秒** → 置 `forced_kill` 并发 SIGKILL」。繁忙的进程探针
（高事件量或机器有负载时）需要 >2s 才能排空 pending table / file-hash 窗口 /
ringbuf 统计，于是被 SIGKILL，整轮判 degraded——**即使没有丢事件**。

现场还发现两台**遗留孤儿 `tls_capture` 探针已运行 3–5 小时**（此前 aborted 的
record 留下的），持续占用 CPU，正是制造该负载的来源。

## 2. 决策

1. 关停宽限改为 `helper_shutdown_grace()`：读
   `MTAGENTLENS_HELPER_SHUTDOWN_GRACE_MS`，默认 **5000 ms**（原硬编码 2 s）。
   行为良好的 helper 立即退出，`child.wait()` 立即返回，**额外宽限只作用于
   真正慢排空的探针**；
2. 单测 `helper_shutdown_grace_is_at_least_five_seconds` 断言下界 ≥5s。

## 3. 证据

- 杀掉两台孤儿 `tls_capture` 后，`b102` 一次干净捕获：
  ```text
  status = healthy
  Process: forced_kill=False exit_status=0 final_stats_seen=True lost=0
  SSL:     forced_kill=False exit_status=0 final_stats_seen=True lost=0
  ```
  即降级由**机器负载 + 2s 宽限过短**共同造成；清负载后恢复 healthy。

## 4. 边界与后续

- 宽限提升只影响"慢排空探针"的关停等待，正常探针无额外延迟；
- **孤儿探针的产生**（aborted record 未清理 helper）是独立的运维缺陷，应确保
  record 被中断时回收子探针；本轮仅人工清除，未做代码级自动回收；
- 该改动对"重负载合法 run 被误判 degraded"是防御性修复；其真实效果需在
  有负载场景复测（本轮受时间/负载限制未单独复现 forced_kill）；
- 容器内 Agent 观测按指令延后。

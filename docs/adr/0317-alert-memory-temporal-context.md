# ADR-0317：alert 的 memory 时间上下文（digest-only）

- **状态**：Accepted（2026-11-26）
- **相关**：ADR-0311（memory span）、ADR-0314（memory target API）
- **决策类型**：根因关联 / 隐私边界

## 1. 问题

alert 只能看到 agent/claims/rule verdicts；当调查点（如被篡改的 memory 文件）在
alert 之前被写入时，没有接口能回答"这个告警之前，主 agent 写过哪些 memory target"。

## 2. 决策

新增 `GET /api/runs/:run/alerts/:alert_id/memory`：

```json
{
  "schema": "mtagentlens.alert-memory/v1",
  "run_id": "...",
  "alert_id": "...",
  "session_id": "...",
  "data": [
    { "target_digest": "<sha256>", "writes": 2, "reads": 0, "last_write_ns": 123 }
  ]
}
```

- 只取 alert `timestamp_ns` **之前**、且属于 alert 主 agent session 的 memory span；
- 按 target digest 聚合写/读次数与最后一次写入时间；
- 只返回 digest，不返回路径/内容；
- 这是**时间上下文，不是因果证明**。

## 3. 证据

- `alert_memory_context_returns_targets_before_the_alert`：写 `MEMORY.md` 后告警 →
  返回 1 个 target、writes=1、无路径；
- route 测试确认嵌套在 `/alerts/:id/memory`；
- incident rail 的告警摘要下展示 `Memory before alert · digest only`，
  无目标时不渲染。

## 4. 边界

- 覆盖 primary agent + involved agents；每行带 `agent_id`，按 `(agent, digest)` 聚合；
- 不建立写→读的因果链；
- 容器内 memory 按指令延后。

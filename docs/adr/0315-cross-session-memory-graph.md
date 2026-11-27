# ADR-0315：跨会话 memory graph（digest-only）

- **状态**：Accepted（2026-11-26）
- **相关**：ADR-0314（单 session memory API）、ADR-0311（memory span）
- **决策类型**：跨会话聚合 / 隐私边界

## 1. 问题

单 session 的 `/memory` 只能回答"本会话读写哪些记忆文件"；跨会话/跨 run
的"同一记忆文件被哪些会话使用"仍需逐 run 打开。

## 2. 决策

新增 `GET /api/memory`：

```json
{
  "schema": "mtagentlens.memory-graph/v1",
  "data": [
    {
      "target_digest": "<sha256>",
      "reads": 3,
      "writes": 1,
      "sessions": 2,
      "first_ns": 123,
      "last_ns": 456,
      "session_keys": ["run:s1", "run:s2"]
    }
  ],
  "diagnostics": {"scanned": 2, "warming": 0, "truncated": false}
}
```

- 聚合所有 ready 的 run 投影（含 imported snapshots）；
- 只返回 digest、计数、时间与 session key；
- 支持 `min_writes` / `min_sessions` / `sort=writes|sessions|recent` / `limit`；
- UI 面板提供 sort / shared-only（min_sessions=2）/ limit 控件，切换即重新请求；
- 行可展开显示完整 digest、首末时间与 session keys；
- 每个 target 附 `session_timeline`（按 first_ns 排序的会话读/写时间线），
  明确是时间顺序，不是因果证明；
- `write_then_read` / `first_write_session` / `first_read_session` 标记
  “不同会话先写后读”的传播候选，仍不是因果证明；
- 最多 500 行，`truncated` 显式标注；
- 不返回路径或文件内容。

## 3. 证据

- `memory_graph_aggregates_targets_across_sessions`：一个 run 写入
  `MEMORY.md` → 1 个 target、writes=1、sessions=1、digest 64 hex、响应不含路径；
- 前端 `fetchMemoryGraph()` 严格解析。

## 4. 边界

- 不是完整因果图（没有操作顺序/父子关系）；
- 容器内 memory 按指令延后；
- 大 run 集合只返回前 500 个 target，避免无界响应。

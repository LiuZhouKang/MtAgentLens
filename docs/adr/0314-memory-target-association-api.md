# ADR-0314：memory target 关联 API（digest-only）

- **状态**：Accepted（2026-11-26）
- **相关**：ADR-0311（memory span）、ADR-0313（session memory counts）
- **决策类型**：API / 隐私边界

## 1. 问题

memory 计数能回答"读写了几次/几个文件"，但根因分析还需要知道"同一个记忆文件
被哪些 span 读写、读写各几次、时间范围"。直接返回路径会泄露工作内容。

## 2. 决策

新增 `GET /api/runs/:run/sessions/:session/memory`：

```json
{
  "schema": "mtagentlens.memory/v1",
  "data": [
    {
      "target_digest": "<sha256>",
      "reads": 2,
      "writes": 1,
      "first_ns": 123,
      "last_ns": 456,
      "span_ids": ["..."]
    }
  ]
}
```

- 目标只以 `mtl.memory.target_digest` 标识；
- 每个目标保留 span 回链，便于和 trace/claims 对齐；
- 不返回路径或文件内容；
- 排序使用 `BTreeMap`，稳定。

## 3. 证据

- `memory_endpoint_aggregates_by_target_digest_without_paths`：
  写入 `MEMORY.md` 后返回 1 个 target、writes=1、digest 64 hex、响应不含路径；
- 前端 `fetchSessionMemory()` 严格解析；
- Memory Ledger 行可展开显示完整 digest、首末时间与 span 回链。

## 4. 边界

- 不是跨会话 memory graph（下一阶段）；
- 不含文件内容/摘要；
- 容器内 memory 按指令延后。

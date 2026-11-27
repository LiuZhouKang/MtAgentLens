# ADR-0313：跨会话 memory 计数进入 session index

- **状态**：Accepted（2026-11-26）
- **相关**：ADR-0311（memory span kind）、ADR-0312（state intervals）
- **决策类型**：跨会话聚合 / 隐私边界

## 1. 问题

memory span 只在单 session 的 span 树里可见；跨会话视图（`/api/sessions`）
无法回答“哪些会话读写过 Agent memory”，根因分析要逐个 session 打开。

## 2. 决策

`SessionIndexRow` 增加：

- `memory_reads: u64`（`semantic_kind=memory_read` 的 span 数）
- `memory_writes: u64`（`semantic_kind=memory_write` 的 span 数）
- `memory_targets: u64`（不同 `mtl.memory.target_digest` 的数量）
- `reasoning_chars: u64`（session 内 `mtl.reasoning.chars` 之和）

- 计数来自投影 span，不读取文件路径；
- 0 不序列化（`skip_serializing_if`），旧索引 payload 保持兼容；
- 前端 `SessionIndexRow` 字段可选，缺失按 0；session list 显示 `MEM R/W`；
- `SessionSummary` 同样增加 `memory_reads`/`memory_writes`/`reasoning_chars`，
  使 session detail 不必逐 span 统计。

## 3. 证据

- `sessions_index_orders_filters_and_paginates_across_runs`：
  run-new 写入 `MEMORY.md` 后 `memory_writes=1`，且 payload 不含路径；
- 前端 sessions 85 / panels 34 / ribbon 3 tests 通过。

## 4. 边界

- 只计数，不关联读写对象；
- 不是完整跨会话 memory graph；
- 容器内 memory 仍按指令延后。

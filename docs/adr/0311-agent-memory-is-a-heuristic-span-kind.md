# ADR-0311：Agent memory 是启发式 span kind，不是路径导出

- **状态**：Accepted（2026-11-26）
- **相关**：ADR-0309（内部 span 语义分类）、Braintrust 四支柱
- **决策类型**：数据模型 / 隐私边界

## 1. 问题

Agent 的 memory/instruction 操作（`MEMORY.md`、`.claude/`、`.cursor/`、
`memory/` 等）与普通文件 effect 在 API 里无法区分；但把完整路径写进 span
attribute 会泄露用户目录结构和工作内容。

## 2. 决策

- `Span.semantic_kind` 增加 `memory_read` / `memory_write`：仅当
  `mtl.effect.kind=file` 且 `filepath` 命中启发式 memory 路径时；
  `access_type`/事件名决定读写，无法判定时回退 `memory`；
- 路径本身**不写入** span attributes；只输出分类；
- 为支持跨 span/跨会话关联，额外输出 `mtl.memory.target_digest`（路径 sha256），
  不导出路径；
- 普通文件 effect 仍为 `effect`；
- 该分类是启发式的，消费者不得把它当作意图证明。

匹配规则（小写路径）：
- basename：`memory.md` / `memory.json` / `memories.md` / `memories.json`
- 目录：`/.claude/` / `/.cursor/` / `/.codex/` / `/memory/` / `/memories/`
  / `/session-state/` / `/agent-state/`

## 3. 证据

- `memory_paths_are_classified_without_exposing_the_path`：
  `MEMORY.md` Write → `memory_write`，同文件 Read → `memory_read`，
  `/tmp/plain.txt` → `effect`，且 span attributes 不含 `MEMORY.md`。

## 4. UI

前端 `SpanLane` 增加 `memory`（标签「记忆」），`spanLane()` 优先读取后端
`semantic_kind=memory`，再回退属性/名称启发式；水位图、图例和主题色同步。

## 5. 边界

- 不是完整 memory 语义（没有内容、没有读写关联、没有跨会话）；
- 未来可增加 memory read/write 关联与 UI 视图，但必须先解决路径隐私。

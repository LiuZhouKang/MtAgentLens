# ADR-0309：内部 span 语义分类（不虚假声明 OpenInference 兼容）

- **状态**：Accepted（2026-11-26）
- **相关**：ADR-0026（OTLP 导出姿态）、OpenInference/OTel GenAI 外部规范
- **决策类型**：内部数据模型 / 互操作边界

## 1. 问题

投影层已有 OTLP `kind`（INTERNAL/CLIENT/...）和本地 `mtl.span.kind`
（session/request/tool_proposed/tool_dispatched/process/file/network），但 API 消费者
无法直接知道一个 span 在语义上是 agent、LLM、tool 还是 effect。前端只能自行解析属性，
每个消费者重复实现同一套映射。

## 2. 决策

`Span` 新增 `semantic_kind`，由 `mtl.span.kind` 映射：

| mtl.span.kind | semantic_kind |
|---|---|
| session | agent |
| request | llm |
| tool_proposed / tool_dispatched | tool |
| process | process |
| file / network | effect |
| 其他 | unknown |

- 字段随 `/api/runs/:run/spans` 与 session detail 返回；
- 前端 `Span` 类型增加可选 `semantic_kind`；
- **不改变 OTLP `kind`**，也不导出 `openinference.*`；OpenInference 兼容需要单独
  ADR + registry 变更（当前 registry 明确禁止被动导出 `openinference.span.kind`）。

## 3. 证据

- `projection.rs` 的 span 测试断言 root=agent、request=llm、process=process；
- 全量 Rust 测试与前端 type-check 通过。

## 4. 边界

- `semantic_kind` 是内部规范，不是 OpenInference/OTel 认证；
- 未覆盖 agent 内部 reasoning/state/memory span（Braintrust 四支柱缺口）；
- 后续可在 ADR 批准后把它映射到 OTel GenAI `gen_ai.operation.name` 或
  OpenInference span kind。

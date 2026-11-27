# ADR-0310：reasoning 不是 assistant content，必须单独计数

- **状态**：Accepted（2026-11-26）
- **相关**：SSE processor、CallObservation、Braintrust 四支柱
- **决策类型**：语义正确性 / 数据模型

## 1. 问题

SSE 流里的 `thinking_delta`（Anthropic）和 `reasoning_content`（OpenAI 兼容）
之前被追加到 `accumulated_text`，与 assistant 文本混在一起。后果：

- `text_content` 把 reasoning 当成回答内容，claims/摘要/UI 都会看到思维链；
- token/内容统计被 reasoning 放大；
- 无法回答“这次调用产生了多少 reasoning”。

## 2. 决策

- `SSEAccumulator` 增加 `reasoning_chars`，只累计 thinking/reasoning 字节；
- thinking/reasoning 不再写入 `accumulated_text`；
- 合并事件新增 `reasoning_chars` 字段（`SSEProcessorEvent`），与 `text_content` 分离；
- reasoning-only 流仍被视为有意义的 LLM 调用（不能因为“只有思考没有回答”就丢弃）；
- `total_size` 计入 reasoning 字节，保持容量边界真实；
- `CallObservation` 新增 `reasoning_chars`（None 时不序列化，保持旧 golden 不变）；
- request span 在见证到 reasoning 时输出 `mtl.reasoning.chars`；
- `SessionSummary` 增加 `reasoning_requests`（见证到 reasoning 的请求数），
  KPI 显示平均 bytes/req，避免把总字节误读成单次推理量；
- provider 暴露 `reasoning_tokens` 时，CallObservation/span 输出
  `mtl.reasoning.tokens`，KPI 显示 `chars/token`；无 witness 不显示；
- request span 的 events 增加 `reasoning` 事件（携带同一字节量），
  时间取 request close/start，只表达“完成时见证到的 reasoning 体积”，
  不伪造 reasoning 起止。

## 3. 证据

- `thinking_is_counted_but_never_becomes_assistant_content`：
  thinking=`hidden`、text=`Hello` → `text_content=Hello`、`reasoning_chars=6`；
- 全量 Rust 测试通过。

## 4. 边界

- 不暴露 reasoning 原文（隐私/提示注入风险）；只记录字节数，后续可按需增加
  digest/annotation；
- 尚未把 reasoning 映射到独立 span（下一步）。

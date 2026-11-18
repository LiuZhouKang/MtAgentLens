---
status: accepted
date: 2026-11-15
---

# 0026 — OTLP 互操作与 GenAI 导出姿态（只导出见证字段）

## Context

一手调研（`docs/research/2026-11-15-agent-semantics-interop.md`）：OpenTelemetry GenAI 语义约定已移出主仓，`semantic-conventions-genai` 无 tag，HEAD `e6658f14c9d9ea0760825f029cb82e7673f48fab`（2026-11-06）全量 **Development**；旧字段（`gen_ai.system`、`gen_ai.usage.prompt_tokens` 等）已删除，指标改名 `gen_ai.client.inference.usage.*`。OpenInference（npm 2.17.0 / PyPI 0.1.44）与 OpenLLMetry 语义不等价；Langfuse 只收 OTLP/HTTP 且会重写非标准 span；Phoenix 依赖 OpenInference。被动采集无法认证 provider/agent/session，也不能生成真实 traceparent。

因此：**互操作是导出/导入问题，不是身份认证问题**。不能为了"兼容"而伪造 GenAI Required 字段。

## Decision

1. **双 scope 导出**：
   - `io.mtagentlens.telemetry`：被动采集 span（`mtl.*` 属性，不写 `gen_ai.provider.name`/`gen_ai.agent.*`）。
   - `io.mtagentlens.imported`：来自 config/import/原生埋点的权威数据（可写 `gen_ai.*`）。
   - resource 固定含 `service.name=mtagentlens`、`mtl.run.id`、`mtl.capability`、`mtl.schema.version`、`mtl.export.posture`。
2. **GenAI span 三道门**（全部满足才作为 GenAI span 导出 Required 字段）：见证 `gen_ai.operation.name`、provider basis=`config|import`、交换闭合（request/response 或 MCP rpc 配对）。任一不满足 → 仅 `io.mtagentlens` scope。
3. **字段映射**以 `docs/contracts/telemetry-attributes.md` 为唯一真源（机器可读 registry + CI gate）：
   - token：canonical `gen_ai.usage.input_tokens` = 归一化 prompt total；cache/reasoning 非零才写；0 与未知都不写；raw 留 `mtl.usage.provider.*`。
   - `gen_ai.response.finish_reasons` 必须是 **string[]**（当前投影写成逗号串，必须修）。
   - `gen_ai.tool.call.id` 仅 provider 原生 id；MCP 另写 `mcp.method.name` + `jsonrpc.request.id`；不写未定义的 `mcp.session.id`。
   - 被动 session 用 `mtl.session.id`（`mtl.synthetic_ids=true`）；`gen_ai.conversation.id` 仅原生；不注入 `traceparent`。
4. **OTLP/HTTP 导出**（file/HTTP，默认 off，显式 `MTL_OTLP_EXPORT`）：JSON 编码；`partial_success` 不重试；截断/采样用 `mtl.capture.truncated` 等本地字段，不冒充 `error.type`。
5. **OTLP/HTTP 导入**：接收 `POST /v1/traces`（仅回环 + 显式开启）；保留原生 ID 与 scope，`derivation=import`；导入数据与被动数据用 `mtl.source` 区分，不合并身份。
6. **禁止声明**：不声明 OpenInference / OpenLLMetry / OTel GenAI 兼容，除非对应 adapter 契约测试（含 forbidden-field 检查）通过；不把 Langfuse/Phoenix 收下 200 当作语义接受。
7. **属性注册表**：`docs/contracts/telemetry-attributes.md` 列 key/type/stability/source；CI 校验：未注册 `gen_ai.*` 失败、错误类型失败、`mtl.claim.stage` 不得被产品 UI 消费；导出 fixture round-trip。

## Consequences

- 需要新增 `collector/src/telemetry/otlp.rs`（导出/导入 mapper）、`docs/contracts/telemetry-attributes.md`、fixture 与 registry gate。
- Langfuse/Phoenix 的接入通过标准 OTLP，不耦合其私有 API；其 UI 可展示 `io.mtagentlens` span 的 `mtl.*` 属性（作为未知/本地证据，不升级为 GenAI 语义）。
- 导出默认关闭；任何把捕获数据送出本机的路径更新威胁模型（ADR-0008）。

## Confirmation

- 契约测试：Required 三门的正/反例；finish_reasons 数组；token 归一化；MCP 字段；导入 round-trip 保留 ID/source；导出 fixture 不包含禁止字段。
- registry gate：`gen_ai.*` 未注册/类型不符/已删除字段 → 测试失败。
- 端到端：本地启动 Langfuse/Phoenix 兼容的 OTLP collector（可用官方 docker 或 mock），验证 `partial_success`、scope、resource、时间戳与 `mtl.*` 属性。

## Addendum (2026-11-15): list-price cost attribution in the telemetry API

- **Decision**: the sessions API may expose a *list-price estimate* for a
  request, but only explicitly labelled as `cost_kind="list_price_estimate"`.
  It is derived from the versioned data file `prices/pricing.toml`; it is
  **not** a billed invoice and **not** provider authentication.
- `PricingBasis::ListPrice` means "look the price book up over a
  provider-reported model string". It makes no identity claim. SNI/host
  guesses stay `PricingBasis::Passive` and are never priced.
- Unknown model, missing price for a used usage type, unwitnessed
  prompt/output usage, `pairing=ambiguous` exchanges and imported OTLP spans
  all yield `null`, never `0`. `StatsData.cost_priced_requests` is the
  coverage denominator (`cost_priced_requests / requests`).
- Subset pricing: `cache_read`/`cache_write` are priced by their own
  `usage_type` and subtracted from the canonical prompt total before the
  input rate is applied; reasoning output is treated analogously. Integer
  micro-units are rounded half-up deterministically.
- Price versions are selected by the request capture date (UTC), so newer
  price-book releases never rewrite historical estimates.
- OTLP export is unchanged: no `cost` attribute is exported (it is not a
  GenAI semconv field and would be misread as a bill); the local API/UI label
  carries the estimate semantics.

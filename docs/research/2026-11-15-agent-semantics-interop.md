# Agent / LLM 遥测语义与互操作契约（2026-11 现状）

- 日期：2026-11-15
- 状态：research / draft（结论可直接用于实现与契约评审；钉版本见 §1）
- 范围：OTel GenAI semconv、OpenInference、OpenLLMetry、MCP observability、主流 Agent 框架原生埋点、OTLP 互操作、身份与 provenance
- 关联：`docs/superpowers/specs/2026-11-11-agent-observability-redesign-design.md`（§4.1/§4.2 导出姿态）、`docs/contracts/telemetry-api-v1.md`、`docs/adr/0022-unified-telemetry-and-investigation.md`、`GLOSSARY.md`
- 原则：**只写有见证的字段；缺 Required 就不冒充 GenAI span；被动采集不认证身份**

---

## 0. 结论摘要

1. **GenAI semconv 已搬仓并重命名**。自 `semantic-conventions` v1.42.0（2026-06-12）起，所有 `gen_ai.*` 属性/指标/事件/span 从主仓移除，迁到独立仓库 `open-telemetry/semantic-conventions-genai`。主仓自 v1.42.0 起将 `gen_ai.*` 全部标记 deprecated 并外迁，**现行定义只在 GenAI 仓**（不是"主仓也还有一份"）。照抄 2024/2025 教程会写出"语法合法、语义已死"的字段（`gen_ai.system`、`gen_ai.usage.prompt_tokens`、`gen_ai.prompt`、`gen_ai.completion` 已从注册表移除）。
2. **该仓库没有任何 release/tag**（`GET /releases` 返回空数组），因此**只能钉 commit**：`e6658f14c9d9ea0760825f029cb82e7673f48fab`（2026-11-06）。状态全局 `Development`（experimental），**不存在 stable 的 GenAI 部分**。
3. **`gen_ai.provider.name` 是 Required**，而被动 TLS 采集只能看到 SNI/host。因此"被动 span 直接作为 GenAI span 导出"在规范层面**不成立**——这正是 MtAgentLens 现有 `io.mtagentlens` scope 姿态的规范依据，而不是保守选择。
4. **token 指标同样 Required `gen_ai.provider.name`**，且"每次测量 MUST 是已知的严格正值贡献"（零值不写）。被动采集既不能认证 provider，也不总有 usage，故 token **指标**默认不导出；token **span 属性**（Recommended）在有 provider 原始 usage 时可写。
5. **MCP 已在 2026-07-28 版本转为 stateless**（无协议级 session），而 OTel 的 MCP 约定仍描述 `mcp.session.id`（引用 2025-06-18/2025-11-25 的 session 机制）。这是一处**规范滞后**，不能跟着抄。
6. **OpenInference ≠ OTel GenAI ≠ OpenLLMetry**。OpenInference 是 Arize 自有规范（`openinference.span.kind` 必填），OTel 侧甚至专门提供 `openinference-instrumentation-openllmetry` 做转换——存在转换器即证明不兼容。MtAgentLens 在补契约测试前**不得声称任何一方兼容**。
7. **OTLP 没有分页**。OTLP 是单次 `Export` 请求/响应协议（spec 1.11.1），"pagination in OTLP/HTTP" 是伪命题；`/v1/traces` 的请求体就是整批数据，替代机制是批大小、`partial_success` 与重试语义。
8. **HTTP 200 不等于语义被接受**。Langfuse 明确"接受不完整/非标准 OTLP span 并重写"（补时间戳、推断 type），Phoenix 走 OpenInference 映射；两者都可能静默改写。互操作必须用**回读断言**（read-back assertion），不能只看 2xx。

---

## 1. 钉版本（本文全部结论的基准）

| 对象 | 钉定值 | 日期 | 依据 |
|---|---|---|---|
| OTel semantic-conventions（主仓） | tag `v1.45.0`，commit `fb30ca17193b551473b1f43c315482918ab6987c` | 2026-11-02 | [release v1.45.0](https://github.com/open-telemetry/semantic-conventions/releases/tag/v1.45.0) |
| OTel GenAI semconv（独立仓） | `main` @ `e6658f14c9d9ea0760825f029cb82e7673f48fab`（无 tag/release，只能钉 commit） | 2026-11-06 | [commit](https://github.com/open-telemetry/semantic-conventions-genai/commit/e6658f14c9d9ea0760825f029cb82e7673f48fab)；`Releases: []` |
| GenAI 文档状态 | `Development`（全部 span/metric/event/attribute 均为 experimental） | — | [README](https://github.com/open-telemetry/semantic-conventions-genai/blob/e6658f14c9d9ea0760825f029cb82e7673f48fab/docs/gen-ai/README.md) |
| OTLP | spec **1.11.1**（trace/metric/log Stable；profiles Development）+ opentelemetry-proto `v1.11.1` | — | [OTLP spec](https://opentelemetry.io/docs/specs/otlp/) |
| OpenInference spec | `main` @ `7f295ae26cff766ee6057b50561ce6fa285d2222`；npm `@arizeai/openinference-semantic-conventions` **2.17.0**；PyPI `openinference-semantic-conventions` **0.1.44** | 2026-11-12 | [semantic_conventions.md](https://github.com/Arize-ai/openinference/blob/7f295ae26cff766ee6057b50561ce6fa285d2222/spec/semantic_conventions.md) |
| OpenLLMetry（Traceloop） | `main` @ `e3d651a0c9f2f5f5019819df5b6320273fd65049` | 2026-11-05 | `opentelemetry-semantic-conventions-ai` 常量文件 |
| MCP 规范 | **2026-07-28**（stateless；stdio + Streamable HTTP 绑定） | — | [spec latest](https://modelcontextprotocol.io/specification/latest) |
| W3C Trace Context | W3C Recommendation，2021-11-23；`traceparent` version `00` | 2021-11-23 | [TR/trace-context](https://www.w3.org/TR/trace-context/) |
| Claude Code / Agent SDK 遥测 | 官方 monitoring 文档；span 属性随 v2.1.x 增量（`first_content_ms` ≥2.1.268、`effort` ≥2.1.274 等） | — | [monitoring-usage](https://code.claude.com/docs/en/monitoring-usage) |
| OpenAI Agents SDK tracing | 官方 tracing 文档（自有 schema，非 OTel） | — | [tracing](https://openai.github.io/openai-agents-python/tracing/) |
| Langfuse OTLP | `/api/public/otel`；仅 OTLP/HTTP（**不支持 gRPC**）；`x-langfuse-ingestion-version: 4` | — | [Langfuse OTel](https://langfuse.com/integrations/native/opentelemetry) |

> 复现方式：`curl -sSL https://raw.githubusercontent.com/open-telemetry/semantic-conventions-genai/e6658f14c9d9ea0760825f029cb82e7673f48fab/docs/gen-ai/client-inference.md`。所有 `gen_ai.*` 断言均可在该 commit 的 `docs/registry/attributes/gen-ai.md` 中逐项核对。

---

## 2. OpenTelemetry GenAI 语义约定（当前真实形态）

### 2.1 Span 目录（不是"chat span"那么简单）

| Span（`gen_ai.operation.name`） | Span name 约定 | Kind | 文档 |
|---|---|---|---|
| `chat` / `generate_content` / `realtime_inference` / `fetch_response` | `{gen_ai.operation.name} {gen_ai.request.model}` | `CLIENT`（同进程可 `INTERNAL`） | `client-inference.md` |
| `embeddings` | 同上 | `CLIENT` | `client-embeddings.md` |
| `execute_tool` | `execute_tool {gen_ai.tool.name}`（技能场景追加 `{gen_ai.skill.name}`） | `INTERNAL` | `execute-tool.md` |
| `create_agent` | `create_agent {gen_ai.agent.name}` | `CLIENT` | `gen-ai-agent-spans.md` |
| `invoke_agent`（远程） | `invoke_agent {gen_ai.agent.name}` / `invoke_agent` | `CLIENT` | `client-invoke-agent.md` |
| `invoke_agent`（本地框架） | `{gen_ai.operation.name} {gen_ai.agent.name}` | `INTERNAL` | `gen-ai-agent-spans.md` |
| `plan` | `plan {gen_ai.agent.name}` / `plan` | `INTERNAL` | `gen-ai-agent-spans.md` |
| `fetch_response` | `fetch_response` | `CLIENT` | `gen-ai-spans.md` |
| `retrieval` / `memory` | 见文档 | `INTERNAL`/`CLIENT` | `retrieval.md`、`gen-ai-spans.md` |

关键点：**不存在名叫 `gen_ai.agent` 的 span**。agent 语义由 `create_agent`/`invoke_agent`/`plan` + `gen_ai.agent.*` 属性承载；框架内部 agent 循环用 `INTERNAL` 的 `invoke_agent`。

### 2.2 推理 span 属性分级（`gen_ai.client.inference`，pinned commit）

**Required（缺一即不是合规 GenAI span）**

- `gen_ai.operation.name`
- `gen_ai.provider.name`

**Conditionally Required**

`error.type`（出错时）、`gen_ai.conversation.id`（上下文有会话时）、`gen_ai.output.type`、`gen_ai.prompt.name`/`gen_ai.prompt.version`、`gen_ai.request.choice.count`、`gen_ai.request.model`（可得时）、`gen_ai.request.seed`、`gen_ai.request.stream`、`gen_ai.request.top_k`、`server.port`（`server.address` 存在时）

**Recommended**

`gen_ai.response.id`、`gen_ai.response.model`、`gen_ai.response.finish_reasons`、`gen_ai.response.time_to_first_chunk`、`gen_ai.request.max_tokens`/`temperature`/`top_p`/`stop_sequences`/`frequency_penalty`/`presence_penalty`/`previous_response.id`/`reasoning.level`、`gen_ai.usage.input_tokens`/`output_tokens`、`gen_ai.usage.cache_read.input_tokens`/`cache_write.input_tokens`/`reasoning.output_tokens`、按模态细分的 `gen_ai.usage.{text,image,audio}.*`、`server.address`、`gen_ai.conversation.compacted`

**Opt-In（内容类，默认不采）**

`gen_ai.input.messages`、`gen_ai.output.messages`、`gen_ai.system_instructions`、`gen_ai.tool.definitions`、`gen_ai.prompt.variable`，以及对应 `*_ref`（外部存储 URI：`s3://…`）

对 MtAgentLens 的直接含义：

- **`gen_ai.response.id` 是 Recommended，不是 Required** —— 这是被动采集能写 GenAI span 的唯一缝；但 `provider.name` 仍是 Required，所以缝被封死。
- **`gen_ai.usage.cache_read.input_tokens` 等标注 "When available and non-zero"** —— 零值应当**省略**，不能写 0。MtAgentLens 的"0 是实测 0"必须留在 `mtl.usage.*`，不能原样进 `gen_ai.usage.*`。
- agent 内部 span 的 Required 只有 `gen_ai.operation.name`；且 `gen_ai.agent.name` 明确要求"低基数，且当没有有意义名称时 **MUST NOT** 默认采集（不得用框架类型名如 `StateGraph`）"。这条直接禁止"把进程名/框架类名当 agent.name"。

### 2.3 事件：旧的事件族已消失

- 现在只剩 `gen_ai.evaluation.result`（`gen-ai-events.md`）与 `gen_ai.client.inference.operation.details`（`client-inference.md`）。
- `gen_ai.client.inference.operation.details` 是**日志信号**（建议 severity DEBUG=5），承载原 `gen_ai.user.message`/`gen_ai.choice` 的职责，属性集与推理 span 同构（含 Opt-In 的 messages）。
- `gen_ai.*.exception` 事件：`gen_ai.client.inference.exception`、`gen_ai.invoke_agent.exception`、`gen_ai.client.fetch_response.exception`。
- **没有** `gen_ai.system.message` / `gen_ai.user.message` / `gen_ai.assistant.message` / `gen_ai.tool.message` / `gen_ai.choice`。任何仍写这些名字的实现都在写已删除的约定。

### 2.4 指标：全部改名（这是最容易踩的坑）

| 指标 | 类型 | 单位 | 备注 |
|---|---|---|---|
| `gen_ai.client.inference.duration` | Histogram | `s` | 推理客户端时延 |
| `gen_ai.client.inference.time_to_first_chunk` | Histogram | `s` | 流式 TTFC |
| `gen_ai.client.inference.time_per_output_chunk` | Histogram | `s` | 流式 chunk 间隔 |
| `gen_ai.client.inference.usage.input_tokens` | Counter | `{token}` | Required 属性含 `gen_ai.token.modality`（`text/image/audio/unknown`） |
| `gen_ai.client.inference.usage.output_tokens` | Counter | `{token}` | 同上 |
| `gen_ai.client.inference.usage.{cache_read,cache_write}.input_tokens` | Counter | `{token}` | 是 input 的子集 |
| `gen_ai.client.inference.usage.reasoning.output_tokens` | Counter | `{token}` | 是 output 的子集，不分模态 |
| `gen_ai.client.inference.operation.{input,output}_tokens` | Histogram | `{token}` | **仅供分位数**，不得用于总量/成本 |
| `gen_ai.client.operation.duration` | Histogram | `s` | **明令不得用于** inference/embeddings/execute_tool/invoke_agent/retrieval（各自有专属指标） |
| `gen_ai.server.request.duration` / `gen_ai.server.time_to_first_token` / `gen_ai.server.time_per_output_token` | Histogram | `s` | 服务端 |
| `gen_ai.invoke_agent.duration` / `.inference_calls` / `.tool_calls` | Histogram / Counter | `s` / `{call}` | agent 级 |
| `mcp.client.operation.duration` / `mcp.server.operation.duration` / `mcp.client.session.duration` / `mcp.server.session.duration` | Histogram | `s` | MCP |

旧的 `gen_ai.client.token.usage` + `gen_ai.token.type` 组合**已不存在**；`gen_ai.usage.prompt_tokens`/`completion_tokens` 也不在注册表中（已核对 `docs/registry/attributes/gen-ai.md`：`gen_ai.system` 出现 0 次、`gen_ai.usage.prompt_tokens` 0 次）。

**两种 token 仪器不可混用**：`usage.*` 是单调 Counter（算消耗速率/成本近似），`operation.*` 是 Histogram（算 p95/p99，且**故意不按模态拆分**，因为跨模态分位数不可加）。

**严格正值约束**：`gen_ai.client.inference.usage.input_tokens` 的注记要求 "Each measurement MUST be a known, strictly positive modality contribution"；无法判定模态时 MUST 用 `gen_ai.token.modality=unknown`。也就是说 **0 token 的 datapoint 是规范外的**。

### 2.5 稳定 vs 实验 vs 未定义

- **Stable**：GenAI 部分 **0 项**。所有 `gen_ai.*` / `mcp.*` 都是 `Development`。
- **被引用的 stable 外部属性**：`error.type`、`server.address`、`server.port`、`network.*`（来自主仓 stable 属性注册表）。MtAgentLens 可以安全依赖这几个的名字。
- **未定义/仍开放**：
  - 无 `gen_ai.*` 的 trace-level 语义（root span 该叫什么）；
  - 无会话/turn/step 边界定义（`gen_ai.conversation.id` 只是标量 id，不定义轮次）；
  - 无 "passive/untrusted telemetry" 概念，也无来源可信度字段；
  - 无成本语义（`gen_ai.usage.cost` 仅 Langfuse 自造）；
  - 无 agent 身份认证语义（`gen_ai.agent.id` 仅"hosted agent 的 provider 分配 id"）；
  - provider 特有子约定（`anthropic.md`/`openai.md`/`aws-bedrock.md`）同为 Development，且 `openai.md` 183 KB、`anthropic.md` 41 KB，仍在快速变动。

---

## 3. OpenInference 与 OpenLLMetry

### 3.1 OpenInference（Arize）

- 强制属性 **`openinference.span.kind`**，取值：`LLM`、`EMBEDDING`、`CHAIN`、`RETRIEVER`、`RERANKER`、`TOOL`、`AGENT`、`GUARDRAIL`、`EVALUATOR`、`PROMPT`、`DECISION`。**没有 `request`/`process`/`file`/`network` 这类 OS 视图**。
- 关键属性族：`llm.model_name`、`llm.request.model_name`、`llm.response.model_name`、`llm.provider`、`llm.system`、`llm.token_count.prompt/completion/total`、`llm.token_count.prompt_details.cache_read/cache_write`、`llm.input_messages.*`/`llm.output_messages.*`（下标扁平化 `llm.input_messages.0.message.role`）、`input.value`/`output.value`、`llm.tools`、`message.tool_call_id`、`session.id`、`llm.cost.*`、`metadata.*`、`tag.tags`。
- 会话：`session.id`（普通 string 属性；`session.annotations`/`session.evaluations` 依赖它存在）。
- **与 OTel GenAI 的差异**：命名体系（`llm.*` vs `gen_ai.*`）、kind 体系（OpenInference 的 `LLM`/`AGENT` 是语义角色，OTel 的 `CLIENT`/`INTERNAL` 是调用关系）、token 字段（`llm.token_count.*` vs `gen_ai.usage.*`）、错误/状态约定不同。两者没有官方映射表。

### 3.2 OpenLLMetry（Traceloop）

- 自称"OTel GenAI 约定的扩展"，但**实际字段是 2024 世代**：`gen_ai.system`、`gen_ai.prompt`、`gen_ai.completion`、`gen_ai.usage.prompt_tokens`/`completion_tokens`/`total_tokens`、`llm.request.type`、`llm.request.functions`、`llm.headers`、`llm.user`；框架层加 `traceloop.span.kind`（`workflow|task|agent|tool`）、`traceloop.workflow.name`、`traceloop.entity.name`、`traceloop.association.properties`。
- 已核对 pinned commit 常量文件：`GEN_AI_USAGE_PROMPT_TOKENS = "gen_ai.usage.prompt_tokens"`、`LLM_USAGE_COMPLETION_TOKENS = "gen_ai.usage.completion_tokens"`、`TRACELOOP_SPAN_KIND`。这些名字在 2026-11 的 GenAI 注册表里**已不存在**。
- OpenLLMetry 社区 issue 亦记录了 `gen_ai.prompt`/`gen_ai.completion` 被上游 deprecated/removed。

### 3.3 兼容性声明的前提（MtAgentLens 的门）

要声称"兼容 X"，至少需要：

1. **规范 pin**：声明针对哪个 commit/版本（OpenInference spec commit + npm/PyPI 版本；GenAI commit）。
2. **必填属性完备**：OpenInference 需 `openinference.span.kind` 全量覆盖 + 每种 kind 的最小属性集；GenAI 需 `gen_ai.operation.name` + `gen_ai.provider.name`。
3. **双向 fixture**：我方产出 → 目标后端 → 回读断言（不是 2xx）。
4. **差异清单**：明确"不映射的字段"（如 `mtl.span.kind=file` 在 OpenInference 无对应，只能进 `metadata`/`io.mtagentlens.*`）。
5. **禁语**：未过上述门时，文档/UI 不得出现"OpenInference compatible""GenAI-conformant"。

**当前结论**：MtAgentLens **不满足**任何一条。spec §7.3/§16 的"不声称 OpenInference 兼容"是正确的，应继续保留；GenAI 侧只能声称 "GenAI-*shaped*（`io.mtagentlens` scope 自定义属性）"。

---

## 4. MCP 可观测性（协议现状 × 遥测约定）

### 4.1 协议侧（2026-07-28）

- 消息仍是 **JSON-RPC 2.0**，UTF-8。
- 传输绑定两种：**stdio**（子进程标准流上的换行分隔消息）与 **Streamable HTTP**（每条消息一次 HTTP POST 到单一 MCP endpoint，回复为 JSON 对象或请求级 SSE 流）。**自定义传输 MUST 保留 JSON-RPC 格式、消息模式与 per-request metadata 模型**；可靠双向字节流（UDS/TCP）**SHOULD 复用 stdio 分帧**。
- **协议元数据全部在 body 里**：每个请求携带 `_meta.io.modelcontextprotocol/*`（协议版本、客户端能力）。HTTP 绑定 MAY 把这些镜像到 header 以便中间件路由，但 **body 是唯一真源**。
- **stateless**：无协议级 session。需要跨请求状态的 server 自行铸造显式 handle（购物车 id、workflow id），作为普通工具参数回传。安全文档明确 "MCP is stateless and has no protocol-level sessions"，并给出 2025-11-25 及更早的 session hijacking 专章（即旧版才有 session）。
- 取消：stdio 用 `notifications/cancelled`；Streamable HTTP 关闭该请求的响应流。
- 进度：`progressToken`/`notifications/progress` 属于 additional utilities（与 cancellation、error reporting 并列）。
- 安全（一手）：工具描述与 annotations **必须视为不可信**（除非来自可信 server）；host **必须在调用任何工具前取得显式同意**；本地 MCP server 的一键配置 **MUST** 先展示完整命令并取得同意；stdio 在 proxy 架构下可把 XSS 升级为 RCE；state handle 不得当作认证。

### 4.2 OTel 侧（GenAI 仓 `docs/gen-ai/mcp.md`）

- 建议**优先用 MCP 约定而非通用 RPC 约定**：HTTP 约定无法覆盖"一个 HTTP 请求里多条 MCP 请求/通知"。
- **上下文传播**：注入到 MCP 请求/通知的 **`params._meta`**，键**不加 DNS 前缀**（`traceparent`、`tracestate`、`baggage`；SEP-414 明确这一点）。这与 2026-07-28 的 `_meta.io.modelcontextprotocol/*` 命名空间并不冲突，但**读端要知道这是两套 key 规则**。
- span：`mcp.client` / `mcp.server`，name `{mcp.method.name} {target}`（target = `gen_ai.tool.name` 或 `gen_ai.prompt.name`）。
- Required：`mcp.method.name`；Conditionally Required：`error.type`、`gen_ai.tool.name`、`gen_ai.prompt.name`、`jsonrpc.request.id`、`mcp.resource.uri`、`rpc.status_code`；Recommended：`mcp.protocol.version`、**`mcp.session.id`**、`network.transport`/`network.protocol.name/version`、`server.address/port`；Opt-In：`gen_ai.tool.call.arguments`、`gen_ai.tool.call.result`、`gen_ai.prompt.variable`。
- 与 GenAI 的关系："MCP tool call execution spans 与 GenAI `execute_tool` span 兼容"；若外层已有 GenAI 工具 span，MCP 埋点 **SHOULD NOT** 再建 span，而是往已有 span 加 MCP 属性。
- 指标：`mcp.client.operation.duration`、`mcp.server.operation.duration`、`mcp.client.session.duration`、`mcp.server.session.duration`。

### 4.3 规范滞后（必须写进我们的契约）

`mcp.session.id` 的定义链接指向 `2025-06-18/basic/transports#session-management`，而 2026-07-28 已删除协议级 session。因此：

- 对 **≤2025-11-25** 的对端：只有在 initialize 结果/`Mcp-Session-Id` header 被见证时才写 `mcp.session.id`。
- 对 **2026-07-28** 对端：**不写** `mcp.session.id`；会话关联只能靠我们自己的 `mtl.session.id`（进程/run 级）与 server 自铸 handle（作为工具参数被见证，属 `gen_ai.tool.call.arguments` 内容，需 Opt-In 与脱敏）。
- `mcp.client.session.duration` 指标在同版本下语义悬空，默认不产出。

### 4.4 被动采集能看到什么 / 看不到什么

| 证据 | 可被动见证 | 说明 |
|---|---|---|
| JSON-RPC `method` / `id` / 错误码 | ✅ | stdio 帧、HTTP body 均可解析；`jsonrpc.request.id` 直接可得 |
| `tools/call` 的 `params.name` 与 `arguments` | ✅（内容需策略） | 参数摘要可做 proposal↔dispatch 连接（现有 `args_digest`） |
| `initialize` 的 protocolVersion | ✅ | 可写 `mcp.protocol.version`；也是判断 stateless/有 session 的依据 |
| `progressToken` 与 `notifications/progress` | ✅（若走同一通道） | 可作"长任务仍在进行"的见证，但不等于完成 |
| `params._meta.traceparent` | ✅（明文时） | 可恢复上游 trace 关系；**这是唯一可合法继承的上游 trace 上下文** |
| 客户端身份 / 用户同意 | ❌ | 同意发生在 UI 层；被动侧只能看到"请求已发出" |
| 工具描述是否被投毒 | ⚠️部分 | 能看到 `tools/list` 返回的描述文本与后续行为，但**无法判定其真实性**；只能作为"描述与行为不一致"的观察 |
| 数据外泄目的地 | ⚠️部分 | 需与 file/network effect span 联合；无 OS 效果则只有"已派发" |

**被动侧能主张的最强结论**是"某个工具调用被派发且收到响应"，**不是**"模型被注入""工具被投毒""用户已授权"。

---

## 5. Agent 框架原生埋点矩阵

| 框架 | 原生 span/ID | 是否 OTel | 被动可关联点 | 不可主张 |
|---|---|---|---|---|
| **Claude Code / Claude Agent SDK** | `claude_code.interaction` → `claude_code.llm_request` / `claude_code.tool`（含 `.blocked_on_user`、`.execution`）/ `claude_code.hook`；属性含 `session.id`、`tool_use_id`、`gen_ai.tool.call.id`、`gen_ai.response.id`、`gen_ai.response.finish_reasons`、`ttft_ms`、`first_content_ms`、`cache_read_tokens`/`cache_creation_tokens`、`request_id` | ✅ 原生 OTLP（metrics+logs，traces 为 beta） | `TRACEPARENT` 环境变量传给子进程；直连 Anthropic API 时请求带 `traceparent`，响应 `traceresponse` 记为 span link；`tool_use_id` 与 wire 上的 `tool_use` id 可 join；默认 metrics temporality 为 **delta** | 不能在无 `CLAUDE_CODE_ENABLE_TELEMETRY=1` 时假定存在；不能把其自报数值当 OS 事实；`OTEL_LOG_*` 默认关，内容多为 `<REDACTED>` |
| **OpenAI Agents SDK** | 自有 schema：`trace`(`workflow_name`,`trace_id`=`trace_<32>` ,`group_id`)、spans：`agent`/`generation`/`function`/`handoff`/`guardrail`/`task`/`turn`/`transcription`/`speech` | ❌ 默认非 OTel（专有 `BackendSpanExporter`） | `group_id` 可作会话线索；第三方 processor 才能导出到 OTLP | `trace_<32>` **不是 W3C trace-id**；默认上报 OpenAI 后端（ZDR 组织不可用）；无 `gen_ai.*` 属性 |
| **LangGraph / LangChain** | 原生是 LangSmith run 树（`chain`/`llm`/`tool`/`retriever`），非 OTel；OTel 需第三方 instrumentor（OpenLLMetry/OpenInference）或 LangSmith 的 OTel 通道 | ❌ 原生 / ⚠️ 三方 | 三方 instrumentor 会写 `traceloop.*` 或 `openinference.span.kind`；LangSmith OTel 文档明确 `gen_ai.agent.name` 等属性**不会**自动生成 agent 结构 | 不能声称"LangGraph 原生发 GenAI span" |
| **CrewAI** | 无第一方 GenAI span 约定（本次未在一手文档确认；仅见第三方指南） | ❌/⚠️ | 只能靠 LLM wire + 进程/文件/网络 effect | 未实测前不得写"支持 CrewAI 追踪" |
| **AutoGen / AG2** | 无第一方 OTel 约定；生态用 OpenLLMetry/OpenInference/Arize 的 instrumentor | ❌/⚠️ | 同上 | 同上 |
| **Codex CLI** | 官方 config reference 未见稳定 OTel span 契约（本次未确认；第三方指南称存在 trace/event exporter） | ⚠️ unverified | 保守：只依赖 wire 证据 + 进程 facts | 不得据第三方博客写映射 |

**共同结论**：框架原生 ID 是**厂商私有命名空间**，只有 Claude Code 明确做了 W3C 传播且显式列出 `gen_ai.*` 对齐字段。凡是"框架自报"的数据，在 MtAgentLens 的证据轴上属 `assertion` 而非 `observation`。

---

## 6. OTLP 互操作

### 6.1 编码与传输（spec 1.11.1）

- 单请求类型 `Export`；gRPC unary；HTTP `POST /v1/traces|/v1/metrics|/v1/logs`（profiles 为 `/v1development/profiles`）。默认端口 4317（gRPC）/4318（HTTP）。
- OTLP/HTTP 二进制 `Content-Type: application/x-protobuf`；JSON `application/json`。响应 **MUST** 用与请求相同的 Content-Type。
- **OTLP/JSON 的硬性偏差**（踩了就 silently 坏）：
  - `traceId`/`spanId` 是**大小写不敏感十六进制字符串**，不是 base64；
  - **枚举值 MUST 编码为整数**，枚举名字符串 **MUST NOT** 使用（`kind: 2`，不是 `"SPAN_KIND_SERVER"`）；
  - 键名 **lowerCamelCase**（`droppedAttributesCount`，不是 `dropped_attributes_count`）；
  - 64 位整数与 `*UnixNano` 用**十进制字符串**（可为数字或字符串解码）；
  - 接收端 **MUST 忽略未知字段**（这就是 `io.mtagentlens.*` 能安全透传的规范基础）。
- 压缩：`none` 与 `gzip` 必备。请求体建议上限 64 MiB（超限 HTTP 413 / gRPC `RESOURCE_EXHAUSTED` 不可重试）。

### 6.2 部分成功与失败

- 全成功：`partial_success` 必须不设。
- 部分成功：HTTP **200** + `partial_success{rejected_spans|rejected_data_points|rejected_log_records|rejected_profiles, error_message}`；客户端 **MUST NOT 重试**。
- 也可用 `partial_success` 传"警告"：`rejected_* = 0` 且 `error_message` 非空。
- 可重试 HTTP：429/502/503/504（遵循 `Retry-After`，否则指数退避+抖动）；400 不可重试。gRPC 可重试表见 spec（`UNAVAILABLE`/`ABORTED`/`OUT_OF_RANGE`/`DATA_LOSS`/`DEADLINE_EXCEEDED`/`CANCELLED`；`RESOURCE_EXHAUSTED` 仅在带 `RetryInfo` 时可重试）。
- **重复数据是设计取舍**：无 ack 时重发可能产生重复。

### 6.3 分页：不存在

OTLP 只有 `Export` 一个请求/响应类型，**没有列表/读取/分页 RPC**，`/v1/traces` 也没有 `page_token`。所谓"OTLP 分页"属于把后端查询 API（如 Langfuse/Phoenix 的 observations/traces REST）误当成 OTLP。MtAgentLens 若需要"分批导出"，正确做法是**切分批次**（按 session/时间窗）并各自处理 `partial_success`，而不是引入分页字段。

### 6.4 Resource 与 Scope

- `resourceSpans[].resource.attributes`：`service.name` 必填（`service.name=mtagentlens`），另有 `service.version`、`telemetry.sdk.*`、`host.*`。MtAgentLens 追加 `mtl.run.id`、`mtl.source`、`mtl.session.id`、`mtl.schema.version`。
- `scopeSpans[].scope`：`{name, version}`。**它是"谁产的"的唯一标准化位置**，因此是区分被动/导入的最佳挂点：
  - `io.mtagentlens.telemetry` / `v1`：被动、合成、非认证；
  - `io.mtagentlens.imported` / `v1`：外部导入、保留原生 ID、可权威；
  - 其它厂商 scope 一律视为上游。
- 同一 resource 下可有多个 scope；**不要**把被动与导入 span 混在同一 scope（下游无法区分）。

### 6.5 时间性（delta vs cumulative）

- Sum/Histogram 都带 `AggregationTemporality`。delta = 上报区间增量（无状态客户端友好）；cumulative = 自进程起累计（默认语义，重发幂等）。
- 结论：**默认 cumulative**（可重复发送不叠加），需要 delta 时显式声明并保证不重发。特别注意 **Claude Code 的 metrics 默认是 `delta`**（`OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE` 默认 `delta`）——把一个 delta 流当 cumulative 聚合会得到荒谬的成本曲线。

### 6.6 Langfuse / Phoenix 怎么接

- **Langfuse**：`/api/public/otel`（trace 走 `/api/public/otel/v1/traces`），仅 **OTLP/HTTP**（JSON 与 protobuf 皆可，**gRPC 不支持**），Basic Auth，建议带 `x-langfuse-ingestion-version: 4`（否则可能延迟 10 分钟）。映射规则：
  - trace 级字段（`userId`/`sessionId`/`tags`/`metadata`/`version`）要**逐个 span 都带**才可过滤；推荐 Baggage + `BaggageSpanProcessor`。
  - `sessionId` 只认 `langfuse.session.id` 或 **`session.id`**——**不认 `gen_ai.conversation.id`**。
  - observation 级：`type` 认 `langfuse.observation.type`（`span|generation|event|embedding|agent|tool|chain|retriever|guardrail|evaluator`），否则按 `gen_ai.operation.name` → 模型属性 → `span` 推断；`input`/`output` 认 `input.value`/`output.value`（OpenInference）、`gen_ai.tool.call.arguments`/`result`；usage 认 `gen_ai.usage.*` 与 `llm.token_count.*`。
  - **接受不完整/非标准 span 并重写**：缺 `startTimeUnixNano`/`endTimeUnixNano` 会互相补齐；显式 type 不合法会回退推断。→ 200 不代表语义保留。
- **Phoenix**：以 **OpenInference** 为规范，用 OTLP 接收（其文档与 README 均以 OpenInference 为唯一语义层），并提供 `openinference-instrumentation-openllmetry` 把 OpenLLMetry 轨迹转成 OpenInference——**这个转换器的存在就是"两套语义不等价"的一手证据**。具体 endpoint/端口随版本，必须用回读 fixture 确认，不要照抄博客。

### 6.7 MtAgentLens 的导出姿态（与 spec §4.1 一致，此处给判定算法）

```
for each span:
  if span has (gen_ai.operation.name witnessed) and
     (provider basis ∈ {config, import}) and
     (operation is closed or explicitly open with mtl.open=true):
        emit as gen_ai.* span, scope = io.mtagentlens.imported | io.mtagentlens.telemetry
  else:
        emit as io.mtagentlens span with mtl.* only,
        name prefixed "mtl." (e.g. mtl.request, mtl.tool_dispatched)
```

- **绝不**为了让 span "看起来像 GenAI" 而补 `gen_ai.provider.name`（用 SNI 猜 = 伪造认证）。
- 只有 `gen_ai.operation.name` + `gen_ai.provider.name` 同时成立才允许用 `gen_ai.*` 命名空间；否则一律 `mtl.*`。
- **不导出 token 指标**（缺 provider 认证且缺模态），只在 span 上写 `gen_ai.usage.*`（Recommended，且非零）。
- 导出默认关闭；每次导出产出 `export-manifest.json`（见 §10）。

---

## 7. 身份与 provenance

| 概念 | 标准 | MtAgentLens 规则 |
|---|---|---|
| 分布式 trace 上下文 | W3C Trace Context（REC 2021-11-23）；`traceparent: 00-<32hex>-<16hex>-<flags>` | 被动侧**不生成 `traceparent` header**。若在 MCP `_meta`/HTTP header 里**读到**上游 `traceparent`，记为 `mtl.trace.parent=upstream` 并保留原值；我们的 trace_id 另建。 |
| trace/span id 来源 | — | 合成时必须 `mtl.synthetic_ids=true`；`mtl.trace.origin ∈ {upstream, synthetic, imported}` |
| 会话 | `gen_ai.conversation.id`（GenAI）、`session.id`（OpenInference/Langfuse）、`mcp.session.id`（MCP ≤2025-11-25）、Claude Code `session.id` | 一律先写 `mtl.session.id`；仅当原生 id 被见证才写对应标准字段；**禁止 hash/拼接伪造** |
| 导入数据 | — | 保留原 id，`mtl.trace.origin=imported`，scope `io.mtagentlens.imported` |
| Baggage | W3C Baggage；Langfuse 推荐用它传播 trace 级属性 | 被动侧仅"读到即记"，不注入；若未来注入，需更新威胁模型（跨越信任边界外发） |
| 身份认证 | — | 被动采集**不认证** provider/agent/session/tenant；`gen_ai.provider.name` 仅 `config|import`；`gen_ai.agent.*` 仅 import/托管配置 |
| 证据等级 | 宪章四值 | 框架自报=assertion；wire/OS=observation；配置=authority；评估=assessment |

**下游防误读三件套**（缺一不可）：

1. **scope 隔离**（§6.4）——机器可读；
2. **属性前缀**（`mtl.*` vs `gen_ai.*`）——人可读；
3. **manifest + UI 标签**（`passive`/`imported`，`synthetic_ids`）——产品层可读。

---

## 8. 映射表：`mtl.*` → 标准字段

图例：✅ 可直接映射（有见证）；🟡 条件映射（需 gate）；⛔ 禁止映射（会变成伪造）；➕ 建议新增。

### 8.1 Span 种类

| `mtl.span.kind` | OTel GenAI | OpenInference | 规则 |
|---|---|---|---|
| `request` | 🟡 `gen_ai.client.inference`（name `{op} {model}`） | 🟡 `LLM` | 需 operation+provider gate；否则 scope 内 `mtl.request` |
| `tool_proposed` | ⛔ `execute_tool`；✅ 仅属性 `gen_ai.tool.name`/`gen_ai.tool.call.id` | 🟡 `TOOL`（若无执行证据则不要用 TOOL） | 模型输出 ≠ 执行 |
| `tool_dispatched` | 🟡 `execute_tool` + `mcp.method.name=tools/call` + `jsonrpc.request.id` | 🟡 `TOOL` | 需 MCP 帧见证 |
| `process` | ⛔（无对应） | ⛔ | 只走 `mtl.*` + `process.pid`/`process.executable.name`（stable 属性） |
| `file` | ⛔ | ⛔ | `mtl.effect.kind=file` + `mtl.effect.outcome` |
| `network` | ⛔；可加 `server.address/port`（stable） | ⛔ | 同上 |
| `reasoning` | 🟡 `gen_ai.usage.reasoning.output_tokens` 仅数值 | ⛔ | 内容永不导出（默认 `mtl.reasoning.exportable=false`） |
| `session` | ⛔ | ⛔ | 用 resource 属性表达，不造 span |

### 8.2 字段

| MtAgentLens | 目标 | 规则 |
|---|---|---|
| `mtl.span.kind` | — | **local-v1，不映射**。禁止用它推 `openinference.span.kind` |
| `mtl.link.basis` | — | local-v1；用于解释父子关系来源（`http_pairing`/`args_digest`/`pid_process`/`unlinked`） |
| `mtl.observation_id` | — | local-v1，指向 artifact 事件；与 `mtl.evidence.id` 区分 |
| `mtl.profile` | — | local-v1（S0/S1/S2 + sensor family），run 级 |
| `mtl.source.grade` | — | local-v1；**不得**降级为 `confidence` 数值 |
| `mtl.claim.stage[]` | — | local-v1；Investigation only，产品 UI 不消费 |
| `mtl.protocol.family` | 🟡 `gen_ai.provider.name` 的**弱替代** | 不得替代；provider 只来自 config/import |
| `mtl.provider.basis` | — | local-v1；`sni|host` 存在但**不得**升级为 `gen_ai.provider.name` |
| `mtl.agent.local_id/name/basis` | ⛔ `gen_ai.agent.*` | 本地 agent 只走 `mtl.*` |
| `mtl.session.id` | 🟡 同时写 `session.id`（Langfuse/OpenInference 可过滤） | 合成时 `mtl.synthetic_ids=true`；`session.id` 与 `gen_ai.conversation.id` 分开写 |
| `mtl.conversation.id` | 🟡 `gen_ai.conversation.id` | 仅原生提供；不 UUID/hash 伪造 |
| `mtl.synthetic_ids` | — | local-v1，bool |
| `mtl.open` | — | local-v1；**open span 不交给要求 `endTimeUnixNano` 的 adapter** |
| `mtl.capture.truncated` | — | local-v1；截断 ≠ `error.type` |
| `mtl.usage.provider.*` | — | local-v1，保留 provider 原始数值（Anthropic raw input / cache 分开） |
| `mtl.usage.input_tokens`（canonical） | 🟡 `gen_ai.usage.input_tokens` = 归一化 prompt total | 定义：Anthropic `input + cache_read + cache_write`；OpenAI raw 已含 cached |
| `mtl.usage.cache_read/cache_write` | 🟡 `gen_ai.usage.cache_read/cache_write.input_tokens` | **非零才写** |
| `mtl.usage.reasoning_tokens` | 🟡 `gen_ai.usage.reasoning.output_tokens` | 非零才写 |
| `mtl.ttft.first_token_ns` | 🟡 `gen_ai.response.time_to_first_chunk`（秒） | 单位换算 + 仅"首内容 token"；thinking/tool-JSON 不算 |
| `mtl.finish_reasons` | 🟡 `gen_ai.response.finish_reasons`（string[]） | 现有实现写成逗号串（`projection.rs`），需改为数组 |
| `mtl.response.id` | 🟡 `gen_ai.response.id` | provider 提供时 |
| `mtl.request.model` / `response.model` | 🟡 `gen_ai.request.model` / `gen_ai.response.model` | 原样记录；未知不猜 |
| `mtl.operation.name` | 🟡 `gen_ai.operation.name` | 由协议映射（chat/generate_content/execute_tool/invoke_agent） |
| `mtl.tool.name` | 🟡 `gen_ai.tool.name` | 名字是 proposal 词汇，不是执行证明 |
| `mtl.tool.call.id` | 🟡 `gen_ai.tool.call.id` | 仅 provider 给出；MCP 的 `jsonrpc.request.id` **不是** tool call id |
| `mtl.effect.kind/outcome` | — | local-v1（process/file/network/http × success/failure/unknown） |
| `mtl.run.id` | resource `mtl.run.id` | 必带 |
| `mtl.source` | resource `mtl.source` | `ebpf|artifact|import` |

### 8.3 需要新增（本文建议）

| 新键 | 类型 | 用途 |
|---|---|---|
| `mtl.trace.origin` | enum(`upstream`,`synthetic`,`imported`) | 替代目前零散的 `synthetic_ids` 布尔，语义更全 |
| `mtl.schema.version` | string（`mtl-telemetry/1`） | resource 级；注册表版本与 wire 解耦 |
| `mtl.capability` | `passive|imported`（resource） | 下游一键判断"是否权威" |
| `mtl.export.posture` | enum(`local_only`,`mtl_scope`,`genai_scope`) | 记录本次导出走的判定分支，可审计 |
| `mtl.link.tool_pairing` | enum(`provider_id`,`args_digest`,`none`) | 明示 tool proposal↔dispatch 连接依据 |
| `mtl.mcp.transport` | enum(`stdio`,`streamable_http`,`uds`,`unknown`) | 被动可判定；比 `network.transport` 更贴语义 |
| `mtl.mcp.session.era` | enum(`sessionful`,`stateless`,`unknown`) | 由 `initialize` 的 protocolVersion 推出，解释为何没有 `mcp.session.id` |

---

## 9. 禁用声明（Forbidden claims）

以下文案不得出现在 README、UI、报告、PR 描述、演讲材料中，除非对应 gate 已通过：

1. ❌ "MtAgentLens 兼容 / 符合 OpenTelemetry GenAI 语义约定" → 只能说 "GenAI-shaped，`io.mtagentlens` scope"。
2. ❌ "兼容 OpenInference" / "Phoenix 原生支持我们" → 无 adapter 契约测试即禁止。
3. ❌ "检测到 provider 是 OpenAI/Anthropic" → 只能 "wire 协议族为 openai_chat/anthropic"，provider 未认证。
4. ❌ "识别出 agent 是 Claude Code / Codex"（当依据仅为进程名/SNI）→ 只能 "local profile 匹配 `claude_code`，basis=exe_basename"。
5. ❌ "工具被执行了"（当仅有 `tool_proposed`）→ 只能 "模型提议调用 X"。
6. ❌ "确认发生 prompt injection / 工具投毒" → 只能 "工具描述与后续参数/效果存在不一致观察"，且需 evidence 链接。
7. ❌ "用户已授权该工具调用" → 同意发生在 UI，被动侧不可见证。
8. ❌ "会话/对话 id 与上游一致"（当 id 为合成）→ 必须显示 `synthetic`。
9. ❌ "turn/step 数"（MVP）→ 只有 request/span；turn 需显式边界。
10. ❌ "成本/费用"（无 price book 与 usage 时）→ 只能 `—`。
11. ❌ "TTFT"（当首个 token 是 thinking/tool JSON）→ 只有"首内容 token"。
12. ❌ "traceparent 已传播/我们是 trace root"（当 id 为合成）→ 不得写入任何 outbound header。
13. ❌ "支持 MCP session 追踪"（对 2026-07-28 对端）→ 协议已无 session。
14. ❌ "Token 指标已上报" → 被动侧默认不产出 token 指标（缺 provider 认证与模态）。
15. ❌ 引用已删除的约定名（`gen_ai.system`、`gen_ai.usage.prompt_tokens`、`gen_ai.prompt`、`gen_ai.choice`、`gen_ai.client.token.usage`）作为"标准字段"。

建议在 CI 加一条 **forbidden-claims lint**：对 `docs/**`、`frontend/**` 的可见文案、`README.md`、`docs/capabilities.json` 做正则扫描（`兼容 OpenInference|符合 GenAI|已认证 provider|工具已执行` 等），命中即失败，白名单只允许出现在"禁用声明"清单本身。

---

## 10. 版本化属性注册表 + fixture/契约测试计划

### 10.1 注册表（唯一字段真源）

建议落地 `docs/contracts/telemetry-attributes.md`（机器可读源：`docs/contracts/telemetry-attributes.json`），每条记录：

```json
{
  "key": "gen_ai.usage.cache_read.input_tokens",
  "type": "int",
  "stability": "development",
  "semconv": "genai@e6658f1/docs/gen-ai/client-inference.md",
  "requirement": "recommended",
  "emit_when": "provider_reported && value > 0",
  "owner": "mapper",
  "since": "mtl-telemetry/1"
}
```

字段约束：

- `stability ∈ {stable, development, local-v1, deprecated, absent}`；
- `absent` 用于显式记录"曾经存在、现已删除"的名字（`gen_ai.system` 等），mapper 见到即报错；
- 生成 Rust/TS 类型（`collector/src/telemetry/registry.rs`、`frontend/lib/telemetry/registry.ts`），**手写 DTO 禁止**；
- 注册表变更必须 bump `mtl.schema.version` 并附 ADR 增量。

### 10.2 Fixture 计划（每个都必须先红后绿）

| # | Fixture | 断言 |
|---|---|---|
| F1 | 单请求 + 单响应（OpenAI Chat，含 usage） | request span 闭合、`gen_ai.usage.*` 精确、`finish_reasons` 为数组 |
| F2 | 6 并发同 `(pid, tid)` | 全部 `pairing=ambiguous` 或正确配对；**不允许**错配；时延 null |
| F3 | SSE 分片 + thinking chunk 先到 | `ttft` 只在首内容 token；reasoning 不进 ttft |
| F4 | Anthropic cache_read/cache_write | canonical input = raw+cache_read+cache_write；`mtl.usage.provider.*` 保原值 |
| F5 | 6 并发超 `connection_buffer` | 缺失请求数进 diagnostics，不静默 |
| F6 | MCP stdio（2025-11-25，含 `Mcp-Session-Id`） | `mcp.session.id` 写出；`jsonrpc.request.id` 与 provider tool id 分开 |
| F7 | MCP Streamable HTTP（2026-07-28，stateless） | **无** `mcp.session.id`；`mtl.mcp.session.era=stateless` |
| F8 | proposal-only（模型提议但无 dispatch） | 只有 `mtl.tool_proposed`；不出现 `execute_tool`；UI 不显示"已执行" |
| F9 | dispatch-no-effect | `tool_dispatched` 有、effect 无；`mtl.effect.outcome=unknown` |
| F10 | OS-fail | effect `outcome=failure`；`error.type` 有、span status ERROR |
| F11 | 截断响应 | `mtl.capture.truncated=true`；**不**设 `error.type` |
| F12 | 导入 OTLP（含上游 `traceparent`） | id 原样保留；scope `io.mtagentlens.imported`；`mtl.trace.origin=imported` |
| F13 | 导出 round-trip（自己 → 自己 receiver） | OTLP/JSON 枚举为整数、traceId 十六进制、字段无损 |
| F14 | 导出 → Langfuse（本地实例） | 回读：`sessionId` 正确、type=generation、usage 正确；记录被重写字段 |
| F15 | 导出 → Phoenix（本地实例） | 回读：OpenInference kind 正确；无 kind 的 span 被拒或落 metadata |
| F16 | `gen_ai.provider.name` 缺失 | 判定走 `mtl.*` 分支；manifest `posture=mtl_scope` |
| F17 | 0 token / 缺 usage | `gen_ai.usage.*` **不写**；`mtl.usage.*` 写 0 或 null（区分实测 0/未知） |
| F18 | synthetic id 会话 | `mtl.synthetic_ids=true`；**无**任何 outbound `traceparent` |
| F19 | Baggage/traceparent in `_meta` | 读到即记；不注入、不回写 |
| F20 | 属性注册表全量校验 | 每个发出的 key 都在注册表；`absent` 名单命中即失败 |

### 10.3 契约测试门（CI）

1. **registry-gate**：`cargo test registry_` + `vitest registry` —— 注册表 ↔ Rust/TS 类型 ↔ fixture 三方一致。
2. **forbidden-claims-gate**：文案正则扫描（§9）。
3. **scope-gate**：任何 span 的 scope 名必须 ∈ `{io.mtagentlens.telemetry, io.mtagentlens.imported}`；`gen_ai.*` 属性只允许出现在通过 gate 的 span 上（对 projection 输出做断言）。
4. **otlp-json-conformance**：枚举整数、camelCase、nanos 字符串、未知字段容忍（用官方 proto JSON 约束校验）。
5. **read-back-gate**（可选，Nightly）：本地 Langfuse + Phoenix，跑 F14/F15，输出差异报告并 fail on regression。
6. **no-fabrication-gate**：随机抽取 N 个 span，断言"凡有 `gen_ai.provider.name`，必有 `mtl.provider.basis ∈ {config, import}`"。

### 10.4 迁移与兼容

- 现有 `export/genai.rs`（scope `io.mtagentlens`，span `mtl.gen_ai.*`）标 legacy，与新 mapper 不并存（spec §9.3 已要求）。
- `frontend/lib/telemetry/trace.ts` 目前构造的是**进程内 OTLP 形状**给 Agent Prism adapter 用，**不上 wire**；若未来上 wire，需补 §10.3 第 4 条（当前 `OTEL_KIND`/`OTEL_STATUS` 常量须确认是整数）。
- `gen_ai.response.finish_reasons` 当前以逗号串写入（`collector/src/telemetry/projection.rs`），与 semconv 的 `string[]` 冲突，列为首个修复项。

---

## 11. 未决问题（需要 spike，不得先写结论）

1. Phoenix 的 OTLP 端点/端口与 scope 处理：需在锁定版本上跑 F15。
2. Codex CLI 的 OTel trace exporter 字段（官方 config reference 未确认）→ 不写映射，先抓真实 span。
3. CrewAI / AG2 的第一方埋点：需在其发布版本上抓 span，而不是引用第三方博客。
4. `gen_ai.conversation.id` 与 Langfuse `session.id` 的双写是否会被下游判为冲突（Langfuse 只认后者，可能忽略前者）。
5. MCP `_meta` 的 `traceparent` 在 2026-07-28 的 `_meta.io.modelcontextprotocol/*` 命名空间下是否仍被接受（规范层面两处描述需对齐）。
6. OTel GenAI 仓无 tag，`main` 变动快（本次 pin 距上一 commit 仅数日）；建议季度复钉并跑 registry-gate。

---

## 12. 参考（一手）

- OTel semconv 主仓 v1.45.0：https://github.com/open-telemetry/semantic-conventions/releases/tag/v1.45.0
- GenAI 仓（pin `e6658f1`）：https://github.com/open-telemetry/semantic-conventions-genai/tree/e6658f14c9d9ea0760825f029cb82e7673f48fab/docs/gen-ai
  - inference span / events / metrics：`client-inference.md`
  - token metrics：`gen-ai-token-metrics.md`
  - tool：`execute-tool.md`；agent：`gen-ai-agent-spans.md`、`client-invoke-agent.md`
  - MCP：`mcp.md`；registry：`docs/registry/attributes/gen-ai.md`
- OTLP spec 1.11.1：https://opentelemetry.io/docs/specs/otlp/
- OTel metrics data model（temporality）：https://github.com/open-telemetry/opentelemetry-specification/blob/main/specification/metrics/data-model.md
- OpenInference spec（pin `7f295ae`）：https://github.com/Arize-ai/openinference/blob/main/spec/semantic_conventions.md
- OpenLLMetry semconv：https://www.traceloop.com/docs/openllmetry/contributing/semantic-conventions
- MCP 2026-07-28：https://modelcontextprotocol.io/specification/2026-07-28
  - transports：`/basic/transports`；security：`/basic/security_best_practices`
- W3C Trace Context：https://www.w3.org/TR/trace-context/
- Claude Code telemetry：https://code.claude.com/docs/en/monitoring-usage
- OpenAI Agents SDK tracing：https://openai.github.io/openai-agents-python/tracing/
- Langfuse OTLP：https://langfuse.com/integrations/native/opentelemetry
- Phoenix（OpenInference 语义层）：https://github.com/Arize-ai/phoenix

# Telemetry attribute registry (mtl-telemetry/1)

- 状态：P4 冻结；机器可读源在本文件末尾的 `BEGIN REGISTRY JSON` 块，**唯一真源**
- 运行时读取：`collector/src/telemetry/attributes.rs` 通过 `include_str!` 解析同一 JSON 块
- Gate：`python3 scripts/check-telemetry-contract.py`（CI 与本地）
- 钉定版本：OTel GenAI semconv `open-telemetry/semantic-conventions-genai@e6658f14c9d9ea0760825f029cb82e7673f48fab`（2026-11-06，无 tag，全部 `Development`）；OTLP spec **1.11.1**；OpenInference npm **2.17.0** / PyPI **0.1.44**（spec `7f295ae26cff766ee6057b50561ce6fa285d2222`）；W3C Trace Context REC 2021-11-23；OTel semconv 主仓 `v1.45.0`（stable 外部属性）。
- 原则：**只写有见证的字段**；`mtl.*` 是本地证据命名空间，`gen_ai.*` 只在三道门全部通过后出现；`absent`/`forbidden_emit` 名单命中即失败；单位、类型、稳定性逐项列明。

## 1. 命名空间与作用域

| scope | 用途 | 允许语义 |
|---|---|---|
| `io.mtagentlens.telemetry` / `v1` | 被动采集（合成 id） | 只能写 `mtl.*` 与 stable 外部属性；**不得**写 `gen_ai.*` |
| `io.mtagentlens.imported` / `v1` | config/import/原生埋点的权威数据 | 可写通过三道门的 `gen_ai.*`；仍保留 `mtl.*` provenance |
| 其它厂商 scope | 上游导入 | 原样保留 scope 名，不升级、不改写 |

**GenAI 三道门**（ADR-0026）：① 见证 `gen_ai.operation.name`；② provider basis ∈ `config|import`（显式 `ExportAuthority`）；③ 交换闭合（`end_time_ns` 存在且 `mtl.open=false`）。任一不满足 → 仅 `io.mtagentlens.telemetry` + `mtl.*`。

## 2. 类型系统

- `string` / `int`（OTLP JSON 十进制字符串）/ `double` / `bool` / `string[]`（OTLP `arrayValue`，元素为 `stringValue`）/ `enum`（string，取值见 `emit_when`）。
- 单位：token 计数字段无单位后缀但语义为 `{token}`；TTFT 若导出必须换算为秒（本仓库当前不导出 TTFT 属性，`mtl.ttft.first_token_ns` 保留本地）。
- 稳定性：`stable`（主仓 stable 属性）/ `development`（GenAI 仓 pinned commit，全部 experimental）/ `local-v1`（本仓库自有）/ `deprecated` / `absent`。

## 3. 属性表

### 3.1 `mtl.*`（local-v1，本仓库证据命名空间）

| key | type | requirement | 说明 |
|---|---|---|---|
| `mtl.run.id` | string | required | run 边界 id |
| `mtl.session.id` | string | required | 被动 session id；合成时配 `mtl.synthetic_ids=true` |
| `mtl.session.derivation` | enum(`agent_root`,`run`,`import`) | required | session 切分依据 |
| `mtl.profile` | enum(`S0`,`S1`,`S2`) | required | run 级观测剖面，不是逐事件层级 |
| `mtl.span.kind` | enum(`request`,`tool_proposed`,`tool_dispatched`,`process`,`file`,`network`,`reasoning`,`session`) | required | span 语义分类；Web 分组唯一依据 |
| `mtl.synthetic_ids` | bool | required | id 是否被动合成 |
| `mtl.trace.origin` | enum(`upstream`,`synthetic`,`imported`) | required | trace id 来源 |
| `mtl.agent.local_id` / `mtl.agent.name` | string | recommended | 本地 profile 匹配结果；**不得**写 `gen_ai.agent.*` |
| `mtl.pairing` | enum(`paired`,`ambiguous`,`unpaired`) | recommended | request 交换配对状态 |
| `mtl.link.basis` | enum(`http_pairing`,`pid_process`,`args_digest`,`pid_ancestry`,`pid_dispatch_window`,`request_paired`,`unlinked`,`ambiguous`,`unattributed`) | required on child spans | 父子关系见证依据 |
| `mtl.protocol.family` | enum(`anthropic`,`openai_chat`,`openai_responses`,`gemini`,`mcp`) | recommended | wire 协议族；**不是** provider 认证 |
| `mtl.operation.name` | string | recommended | 被动侧原始 operation 见证 |
| `mtl.request.model` / `mtl.response.model` | string | recommended | provider 原样 model 字符串 |
| `mtl.response.id` | string | recommended | provider response id |
| `mtl.finish_reasons` | string[] | recommended | provider finish reasons；**数组**，逗号串非法 |
| `mtl.reasoning.chars` | int | recommended | 本次 LLM 调用见证到的 reasoning 字节数（thinking/reasoning_content）；只计数，不存原文 |
| `mtl.reasoning.tokens` | int | recommended | provider 报告的 reasoning token 数；仅当 provider 明确暴露时输出 |
| `mtl.memory.target_digest` | string | recommended | memory 文件路径的 sha256（仅 memory 路径）；用于关联同一记忆文件，不导出路径 |
| `mtl.usage.provider.input_tokens` / `output_tokens` / `cache_read_input_tokens` / `cache_write_input_tokens` / `reasoning_tokens` | int | recommended | provider 原始 usage（0 是实测 0） |
| `mtl.usage.canonical.input_tokens` / `output_tokens` | int | recommended | 归一化 canonical usage（Anthropic = raw input + cache_read + cache_write） |
| `mtl.usage.cache_read.input_tokens` / `mtl.usage.cache_write.input_tokens` / `mtl.usage.reasoning.output_tokens` | int | recommended | 非零才写 |
| `mtl.provider.basis` | enum(`config`,`import`,`sni`,`host`,`none`) | recommended | provider 身份依据；只有 `config|import` 可开门 |
| `mtl.effect.kind` | enum(`process`,`file`,`network`,`http`) | recommended | OS 效果分类 |
| `mtl.effect.outcome` | enum(`success`,`failure`,`unknown`) | recommended | 效果结果；截断不是 failure |
| `mtl.observation_id` | string | recommended | 指回 artifact 事件 |
| `mtl.capture.truncated` | bool | recommended | 捕获截断；**不是** `error.type` |
| `mtl.open` | bool | recommended | span 未闭合；open span 不交给要求 end 的 adapter |
| `mtl.link.tool_pairing` | enum(`provider_id`,`args_digest`,`none`) | recommended | proposal↔dispatch 连接依据 |
| `mtl.mcp.transport` | enum(`stdio`,`streamable_http`,`uds`,`unknown`) | recommended | 比 `network.transport` 更贴 MCP 语义 |
| `mtl.mcp.session.era` | enum(`sessionful`,`stateless`,`unknown`) | recommended | 解释为何没有 `mcp.session.id` |
| resource: `mtl.capability` | enum(`passive`,`imported`) | required | resource 级权威性判断 |
| resource: `mtl.schema.version` | string | required | 本注册表/wire 版本，当前 `mtl-telemetry/1` |
| resource: `mtl.export.posture` | enum(`local_only`,`mtl_scope`,`genai_scope`) | required | 本次导出实际分支（可审计） |
| resource: `mtl.source` | enum(`ebpf`,`artifact`,`import`) | required | 数据来源 |

### 3.2 `gen_ai.*`（GenAI semconv @ `e6658f1`，全部 Development）

| key | type | requirement | 写入条件 |
|---|---|---|---|
| `gen_ai.operation.name` | enum(`chat`,`generate_content`,`execute_tool`) | required | 三道门通过；由协议族映射，不猜 |
| `gen_ai.provider.name` | enum(`anthropic`,`openai`,`gcp.gemini`,`aws.bedrock`,`azure.ai.openai`) | required | 仅 `ExportAuthority`（config/import）显式给出 |
| `gen_ai.request.model` | string | recommended | 原样记录 |
| `gen_ai.response.model` | string | recommended | 原样记录 |
| `gen_ai.response.id` | string | recommended | provider 提供时 |
| `gen_ai.response.finish_reasons` | string[] | recommended | **必须是 `arrayValue`**；逗号串非法 |
| `gen_ai.usage.input_tokens` | int | recommended | `mtl.usage.canonical.input_tokens` 存在且 > 0 |
| `gen_ai.usage.output_tokens` | int | recommended | `mtl.usage.canonical.output_tokens` 存在且 > 0 |
| `gen_ai.usage.cache_read.input_tokens` | int | recommended | 见证且 > 0 |
| `gen_ai.usage.cache_write.input_tokens` | int | recommended | 见证且 > 0 |
| `gen_ai.usage.reasoning.output_tokens` | int | recommended | 见证且 > 0 |
| `gen_ai.tool.name` | string | recommended | tool proposal/dispatch 见证 |
| `gen_ai.tool.call.id` | string | recommended | 仅 provider 原生 id；MCP rpc id 不得冒充 |
| `gen_ai.conversation.id` | string | opt_in | 仅原生提供时；被动侧不 UUID/hash 伪造 |

### 3.3 MCP / JSON-RPC（GenAI 仓 `mcp.md`）

| key | type | requirement | 规则 |
|---|---|---|---|
| `mcp.method.name` | string | required | 如 `tools/call` |
| `jsonrpc.request.id` | string | conditional | JSON-RPC id；**不是** `gen_ai.tool.call.id` |
| `rpc.jsonrpc.request_id` | string | conditional | OTel rpc 约定键；与上者择一，导入侧兼容 |

### 3.4 stable 外部属性（semconv 主仓 `v1.45.0`）

| key | type | 说明 |
|---|---|---|
| `service.name` / `service.version` | string | resource 身份；`service.name=mtagentlens` |
| `telemetry.sdk.name` / `telemetry.sdk.language` / `telemetry.sdk.version` | string | SDK 自报 |
| `process.pid` | int | 进程见证（本地/OS 事实） |
| `process.executable.name` | string | 进程 exec 见证 |

## 4. Forbidden / removed（命中即 gate 失败）

- 已删除的旧 GenAI 名（不得写出、不得当"标准字段"引用）：`gen_ai.system`、`gen_ai.usage.prompt_tokens`、`gen_ai.usage.completion_tokens`、`gen_ai.usage.total_tokens`、`gen_ai.prompt`、`gen_ai.completion`、`gen_ai.choice`、`gen_ai.user.message`、`gen_ai.system.message`、`gen_ai.assistant.message`、`gen_ai.tool.message`、`gen_ai.client.token.usage`、`gen_ai.token.type`。
- 未经 adapter 契约测试不得 emit：`openinference.*`（本仓库不声称 OpenInference 兼容）。
- `mcp.session.id`：MCP 2026-07-28 已 stateless；本仓库默认**不写**（除非对端 ≤2025-11-25 且读到 `Mcp-Session-Id`，当前未实现 → forbidden_emit）。
- `gen_ai.agent.id/name/version`：仅 import/托管配置；被动导出禁止。
- 不得注入 `traceparent`/`tracestate` header（导出器只产出 payload，不写 header）。

## 5. 校验规则（脚本实现）

1. 注册表 JSON 结构合法、key 唯一、type/stability 枚举合法。
2. 导出 fixture 中所有 `gen_ai.*`/`mtl.*`/`mcp.*`/`jsonrpc.*`/`rpc.*`/`process.*`/`service.*`/`telemetry.*` 键必须已注册；`forbidden_emit` 命中失败。
3. `gen_ai.response.finish_reasons` 必须是 `arrayValue`（元素 `stringValue`）。
4. token 规则：任何 `gen_ai.usage.*` 整数必须 > 0；`gen_ai.usage.*` 只允许出现在带 `mtl.provider.basis ∈ {config,import}` 的 GenAI span 上。
5. `io.mtagentlens.telemetry` scope 的 span 不得含任何 `gen_ai.*` 属性（防线 A）。
6. `mtl.claim.stage` 不得被产品 UI（`frontend/lib`、`frontend/components/sessions`、`frontend/app/(main)/sessions`）消费。
7. 导出源码中的 `gen_ai.*` 字符串字面量必须在注册表内（防 drift）。

<!-- BEGIN REGISTRY JSON -->
{
  "schema_version": "mtl-telemetry/1",
  "semconv_genai": "e6658f14c9d9ea0760825f029cb82e7673f48fab",
  "otlp": "1.11.1",
  "openinference": "2.17.0",
  "scopes": ["io.mtagentlens.telemetry", "io.mtagentlens.imported"],
  "provider_names": ["anthropic", "openai", "gcp.gemini", "aws.bedrock", "azure.ai.openai"],
  "operation_names": ["chat", "generate_content", "execute_tool"],
  "attributes": [
    {"key": "mtl.run.id", "type": "string", "stability": "local-v1", "source": "local", "requirement": "required", "emit_when": "always", "owner": "projection", "since": "mtl-telemetry/1"},
    {"key": "mtl.session.id", "type": "string", "stability": "local-v1", "source": "local", "requirement": "required", "emit_when": "always", "owner": "projection", "since": "mtl-telemetry/1"},
    {"key": "mtl.session.derivation", "type": "enum", "stability": "local-v1", "source": "local", "requirement": "required", "emit_when": "session_span", "owner": "projection", "since": "mtl-telemetry/1"},
    {"key": "mtl.profile", "type": "enum", "stability": "local-v1", "source": "local", "requirement": "required", "emit_when": "always", "owner": "projection", "since": "mtl-telemetry/1"},
    {"key": "mtl.span.kind", "type": "enum", "stability": "local-v1", "source": "local", "requirement": "required", "emit_when": "always", "owner": "projection", "since": "mtl-telemetry/1"},
    {"key": "mtl.synthetic_ids", "type": "bool", "stability": "local-v1", "source": "local", "requirement": "required", "emit_when": "always", "owner": "projection", "since": "mtl-telemetry/1"},
    {"key": "mtl.trace.origin", "type": "enum", "stability": "local-v1", "source": "local", "requirement": "required", "emit_when": "exporter", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.agent.local_id", "type": "string", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "witnessed", "owner": "projection", "since": "mtl-telemetry/1"},
    {"key": "mtl.agent.name", "type": "string", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "witnessed", "owner": "projection", "since": "mtl-telemetry/1"},
    {"key": "mtl.pairing", "type": "enum", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "request_span", "owner": "projection", "since": "mtl-telemetry/1"},
    {"key": "mtl.link.basis", "type": "enum", "stability": "local-v1", "source": "local", "requirement": "required", "emit_when": "child_span", "owner": "projection", "since": "mtl-telemetry/1"},
    {"key": "mtl.protocol.family", "type": "enum", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "witnessed", "owner": "projection", "since": "mtl-telemetry/1"},
    {"key": "mtl.operation.name", "type": "string", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "witnessed", "owner": "projection", "since": "mtl-telemetry/1"},
    {"key": "mtl.request.model", "type": "string", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "passive_export", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.response.model", "type": "string", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "passive_export", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.response.id", "type": "string", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "passive_export", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.tool.name", "type": "string", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "passive_export", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.tool.call.id", "type": "string", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "passive_export", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.conversation.id", "type": "string", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "passive_export", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.finish_reasons", "type": "string[]", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "passive_export", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.usage.provider.input_tokens", "type": "int", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "provider_reported", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.usage.provider.output_tokens", "type": "int", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "provider_reported", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.usage.provider.cache_read_input_tokens", "type": "int", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "provider_reported", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.usage.provider.cache_write_input_tokens", "type": "int", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "provider_reported", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.usage.provider.reasoning_tokens", "type": "int", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "provider_reported", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.reasoning.chars", "type": "int", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "witnessed", "owner": "projection", "since": "mtl-telemetry/1"},
    {"key": "mtl.reasoning.tokens", "type": "int", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "provider_reported", "owner": "projection", "since": "mtl-telemetry/1"},
    {"key": "mtl.memory.target_digest", "type": "string", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "witnessed", "owner": "projection", "since": "mtl-telemetry/1"},
    {"key": "mtl.usage.canonical.input_tokens", "type": "int", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "provider_reported", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.usage.canonical.output_tokens", "type": "int", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "provider_reported", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.usage.cache_read.input_tokens", "type": "int", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "non_zero", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.usage.cache_write.input_tokens", "type": "int", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "non_zero", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.usage.reasoning.output_tokens", "type": "int", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "non_zero", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.provider.basis", "type": "enum", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "authority", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.effect.kind", "type": "enum", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "effect_span", "owner": "projection", "since": "mtl-telemetry/1"},
    {"key": "mtl.effect.outcome", "type": "enum", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "effect_span", "owner": "projection", "since": "mtl-telemetry/1"},
    {"key": "mtl.observation_id", "type": "string", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "witnessed", "owner": "projection", "since": "mtl-telemetry/1"},
    {"key": "mtl.capture.truncated", "type": "bool", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "truncated", "owner": "projection", "since": "mtl-telemetry/1"},
    {"key": "mtl.open", "type": "bool", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "open_span", "owner": "projection", "since": "mtl-telemetry/1"},
    {"key": "mtl.link.tool_pairing", "type": "enum", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "tool_link", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.mcp.transport", "type": "enum", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "mcp_witnessed", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.mcp.session.era", "type": "enum", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "mcp_witnessed", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.capability", "type": "enum", "stability": "local-v1", "source": "local", "requirement": "required", "emit_when": "resource", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.schema.version", "type": "string", "stability": "local-v1", "source": "local", "requirement": "required", "emit_when": "resource", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.export.posture", "type": "enum", "stability": "local-v1", "source": "local", "requirement": "required", "emit_when": "resource", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.source", "type": "enum", "stability": "local-v1", "source": "local", "requirement": "required", "emit_when": "resource", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.import.scope", "type": "string", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "import", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "mtl.import.source", "type": "string", "stability": "local-v1", "source": "local", "requirement": "recommended", "emit_when": "import", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "gen_ai.operation.name", "type": "enum", "stability": "development", "source": "genai@e6658f1/docs/gen-ai/client-inference.md", "requirement": "required", "emit_when": "three_gates", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "gen_ai.provider.name", "type": "enum", "stability": "development", "source": "genai@e6658f1/docs/gen-ai/client-inference.md", "requirement": "required", "emit_when": "authority_config_or_import", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "gen_ai.request.model", "type": "string", "stability": "development", "source": "genai@e6658f1/docs/gen-ai/client-inference.md", "requirement": "recommended", "emit_when": "three_gates_and_witnessed", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "gen_ai.response.model", "type": "string", "stability": "development", "source": "genai@e6658f1/docs/gen-ai/client-inference.md", "requirement": "recommended", "emit_when": "three_gates_and_witnessed", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "gen_ai.response.id", "type": "string", "stability": "development", "source": "genai@e6658f1/docs/gen-ai/client-inference.md", "requirement": "recommended", "emit_when": "three_gates_and_witnessed", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "gen_ai.response.finish_reasons", "type": "string[]", "stability": "development", "source": "genai@e6658f1/docs/gen-ai/client-inference.md", "requirement": "recommended", "emit_when": "three_gates_and_array", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "gen_ai.usage.input_tokens", "type": "int", "stability": "development", "source": "genai@e6658f1/docs/gen-ai/client-inference.md", "requirement": "recommended", "emit_when": "canonical_witnessed_and_non_zero", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "gen_ai.usage.output_tokens", "type": "int", "stability": "development", "source": "genai@e6658f1/docs/gen-ai/client-inference.md", "requirement": "recommended", "emit_when": "canonical_witnessed_and_non_zero", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "gen_ai.usage.cache_read.input_tokens", "type": "int", "stability": "development", "source": "genai@e6658f1/docs/gen-ai/client-inference.md", "requirement": "recommended", "emit_when": "non_zero", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "gen_ai.usage.cache_write.input_tokens", "type": "int", "stability": "development", "source": "genai@e6658f1/docs/gen-ai/client-inference.md", "requirement": "recommended", "emit_when": "non_zero", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "gen_ai.usage.reasoning.output_tokens", "type": "int", "stability": "development", "source": "genai@e6658f1/docs/gen-ai/client-inference.md", "requirement": "recommended", "emit_when": "non_zero", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "gen_ai.tool.name", "type": "string", "stability": "development", "source": "genai@e6658f1/docs/gen-ai/execute-tool.md", "requirement": "recommended", "emit_when": "three_gates_and_witnessed", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "gen_ai.tool.call.id", "type": "string", "stability": "development", "source": "genai@e6658f1/docs/gen-ai/execute-tool.md", "requirement": "recommended", "emit_when": "provider_native_id_only", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "gen_ai.conversation.id", "type": "string", "stability": "development", "source": "genai@e6658f1/docs/gen-ai/client-inference.md", "requirement": "opt_in", "emit_when": "native_only", "owner": "import", "since": "mtl-telemetry/1"},
    {"key": "mcp.method.name", "type": "string", "stability": "development", "source": "genai@e6658f1/docs/gen-ai/mcp.md", "requirement": "required", "emit_when": "three_gates_and_mcp", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "jsonrpc.request.id", "type": "string", "stability": "development", "source": "genai@e6658f1/docs/gen-ai/mcp.md", "requirement": "conditional", "emit_when": "mcp_witnessed", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "rpc.jsonrpc.request_id", "type": "string", "stability": "development", "source": "semconv@v1.45.0 rpc", "requirement": "conditional", "emit_when": "rpc_witnessed", "owner": "projection", "since": "mtl-telemetry/1"},
    {"key": "service.name", "type": "string", "stability": "stable", "source": "semconv@v1.45.0 resource", "requirement": "required", "emit_when": "resource", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "service.version", "type": "string", "stability": "stable", "source": "semconv@v1.45.0 resource", "requirement": "recommended", "emit_when": "resource", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "telemetry.sdk.name", "type": "string", "stability": "stable", "source": "semconv@v1.45.0 resource", "requirement": "recommended", "emit_when": "resource", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "telemetry.sdk.language", "type": "string", "stability": "stable", "source": "semconv@v1.45.0 resource", "requirement": "recommended", "emit_when": "resource", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "telemetry.sdk.version", "type": "string", "stability": "stable", "source": "semconv@v1.45.0 resource", "requirement": "recommended", "emit_when": "resource", "owner": "otlp", "since": "mtl-telemetry/1"},
    {"key": "process.pid", "type": "int", "stability": "stable", "source": "semconv@v1.45.0 process", "requirement": "recommended", "emit_when": "process_witnessed", "owner": "projection", "since": "mtl-telemetry/1"},
    {"key": "process.executable.name", "type": "string", "stability": "stable", "source": "semconv@v1.45.0 process", "requirement": "recommended", "emit_when": "process_witnessed", "owner": "projection", "since": "mtl-telemetry/1"}
  ],
  "forbidden_emit": [
    {"key": "gen_ai.system", "reason": "removed from semconv (moved out of main repo); use gen_ai.provider.name with config|import basis"},
    {"key": "gen_ai.usage.prompt_tokens", "reason": "removed; use gen_ai.usage.input_tokens with canonical normalization"},
    {"key": "gen_ai.usage.completion_tokens", "reason": "removed; use gen_ai.usage.output_tokens"},
    {"key": "gen_ai.usage.total_tokens", "reason": "removed; totals are derived, not emitted"},
    {"key": "gen_ai.prompt", "reason": "removed content field; content is opt-in input/output messages"},
    {"key": "gen_ai.completion", "reason": "removed content field"},
    {"key": "gen_ai.choice", "reason": "removed event family"},
    {"key": "gen_ai.user.message", "reason": "removed event family"},
    {"key": "gen_ai.system.message", "reason": "removed event family"},
    {"key": "gen_ai.assistant.message", "reason": "removed event family"},
    {"key": "gen_ai.tool.message", "reason": "removed event family"},
    {"key": "gen_ai.client.token.usage", "reason": "old metric name; token metrics are not exported by this repository"},
    {"key": "gen_ai.token.type", "reason": "removed dimension; modality is gen_ai.token.modality in metrics only"},
    {"key": "openinference.span.kind", "reason": "no OpenInference adapter contract test; claiming compatibility is forbidden"},
    {"key": "mcp.session.id", "reason": "MCP 2026-07-28 is stateless; only allowed for <=2025-11-25 peers when witnessed (not implemented)"},
    {"key": "gen_ai.agent.id", "reason": "hosted/import-only identity; passive export must not fabricate agent identity"},
    {"key": "gen_ai.agent.name", "reason": "hosted/import-only identity; passive export must not fabricate agent identity"},
    {"key": "gen_ai.agent.version", "reason": "hosted/import-only identity; passive export must not fabricate agent identity"}
  ]
}
<!-- END REGISTRY JSON -->

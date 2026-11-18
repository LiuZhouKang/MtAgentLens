---
status: accepted
date: 2026-11-10
---

# 0018 — Agent 与协议解耦，复用 agtap 的协议能力

## Context

本次目标是将 [agtap](https://github.com/zhebrak/agtap) 的调用观测能力融合进 MtAgentLens，并支持 Claude Code、OpenClaw 及其他 Agent。参考版本固定为 `935410008d5d4c20fd92a07347a74d93e161998f`；其 MIT 许可及版权保留在根目录 `THIRD-PARTY-NOTICES.md`。

现有系统具有 libbpf 采集、HTTP/SSE 解码、责任分析、SQLite 与 Web 查询。agtap 使用 Aya，并额外提供 provider 调用解析、MCP、调用指标、TUI、OTLP 和 Prometheus。两者的事件、身份、脱敏与持久化契约不同；协议兼容不能推导为某个产品已经通过实机验收。

## Options

1. 同时运行两套采集器：重复挂载和事件去重会增加证据关联风险。
2. 按 Agent 名称各写一条完整管线：相同协议重复实现，新增工具会牵动采集到界面各层。
3. 复用现有采集与分析管线，按协议接入上游能力；Agent 识别独立于协议解码。

## Outcome

采用第三项，分阶段交付；本 ADR 不声明全量迁移已完成。

| 边界 | 职责与扩展规则 |
|---|---|
| 采集传输 | libbpf runner 输出带来源、进程代际、方向及完整性信息的事实；不得因产品名推断未捕获的流量 |
| 协议解析 | Anthropic Messages、OpenAI Chat/Responses、Gemini、MCP 各自解析结构和结束标记；复用通用 HTTP/SSE 解帧 |
| Agent 识别 | comm/exe、进程派生关系与带外声明分别保留来源；Claude Code、OpenClaw 或其他品牌名不构成认证 |
| 工具语义 | 保留原始工具名和参数；未知工具保留为 Unknown，不能通过别名猜测获得可信身份或授权 |
| 调用观测 | 当前记录协议元数据；后续以真实请求/响应配对生成调用指标；缺少开始、结束、usage 时保留未知，不补零或伪造 TTFT |
| 责任分析 | 所有协议复用 Intent、Action、Evidence 与既有决策内核；调用统计不改变责任裁决 |
| 展示与导出 | 后续消费同一调用记录；新增出口遵守 ADR-0008，外发能力同步威胁模型 |

第一批接入 Responses `output[].function_call`、Gemini `candidates[].content.parts[].functionCall` 及完整 SSE 工具调用。Responses 仅使用 `call_id` 作为工具关联引用；输出项 `id` 只能帮助流内去重。缺失原生 ID 保持缺失。请求历史、任意嵌套 JSON、stdio 文件内容不能提升为响应来源。

不新增第二个 daemon、Aya 依赖或数据库 schema；不将上游正文直接落盘路径移入现有系统。修改内核采集后必须单独执行真实 verifier 加载。HTTP/2、HTTP/3、Go TLS、rustls 等现有盲区继续显式保留。

## Confirmation

### 调用观测工作包

在已有 Event 的 `data.call_observations` 中附加版本化、只含元数据的观测列表；输入事件保留。单个 `CallObservationAnalyzer` 放在输出日志之前，复用 JSONL、实时广播及运行日志的生命周期。数据库 schema 不变，新增 `/api/runs/:id/calls` 读取所选 events artifact 中的注解，前端在追踪页显示。这些记录是协议观测，不是责任裁决，也不证明工具执行成功。

模型统一表示 Anthropic、OpenAI Chat/Responses、Gemini 响应及 MCP request/response/notification。Token 缺失保持 null；零是实际观测值。请求/响应配对及首内容时刻尚无充分证据，因此 `latency_ns`、`ttft_ns` 保持 null，不能复用 syscall latency 或 SSE duration。

stdio 仅在 PID、FD、方向及可用 fd_target 的相同流中做有界 JSONL/Content-Length 解帧；截断、copy_failed、退出、过期或容量淘汰清除残片，并给出诊断。它不提供跨进程关联、进程认证或执行结论。传输原始字节依旧遵守既有逐事件脱敏边界；新记录不复制参数、正文或错误消息。

calls API 限定单个 events artifact、64 MiB 文件、4 MiB 单行，最多保留最近 1000 条观测并返回总数、遗漏数、live 不完整尾行状态。时间戳以十进制纳秒字符串返回，避免浏览器浮点精度损失。轮转日志不自动拼接，界面显示当前日志窗口；不存在的 artifact、无观测、读取失败分别表示。日志可能追加多次采集，故该接口不声称 artifact 与数据库单个 run 具有严格事件归属。

前端对 API run 及具有后端 artifact 关联的数据库 run 请求该快照；导入的本地数据库没有此关联，实时模式轮询刷新；切换 run 隔离缓存、旧记录和请求结果。未知 usage/时间显示未知，所有 MCP 记录用请求/响应/通知标签显示，统计保留请求与响应的差别，不把两者合成工具执行次数。下载为派生视图 `mtagentlens.calls-view/v1`，记录使用 `mtagentlens.call-observation-view/v1`，通过 `source_schema` 保留源契约名称；计数包含安全性状态，不能伪装成原始 wire DTO。不引入外部发送。

本工作包不增加采集 hook；readv/writev、子进程捕获、跨 TLS 请求配对、OTLP/Prometheus 和 TUI 的迁移需要各自完整验收。后续 [ADR-0020](0020-multi-strategy-tls-capture.md) 作为独立工作包增加了静态 BoringSSL 的偏移 uprobe，不属于本 ADR 的原有承诺。

- `cargo test --lib intent_extractor`：协议结构、参数完整性、原生 ID、去重和不可信来源回归。
- `cargo test --test provider_stream_routing`：原始 SSE 经实际处理器后进入责任分析；覆盖范围以测试源码为准。
- `cargo test --lib sse`：现有 Anthropic/OpenAI Chat 流式行为保持可验证。
- `./scripts/verify.sh`：现有统一门禁；预算不得上调。
- 产品实机、内核、性能与科研数据分别验证；源码回归通过不等于这些验收已完成。

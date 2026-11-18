# MtAgentLens Agent Observability 重构设计 v0.3

- 日期：2026-11-11
- 状态：Draft for review（v0.3，吸收三轮红队审查）
- 范围：产品观测数据模型、Web、TUI、Investigation 分层、旧代码清理
- 依据：`01_唯一科研路线与实现裁决.md`、`docs/research/agent-observability-matrix.md`、宪章证据等级与 `EvidenceType`/`EvidenceDirectness`、DSH 0.2.2-rc.1、OTel GenAI semconv、AgentSight、Agent Prism
- 本轮不写代码；先完成 spec 审查，再写实现计划

## 1. 决策摘要

1. **L0–L6 不是科学标准**；从产品 Web/TUI 删除；matrix 保留并只改 L 编号；Investigation 用宪章术语，WAM/CERS 当前 NOT_RUN。
2. **单数据模型、双视图**：Agent Observability + Investigation 共享 raw facts、evidence ID、telemetry projection。
3. **三层证据轴分离**：run-level 观测剖面（S0/S1/S2）、record-level source grade（宪章证据等级 + `EvidenceType`/`EvidenceDirectness`）、claim-level stage（宪章四值，多值、无序、需独立见证）。禁止把传感器能力写成语义阶段。
4. **被动采集不认证 provider/agent/session 身份**：`mtl.*` + basis；`gen_ai.agent.*` 只用于导入/真实 hosted 配置；`gen_ai.provider.name` 仅 `config|import` basis。
5. **OTel GenAI-shaped domain + OTLP wire mapper**；不声称 OpenInference 兼容，直到 adapter 契约测试通过。
6. **MVP 不做 Turn/Step 推断**：只做 per-request/span 统计；turn/step 仅在显式边界或 Phase 2 实验验证后出现。
7. **DSH 吸收语义，不引入 runtime**；Trajectory/Stats/Inspector/sessionStats 是参考，experimental/dev-only，不作为默认 UX 依赖。
8. **Reasoning 默认按 provider 矩阵**：Anthropic/Gemini none、full 显式 opt-in；OpenAI summary（若存在）；redacted/unavailable 不推测；默认不导出。
9. **MVP 收敛**：`/sessions` + Overview/Trajectory/Stats + Inspector 详情；TUI 三视图；Agent Prism/OTLP import/export/pricing/WAM-CERS adapter 后移。
10. **删除旧 `/api/observability` 前 parity gate**：capture/health/agents/calls/activity/effects/artifact-only 全部覆盖。

## 2. L0–L6 审计与处置

### 2.1 审计事实

- `docs/research/agent-observability-matrix.md` 是**未提交草案 v0.1**；
- `git ls-files` 无该文件，`git log --follow` 无历史；
- L0–L6 没有外部标准引用，不在已提交的科研宪章中；
- 它是内部观察阶梯，不能作为科学标准或产品指标。

### 2.2 处置

| 对象 | 处置 |
|---|---|
| 产品 Web/TUI 的 L0–L6 标签 | 删除 |
| `research.layers`、`ActivityEvent.layer`、`layer_for` | 随旧 snapshot 删除 |
| matrix 整份文件 | **保留**；§2–8 是 ADR-0019/15 产品证据来源；只移除/归档 §1.2 的 L 编号与 §2.8/§6 的 L 引用；frontmatter 改为 `status: draft` |
| L0–L6 历史 | 归档到 `docs/internal/legacy-l0-l6.md`，横幅“非权威、不可对外引用” |
| ADR-0021 | **部分修订**（supersede 其 observation snapshot 部分），不整份废弃；新 ADR 记录新契约 |
| README 的“检测层次 L1/L2/L3” | 属于检测算法，不是 observability 层级；加说明或改名，避免 grep 误伤 |

### 2.3 消费者删除 gate

删除前逐项处理：

- `frontend/lib/observability.ts`、`components/observability/**`、`app/(main)/observability/**`；
- `frontend/__tests__/observability*.ts*`、`e2e/observability.spec.ts`；
- `layout.tsx` “观测” tab、`scripts/demo-observability.sh`；
- `README.md`、`collector/README.md`、`docs/README.md`、`docs/architecture.md`、`docs/capabilities.json`、ADR-0021；
- `collector/src/observability.rs`、`server/observability.rs`、`tui.rs` 旧渲染；
- `server/web.rs` `/api/observability` 路由。

**L-token grep 门**：作用域限定产品 observability 路径；白名单 `replay.rs`、`scoring.rs`、README 检测层次；不要求科研代码改名。

## 3. 两个平面

### Plane A — Agent Observability

- 默认 `/sessions`；
- Overview / Trajectory / Stats / Inspector；
- 模型/Token/成本/时延/工具/错误/effects；
- 数字标注实测/估计/窗口/全量；
- 未知 `—`，不填 0。

### Plane B — Investigation

- 独立 `/investigations`，引用 evidence ID；
- 只展示已有 claims/evidence/alerts；
- WAM/CERS **NOT_RUN**，UI 标 `research_preview=unavailable`；
- 不展示伪造的 R1/R2/R3/CERS 结论；
- CERS 保留宪章 8 个角色/标签；4 组只用于 Top-k；
- S0/S1/S2 是 **run-level profile**，不是逐事件层级；
- `independent_impact` 无独立见证强制 null；
- 唯一性只写 `UNIQUE_WITHIN_CERTIFIED_SCOPE`。

## 4. Canonical telemetry

### 4.1 Domain model

内部 `mtagentlens.telemetry/v1`；对外 OTLP JSON 子集 mapper。

```text
TelemetryDocument
  schema, generated_at
  sessions: Session[]
  traces: Trace[] (Phase 2 public; MVP internal spans only)

Session
  session_id, run_id, derivation(agent_root|run|import)
  profile S0|S1|S2 + sensor family (run-level)
  root_pid?, root_start_ns?
  agent{local_id,name,basis}
  started_at, ended_at, status, trace_ids[], span_ids[]

Trace
  trace_id, session_id, spans[]

Span
  trace_id, span_id, parent_span_id, name
  kind INTERNAL|SERVER|CLIENT|PRODUCER|CONSUMER
  start_time_ns, end_time_ns?, status{code UNSET|OK|ERROR,message?}
  attributes KV[] (OTLP attribute shape)
  events[], links[], mtl.observation_id
```

Session 切分（MVP）：

- 每个 agent root process 实例（`root_pid + root_start_ns`）一个 session，子进程/HTTP/TLS 按 ancestry 归入；
- 无 root process 时整个 run 一个 session，`derivation=run`；
- OTLP import 使用原生 session id，`derivation=import`；
- 不能可靠切分时 `derivation=run` 并在 UI 标 run 级，不伪造多会话。

Span：

- 进行中 `end_time_ns=null`，`mtl.open=true`；**不交给要求 `BigInt(endTimeUnixNano)` 的 adapter**；
- OTLP mapper 输出 `resourceSpans/scopeSpans`、纳秒字符串、attributes KV、enum kind/status；round-trip fixture；
- **导出姿态**：只有具备 `gen_ai.provider.name`（basis=config|import）与 `gen_ai.response.id` 等 Required 属性的 span 才作为 GenAI span 导出；被动 span 不伪造 Required 字段，使用 `io.mtagentlens` 自定义 scope/属性，或仅本地展示。
- resource 至少含 `service.name=mtagentlens`、`mtl.run.id`、`mtl.source`。

### 4.2 身份与标准字段

| 概念 | 字段 | 规则 |
|---|---|---|
| protocol family | `mtl.protocol.family` | anthropic/openai/gemini/mcp；保留 openai_chat/openai_responses 子型 |
| provider | `gen_ai.provider.name` | **仅** `mtl.provider.basis=config|import` 时写；sni/host 不算认证 |
| provider basis | `mtl.provider.basis` | config/import/sni/host/none |
| local agent | `mtl.agent.local_id/name/basis` | profiles/process ancestry；不写 `gen_ai.agent.*` |
| hosted agent | `gen_ai.agent.id/name/version` | 仅 import/真实 hosted 配置 |
| session | `mtl.session.id` | 合成时 `mtl.synthetic_ids=true` |
| conversation | `mtl.conversation.id` | 仅原生提供；不 UUID/哈希伪造 |
| operation | `gen_ai.operation.name` | 协议映射 |
| model | `gen_ai.request.model` / `gen_ai.response.model` | 原样记录 |
| response id | `gen_ai.response.id` | provider 提供时 |
| endpoint | `server.address/port` | 仅观测；不等于认证 |
| tokens | `gen_ai.usage.input_tokens/output_tokens` | canonical `input_tokens` 是**归一化 prompt total**：Anthropic raw input+cache_read+cache_write；OpenAI raw 已含 cached；原始值存 `mtl.usage.provider.*`；仅 provider 报告 |
| cache | `gen_ai.usage.cache_read/cache_write.input_tokens` | 仅 semconv 定义且 provider 报告；否则 `mtl.usage.*` |
| reasoning tokens | `gen_ai.usage.reasoning.output_tokens` | 仅 provider 报告 |
| finish | `gen_ai.response.finish_reasons` | 截断附 `mtl.capture.truncated` |
| TTFT | internal `mtl.ttft.first_token_ns` | 仅首 **内容** token；映射 semconv 前确认 |
| error | `error.type` | 截断不是 error |
| cost | `mtl.cost.*` | Phase 2；versioned price book；缺价 null |
| capture | `mtl.capture.truncated` | 状态 UNKNOWN |
| evidence grade | `mtl.source.grade` | observation/assertion/authority/assessment；来源为 `01_…裁决.md:35-36` + 现有 `EvidenceType`/`EvidenceDirectness` 映射；Phase 1 无 producer 时 unknown/不显示 |
| claim stage | `mtl.claim.stage[]` | 仅 investigation producer；四值见 §4.3 |

**semconv 版本钉死**：实现时固定 tag/commit；属性注册表逐项标 `defined|experimental|absent→mtl.*`。不得用未定义字段。

### 4.3 三层证据轴（不可合并）

| 轴 | 字段 | 取值 | 作用域 |
|---|---|---|---|
| 观测剖面 | `mtl.profile` | S0/S1/S2 + sensor family | run-level |
| 来源等级 | `mtl.source.grade` | observation/assertion/authority/assessment | record-level（宪章证据等级 + 现有 `EvidenceType`/`EvidenceDirectness`） |
| 主张阶段 | `mtl.claim.stage[]` | `tool_proposed`, `tool_dispatched`, `OS_accepted`, `independently_verified_harm` | claim-level（需各自见证） |

规则：

- 禁止有序比较/跨级升级；`stage[]` 可多值，每值独立见证；
- 没有 producer 时（Phase 1）`independent_verified_harm` 不允许出现；
- `mtl.effect.kind/outcome` 记录 OS 效果：
  - kind = process/file/network/http；
  - outcome = success/failure/unknown；
  - 只有成功返回/实际效果才是 `OS_accepted` 候选；
- proposal-only / dispatch-no-effect / OS-fail / unattributed fixture 必须覆盖。

### 4.4 映射注册表（防第二 schema）

| 现有事实 | telemetry 落点 |
|---|---|
| `CallObservation` | `gen_ai.*` span + `mtl.observation_id` |
| HTTP request/response | LLM/tool span 或 `http` effect；配对后合并 |
| `file_access` | `mtl.effect.kind=file` span/event，outcome 来自返回 |
| `NETWORK_*` | `mtl.effect.kind=network` span/event |
| process EXEC/EXIT | `mtl.effect.kind=process` + session root |
| MCP request/response | `execute_tool` 仅 dispatch 见证；否则 proposal/stdio observation |
| Responsibility evidence/claim | `mtl.evidence.id`/`mtl.claim.stage`；Investigation 只读 |

`span.status.message` 只存 `error.type` 类别，不复制 provider 错误正文。属性注册表是唯一字段真源，UI/TS 从它生成类型或 fixture 校验。

### 4.5 合成 ID

- import 保留 ID；
- 被动：确定性 ID + `mtl.synthetic_ids=true` + provenance；
- `mtl.observation_id` 指向 artifact；
- 不写 W3C `traceparent` 伪装上游。

### 4.5 属性注册表（唯一字段真源）

实现时维护 `docs/contracts/telemetry-attributes.md`（或 Rust/TS 生成源），逐项列出 key/类型/稳定性/来源；UI/TS 类型与 fixture 从它校验。MVP 注册：

| key | 类型 | 稳定性 | 来源 |
|---|---|---|---|
| `mtl.profile` | enum(S0,S1,S2)+sensor family | local-v1 | run-level capture |
| `mtl.protocol.family` | enum(anthropic,openai_chat,openai_responses,gemini,mcp) | local-v1 | 协议解析 |
| `mtl.provider.basis` | enum(config,import,sni,host,none) | local-v1 | 配置/导入/网络 |
| `mtl.agent.local_id/name/basis` | string/enum | local-v1 | profiles/process |
| `mtl.session.id/derivation/root_pid/root_start_ns` | string/enum/u32/u64 | local-v1 | projection |
| `mtl.observation_id` | string | local-v1 | artifact |
| `mtl.source.grade` | enum(observation,assertion,authority,assessment) | local-v1 | 宪章证据等级 + `EvidenceType`/`EvidenceDirectness` |
| `mtl.claim.stage[]` | set(tool_proposed,tool_dispatched,OS_accepted,independently_verified_harm) | local-v1 | Investigation only |
| `mtl.evidence.id` | string | local-v1 | evidence/claim join; 与 `mtl.observation_id` 区分 |
| `mtl.effect.kind/outcome` | enum(process,file,network,http)/enum(success,failure,unknown) | local-v1 | capture |
| `mtl.ttft.first_token_ns` | u64 ns | local-v1 | SSE/stream |
| `mtl.usage.provider.*` | number | local-v1 | provider raw usage |
| `mtl.usage.provider_raw.*` | number | local-v1 | provider usage |
| `mtl.capture.truncated` | bool | local-v1 | capture |
| `mtl.reasoning.visibility/source/tokens/exportable` | enum/string/u64/bool | local-v1 | reasoning adapter |
| `mtl.synthetic_ids` | bool | local-v1 | projection |
| `mtl.open` | bool | local-v1 | projection |
| `mtl.cost.usd/estimated/price_book` | number/bool/string | Phase 2 | pricing |
| `gen_ai.*` | semconv 属性表 | pinned semconv | mapper |

任何 `gen_ai.*` 未在固定 semconv 中出现→改 `mtl.*`；`mtl.claim.stage` 不得被产品 UI 消费。

## 5. 事实前提与统计口径

### 5.1 当前事实

- `CallObservation` 单事件；analyzer 不做 request/response pairing；
- `ttft_ns` 恒 null；
- 被动 artifact 无 DSH turn/step；
- `connection_buffer` 已知并发缺陷：6 并发可能只解析 4 请求。

### 5.2 Phase 0 必需能力

| 能力 | 键/条件 | 缺失/冲突 |
|---|---|---|
| request↔response 配对 | `ssl_ptr` + HTTP/1.1 顺序；provider id 校正 | 并发/分片不唯一时 `pairing=ambiguous`，指标 null |
| 首内容 token | 首个携带内容的 SSE chunk | 非内容帧不算；无则 null |
| token usage | provider 响应/usage chunk | null，不填 0 |
| 工具配对 | tool_call_id/MCP id | pending/late/unpaired 诊断 |
| turn/step | MVP 不推断；仅显式边界（Phase 2） | `turns=null`、`unscoped` |

**Phase 0 fixture**：单请求、6 并发、分片、乱序、重复/重试、截断；配对不唯一时全部 null，不猜。

### 5.3 统计口径（DSH-inspired，非直接移植）

MVP 统计单位是 **request/span**，不是 DSH turn：

| 字段 | 规则 |
|---|---|
| `requests` | LLM 请求数 |
| `llm_ms` | 已配对请求的墙钟；只计有响应闭合 |
| `tool_sum_ms` | tool call→result 配对逐次和 |
| `tool_union_ms` | 配对区间并集；并行不重复 |
| `ttft_sum_ms` / `ttft_requests` | 首内容 token 延迟之和/请求数；UI 可均值但带分母（MVP 单位是 request，不是 DSH step） |
| `decode_ms` / `decode_tokens` | 仅当 usage 与首 token 均有 |
| `input_tokens` / `output_tokens` / `cache_read` / `cache_write` | canonical `input_tokens` = 归一化 prompt total；raw 存 `mtl.usage.provider.*` |
| `prompt_total_tokens` | 与 canonical input 相同；UI 上下文展示用这个；未知 provider null |
| `cache_hit_rate` | cache_read / prompt_total；≤100% 断言；分母语义按 provider fixture |
| `wall_ms` | session span 墙钟；缺失时 `llm+tool` 回退并标 fallback |
| 0 vs null | 0 是实测/计数零；null 未知，UI `—` |
| async tool | pending/late/unpaired 诊断，不静默丢 |
| turn | Phase 2 仅在显式边界时统计；MVP 不展示 turn 指标 |

## 6. 参考项目与吸收方式

| 来源 | 版本/许可 | 吸收 |
|---|---|---|
| DSH `dsh-client-ui-trajectory` | 0.2.2-rc.1, MIT | 轮次/步骤账本语义（Phase 2）、检查器、reasoning 展示、不虚构耗时 |
| DSH `dsh-experimental-client-ui-stats` | 0.2.2-rc.1, MIT | 统计字段语义、缺失 `—`、事件行；不是默认 UX |
| DSH `dsh-experimental-session-inspector` | 0.2.2-rc.1, MIT | raw log/分组/筛选/引用；无 Chat surface 时隐藏定位功能 |
| DSH `dsh-session-stats` | 0.2.2-rc.1, MIT | turns/steps/llmMs/toolMs/ttftMs/ttftSteps/decode 口径；MVP 只借用 request/step 语义 |
| AgentSight | MIT | session ranking、LLM/tool/effect 关联、OTel export 参考 |
| agtap | MIT, commit `9354100…` | 协议适配/TUI 参考 |
| Agent Prism | data/types 0.0.9, MIT | Phase 2：仅 data adapter；UI 源码 vendored 需 Tailwind 4 spike |

**代码复用**：

- 本机 DSH tarball 无 `src/`，bundled `lib/` 不复制；代码级复用从 MIT 上游固定 tag 取源码；
- 语义移植也要在 ADR/通知中注明；
- 不引入 DSH Cordis runtime；
- Agent Prism 无 npm UI 包；默认 adapter-only，vendored UI 必须 spike+ADR；
- 所有直接复制/改写登记 `THIRD-PARTY-NOTICES.md`。

## 7. Web 信息架构

### 7.1 路由 disposition

| 路由 | 处置 |
|---|---|
| `/console`、`/overview` | 保留现有监控；不新增第二套 session 数据 |
| `/traces` | 保留现有 trace/evidence workbench（graph/evidence 视图）；Session Workbench 链接进入；不新建重复 span 树 |
| `/investigations` | 保留；标 research preview/NOT_RUN |
| `/sessions` | 新增产品默认入口 |
| `/observability` | 迁移完成后删除 |

### 7.2 Session Workbench

`/sessions?run=<run>&session=<id>&view=overview|trajectory|stats|inspector`（静态导出 query state）。

MVP tabs：

1. **Overview**：session totals、agent/model、tokens、duration、errors、capture health；
2. **Trajectory**：request/response/LLM/tool/reasoning/effect 行；无 turn 边界时 `unscoped`；
3. **Stats**：per-request 统计 + DSH-inspired 字段；缺失 `—`；0/null 区分；
4. **Inspector**：raw event 分页、类型筛选、流式更新；Chat 定位功能无 surface 时隐藏。

右侧 Session Diagnostics rail：requests、tokens、cache、TTFT、model/tool time、完整性；打开 Inspector。

Trace/Effects/Reasoning 深层视图：

- Trace：链接现有 `/traces` workbench（graph/evidence），不重复实现；
- Effects：Trajectory 过滤/详情；
- Reasoning：Trajectory/Span detail 标签页。

不出现 L0–L6。

### 7.3 Agent Prism（Phase 2）

- 不阻塞 MVP；
- 仅 data adapter + 自研展示；vendored UI 需 Tailwind 4 spike + 固定 commit + ADR；
- 进行中 span 不交 adapter；
- 不声称 OpenInference 兼容。

## 8. TUI

ratatui + crossterm；MVP 三视图：

1. **Sessions**：agent/model/tokens/duration/tools/effects/status；
2. **Trajectory**：request/response 账本；j/k；Enter 详情；
3. **Stats**：per-request 统计 + totals。

Phase 2：Trace/Inspector/Reasoning 二级视图；不做首屏并列。

交互：`1`–`3` 切视图；`Tab` 焦点；`j/k/PgUp/PgDn/Home/End`；`Enter` 详情；`Esc` 返回；`r` 刷新；`/` 搜索；`q`/`Ctrl-C` 退出。顶部 masthead；底部口径/完整性/快捷键；80×24 不 panic；`--once` TestBackend 纯文本。

## 9. API 与存储

### 9.1 API（run-scoped）

```text
GET /api/status
GET /api/runs/:run/sessions
GET /api/runs/:run/sessions/:id
GET /api/runs/:run/sessions/:id/trajectory?limit&cursor
GET /api/runs/:run/sessions/:id/stats
GET /api/runs/:run/sessions/:id/inspector?limit&cursor
# Phase 2
GET /api/runs/:run/sessions/:id/spans
GET /api/runs/:run/investigations/:id   # id=alert_id; join=evidence_id
```

- `Session.run_id` 必填；Web RunSelector 决定 run；MVP 无跨 run `/api/sessions`；
- `run=live|归档`；归档来自 `env/runs` 现有索引；
- 响应 `schema/data/diagnostics`；diagnostics 含 truncated/window/unknown_fields/synthetic_ids/source/drops/line_errors/pairing；
- 分页 `limit+cursor+next_cursor|exhausted`；单行错误计数；
- 缺失 null，不静默 0。

### 9.2 `/api/status` parity（删除 gate）

必须覆盖旧 snapshot：

- capture backends/health、TLS 策略、stdio、protocol families、artifact availability；
- 15 Agent 覆盖、TLS/evidence/limits；
- calls/activity 聚合（process/file/network/http/llm/mcp）与截断状态；
- live/archived session counts；
- `--capture-only` 无 DB 时从 artifact 提供只读 ephemeral session（`source=artifact`，`derivation=run`），不能 404；
- 逐项 parity 测试通过后才删除 `/api/observability`。

### 9.3 存储与 projection

MVP 三张 projection 表：

- `telemetry_sessions`、`telemetry_spans`、`telemetry_reasoning`；
- Phase 2 按需加 `telemetry_traces`、`telemetry_evidence_links`；
- 不建 raw_events 表；raw facts 仍为 artifact；
- 写者 collector runtime 阶段 1 增量写；server 只读；
- 单写队列满 → `telemetry_drops`；checkpoint 重建补洞，不静默；
- evidence ID ↔ span ID 映射在 Phase 2；
- migration v6 幂等；先加表、双读、切写、删旧；`compact_db.py` ESSENTIAL_TABLES 同步；
- 删除 projection 不丢事实；
- `export-genai` 标 legacy，不并存两套 GenAI export；
- OTLP import/export Phase 2 file-based，默认 export off。

## 10. Reasoning / CoT

### 10.1 Provider 能力矩阵

| Provider | 可见形态 | 默认 capture | 默认 display | full |
|---|---|---|---|---|
| Anthropic | `thinking` 全文；`redacted_thinking` 不可见 | none | off | 显式 opt-in |
| OpenAI | reasoning items/summaries；`encrypted_content` 不可展示 | summary（若存在） | on | 显式 opt-in（若 provider 返回全文） |
| Gemini | thought parts/summaries | none（无 fixture 前） | off | 显式 opt-in |

字段：

```text
mtl.reasoning.visibility = full | summary | redacted | unavailable
mtl.reasoning.source = anthropic.thinking | openai.reasoning | gemini.thought
mtl.reasoning.tokens
mtl.reasoning.exportable = false
```

### 10.2 规则

- capture mode 与 visibility 分离；不把全文标成 summary；
- capture 默认按 §10.1 provider 矩阵（Anthropic/Gemini none；OpenAI summary，若 provider 返回 summary）；显式 env `MTL_REASONING_CAPTURE=none|summary|full` 覆盖；`MTL_REASONING_DISPLAY=on|off`、`MTL_REASONING_EXPORT=off`、`MTL_REASONING_PROVIDERS`；
- redacted/encrypted 只显示隐藏状态；
- display-off 不删原始证据；capture policy 写 run metadata；不称 WAM/CERS 消融；
- retention 默认 run 生命周期，可配；本地敏感，默认不导出；更新 `docs/security/threat-model.md`（仓库无 `SECURITY.md`，新建或删除引用）；
- Inspector raw API 本地绑定/访问控制。

## 11. Investigation

- 现有 `/investigations` alerts/evidence；WAM/CERS **未实现**，Gate NOT_RUN；
- `research_preview=unavailable`，接口断言，不只是文案；
- 不展示伪造 R1/R2/R3/CERS；
- S0/S1/S2 run-level；CERS 8 角色；4 组仅 Top-k；
- `independent_impact` 无见证 null；
- 唯一性 `UNIQUE_WITHIN_CERTIFIED_SCOPE`；
- Phase 2 实现 WAM/CERS 前先补 ADR/Gate；不建无 producer adapter。

## 12. 代码组织、清理与迁移

```text
collector/src/telemetry/
  model.rs, projection.rs, stats.rs, reasoning.rs, otlp.rs (P2), pricing.rs (P2)
collector/src/server/sessions.rs, status.rs, investigations.rs
frontend/lib/telemetry/schema.ts, format.ts
frontend/components/telemetry/{session-list,workbench,trajectory,stats,inspector}
frontend/components/investigation/
collector/src/tui/{app,views,widgets}
```

迁移：

1. Phase 0：pairing/并发 fixture、属性注册表、telemetry domain + projection + stats；
2. Phase 1：`/api/status` parity + sessions API + Web MVP + TUI 3 views；
3. Phase 2：Inspector 深化、Effects、Investigation、Agent Prism、OTLP/pricing；
4. 删除旧 snapshot/activity/observability/L0–L6；ADR-0021 部分修订；更新 capabilities/docs；
5. 全量门禁 + static export server e2e。

删除前：路由 disposition、`export-genai` legacy、matrix 保留、grep 门、无第二 DTO。

## 13. 安全与隐私

- reasoning/body/args 本地敏感，默认不导出；
- 新外发路径更新威胁模型；
- 不推断隐藏 CoT；不把 summary 当原文；
- synthetic ID 不冒充上游；身份/ provider 不认证；
- effects 有界：窗口/聚合/采样/保留期/truncated；避免逐 syscall 无界；
- Inspector 本地绑定/访问控制；raw artifact 分页/上限。

## 14. 验收

### 14.1 契约

- request/response pairing：单请求、6 并发、分片、乱序、重试、截断；歧义→null；
- proposal-only / dispatch-no-effect / OS-fail / unattributed；
- OTLP wire round-trip；
- stats：input/cache 归一化、cache≤100%、0/null、ttft_sum+steps、tool sum/union、async pending；
- reasoning：provider×mode + default no-export；Anthropic/Gemini full opt-in；
- 不声称 OpenInference 兼容；如实现，补 `openinference.span.kind`、`llm.token_count.*`、input/output value 映射测试；
- semconv 属性注册表校验（defined/experimental/absent）。

### 14.2 UI/TUI

- Web Trajectory/Stats/Inspector 渲染、分页、移动端、axe；
- 真实 static export 由 Hyper 服务，Playwright 直连 server（不只 next dev+mock）；
- TUI 3 视图 + 80×24 + stale/offline；
- 视觉对照 AgentSight/DSH；不复制 runtime。

### 14.3 删除 gate

- `/api/status` 覆盖 capture/health/agents/calls/activity/artifact-only；
- 旧文件 grep 门（作用域限定）；
- migration/rebuild/compact_db；
- `./scripts/verify.sh` 全绿；clippy 预算不升；前端测试/type/lint/build/e2e。

## 15. 版本与风险

| 风险 | 对策 |
|---|---|
| OTel semconv Development | 固定 tag/commit；属性注册表；不称 stable |
| Agent Prism/Tailwind | adapter-only；vendored UI spike+ADR |
| DSH 耦合 | 语义/纯函数移植；固定 tag；不引入 Cordis |
| 被动数据缺 turn/ttft/cache | null/`—`/unscoped；Phase 0 gate |
| 并发配对 | ambiguous/null + 诊断；不猜 |
| WAM/CERS 未实现 | research preview unavailable；接口断言 |
| schema/迁移 | 单库单写、checkpoint、幂等、compact_db |
| 范围过大 | Phase 0/1/2；MVP 4 Web tabs/3 TUI views |

钉版本：DSH 0.2.2-rc.1；Agent Prism data/types 0.0.9；AgentSight/agtap 记录 commit；OTel semconv 实现时固定 tag。

## 16. 非目标与声明边界

- 不声称 OpenInference 兼容（无 adapter 测试）；
- 不声称被动观测认证 provider/agent/session；
- 不声称 WAM/CERS 已实现或有效（NOT_RUN）；
- 不声称 `execute_tool`=实际执行；
- 不声称 DSH stats 直接移植；MVP 不做 turn 指标；
- 不声称删除 `/api/observability` 后等价，除非 parity gate；
- 不声称真实 Claude 流量；仅 Claude Code + 本地 TLS mock；
- 不声称 Agent Prism 是 npm UI 包。

## 17. 审查门

- 本 v0.3 已通过三轮红队审查；剩余 B1–B5 已写入（见 §18）；
- **用户审阅通过后**才进入 `writing-plans`；
- 每 Phase 独立 review；最终 verify + static export e2e。

## 18. 审查记录

- 2026-11-11 第一轮科研红队：指出 L0–L6 无外部依据、证据轴混用、TTFT/cache/身份字段猜测；已改为三层证据轴与 `mtl.*`。
- 2026-11-11 第二轮架构红队：指出 run/session 作用域、turn/step 无事实源、OTLP/Agent Prism 不可直接兼容、删除 parity；已改为 run-scoped API、MVP 不推断 turn、adapter-only、`/api/status` parity。
- 2026-11-11 第三轮复审：两轮 P0 关闭；剩余 B1–B5（cache 归一化、OTLP 导出姿态、证据轴来源、reasoning 默认、一致性）已写入本 v0.3。
- 结论：设计层可进入 writing-plans；实现前仍需用户审阅本文件。

---
status: draft
date: 2026-11-15
scope: OSS/industry Agent observability — data model, storage/query, trace UX, local-first production architecture
audience: MtAgentLens 架构/实现负责人
---

# Agent 可观测性：一流开源与工业系统的一手调研，与 MtAgentLens 的下一步架构裁决

本文回答两个问题：

1. 世界级、可上生产的 Agent observability 产品，在**数据模型、存储/查询、trace 会话体验、本地优先的生产化**四件事上，各自真正做对了什么？
2. 对 MtAgentLens（Rust 单二进制 + Next.js 16 静态导出 + ratatui TUI，单一 `mtagentlens.telemetry/v1` 模型，artifact 只读投影），**下一步应该抄什么、不该抄什么、按什么顺序落地**？

硬约束在全文生效：**不新增第二套 telemetry DTO；不新增第二个 daemon 或数据库（除非先写 ADR）；不伪造数据；只直接复用 MIT/Apache-2.0/BSD 代码并保留 notices。**

---

## 0. TL;DR（给赶时间的人）

- **语义层已经事实分裂，且核心 GenAI 约定仍是 Development。** OTel 核心 semantic-conventions 在 **v1.42.0** 把 `gen_ai.*` 整体迁出到独立仓库；迁出后的 [open-telemetry/semantic-conventions-genai](https://github.com/open-telemetry/semantic-conventions-genai) 在 **commit `e6658f14c9d9ea0760825f029cb82e7673f48fab`（2026-11-06）** 仍是 `Development`，README 里 Schema URL 还是 `TODO`，**没有发布任何 tag**。结论：MtAgentLens 只能"形状对齐 + 明确标注 local-v1"，不能声称兼容（这与 [ADR-0022](../adr/0022-unified-telemetry-and-investigation.md) 现有裁决一致）。
- **存储架构分成两个世界。** 服务型系统（Langfuse/SigNoz/Tempo/OpenObserve/Uptrace）都靠"列存/对象存储 + TTL"，代价是**至少两个守护进程 + 一个对象存储**；本地优先产品（Phoenix、OpenObserve single-node、Jaeger all-in-one+Badger）证明**"嵌入式 + 单进程 + 列式文件"是可行路线**，但都靠"单租户 + 有界保留 + 明确降级"换来的。
- **真正值得抄的不是它们的数据库，而是三件事**：(a) **price book 作为数据**（Langfuse 的 `Model`/`Price`/`PricingTier`）；(b) **增量投影 + 持久化 checkpoint + 派生索引三层分离**（DSH 的 `session-projection` / `session-projection-cache` / `session-query-sqlite`，MIT，已在本机安装包内可读）；(c) **trace 视图的因果可视化细节**（Jaeger critical path、SigNoz 的 span scope 选择器、DSH 的 tail-follow + 拖动缩放 + TTFT/decode 分段）。
- **MtAgentLens 当前最大的生产化缺口不是 UI，而是读模型的时间复杂度与尾部截断**：`project_cached` 以文件身份 `(dev,ino,len,mtime)` 做整投影缓存，**artifact 每追加一次就整体失效**，源码注释自述 12.5 MB / 20k 事件下一次请求 1.5–2.5 s；并且 `MAX_EVENTS=20_000` 是从文件头开始计数，**超限后丢的是最新事件**（尾部）。参见 [cache.rs](../../collector/src/telemetry/cache.rs)、[projection.rs](../../collector/src/telemetry/projection.rs)。
- **鉴权是已知的、写在文档里的洞**：[docs/architecture.md](../architecture.md) 明确"服务没有内置用户鉴权；回环绑定不构成同机用户隔离"，而 `MTAGENTLENS_BIND` 允许改绑定地址（[main.rs](../../collector/src/main.rs)、[web.rs](../../collector/src/server/web.rs)）。任何"生产可用"的声明必须先补这一条。

---

## 1. 取证口径

- 取证日期：**2026-11-15**（Asia/Shanghai）。
- 仓库基线：MtAgentLens `350efaeb3c531ab1195d001c621be69089f36e78`（2026-11-09）。
- 版本一律取**发布 tag 或 commit**；文档页注明"检索日期"。
- 许可证一律取各仓库 `LICENSE` 原文（HEAD 或对应 tag），不依赖二手描述。
- 证据分级：
  - `源码`：仓库文件（可复核行号/路径）；
  - `官方文档`：产品方文档站；
  - `本机安装包`：DSH `@deepseek-ai/dsh@0.2.2-rc.1` 的已安装 npm 包 README/源码；
  - `未验证`：见 §11，明确标出，不作为结论依据。

---

## 2. 数据模型与语义层

### 2.1 OpenTelemetry GenAI semantic conventions：迁出、未定版、且内容捕获是 opt-in

**状态链条（每一步都可复核）：**

| 事实 | 证据 |
|---|---|
| 核心语义约定最新发布为 **v1.45.0**（2026-11-02） | [semantic-conventions releases](https://github.com/open-telemetry/semantic-conventions/releases/tag/v1.45.0) |
| 核心仓库在 **v1.42.0** 段落中把 GenAI 整体迁出并弃用 | [CHANGELOG.md v1.42.0](https://github.com/open-telemetry/semantic-conventions/blob/v1.45.0/CHANGELOG.md)："`gen-ai`: Move Generative AI semantic conventions to a dedicated repository … deprecated in this repository and have moved to the OpenTelemetry GenAI semantic conventions repository" |
| 新仓库 `open-telemetry/semantic-conventions-genai`，Apache-2.0，**HEAD = `e6658f14c9d9ea0760825f029cb82e7673f48fab`（2026-11-06）**，**0 个 tag**，231 open issues | 仓库 API 元数据与 commits 接口（2026-11-15 拉取）；[README](https://github.com/open-telemetry/semantic-conventions-genai/blob/e6658f14c9d9ea0760825f029cb82e7673f48fab/README.md) 中 `## Schema URL` 内容为 `TODO` |
| 所有 GenAI 文档页顶部状态为 **`Development`** | [gen-ai-spans.md](https://github.com/open-telemetry/semantic-conventions-genai/blob/e6658f14c9d9ea0760825f029cb82e7673f48fab/docs/gen-ai/gen-ai-spans.md)、[gen-ai-agent-spans.md](https://github.com/open-telemetry/semantic-conventions-genai/blob/e6658f14c9d9ea0760825f029cb82e7673f48fab/docs/gen-ai/gen-ai-agent-spans.md) |

**Agent 相关 span 语义（同一 commit）：**

| span | operation / 命名 | kind | 关键属性 |
|---|---|---|---|
| Create agent | `gen_ai.operation.name=create_agent`，span name `create_agent {gen_ai.agent.name}` | `CLIENT` | `gen_ai.agent.id/name/description/version`、`gen_ai.provider.name`（取代旧的 `gen_ai.system`） |
| Invoke agent（client / internal） | `invoke_agent`；internal 用于"LLM 驱动控制流" | client / internal | `gen_ai.agent.name`（**必须低基数**）、request/response 属性、`gen_ai.usage.input_tokens/output_tokens` |
| Plan | `plan` | — | — |
| Execute tool | `execute_tool {gen_ai.tool.name}` | `INTERNAL` | `gen_ai.tool.name`（Required）、`gen_ai.tool.call.id`（条件必填）、`gen_ai.tool.type` ∈ `function/extension/datastore`、`gen_ai.conversation.id` |

来源：[gen-ai-agent-spans.md](https://github.com/open-telemetry/semantic-conventions-genai/blob/e6658f14c9d9ea0760825f029cb82e7673f48fab/docs/gen-ai/gen-ai-agent-spans.md)、[execute-tool.md](https://github.com/open-telemetry/semantic-conventions-genai/blob/e6658f14c9d9ea0760825f029cb82e7673f48fab/docs/gen-ai/execute-tool.md)。

**三条对 MtAgentLens 直接有用的原文规则：**

1. **会话建模有官方槽位，但只给"有就填"。** `gen_ai.conversation.id` 明确写着 "If and only if the instrumented library has one readily available, or the user application provides one"（[client-inference.md](https://github.com/open-telemetry/semantic-conventions-genai/blob/e6658f14c9d9ea0760825f029cb82e7673f48fab/docs/gen-ai/client-inference.md)）。→ MtAgentLens 被动采集拿不到 provider 侧 conversation id 时**必须留空**，而不是用 PID 冒充。
2. **内容捕获默认关闭，并给了"外置引用"这一等公民路线。** 文档把生产实践分为三档：默认不记录；记录到 `gen_ai.input.messages`/`gen_ai.output.messages`/`gen_ai.system_instructions`；**把内容存到外部、span 上只留 `*_ref`**，并明确"该约定不规定 URI scheme、对象布局、序列化、保留策略"（[gen-ai-spans.md · Uploading content to external storage](https://github.com/open-telemetry/semantic-conventions-genai/blob/e6658f14c9d9ea0760825f029cb82e7673f48fab/docs/gen-ai/gen-ai-spans.md)）。
3. **token 计数是"子集关系"，不是并列求和。** `cache_read`/`cache_write`/`reasoning` 计数器是 `input_tokens`/`output_tokens` 的**子集**（"report subsets of the `input_tokens`"），因此**成本计算不能把 cache token 再加一遍**（[gen-ai-token-metrics.md](https://github.com/open-telemetry/semantic-conventions-genai/blob/e6658f14c9d9ea0760825f029cb82e7673f48fab/docs/gen-ai/gen-ai-token-metrics.md)）。

### 2.2 OpenInference（Arize）：自成一派的属性方言

- **许可**：Apache-2.0（[LICENSE](https://github.com/Arize-ai/openinference/blob/main/LICENSE)）。
- **形状**：`openinference.span.kind` ∈ `CHAIN` / `LLM` / …，内容放 `input.value` / `output.value` / `input.mime_type`，LLM 消息用**扁平点号键** `llm.input_messages` 下的 `message.role` / `message.content`；span 仍是标准 OTel span（`trace_id`/`span_id`/`parent_id`/`status_code`/`events`）。
  - 来源：[spec/traces.md](https://github.com/Arize-ai/openinference/blob/main/spec/traces.md)（2026-11-15 检索）。
- **对 MtAgentLens 的含义**：它和 `gen_ai.*` 是**两套属性命名**，同一个 span 不能既叫 `openinference.span.kind=LLM` 又叫 `gen_ai.operation.name=chat` 而假装是同一件事。ADR-0022 已经裁决"产品不显示 L0–L6，也不声称 OpenInference 兼容"，本文不推翻该裁决。

### 2.3 OpenLLMetry（Traceloop）：把"就是 OTel"做成卖点

- **许可**：Apache-2.0（[LICENSE](https://github.com/traceloop/openllmetry/blob/main/LICENSE)）。
- **定位**：明确自述为 "a set of extensions built on top of OpenTelemetry"，输出**标准 OTel 数据**，可直接接 Datadog/Honeycomb 等（[README](https://github.com/traceloop/openllmetry/blob/main/README.md)）。
- **对 MtAgentLens 的含义**：这条路线的价值不在属性名，而在**"不发明新传输/新后端"的克制**——这正是 MtAgentLens 应该保持的（OTLP wire 只导出、不引入 collector 依赖）。

### 2.4 语义层结论（本节的裁决建议）

| 决策 | 内容 | 理由 |
|---|---|---|
| D1 | 保持 `mtagentlens.telemetry/v1` 为唯一 DTO；`gen_ai.*` 仅作**可选映射层**，且只在有见证时写 | 上游仍是 `Development` 且无版本，反向依赖会锁死在 draft 上 |
| D2 | 新增**只读**"semconv 覆盖度"报告（哪些 span 能映射到 `gen_ai.*`、哪些只能 `mtl.*`），作为诊断而不是产品承诺 | 与现有 `Diagnostics` 风格一致，避免把"形状像"写成"兼容" |
| D3 | 会话 id 输出 `gen_ai.conversation.id` **留空**，除非显式拿到 runtime 会话标识；同时保留 `mtl.session.id` | 上游原文是 "if and only if … readily available" |

---

## 3. 存储与查询架构：它们各自真正怎么存

> 说明：本节只写**能指到源码/官方文档的**结构事实。凡是我只看到"宣传页"的部分，放到 §11 未验证。

### 3.1 Langfuse：ClickHouse 存事件 + Postgres 存元数据 + S3 存大对象 + Redis 队列 + 独立 worker

**架构事实（v4.80.0，2026-11-13）：**

- `docker-compose.yml` 里同时起 `langfuse-web`、`langfuse-worker`、`clickhouse:26.3.62.3`、`postgres`、`redis`、`minio`，并配置 `LANGFUSE_S3_EVENT_UPLOAD_*`、`LANGFUSE_S3_MEDIA_UPLOAD_*`、`LANGFUSE_S3_BATCH_EXPORT_*`（[docker-compose.yml](https://github.com/langfuse/langfuse/blob/v4.80.0/docker-compose.yml)）。
- 读模型在 ClickHouse：源码直接用 `FROM observations`、`FROM traces`，并用 **`ORDER BY event_ts DESC LIMIT 1 BY id, project_id`** 做"读时去重"（[observations.ts](https://github.com/langfuse/langfuse/blob/v4.80.0/packages/shared/src/server/repositories/observations.ts)、[traces.ts](https://github.com/langfuse/langfuse/blob/v4.80.0/packages/shared/src/server/repositories/traces.ts)）。
- **Price book 是数据，不是常量**（Postgres/Prisma）：
  - `Model`：`matchPattern`、`unit` ∈ `TOKENS|CHARACTERS|MILLISECONDS|SECONDS|REQUESTS|IMAGES`、`tokenizerConfig`、`@@unique([projectId, modelName, startDate, unit])`；
  - `Price`：`usageType` + `Decimal price` + `@@unique([modelId, usageType, pricingTierId])`；
  - `PricingTier`：`isDefault`、`priority`、`conditions Json @db.JsonB`。
  - 来源：[packages/shared/prisma/schema.prisma](https://github.com/langfuse/langfuse/blob/v4.80.0/packages/shared/prisma/schema.prisma)（`model Model` / `model Price` / `model PricingTier`）。
- **保留策略是"按项目、最小 3 天、默认不删"**：self-hosted 默认无限期；Cloud 是"访问窗口"而非删除；**把 trace 加入 dataset 不会保护它**（[docs/administration/data-retention](https://langfuse.com/docs/administration/data-retention)，检索 2026-11-15）。
- **许可**：MIT Expat，**除 `ee/`、`web/src/ee/`、`worker/src/ee/`、`packages/shared/src/server/ee/` 之外**（[LICENSE](https://github.com/langfuse/langfuse/blob/main/LICENSE)，版权已为 "ClickHouse, Inc."，2023–2026）。

**可复用性判断**：`LIMIT 1 BY` 的读时去重、S3 外置大对象、worker 进程——这三件事对 MtAgentLens **都不可直接搬**（需要第二个 DB/daemon 且假设事件可重复投递）。可搬的是 **price book 的数据形状**与 **per-project retention 语义**。

### 3.2 Arize Phoenix：SQLite 默认 / Postgres 生产，SQL 里既存 trace 也存"保留策略"

- **许可**：**Elastic License 2.0（ELv2）**（[LICENSE](https://github.com/Arize-ai/phoenix/blob/main/LICENSE)）。→ **不可直接复用任何代码**，只能读设计。
- **存储**：默认 **SQLite**（`~/.phoenix/` 或 `PHOENIX_WORKING_DIR`），生产用 **PostgreSQL ≥ 14**；单实例 = 单租户；横向扩展靠"多实例共享同一 DB"（[Self-hosting · Architecture](https://arize.com/docs/phoenix/self-hosting/architecture)，检索 2026-11-15）。
- **SQL schema 里有几个值得抄的结构**（[src/phoenix/db/models.py @ arize-phoenix-v21.1.0](https://github.com/Arize-ai/phoenix/blob/arize-phoenix-v21.1.0/src/phoenix/db/models.py)）：
  - `traces`、`spans`、`project_sessions`；
  - `span_annotations`、`trace_annotations`、`project_session_annotations`、`document_annotations`（**评估/标注是与 trace 平级的一等实体**）；
  - `project_trace_retention_policies`：`cron_expression` + `rule`，`projects.trace_retention_policy_id` 外键（**保留策略是数据行，不是环境变量**）；
  - `TokenPriceCustomization` 类型装饰器（自定义价格）。
- **部署证据**：官方 `docker-compose.yml` 只有 `phoenix` + `postgres:16`，端口 `6006`（UI）与 `4317`（**OTLP gRPC**）（[docker-compose.yml](https://github.com/Arize-ai/phoenix/blob/arize-phoenix-v21.1.0/docker-compose.yml)）。

**可复用性判断**：Phoenix 是"**本地优先也能用 SQL 做 trace 后端**"的最强证据（SQLite 默认 + PG 升级 + 多实例共享 DB）。它的 schema *思路* 可借鉴，代码因 ELv2 不可抄。

### 3.3 SigNoz：OTel Collector → ClickHouse，单二进制同时是 API 和 React UI

- **许可**：MIT Expat，除 `ee/` 与 `cmd/enterprise/`（[LICENSE](https://github.com/SigNoz/signoz/blob/main/LICENSE)）。
- **架构**：OTel Collector 收 Jaeger/OTLP/Zipkin/Kafka/OpenCensus 并写 ClickHouse；"SigNoz binary"同时提供 API 与 React 前端（[docs/architecture](https://signoz.io/docs/architecture/)，检索 2026-11-15）。
- **查询/UX 语义（可抄的产品语义）**：Traces Explorer 有 **List / Trace / Time Series / Table 四种视图**；span scope 选择 **All / Root / Entrypoint spans**；单页最多 **200 spans**；列可自定义；LLM/agent 场景有 **AI Observability Explorer**，每行一个 AI trace，带 tokens/cost/call counts，并支持 `trace.total_tokens > 1000` 这类**按 trace 汇总值过滤**（[docs/userguide/traces](https://signoz.io/docs/userguide/traces/)，检索 2026-11-15）。
- **保留/采样**：官方把"sampling trace volume / scrubbing sensitive data / linking spans"作为独立 User Guides 主题（[llms.txt 索引](https://signoz.io/llms.txt)）。

**可复用性判断**：**"单二进制里既跑 API 又内嵌前端"和 MtAgentLens 完全同构**，可以放心抄产品语义；代码（Go + ClickHouse）不适用。

### 3.4 Jaeger：v2 一进程多角色；all-in-one + Badger 明确"能上生产但只适合小体量"

- **许可**：Apache-2.0（[LICENSE](https://github.com/jaegertracing/jaeger/blob/main/LICENSE)）。**这是本文里最"能直接抄代码"的 trace 后端。**
- **v2 角色模型**（[docs/2.23/architecture](https://www.jaegertracing.io/docs/2.23/architecture/)）：`collector` / `query` / `ingester` / `all-in-one` / `agent`，**单二进制用 `-target` 选角色**。
- **原文级别的本地部署裁决**：
  - "all-in-one with in-memory storage … not recommended for production since the data is lost on restarts"；
  - "**all-in-one with the Badger backend can be used in production, but only for modest data volumes since it is limited to a single instance and cannot be scaled horizontally**"；
  - 直写存储 vs **Kafka 缓冲**：直写时 collector 只有内存队列平滑尖峰，"a sustained traffic spike may result in dropped data"。
- **存储分层**：primary（短 TTL，例如两周）+ **archive**（手动 save、可无限期，且可与 primary 不同类型）；存储后端 Cassandra/ES/OpenSearch 为主，**ClickHouse 是 experimental**；另有 **Remote Storage API v2（gRPC）**（[docs/2.23/storage](https://www.jaegertracing.io/docs/2.23/storage/)）。
- **采样**：head-based（SDK 内建）/ tail-based / remote / file-based / adaptive 五类（[docs/2.23/sampling](https://www.jaegertracing.io/docs/2.23/sampling/)）。
- **UI 可配置项**：critical path 可视化开关、可禁用的 UI controls（embedding）、link patterns、trace ID 显示长度、tag 展示优先级（[docs/2.23/frontend-ui](https://www.jaegertracing.io/docs/2.23/frontend-ui/)）。

**可复用性判断**：**Badger 的"单实例 + TTL + 有界"定位，与 MtAgentLens 的本地优先目标几乎一一对应**；Jaeger 的 `storage` 接口抽象（primary/archive 双后端）也值得抄成 trait。代码 Apache-2.0，可直接借，但 Go 与 Rust 的语言隔阂意味着"抄结构不抄实现"。

### 3.5 Grafana Tempo：Parquet block + 列裁剪 + RF1

- **许可**：**AGPL-3.0**（[LICENSE](https://github.com/grafana/tempo/blob/main/LICENSE)）。**不可抄代码。**
- **架构事实**（[docs/tempo/latest/introduction/architecture](https://grafana.com/docs/tempo/latest/introduction/architecture/)，检索 2026-11-15）：
  - "Tempo stores blocks in **Apache Parquet**, a columnar format, so a query reads only the columns it needs"；
  - 数据持久化在对象存储 → **写路径不做副本，RF1 即可**；
  - monolithic（`-target=all`，无需 Kafka）vs microservices（**需要 Kafka 兼容系统**）；
  - 写路径 = distributor → Kafka → live-store / block-builder / metrics-generator；读路径 = query-frontend 分片 → querier（近端 live-store、远端 object storage）。
- **Grafana 本体**同样是 **AGPL-3.0**（[LICENSE](https://github.com/grafana/grafana/blob/main/LICENSE)）。

**可复用性判断**：**"Parquet + 列裁剪 + 先写近端再落冷"是本地优先大数据量 trace 的正解**，但落地形态应是"**用 DuckDB/Arrow 读 Parquet**"而不是"起 Tempo"。

### 3.6 MLflow Tracing：SQL 表 + **日粒度 rollup 表**

- **许可**：Apache-2.0（[LICENSE.txt](https://github.com/mlflow/mlflow/blob/master/LICENSE.txt)）。
- **schema（v3.18.0）**（[dbmodels/models.py](https://github.com/mlflow/mlflow/blob/v3.18.0/mlflow/store/tracking/dbmodels/models.py)）：
  - `spans` 表：`parent_span_id`、`start_time_unix_nano`、`end_time_unix_nano`、**`duration` 是数据库 Computed 列**（`end - start`，`persisted=True`），索引按 `start_time_unix_nano`；
  - `trace_info`：`request_id`（V3 里即 `trace_id`）、`timestamp_ms`、`session_id`，并建 `(experiment_id, timestamp_ms)`、`timestamp_ms + request_id`、`(experiment_id, session_id)` 索引；
  - **预聚合表**：`sql_trace_metric_daily_rollups`（`rollup_day`、`metric_name`、`grouping_set`、`sample_count`、`sum/min/max/p50/p90/p99`）、`sql_span_cost_daily_rollups`（额外 `model_name`、`model_provider`）、`sql_assessment_daily_rollups`。
  - 类型上刻意兼容 SQLite：`BigInteger().with_variant(Integer, "sqlite")`。

**可复用性判断**：**"明细表 + 日 rollup 表"是 dashboard 不扫全表的唯一低复杂度解法**，并且 SQLite 一等公民。这是本文推荐给 MtAgentLens 的**最强单点借鉴**之一。

### 3.7 Helicone / W&B Weave / OpenObserve / Uptrace / Quickwit

| 系统 | 许可 | 存储/架构事实（含出处） | 对 MtAgentLens 的价值 |
|---|---|---|---|
| **Helicone** | Apache-2.0（[LICENSE](https://github.com/Helicone/helicone/blob/main/LICENSE)） | README 架构段列出 **ClickHouse（分析库）+ MinIO（日志对象存储）** 等组件（[README](https://github.com/Helicone/helicone/blob/main/README.md)）；产品面有 sessions/custom properties/tool call logging（[docs](https://docs.helicone.ai/features/sessions)） | "请求级日志 + 大 body 外置"的分层；proxy 路线不适用 |
| **W&B Weave** | Apache-2.0（[LICENSE](https://github.com/wandb/weave/blob/main/LICENSE)） | 概念模型 **Ops / Calls / Traces / Threads**；Call 记录 args、output、timing、父子关系（[docs/tracking/tracing](https://weave-docs.wandb.ai/guides/tracking/tracing)） | **Threads = 多轮会话**的显式建模词汇 |
| **OpenObserve** | **AGPL-3.0**（[LICENSE](https://github.com/openobserve/openobserve/blob/main/LICENSE)） | 五种节点（Router/Ingester/Compactor/Querier/Scheduler）；**单机默认 = SQLite + 本地盘**，或 **SQLite + 对象存储（Parquet 文件）**；HA 才需要 NATS + PostgreSQL（[docs/architecture](https://openobserve.ai/docs/architecture/)） | **"单机 SQLite + Parquet 落盘"是本地优先的成熟形态**（自述单机 ~31 MB/s） |
| **Uptrace** | **AGPL-3.0**（[LICENSE](https://github.com/uptrace/uptrace/blob/master/LICENSE)） | ClickHouse 存数据 + **PostgreSQL 存元数据**，要求 ClickHouse 26.3+ / PostgreSQL 15+（[README](https://github.com/uptrace/uptrace/blob/master/README.md)） | 反例：**两库 = 两套备份/迁移**，本地产品不该学 |
| **Quickwit** | Apache-2.0（[LICENSE](https://github.com/quickwit-oss/quickwit/blob/main/LICENSE)，HEAD 核对） | 索引拆成 **splits**；字段可分存 **inverted index / fast field / doc store**；**hotcache 让 split 打开 <60ms**（[docs/overview/architecture](https://quickwit.io/docs/overview/architecture)） | "不可变分片 + 热缓存"的搜索架构；可作为 oversize artifact 的检索层参考 |

> 许可提醒：**Quickwit 的 HEAD LICENSE 为 Apache-2.0（2026-11-15 核对）**。若真要复用，必须对**具体 tag** 再核一次 `LICENSE`，不要按历史印象判断。

### 3.8 横向对比表（存储与查询）

| 系统 | 版本（2026-11-15） | 许可 | 主存储 | 元数据/OLTP | 大对象 | 保留 | 成本模型 | 直接复用（Rust+Next，不增 daemon） |
|---|---|---|---|---|---|---|---|---|
| Langfuse | v4.80.0 | MIT（除 ee/） | ClickHouse | Postgres | S3/MinIO | per-project，≥3 天 | `Model`+`Price`+`PricingTier`（Decimal、tier、conditions） | ✗（ClickHouse+Redis+worker） |
| Phoenix | arize-phoenix-v21.1.0 | **ELv2** | SQLite / Postgres | 同库 | — | per-project policy 行（cron+rule） | 自定义价格类型 | ✗ 代码；✓ 结构思路 |
| SigNoz | v0.150.0 | MIT（除 ee/） | ClickHouse | — | — | 文档级 | trace 级 tokens/cost 汇总 | ✗ 代码；✓ 产品语义 |
| Jaeger | v2.23.0 | Apache-2.0 | Badger / ES / OpenSearch / Cassandra / CH(exp) | — | — | primary+archive | — | ✓ 结构/接口 |
| Tempo | v3.1.1 | **AGPL-3.0** | 对象存储 + Parquet block | — | 对象存储 | block 级 | — | ✗ 代码；✓ 格式思路 |
| Grafana | latest | **AGPL-3.0** | — | — | — | — | — | ✗ |
| MLflow | v3.18.0 | Apache-2.0 | SQL（SQLite/PG/MySQL/MSSQL） | 同库 | artifact store | — | cost rollup 表 | ✓ 表结构/rollup 模式 |
| Helicone | HEAD | Apache-2.0 | ClickHouse | Postgres | MinIO | — | — | ✗ |
| Weave | HEAD | Apache-2.0 | （见 §11 未验证） | — | — | — | — | ✓ 概念模型 |
| OpenObserve | v1.2.0-rc2 | **AGPL-3.0** | SQLite + Parquet（本地/对象） | SQLite | 对象存储 | — | — | ✗ 代码；✓ 部署形态 |
| Uptrace | v2.1.0 | **AGPL-3.0** | ClickHouse | Postgres | — | — | — | ✗ |
| Quickwit | HEAD | Apache-2.0 | splits（本地/对象） | — | — | split 级 | — | ✓ 结构思路 |

### 3.9 本节结论：什么才"现实可复用"

1. **不要引入 ClickHouse/Postgres/Redis/MinIO 任一**。Langfuse/SigNoz/Tempo/Uptrace/Helicone 的收益都建立在"列存 + 多进程 + 对象存储"上，MtAgentLens 引入任一都会违反"单二进制"并带来第二套备份/迁移/权限模型（Uptrace 的"两库"就是最直接的反面教材）。
2. **可复用的是四种"局部技术"**，都能在单进程内实现：
   - **SQL 明细表 + rollup 表**（MLflow，Apache-2.0）；
   - **不可变分片 + 热缓存**（Quickwit，Apache-2.0）；
   - **Parquet 列裁剪**（Tempo 的思路，配 DuckDB/Arrow，MIT）；
   - **读时去重之外的"幂等写入 + 水位线"**（DSH checkpoint 语义，MIT）。
3. **价格必须当数据处理**（Langfuse 形状），并且**成本 = null 而不是 0**——当没有匹配价格时，这与 MtAgentLens"未知即 null"的契约天然一致。

---

## 4. Trace / Session UX：谁真正好，好在哪

### 4.1 逐系统的一手特征

**Langfuse（MIT 除 ee/）**

- Session 视图是"**跨 trace 的回放**"：可 replay 整个交互、**发布成公开分享链接**、bookmark、在 UI 里给 **session 打 score**（human-in-the-loop）；交互细节是"点某轮 user message 跳转、在 session 内搜索、点 trace 名在**侧边 panel** 打开该 trace"（[docs/tracing-features/sessions](https://langfuse.com/docs/tracing-features/sessions)，检索 2026-11-15）。
- trace 的定位是"结构化日志：prompt、response、token usage、latency、tools/retrieval steps"（[docs/observability/overview](https://langfuse.com/docs/observability/overview)）。
- **保留与分享是解耦的**：把 trace 存进 dataset 不会延长它的寿命（[data-retention](https://langfuse.com/docs/administration/data-retention)）。

**Arize Phoenix（ELv2）**

- 产品面四件套：**Projects / Sessions / Annotations / Metrics**；Sessions 定义为"把相关 trace 归组成对话与用户会话"，Metrics 是"latency、token usage、error rates"（[docs/phoenix/tracing/llm-traces](https://arize.com/docs/phoenix/tracing/llm-traces)，检索 2026-11-15）。
- **标注（annotation）是 schema 一等实体**，不是外挂表（见 §3.2 的 `span_annotations` / `trace_annotations`）。

**Jaeger（Apache-2.0）**

- **critical path 可视化**是显式开关（"Critical path visualization can be enabled"），并且 UI 支持 embedding 时禁用部分 controls、自定义 link patterns、trace ID 显示长度、tag 优先级（[docs/2.23/frontend-ui](https://www.jaegertracing.io/docs/2.23/frontend-ui/)）。
- 采样文档把"成本"与"保留信息的价值"直接挂钩：采样目标是"discard less interesting data and keep the data needed to diagnose issues"（[docs/2.23/sampling](https://www.jaegertracing.io/docs/2.23/sampling/)）。

**SigNoz（MIT 除 ee/）**

- 四个视图（List/Trace/Time Series/Table）+ **span scope（All/Root/Entrypoint）** + 200/page + 列自定义 + **按 trace 聚合值过滤**（`trace.total_tokens > 1000`）+ AI trace 一行一个（[docs/userguide/traces](https://signoz.io/docs/userguide/traces/)）。
- 这组设计的本质是：**"看一列 trace" 和 "看一条 trace" 是两个不同查询模式，UI 必须显式让用户选**，而不是靠一个下拉框暗示。

**Braintrust（闭源 SaaS，官方文档为唯一一手源）**

- span **类型分类法**：`eval` / `task` / `llm` / `function` / `tool` / `score` / `classifier`；trace 由 `root_span_id` 标识；每个 span 统一捕获 Input / Output / Metadata / Metrics / Scores（[docs/guides/traces](https://www.braintrust.dev/docs/guides/traces)，检索 2026-11-15）。
- 价值：**"score/classifier 是 span 类型，不是旁路表"**——评估结果和工具调用在同一棵树里，用户不需要在两套 UI 间切换。

**W&B Weave（Apache-2.0）**

- 四概念：**Op（被跟踪的函数）/ Call（一次执行）/ Trace（一棵调用树）/ Thread（多轮）**；Call 记录 args、output、timing、父子（[docs/tracking/tracing](https://weave-docs.wandb.ai/guides/tracking/tracing)）。
- 价值：**"Op = 可版本化的函数"** 让"同一次工作在新旧代码下重跑"的比较成为可能；对 MtAgentLens 来说对应"同一条 tool/请求在采集器版本变化下的可比性"。

**Helicone（Apache-2.0）**

- 功能面：vector DB logging、tool call logging、custom properties、user metrics（[docs/features](https://docs.helicone.ai/features/sessions)）。
- 价值：**custom properties** 是"用户在请求上挂业务维度"的最小可用机制；MtAgentLens 的被动采集没有这个入口，只能从已观测事实派生（例如 cwd、profile），**不能假装用户能自由打标**。

**Agent Prism（MIT，本仓库已 vendor）**

- 已有能力（[frontend/components/agent-prism](../../frontend/components/agent-prism)）：
  - `TraceViewer` 有**桌面/移动两套布局**（`TraceViewerDesktopLayout.tsx`、`TraceViewerMobileLayout.tsx`）；
  - `TraceViewerSearchAndControls.tsx` + `SearchInput.tsx` + `CollapseAllButton/ExpandAllButton`；
  - `SpanCard/SpanCardTimeline.tsx` 用**百分比**画 span 时间条（`getTimelineData` 产出 `startPercent`/`widthPercent`），并按 category 上色；
  - `TokensBadge` / `PriceBadge` / `ThinkingBadge` / `TimestampBadge`；
  - `DetailsView` 分 Input/Output/Thinking/Context/Raw 五个 tab。
- **缺口**：`TreeView.tsx` 里没有任何虚拟化/窗口化调用（库依赖里其实已经有 `@tanstack/react-virtual`），也没有"跟随尾部的实时流"与"拖动缩放时间轴"。这两件事 DSH 的 Trajectory 已经做到（见下）。

**DSH Trajectory / Stats / Session Inspector（MIT，本机安装包 `@deepseek-ai/dsh@0.2.2-rc.1`）**

- **Trajectory**：turn-aware 事件账本 + 交互式 timing overview；"Long histories open at the current tail, load older pages on demand, and render only visible rows"；**流式时跟随尾部，向上滚动即暂停跟随**；"in-flight records show a start marker without inventing elapsed time"；固定 Overview 把真实 start/duration 从左到右投影，**Assistant 段把 TTFT 与 decode 分段**；**拖动区间 = 过滤 ledger、滚轮缩放时间域、右键清除/平移**（见安装包内 `dsh-client-ui-trajectory/README.md`）。
- **Stats**：`turns` / `steps` / `llmMs` / `toolMs` / `ttftMs` / `decodeMs` / `decodeTokens`，且明确"**statistics come from the complete durable log, so paging and compaction do not change them**"（`dsh-session-stats/README.md`）。
- **Session Inspector**：虚拟化的 raw log 表；`turn/start`–`turn/end` 与 `step/start`–`step/end` 分组；**sticky 祖先行**；按 type 过滤（"Matching ignores case and uses containment"）；与 Chat 视图**双向定位高亮**（`dsh-experimental-session-inspector/README.md`）。

> 这三者共同定义了一个 MtAgentLens 应该抄的"语义三角"：**Trajectory = 因果 + 时间**，**Stats = 口径 + 不可变总量**，**Inspector = 原始事实 + 可定位**。三者共享同一份事件，不各造 DTO。

### 4.2 能力矩阵（✓ 有 / △ 部分 / ✗ 无 / ? 未验证）

| 能力 | Langfuse | Phoenix | Jaeger | SigNoz | Braintrust | Weave | Agent Prism（本地） | DSH（本机包） | MtAgentLens 现状 |
|---|---|---|---|---|---|---|---|---|---|
| 树 / waterfall | ✓ tree | ✓ | ✓（+DAG） | ✓ 四视图 | ✓ | ✓ | ✓ 树 + 百分比时间条 | ✓ ledger + overview | ✓ span 树（`/api/.../spans`） |
| 时间轴缩放/拖动 | △ | ? | △ | △ | ? | ? | ✗ | ✓ 拖动=过滤、滚轮=缩放 | ✗ |
| 尾部跟随 + 上滚暂停 | ✗ | ? | ✗ | ✗ | ? | ? | ✗ | ✓ | ✗ |
| 虚拟化长列表 | ✓ | ✓ | ✓ | ✓（200/页） | ✓ | ? | ✗（依赖在但未用） | ✓ | ✗（未发现使用） |
| 全局/库内搜索 | ✓ 过滤+session 内搜索 | ✓ | ✓ tag 搜索 | ✓ 查询构建器 | ✓ | ? | ✓ 树内搜索 | ✓ FTS5 派生索引 | ✗（仅窗口内） |
| URL 状态 / 可分享链接 | ✓ 公开分享 | ✓ | ✓ link patterns | ✓ | ? | ? | ✗ | △ | ✗ |
| 键盘操作 | ? | ✓ ⌘K | ✓ | ✓ | ✓ | ? | ✗ | ✓（Enter/Space、Up/Down、Esc） | ✗ |
| 移动端布局 | △ | △ | ✗ | △ | ? | ? | ✓ 专门布局 | ✗（桌面为主） | ✗ |
| token/成本归属 | ✓ 每 observation | ✓ | ✗ | ✓ trace 级 | ✓ 每 span | ✓ usage | ✓ badge | ✓ usage | △（`cache_*` 为 null 占位） |
| 评估 / 标注 | ✓ scores | ✓ annotations | ✗ | △ | ✓ score span | ✓ Evals | ✗ | ✗ | ✗（研究面另有 claims） |
| 跨 trace 会话 | ✓ Sessions | ✓ Sessions | ✗ | △ | △ | ✓ Threads | ✗ | ✗ | ✓ session（agent root pid） |
| critical path | ✗ | ✗ | ✓ 开关 | ✗ | ✗ | ✗ | ✗ | ✗ | ✗ |

### 4.3 UX 结论：真正拉开差距的五个细节

1. **"一条 trace"与"一列 trace"是两种查询模式**（SigNoz 用视图 + span scope 显式表达；Jaeger 用 search vs trace page）。MtAgentLens 目前只有 `/sessions` 与 `/traces`，缺少"在同一页切换 root/entrypoint/all"的等价物。
2. **长历史的默认落点是尾部，不是顶部**（DSH Trajectory 原文）。MtAgentLens 现在按 `start_time_ns` 升序 + `limit/cursor`，对"实时录制中的会话"是反直觉的。
3. **"未完成"必须画成未完成**（DSH："in-flight records show a start marker **without inventing elapsed time**"）。这与 MtAgentLens 的 `open: bool` + `duration_ms: null` 契约完全一致——**只要 UI 不自己补 0，就已经领先大多数产品**。
4. **成本/评估若不进同一棵树，用户就会开两个窗口**（Braintrust 把 `score`/`classifier` 做成 span 类型；Phoenix 把 annotation 做成表）。
5. **可分享 URL 是排障协作的刚需**（Langfuse 的 session 公开链接、Jaeger 的 link patterns）。静态导出的 Next 前端天然可以做到"状态全在 URL"，成本极低。

---

## 5. Agent 专有可观测性：span 语义、工具、会话、内容与成本

### 5.1 工具调用：三层证据链必须映射到三个不同 span，而不是一个

MtAgentLens 已经冻结了 `mtl.span.kind` 的八个取值：`request | tool_proposed | tool_dispatched | process | file | network | reasoning | session`（[telemetry-api-v1.md](../contracts/telemetry-api-v1.md)）。把它对到上游语义：

| MtAgentLens | 语义 | 可映射上游 | 允许的"不知道" |
|---|---|---|---|
| `tool_proposed` | provider 响应里的 `tool_use`/`function_call` | `execute_tool` 的**提议侧事实**（但上游 `execute_tool` 描述的是执行） | 没有 `gen_ai.tool.call.id` 时必须留空 |
| `tool_dispatched` | runtime 真的发出 MCP 请求 / 真的 fork 子进程 | 上游无对应（`execute_tool` 不含"派发"与"OS 接受"的区分） | 无 rpc 配对时 `duration_ms = null` |
| `process`/`file`/`network` | OS 事实（`OS_accepted`） | 上游无对应 | effect span 必须有 pid/basis provenance |

**结论**：`execute_tool` 的 "INTERNAL span" 语义**不足以表达 MtAgentLens 的证据分层**，所以正确做法是**"用 `mtl.span.kind` 作为权威分类，用 `gen_ai.tool.*` 作为可选补充属性"**，而不是把三个 span 折叠成一个 `execute_tool`。这一点与 [ADR-0022](../adr/0022-unified-telemetry-and-investigation.md) 的"OLTP wire 只在 Required 字段完备时导出 GenAI span"一致。

### 5.2 会话建模：三种模式，别混用

| 模式 | 定义方 | 例子 | MtAgentLens 状态 |
|---|---|---|---|
| 显式 conversation id | provider/应用 | `gen_ai.conversation.id`（"if and only if readily available"） | 被动采集**通常拿不到** → 留空 |
| Runtime 会话（thread） | Agent runtime | Weave Threads；Langfuse sessionId；Phoenix Sessions | 用 **agent root process 实例**近似（ADR-0022 已裁决） |
| Turn/Step 账本 | runtime 自己记账 | DSH `step/end` 作为唯一计数事件 | **不做推断**（ADR-0022 明确 MVP 不做 Turn/Step） |

**风险点**：Langfuse/Phoenix 的 session 是"用户/应用声明"的，DSH 的 turn/step 是"runtime 记录"的。MtAgentLens 的 session 是"**观测推断**"的第三种东西。产品文案必须说清楚这一点，否则会把"同一个 PID 下的两次独立对话"显示成"一个会话"。

### 5.3 内容捕获与隐私：上游给了三条路，MtAgentLens 只能走第三条

OTel 原文的三档（§2.1）里，MtAgentLens 的位置非常明确：

- 它**被动**抓 TLS 明文与 stdio，本来就会有 prompt/response 字节；
- 但产品契约规定 span 属性里**只在有见证时**写 `gen_ai.*`，且"不伪造"；
- 因此推荐：**artifact 存原始字节（已有），span 上只放 `*_ref` 语义的 `mtl.observation_id` / provenance**，由前端按需拉取，而不是把 prompt 正文塞进 `/spans` 响应。

这与上游"生产环境推荐 external storage + references"的结论一致（[gen-ai-spans.md](https://github.com/open-telemetry/semantic-conventions-genai/blob/e6658f14c9d9ea0760825f029cb82e7673f48fab/docs/gen-ai/gen-ai-spans.md)），也顺带解决 payload 体积问题。

### 5.4 推理（reasoning）捕获

- 上游有 `gen_ai.usage.reasoning.output_tokens` 计数（[gen-ai-token-metrics.md](https://github.com/open-telemetry/semantic-conventions-genai/blob/e6658f14c9d9ea0760825f029cb82e7673f48fab/docs/gen-ai/gen-ai-token-metrics.md)），但**不提供"推理文本"的属性**；内容仍在 `gen_ai.output.messages` 的 parts 里。
- MtAgentLens 的契约已经正确：**"没有 reasoning 见证时不生成 reasoning span（未知不伪造）"**（[telemetry-api-v1.md](../contracts/telemetry-api-v1.md) §2.1）。保持。
- 可借的 UX：Agent Prism 的 `ThinkingBadge` + `DetailsViewThinkingTab`、DSH 的"reasoning block 折叠 + `block-end` 自动收起"（`dsh-experimental-session-inspector/README.md`）。

### 5.5 成本/价格账本（price book）——本节最重要的可执行结论

Langfuse 的形状（§3.1）可以直接映射成 MtAgentLens 的数据文件，而**不需要数据库**：

```text
# 概念形状（不是最终 schema；落地前需 ADR）
model   { match_pattern, unit, tokenizer_config?, start_date }
price   { model_ref, usage_type, amount(Decimal), currency, tier_ref }
tier    { name, is_default, priority, conditions }   # 例如 batch / cache / 区域
```

四条硬规则：

1. **`usage_type` 必须区分 `input` / `output` / `cache_read` / `cache_write` / `reasoning`**，且按上游"子集"语义**不得重复求和**（§2.1 第 3 条）。
2. **成本 = 未匹配价格时为 `null`，不是 0**（与 `cache_read_tokens: None` 现状一致，见 [server/telemetry.rs](../../collector/src/server/telemetry.rs)）。
3. **价格要带版本**：`start_date`（Langfuse）或 `price_version`，否则历史成本会随时间漂移——这是审计场景的硬伤。
4. **价格来源要标注**：内置表 / 用户覆盖 / 未知。第三方价格表属于"数据"，不能写成代码常量后假装权威。

---

## 6. 真正生产级的"本地优先"架构：真实系统的证据

问题不是"能不能存"，而是**单进程在长时间录制、artifact 持续增长、UI 高频轮询时仍然可控**。

### 6.1 证据：单进程 + 嵌入式存储确实能上生产，但有明确边界

| 系统 | 单进程形态 | 明确边界（原文） |
|---|---|---|
| Jaeger | all-in-one + Badger | "can be used in production, but only for **modest data volumes** since it is limited to **a single instance**"（[architecture](https://www.jaegertracing.io/docs/2.23/architecture/)） |
| Phoenix | SQLite 默认 | SQLite 定位 "Local development, single-user deployments"；生产建议 PG（[self-hosting](https://arize.com/docs/phoenix/self-hosting/architecture)） |
| OpenObserve | 单机 SQLite + 本地盘/对象存储 | 单机自述 ~31 MB/s；HA 才上 NATS+PG（[architecture](https://openobserve.ai/docs/architecture/)） |
| Tempo | monolithic `-target=all` | 生产仍推荐对象存储；微服务模式**需要 Kafka**（[architecture](https://grafana.com/docs/tempo/latest/introduction/architecture/)） |

**结论**：本地优先 = **必须接受"有界"**。任何"无限增长且仍然快"的承诺都是假的。产品应当把"有界"做成**显式、可见、可配置**的东西（保留策略、容量上限、截断诊断），而不是静默丢数据。

### 6.2 有界内存与增量摄入

- **读取必须有界**：MtAgentLens 已有 `MAX_LINE = 4 MiB`、`MAX_BYTES = 64 MiB`、`MAX_EVENTS = 20_000`（[projection.rs](../../collector/src/telemetry/projection.rs)）。问题是**方向**：`MAX_EVENTS` 从文件头计数，超限即 `truncated = true` 并 `break`，**丢的是最新事件**。对"正在录制的会话"这是最坏方向。
- **增量必须有水位线**：DSH 的 `session-projection-cache` 用"**log leads, cache follows**"的因果方向（先持久化日志，再落 checkpoint），checkpoint 记录 `asOfSeq`，冷启动时**跳过已 checkpoint 的前缀**继续折叠；版本/生命周期不匹配时**拒绝使用旧 checkpoint 并重折**（`dsh-session-projection-cache/README.md`，本机包）。
- **派生索引必须与源分离**：DSH 的 SQLite FTS5 索引是"**separate derived database**"，明确"the session-persistence database is never opened here"，并且游标**绑定 generation**，语料变化即 `SESSION_QUERY_STALE_CURSOR`（`dsh-session-query-sqlite/README.md`）。

### 6.3 保留 / 轮转 / 归档

四种已被验证的形态：

1. **双后端 primary + archive**（Jaeger）：主库存短 TTL，**手动 save 到归档**，归档可以是另一种存储（[storage](https://www.jaegertracing.io/docs/2.23/storage/)）。
2. **per-project 策略行**（Phoenix）：`cron_expression` + `rule` 存 DB，项目外键引用（[models.py](https://github.com/Arize-ai/phoenix/blob/arize-phoenix-v21.1.0/src/phoenix/db/models.py)）。
3. **per-project 天数 + 下限**（Langfuse，最小 3 天，默认不删）。
4. **列存 TTL**（ClickHouse）：`TTL expr [DELETE|TO DISK|TO VOLUME] [WHERE ...] [GROUP BY ... SET ...]`，支持"过期后聚合降采样再删"（[MergeTree TTL](https://clickhouse.com/docs/engines/table-engines/mergetree-family/mergetree)）。

→ 对单二进制最有价值的是 **(1) + (4) 的本地变体**：**轮转文件 + 过期聚合降采样 + 归档只留 summary/spans**。

### 6.4 背压与崩溃恢复

- **背压**：Jaeger 直写模式只有内存队列，"sustained traffic spike may result in **dropped data**"；要防丢就上 Kafka（[architecture](https://www.jaegertracing.io/docs/2.23/architecture/)）。→ 单进程产品**无法用"加 Kafka"解**，只能：**有界队列 + 明确丢弃计数 + UI 显示丢弃**。MtAgentLens 已有 `drops` 诊断字段（[telemetry-api-v1.md](../contracts/telemetry-api-v1.md) §3），应把它升级为**一等公民**（每个 source 的 drop/backpressure 状态）。
- **崩溃恢复**：DSH 的保证是"**a crash can leave a checkpoint stale, but never ahead of committed events**"；损坏记录按 `invalidRecords: 'backup-and-skip'` 移到 `<id>.json.bak.<stamp>` 并重建（`dsh-session-projection-cache/README.md`）。这是可以直接照搬的**不变量**。
- **SQLite 并发**：WAL 模式是"readers 不阻塞 writers、writer 不阻塞 readers"的官方机制（[sqlite.org/wal.html](https://sqlite.org/wal.html)）。若将来引入派生索引 SQLite，WAL + 单写者是唯一可接受的配置。

### 6.5 非 loopback 绑定的鉴权

现状（必须写进风险）：[docs/architecture.md](../architecture.md) 明确"服务没有内置用户鉴权；回环绑定不构成同机用户隔离"；`MTAGENTLENS_BIND` 可改绑定（[main.rs](../../collector/src/main.rs) L2247、[web.rs](../../collector/src/server/web.rs) L465），且 L2250 只是打印一条提示。

**最低可接受门槛（建议）**：

1. 非 loopback 绑定时**强制**要求 `MTAGENTLENS_AUTH_TOKEN`，缺失则拒绝启动（fail-closed），而不是警告；
2. token 只走 `Authorization`/cookie，不进 URL（避免 Referer 泄漏）；静态资源与 API 同源；
3. Unix domain socket 作为"本机多用户"推荐路径；
4. 威胁模型同步更新（[docs/security/threat-model.md](../security/threat-model.md) 已在 CLAUDE.md 里被要求随外发路径更新）。

### 6.6 多 run 搜索

- 参考 DSH：**派生 FTS5 索引 + 字面短语 + generation 游标 + 明确的 `maxLimit`**；"queries are literal phrases … FTS5 syntax such as quotes, `OR`, `NEAR`, and `*` is treated as data"（`dsh-session-query-sqlite/README.md`）——这一条直接决定**注入安全**，必须抄。
- 参考 SigNoz：**过滤与聚合分开**（List/Trace 视图不支持 group by，聚合只在 Time Series/Table 做），避免"一个查询框承担所有语义"。

---

## 7. 针对 MtAgentLens 的架构建议：ingest → projection → query → UI

> 原则：**artifact 是唯一事实源；一切加速结构都是可删除的派生品**。任何需要第二个常驻进程的方案，先写 ADR 并默认拒绝。

### 7.1 现状（准确版，纠正一个常见误解）

- **不是"每个请求都重扫"**：有 `ProjectionCache`（[cache.rs](../../collector/src/telemetry/cache.rs)）。但它**按文件身份 `(dev, ino, len, mtime_ns)` 缓存整份投影**，因此**任何追加都会让整份投影重算**；源码注释给出了量化："Every sessions endpoint used to re-read and re-project the whole events artifact. On a 12.5 MB / 20k-event artifact one HTTP request cost 1.5–2.5 s and the dashboard issues six requests per poll."
- **尾部截断**：`MAX_EVENTS=20_000` 达上限即 `break`（[projection.rs](../../collector/src/telemetry/projection.rs) L724），**超出部分是新事件**。
- **响应有界但无预算**：`DEFAULT_LIMIT=200`、`MAX_LIMIT=1000`（[server/telemetry.rs](../../collector/src/server/telemetry.rs) L21、L31）。

### 7.2 建议的四层（每层都可独立验收）

```text
ingest ──► projection ──► query ──► UI
(JSONL,     (incremental   (cursor +   (tree+waterfall,
 append,     fold +         budget +    URL state,
 rotate,     checkpoint)    rollup)     keyboard,
 backpressure)                          virtualized)
```

**L1 ingest（Rust，单进程）**

- artifact 保持 append-only；新增**轮转**（按大小/时长，文件名带序号），**轮转点写一条 marker 事件**，让投影能跨文件续接。
- 读取改为**从尾部回退**的有界扫描（tail-biased），或"从 checkpoint offset 继续"；`MAX_EVENTS` 语义从"前 20k 事件"改为"**最近 20k 事件**（或最近 N 字节）"。
- 背压：单写者 + 有界 channel；满时**计数丢弃并写诊断**，绝不静默；`drops` 按 source 分列。
- 崩溃恢复：每批落盘后更新 `<artifact>.offset`（原子 rename），损坏则 `.bak` 跳过。

**L2 projection（Rust，纯函数 + checkpoint）**

- 把 `ProjectedRun` 的构造改成**可续折叠**：输入 `(checkpoint, events[from_seq..])`，输出 `(new_checkpoint, delta)`。
- checkpoint 内容：`schema_version`、`state_version`、`artifact_id/dev/ino`、`last_seq`、`last_offset`、`as_of_timestamp_ns`、per-session 的 `SessionSummary`/`StatsData`/`span 索引`。
- **不变量**：checkpoint 永不超前于已提交事件（DSH 语义）；schema 不匹配 → 丢弃并重折；损坏 → `.bak` 保留证据。
- 内存：以**字节**为上限的 LRU（不是条目数），单 session 行数上限保持现有 `MAX_TRAJECTORY_PER_SESSION=2000` / `MAX_INSPECTOR_PER_SESSION=500`，但**溢出要计入 diagnostics**。

**L3 query（Rust HTTP）**

- 游标改成**不透明 + 绑定 generation**（DSH 的 generation-bound cursor），避免 offset 漂移导致翻页重复/漏行。
- 增加**查询预算**：单请求最多扫描事件数/毫秒数，超限返回 `diagnostics.truncated` 而不是超时。
- **rollup**：投影时顺带写入 per-session/per-run 的 `p50/p90/p99`、token/cost 总计（MLflow 形状），dashboard 只读 rollup，不扫明细。
- 派生索引（可选、需 ADR）：独立 SQLite（WAL、单写者、owner-only、application_id 标识），只索引 `text` 类字段，**可整文件删除重建**。

**L4 UI（Next.js 16 / React 19 静态导出）**

- **URL 即状态**：`?session=&span=&tab=&t0=&t1=&q=`；静态导出下用 `nuqs`/原生 `searchParams` 均可，保证"贴链接就能复现"。
- **虚拟化**：`@tanstack/react-virtual`（已在依赖里）用到 `TreeView` 与 Inspector 表。
- **尾部跟随**：实时录制时默认落尾，用户上滚即暂停跟随，显示"回到最新"。
- **时间轴**：Agent Prism 的百分比时间条 + DSH 的 drag-to-zoom / 右键清除，二者可组合。
- **键盘**：`j/k` 移动、`Enter` 展开、`Esc` 关闭、`/` 搜索、`g` 跳转；与 TUI 保持同一套语义命名。
- **成本**：`PriceBadge` 已存在，缺的是 price book 与 `null` 语义的 UI 表达（`—`）。
- **多 run 搜索**：独立页 + generation 游标 + 字面短语搜索。

### 7.3 明确"不做"的边界（与硬约束对齐）

- 不引入 ClickHouse/Postgres/Redis/MinIO/NATS；
- 不做 head-based sampling（会破坏"零插桩全量观测"的产品前提；采样只允许在**导出 OTLP** 时进行）；
- 不做 turn/step 推断（ADR-0022）；
- 不新增第二个 telemetry DTO（`openinference.*` 只做只读映射报告）。

---

## 8. Top 10 可借鉴清单（按 impact/effort 排序）

> 许可列只列**代码/结构可直接复用**的上游。所有条目最终都必须落在 `mtagentlens.telemetry/v1` 之内。

| # | 借鉴点 | 来源（精确路径） | 许可 | 适配方式 | impact/effort |
|---|---|---|---|---|---|
| 1 | **增量投影 + 持久化 checkpoint**（"log leads, cache follows"，`asOfSeq` 水位线，版本不匹配即重折，损坏 `.bak` 跳过） | `dsh-session-projection-cache`（`README.md`；包内 `src/index.ts`）`@deepseek-ai/dsh@0.2.2-rc.1` | MIT | 把 `ProjectionCache` 从"整份投影"改成"checkpoint + 续折"；新增 `telemetry/checkpoint.rs`，不新增 DB | **极高 / 中** |
| 2 | **Price book 作为数据**（`usage_type` 维度、Decimal、tier/priority/conditions、`start_date` 版本化） | Langfuse `packages/shared/prisma/schema.prisma` 的 `Model`/`Price`/`PricingTier` | MIT（除 ee/） | 内置 `pricing.toml` + 用户覆盖；`cost=null` 未匹配；成本写入 rollup | **极高 / 低** |
| 3 | **明细 + 日/会话 rollup 表**（p50/p90/p99，按 model 维度） | MLflow `mlflow/store/tracking/dbmodels/models.py`（`sql_trace_metric_daily_rollups`、`sql_span_cost_daily_rollups`） | Apache-2.0 | 在投影阶段累加，写入 checkpoint 的 rollup 段；dashboard 只读它 | 高 / 中 |
| 4 | **派生索引与源分离 + generation 游标 + 字面短语查询** | `dsh-session-query-sqlite/README.md` | MIT | 需 ADR：独立 SQLite（WAL、单写者、owner-only）；先用内存倒排做 MVP | 高 / 高 |
| 5 | **尾部优先的读取与"最近 N 条"上限**（修掉 head-biased 截断） | 本项目 `projection.rs` L661–L726 与 `cache.rs` 注释；对照 Jaeger all-in-one 边界 | 本项目 | 改为 tail 扫描/offset 续读；截断方向写进诊断与 UI | 高 / 低 |
| 6 | **Trace 视图的因果可视化**：critical path 开关 + span scope（All/Root/Entrypoint）+ 视图切换（List/Trace/Series/Table） | Jaeger `docs/2.23/frontend-ui`；SigNoz `docs/userguide/traces` | Apache-2.0 / MIT | 只抄语义与交互，不抄实现；在 `/traces` 增加 scope 选择器与 critical-path 高亮 | 高 / 中 |
| 7 | **虚拟化 + 尾部跟随 + 拖动缩放时间轴 + TTFT/decode 分段** | `dsh-client-ui-trajectory/README.md`；本项目 `agent-prism/SpanCard/SpanCardTimeline.tsx` | MIT | `@tanstack/react-virtual` + Prism 时间条；状态入 URL | 高 / 中 |
| 8 | **保留策略作为数据**（per-run/per-profile 的 cron/天数额度；过期降采样后再删） | Phoenix `project_trace_retention_policies`；Langfuse data-retention；ClickHouse TTL 语法 | ELv2 / MIT / — | 仅借结构：`retention.toml` + 轮转 + 聚合归档；不抄代码 | 中高 / 中 |
| 9 | **非 loopback 强制鉴权（fail-closed）+ 丢弃/背压诊断一等公民** | Jaeger 直写丢数据原文；本项目 `docs/architecture.md`、`MTAGENTLENS_BIND` | Apache-2.0 / 本项目 | token 校验中间件 + 启动拒绝；`drops` 按 source 展示 | **高 / 低** |
| 10 | **Session 级 UX**：跨 trace 回放 + 轮次跳转 + 分享链接 + 就地打分 | Langfuse `docs/tracing-features/sessions` | MIT | session 详情页左右分栏（列表+侧 panel）；score 概念先做只读展示层，不引入写模型 | 中 / 中 |

**不建议现在做**（成本高、收益不确定）：OTLP **接收端**（先只做导出）、Parquet/DuckDB 冷层（等 artifact 常态 >1 GB 再说）、tail-based sampling、多租户。

---

## 9. 三个"不要抄"

### 9.1 不要抄 AGPL/ELv2 的代码，也不要抄"两库一队列"的部署形态

- AGPL-3.0：Tempo、Grafana、OpenObserve、Uptrace；ELv2：Phoenix（[各 LICENSE](https://github.com/Arize-ai/phoenix/blob/main/LICENSE)）。**读设计可以，复制代码不行。**
- 更现实的理由：Langfuse（ClickHouse+PG+Redis+MinIO+worker）、Uptrace（CH+PG）、Helicone（CH+MinIO+PG）都把复杂度转嫁给了"部署者"。Uptrace README 明确要求 ClickHouse 26.3+ 与 PostgreSQL 15+ 两套升级路径——**这正是"第二个 DB"的真实代价**，而 MtAgentLens 的硬约束就是拒绝它。

### 9.2 不要抄 Langfuse 的"读时去重 + 可变事件"模型

`ORDER BY event_ts DESC LIMIT 1 BY id, project_id`（[observations.ts](https://github.com/langfuse/langfuse/blob/v4.80.0/packages/shared/src/server/repositories/observations.ts)）隐含一个前提：**同一 id 可以被多次写入/更新**。MtAgentLens 的 artifact 是**追加式事实日志**，没有 update 语义；照搬会诱导"为了 dedupe 而引入 event id + 覆盖写"，直接破坏"原始事实不可变"和"单一 schema"。**该抄的是它背后的需求（幂等重放），用 offset+seq 水位线满足，而不是用 dedupe SQL。**

### 9.3 不要抄"DAG 化的 trace 图"和"推断出来的 turn/step"

- Jaeger 的 trace **DAG/图视图**依赖 span references（`CHILD_OF`/`FOLLOWS_FROM`）的完整图关系；MtAgentLens 的被动采集**拿不到跨进程 span context**，画出来就是编的。
- DSH 的 turn/step 来自 **runtime 显式写入的 `turn/start` / `step/end`**（`dsh-session-stats/README.md`："`step/end` is the counted step event because the agent loop appends exactly one per entered step in a `finally`"）。MtAgentLens 没有这个写入方，**任何 turn/step 推断都是 fabricated data**（ADR-0022 已经禁止）。
- 同理不要抄"默认记录完整 prompt/response 到 span 属性"：上游自己都说生产应外置（§2.1 第 2 条）。

---

## 10. 风险

| # | 风险 | 触发条件 | 缓解 |
|---|---|---|---|
| R1 | **上游语义漂移**：GenAI semconv 仍 `Development` 且无 tag，属性可能改名（如 `gen_ai.system` → `gen_ai.provider.name` 已发生） | 升级映射层时 | 只做**单向映射 + 覆盖度报告**；把 commit 写进代码注释；禁止把 `gen_ai.*` 作为内部主键 |
| R2 | **checkpoint 与 artifact 不一致**（轮转、外部 truncate、时钟回拨） | 长录制 / 手工清理 | `as_of_seq` + `dev/ino/len` 指纹；不匹配即重折；`.bak` 保留 |
| R3 | **派生索引成为事实源**（一旦有人写它，就再也删不掉） | 引入 FTS5 后 | ADR 明写"可整文件删除重建"；代码层面禁止写路径；测试覆盖"删索引后功能仍正确" |
| R4 | **尾部截断被误读为"没有事件"** | artifact > 64 MB / 20k | 截断必须在 UI 顶部与 API `diagnostics` 双处显示；文案禁止说"无数据" |
| R5 | **鉴权缺失被当成已解决** | 非 loopback 部署 | fail-closed 启动检查 + 威胁模型更新 + 测试 |
| R6 | **成本数字误导**（价格表过期、cache token 重复计） | 引入 price book | `price_version` + `cost_source` 字段；`cache_*` 按子集语义求和；缺价即 `null` |
| R7 | **许可污染**：从 ELv2/AGPL 仓库"顺手"复制一段 UI 逻辑 | 复用 Prism 之外组件时 | 只从 MIT/Apache-2.0/BSD 取；`THIRD-PARTY-NOTICES.md` 同步；review checklist 增加许可项 |
| R8 | **性能回归被缓存掩盖**：整份投影缓存让基准测试看不到增量成本 | artifact 变大 | 基准改用"持续追加下的 p95 请求延迟"，而非静态文件一次性读取 |

---

## 11. 未验证 / 待核对清单（不作为结论依据）

1. **W&B Weave 的后端存储**（ClickHouse/MySQL/对象存储的具体组合）：官方 trace-server 文档页返回访问受限，未取得一手证据。
2. **Braintrust 的存储实现**：闭源 SaaS，仅有产品文档，无架构一手源。
3. **SigNoz 的 retention/TTL 具体配置路径**：未找到稳定文档 URL（站内多个候选路径 404），本文只引用了 ClickHouse TTL 机制与 SigNoz 的架构页。
4. **Helicone 的队列/worker 细节**：README 只列了 ClickHouse/MinIO 等组件名，未读部署清单。
5. **Jaeger Badger 的 TTL 配置字段**：`internal/storage/badger/config.go` 在 v2.23.0 已不存在（v2 目录结构调整），本文只引用文档级结论。
6. **Langfuse 的 trace 详情页交互细节**（tree vs timeline 默认、键盘快捷键）：仅从 docs 概览页与源码仓库表层判断，未逐文件核对 UI 实现。
7. **DSH 的仓库 URL**：来自 `@deepseek-ai/dsh@0.2.2-rc.1` 的 `package.json` 字段（`github.com/deepseek-ai/deepseek-harness`），本文的所有 DSH 事实均以**本机安装包 README** 为准，未联网核对仓库。

---

## 12. 附录 A：版本与许可一览（2026-11-15）

| 项目 | 版本/commit | 日期 | 许可 | 备注 |
|---|---|---|---|---|
| OTel semantic-conventions（核心） | v1.45.0 | 2026-11-02 | Apache-2.0 | v1.42.0 起 GenAI 迁出 |
| OTel semantic-conventions-genai | `e6658f14c9d9ea0760825f029cb82e7673f48fab` | 2026-11-06 | Apache-2.0 | 无 tag；全 `Development` |
| OTLP spec | 1.11.1 | — | Apache-2.0 | traces/metrics/logs Stable |
| OpenInference | `main`（检索日） | 2026-11-15 | Apache-2.0 | `openinference.span.kind` |
| OpenLLMetry | `main`（检索日） | 2026-11-15 | Apache-2.0 | OTel extensions |
| Langfuse | v4.80.0 | 2026-11-13 | MIT（除 ee/） | CH+PG+Redis+S3 |
| Phoenix | arize-phoenix-v21.1.0 | 2026-11-13 | **ELv2** | SQLite/PG |
| SigNoz | v0.150.0 | 2026-11-13 | MIT（除 ee/、cmd/enterprise/） | CH |
| Jaeger | v2.23.0 | 2026-11-05 | Apache-2.0 | Badger/all-in-one |
| Tempo | v3.1.1 | 2026-10-21 | **AGPL-3.0** | Parquet blocks |
| Grafana | `main` | 2026-11-15 | **AGPL-3.0** | — |
| MLflow | v3.18.0 | 2026-11-04 | Apache-2.0 | spans + rollups |
| Helicone | `main` | 2026-11-15 | Apache-2.0 | CH+MinIO |
| Weave | `main` | 2026-11-15 | Apache-2.0 | Ops/Calls/Threads |
| OpenObserve | v1.2.0-rc2 | 2026-11-12 | **AGPL-3.0** | SQLite+Parquet |
| Uptrace | v2.1.0 | 2026-11-14 | **AGPL-3.0** | CH+PG |
| Quickwit | `main` | 2026-11-15 | Apache-2.0（HEAD 核对） | splits |
| Agent Prism | vendored in repo | — | MIT | 本仓库 `THIRD-PARTY-NOTICES.md` |
| DSH | `@deepseek-ai/dsh@0.2.2-rc.1` | 本机安装 | MIT | 本机包 README |

## 附录 B：本仓库关键坐标

| 主题 | 文件 |
|---|---|
| 单一 telemetry DTO | [collector/src/telemetry/model.rs](../../collector/src/telemetry/model.rs) |
| 投影与上限 | [collector/src/telemetry/projection.rs](../../collector/src/telemetry/projection.rs) |
| 整投影缓存 | [collector/src/telemetry/cache.rs](../../collector/src/telemetry/cache.rs) |
| API/分页 | [collector/src/server/telemetry.rs](../../collector/src/server/telemetry.rs) |
| API 契约 | [docs/contracts/telemetry-api-v1.md](../contracts/telemetry-api-v1.md) |
| 产品裁决 | [ADR-0022](../adr/0022-unified-telemetry-and-investigation.md) |
| 安全边界 | [docs/architecture.md](../architecture.md)、[docs/security/threat-model.md](../security/threat-model.md) |
| 前端 Prism | [frontend/components/agent-prism](../../frontend/components/agent-prism) |
| 许可与 notices | [THIRD-PARTY-NOTICES.md](../../THIRD-PARTY-NOTICES.md)、[LICENSE-MIT](../../LICENSE-MIT)、[LICENSE-APACHE](../../LICENSE-APACHE) |

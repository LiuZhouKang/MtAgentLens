# Telemetry API 扩展契约 v1（W1/W2/W3 共同冻结）

- 日期：2026-11-12
- 状态：实现冻结；只允许在 `mtagentlens.telemetry/v1` 单一模型内加字段
- 原则：缺失 = `null`（UI `—`）；0 是实测 0；不推断 turn/step；所有派生值必须能指向 artifact 事件
- 消费者：`/sessions` Web、TUI、测试 fixture；禁止为某个消费者单独造 DTO

## 1. 现有端点（保持）

```text
GET /api/status
GET /api/runs/:run/sessions
GET /api/runs/:run/sessions/:id
GET /api/runs/:run/sessions/:id/trajectory?limit&cursor
GET /api/runs/:run/sessions/:id/stats
GET /api/runs/:run/sessions/:id/inspector?limit&cursor
```

## 2. 新增端点

```text
GET /api/runs/:run/sessions/:id/spans
{
  "schema": "mtagentlens.spans/v1",
  "run_id": "...",
  "session_id": "...",
  "data": { "trace_id": "...", "spans": [Span, ...] },
  "diagnostics": Diagnostics
}
```

`Span`（OTLP JSON 形状子集，供 Agent Prism adapter 直接消费）：

```text
Span {
  trace_id: string,
  span_id: string,
  parent_span_id: string|null,
  name: string,
  kind: "INTERNAL"|"SERVER"|"CLIENT"|"PRODUCER"|"CONSUMER",
  start_time_ns: u64,
  end_time_ns: u64|null,
  duration_ms: u64|null,          // end-start；未知 null
  status: { code: "UNSET"|"OK"|"ERROR", message: string|null },
  attributes: Attribute[],
  events: { name: string, time_ns: u64, attributes: Attribute[] }[],
  mtl_observation_id: string|null,
  open: bool
}
Attribute { key: string, value: AnyValue }
AnyValue = { stringValue?: string, intValue?: string, doubleValue?: number,
             boolValue?: boolean, arrayValue?: { values: AnyValue[] } }
// `arrayValue` 是 OTLP JSON 子集：语义约定要求 string[] 的属性必须用它，
// 例如 `gen_ai.response.finish_reasons`（不得逗号拼接或退化为 string）。
```

排序：root 在前，其余按 `start_time_ns` 升序、父先于子（pre-order 即可）。

### 2.1 Span 属性（W1 实现）

每个 span 的 `attributes` 必含 `mtl.span.kind`（stringValue，local-v1），取值精确为：

```text
request | tool_proposed | tool_dispatched | process | file | network | reasoning | session
```

- `file` / `network` 是 effect span 的细分值，同时保留 `mtl.effect.kind`；
- 没有 reasoning 见证时不生成 reasoning span（未知不伪造）；
- Web Trace 分组只允许使用该字段，不得按 span name/kind 猜测；
- 其余属性沿用既有规则：`mtl.link.basis`、`mtl.observation_id`、`service.name=mtagentlens`、
  `mtl.run.id`、`mtl.session.id`、`mtl.profile`、`mtl.synthetic_ids=true`；`gen_ai.*`
  只在有见证时写（model/response id/usage/finish reasons 等）。

## 3. Diagnostics 新字段（所有端点共用）

```text
pairing: "unavailable"|"partial"|"paired"|"ambiguous"
requests_total: u64
requests_paired: u64
requests_ambiguous: u64
requests_unpaired: u64
tools_proposed: u64
tools_dispatched: u64
tools_paired: u64
ttft_requests: u64
unattributed_effects: u64
open_spans: u64
```

既有字段（truncated/window/unknown_fields/synthetic_ids/source/drops/line_errors）不变。

## 4. SessionSummary 新字段

```text
root_pid: u32|null
root_start_ns: u64|null
wall_ms: u64|null
llm_ms: u64|null            // 仅已配对 request 的和
tool_sum_ms: u64|null       // 仅已配对 MCP request→response 的和
ttft_avg_ms: u64|null       // 仅首内容 token 请求的均值
ttft_requests: u64
pairing: string             // 同 Diagnostics.pairing
spans: u64
```

`tool_calls` 语义保持=provider 提议的 tool 数；未配对时不要拿 MCP 派发数冒充。

## 5. TrajectoryRow 新字段

```text
end_timestamp_ns: u64|null
duration_ms: u64|null
ttft_ms: u64|null
parent_span_id: string|null
pairing: string|null        // "paired"|"ambiguous"|"unpaired"；非 request 行 null
tool_call_id: string|null
provenance: string|null     // 例如 "http_parser:ssl_ptr=987" / "process:pid=4002"
```

request 行：`duration_ms`=llm_ms；tool_proposed 行 parent=request span；
tool_dispatched 行有 rpc 配对时 duration 有值，否则 null；effect 行 provenance 必填 pid/basis。

## 6. StatsData 新字段

```text
paired_requests: u64
ambiguous_requests: u64
unpaired_requests: u64
```

`derivation`：`request_only`（无任何配对）| `request_paired`（至少一个 request 配对）。
`llm_ms`/`ttft_sum_ms`/`tool_sum_ms`/`tool_union_ms`：只有配对后才有值，否则 null。

## 7. 事实层规则（W1 实现）

- HTTP pairing key：`captured_tls.ssl_ptr != 0` → `(pid, ssl_ptr)`；否则退化 `(pid, tid)`；pid=0 不配对。
- request 事件：`source=http_parser` 且 `message_type=request`。
- exchange 完成：同 key 上后续携带 `call_observations` 的事件（http_parser response / sse_processor merged）。同 key 连续多个完成事件、且中间没有新 request 时，视为同一 exchange 的补充（合并 end 最大值），不重复计 request。
- 并发歧义：完成时同 key 未完成 request 队列 >1 → 该 exchange `pairing=ambiguous`，时延 null，diagnostics 计数；不得猜测。
- TTFT：`sse_processor` 合并事件新增 `first_content_time`（首个**内容** token 的捕获时间 ns；thinking/工具 JSON 不算内容）。`ttft_ms = first_content_time - request_timestamp_ns`；没有该字段→null。
- `llm_ms = exchange_end_ns - request_timestamp_ns`；exchange_end 取该 exchange 所有完成事件的最大 `timestamp_ns`。
- MCP tool pairing：同 `(pid, rpc_id)` 的 mcp_request/mcp_response；缺失/重复→null + diagnostics。
- provider tool_calls：`CallObservation` 新增 `tool_calls: ToolCall[]`，`ToolCall { id: string|null, name: string, index: u64|null }`；保留 `tool_names`。
- 可选强连接：provider tool_use 参数摘要与 MCP `tools/call` 参数摘要相同且唯一 → proposal→dispatch 连接，`mtl.link.basis=args_digest`；不能唯一匹配则 `unlinked`，不要按名字猜。
- span parent 规则（只允许有见证的连接）：
  - request → 同 pid 的 process span（请求时间落在进程生命周期内，`mtl.link.basis=pid_process`）；
    无匹配 process 见证时 → root（`mtl.link.basis=http_pairing`，http pairing 见证仍成立）
  - tool_proposed → request（provider response 内见证）
  - mcp dispatch → 匹配的 tool_proposed（args_digest 唯一）否则 root，`mtl.link.basis=unlinked`
  - process → root（pid ancestry 见证）
  - effect(file/network) → 同 pid 的 process span（若存在；basis=pid_process），否则 root（basis=unattributed）
  - MCP server pid 上、落在唯一 dispatch 窗口内的 effect → dispatch span（basis=pid_dispatch_window），否则同上
- duration 未知一律 null；open span `open=true`、`end_time_ns=null`（前端不得显示 0ms）。
- 不新增表、不新增写路径：全部从 events artifact 读时投影。

## 8. 兼容

- 旧 `/api/observability` 保留到 parity gate 完成；本契约不改变它。
- 前端只允许 `frontend/lib/telemetry/schema.ts` 一个解析入口；不得新增 DTO 文件。
- 所有新增字段在 Rust serde 中必须序列化（null 而非缺省），前端 strict parser 同步。

## 9. v1 additive：运行时、有界查询与自观测（2026-11-15，ADR-0023）

以下全部为**加字段/加端点**，既有字段与形状不变；不得为某个消费者另造 DTO。

### 9.1 Diagnostics 新字段（所有端点共用）

```text
window_truncated: bool   // true = MAX_EVENTS/MAX_BYTES 从头部丢弃了旧事件，响应是最近窗口
warming: bool            // true = 首次投影尚未发布；数值字段为 null/空，不伪造 0
```

`truncated` 保留（兼容），语义 = "投影对 artifact 做了有界处理"。窗口语义固定为
**保留最近事件**：`truncated && window_truncated` 时 `window_start_ns` 是第一个**保留**
事件的 `timestamp_ns`，`window_end_ns` 是最后一个；最新事件永不因上限被丢弃。

### 9.2 Keyset 分页（trajectory / inspector / spans）

```text
GET /api/runs/:run/sessions/:id/trajectory?limit=&cursor=
GET /api/runs/:run/sessions/:id/inspector?limit=&cursor=
GET /api/runs/:run/sessions/:id/spans?limit=&cursor=
```

- `cursor` 是**不透明字符串**（base64url，内部含 sort key/tie-breaker，实现可改）。
  客户端必须原样回传上一页的 `next_cursor`，不得解析。
- keyset 键：`trajectory=(timestamp_ns,row_id)`、`inspector=(seq)`、
  `spans=(start_time_ns,span_id)`。投影窗口从头部淘汰旧事件时，已发出的行不会重复，
  未发出的行不会因数组位移被跳过。
- 三个响应新增 `next_cursor: string|null` 与 `exhausted: bool`
  （`TrajectoryResponse` 由此补上；`InspectorResponse` 沿用既有字段）。
- 非法 cursor → `400 {"error":"invalid_cursor"}`，绝不静默返回错误页。
- `limit` 默认 200（spans 默认 5000）、最大值 1000（spans 5000）。
- spans 仍是 `MAX_SPANS_PER_SESSION=5000` 的 pre-order 前缀，`diagnostics.spans_truncated`
  表示树被裁剪；分页只是在已裁剪序列上继续。

### 9.3 响应硬上限

- 单个 JSON 响应 **≤ 8 MiB**。可分页端点按已序列化行大小分页（不会截断行）；
  不可分页端点（sessions/session_detail/stats/sessions_index）超限返回
  `413 {"error":"response_too_large","details":{...}}`，不静默截断。
- 压缩：JSON >1 KiB 且客户端 `Accept-Encoding: gzip` 时 gzip；`Vary: accept-encoding`。
  NDJSON 流不压缩（会破坏增量刷出）。

### 9.4 `/api/events` 与 `/api/runs/:run/events` 流式

- 响应改为 **chunked NDJSON**（`Content-Type: application/x-ndjson`，每行一个事件对象），
  不再整文件读入内存后返回 JSON 数组。旧数组形状不再保证。
- 每行事件带 `id: "<run_id>:<line_no>"`（1-based，非空行计数），与旧数组元素语义一致。
- 解析失败行输出 `{"error":"invalid_event_line","line":N}` 并继续，不中断整条流。
- artifact 内容指纹（dev+ino+len+mtime）生成弱 `ETag: W/"..."`；`If-None-Match`
  命中返回 `304` 空 body。归档 run 事件流 `Cache-Control: public, max-age=60`，
  live 为 `no-cache, no-store`。

### 9.5 `GET /api/sessions`（跨 run 会话索引）

```text
GET /api/sessions?query=&sort=started_desc|started_asc|requests_desc&limit=&cursor=
{
  "schema": "mtagentlens.sessions-index/v1",
  "data": [SessionIndexRow...],
  "next_cursor": string|null,
  "exhausted": bool,
  "diagnostics": Diagnostics
}
SessionIndexRow {
  run_id: string, session_id: string, agent: AgentIdentity|null, model: string|null,
  status: string, requests: u64, input_tokens: u64|null, output_tokens: u64|null,
  wall_ms: u64|null, pairing: string, spans: u64, started_at_ns: u64|null
}
```

- 数据源 = live run + `env/runs/*/trace.log` 的同一 `ProjectionSnapshot`；无第二套投影。
- 上限 500 行/响应 + 8 MiB cap；`cursor` 为不透明 keyset（sort key + `run_id`/`session_id`），
  排序/过滤改变时不得复用旧 cursor（返回 400）。
- 冷 run 仍在预热时 `diagnostics.warming=true`，`data` 只含已就绪 run 的行。

### 9.6 `GET /metrics`（Prometheus text）

- `Content-Type: text/plain; version=0.0.4`。label 白名单固定：
  `route`（session_detail/trajectory/spans/... 等枚举，未知路径 → `other`）、
  `status`、`quantile`、`stage`、`direction`、`reason`、`source`。
- **禁止** `run_id`/`session_id` 进 label；投影指标跨 runtime 聚合。
- 必需系列：`mtl_http_requests_total`、`mtl_http_request_duration_seconds{,_bucket,_sum,_count}`、
  `mtl_analyzer_latency_seconds{stage,quantile}`、`mtl_projection_events_total`、
  `mtl_projection_lag_bytes`、`mtl_projection_replay_total`、
  `mtl_projection_materialize_seconds{,_max}`、`mtl_projection_rotations_total`、
  `mtl_projection_line_errors_total`、`mtl_projection_warming_runtimes`、
  `mtl_projection_window_truncated_runtimes`、`mtl_cache_hits_total`、`mtl_cache_misses_total`、
  `mtl_compression_bytes_total`、`mtl_compression_skipped_total`、
  `mtl_http_errors_total`、`mtl_http_response_cap_rejections_total`、
  `mtl_http_stream_responses_total`、`mtl_connection_rejections_total`、
  `mtl_active_connections`、`mtl_bpf_dropped_total`、`mtl_bpf_events_total`、
  `mtl_process_resident_memory_bytes`、`mtl_build_info`。
- `analyzer` p50/p99 目前对 `stage="projection"` 是真实分位数；其余分析链阶段只有
  `/health` 的平均值（尚无 p50/p99 埋点，列为已知缺口，不伪造分位数）。

### 9.7 冷启动与 `/ready`

- 服务启动即预热 live 投影（tailer 后台线程）。
- 冷请求期间：session/status 端点返回 `503 {"error":"warming","warming":true,
  "retry_after_ms":250}` + `Retry-After: 1` + `diagnostics.warming=true`；不阻塞 1-2 s。
- `/ready` 区分 `pipeline_ready` 与 `projection_ready`：投影未发布快照时
  `503 {"status":"warming","projection":"warming"}`。/health 仍是完整 pipeline 健康。

### 9.8 绑定与鉴权（ADR-0023 §4）

- 默认只绑 `127.0.0.1`。
- `MTAGENTLENS_BIND` 非 `127.0.0.1`/`::1`/`localhost` 且 `MTAGENTLENS_AUTH_TOKEN`
  未设置/为空 → **启动失败**（错误信息含补救命令），不再只打印 warning。
- 设置 token 后，`/api/**` 与 `/metrics` 需要 `Authorization: Bearer <token>`
  （常量时间比较）；`/health`、`/ready`、`/live` 保持开放（健康探针）。
  SSE `/api/live/events` 同样需要 header；EventSource 无法自定义 header，因此
  token 模式下面向前端的方案是反向代理注入 header（文档化限制）。
- token 只从环境读，绝不写日志。

### 9.9 hyper 边界

- `http1::Builder` 安装 `TokioTimer` + `header_read_timeout`（默认 10 s，
  `MTL_HEADER_READ_TIMEOUT_SECS`），`max_buf_size(16 KiB)`。
- 并发连接上限 `MTL_MAX_CONNECTIONS`（默认 256）；超限直接回
  `503 {"error":"too_many_connections"}` 并记录 `mtl_connection_rejections_total`。

### 9.10 OTLP import/export（ADR-0026 posture，默认关闭）

- **Import**：`POST /v1/traces`（OTLP/HTTP JSON `ExportTraceServiceRequest`）。
  - 仅 loopback peer；非 loopback → `403 {"error":"forbidden_peer"}`。
  - 默认关闭；未设 `MTL_OTLP_IMPORT=1` → `404 {"error":"otlp_import_disabled"}`。
  - body 上限 `otlp::DEFAULT_MAX_IMPORT_BYTES`（16 MiB）；超限 → `413`
    `{"error":"payload_too_large","details":{"limit":...}}`。
  - 成功 → `200 {}`，`ImportResult.as_projected_run()` 安装进 runtime import slot
    （按 `run_id`，最多 8 个 LRU），随后 `/api/runs/:run/sessions`、`/spans`、
    `/api/sessions` 正常可读；不新增第二套 DTO/route。
  - 失败一律非 2xx：`413 payload_too_large`；`400 too_many_spans` /
    `not_otlp` / `invalid_json` / `invalid_payload`。
  - 配置 token 时该端点同样要求 `Authorization: Bearer <token>`。
- **Export**：默认关闭；`MTL_OTLP_EXPORT=<path>/traces.json` 时 server 启动预热完成后
  单次写出 `outcome.to_json_string()` 与同目录 `export-manifest.json`
  （`schema=mtagentlens.otlp-export-manifest/v1`，含 `otlp_spec_version`、`posture`、
  `telemetry_spans`/`genai_spans`/`rejected_spans`、`rejection_reasons`、`run_id`）。
  部分成功（`rejected_spans>0`）只记录日志，**不重试**；不伪造 traceparent/鉴权头。

## 10. v1 additive：列表价成本归因（P9，2026-11-15）

不新增端点；只在既有 `SessionSummary` / `TrajectoryRow` / `StatsData` 上加字段。
成本是**列表价估算**，不是账单金额，也不是 provider 身份认证。

```text
SessionSummary / TrajectoryRow / StatsData 新增（全部 Option，未知=null）:
cost_micros: u64|null           // 整数 micro-currency（1e-6 currency 单位）
cost_currency: string|null      // 价目表币种，当前 "USD"
cost_kind: string|null          // 恒为 "list_price_estimate"
cost_price_version: string|null // prices/pricing.toml 的 price_version
StatsData 另加:
cost_priced_requests: u64       // 覆盖率分母：贡献了非 null 成本的 request 数
```

规则（实现：`collector/src/telemetry/pricing.rs` + `projection.rs`）：

1. 仅当 **provider 报告的 model 字符串** + **prompt 与 output token 均被见证** +
   价目表命中时才有值；任一缺失 → `null`（绝不写 0）。
2. `cost_kind` 恒为 `list_price_estimate`；`cost_currency` = 价目表币种；
   `cost_price_version` = 价目表版本（不是 tier 的 `start_date`）。
3. **子集语义**：`cache_read`/`cache_write` 是 prompt 的子集，reasoning 是 output 的子集。
   input 按 `canonical prompt total − cache_read − cache_write` 计价；
   cache/reasoning 按各自 `usage_type` 计价；不重复求和。
4. 价目表版本以 **request 捕获时间的 UTC 日期** 为 `as_of` 选择 `start_date`；
   历史请求成本不因发布新价格而漂移。
5. 金额是整数 micros，half-up 舍入，确定性；同一输入必得同一输出。
6. `pairing=ambiguous` 的 exchange 无 per-request 归因：其 request 行成本为 null，
   且不计入 `cost_priced_requests`。
7. Session/Stats 的 `cost_micros` = 已计价 request 之和；全部未计价时 = null。
   覆盖率由 UI 用 `cost_priced_requests / requests` 展示（分母来自 Stats）。
8. 导入的 OTLP span 不在此处计价（`ImportResult` 的会话成本为 null），
   避免把外部数据静默变成账单。

示例（`GET /api/runs/live/sessions/:id/stats`，节选）：

```json
{
  "requests": 2,
  "cost_micros": 15000000,
  "cost_currency": "USD",
  "cost_kind": "list_price_estimate",
  "cost_price_version": "2026-11-15",
  "cost_priced_requests": 1
}
```

明确不声称：billed invoice / 账单对账、provider 认证、折扣、区域价、批量价
（除非 artifact 有见证；当前只有标准档）、导入数据的成本。

## 11. v1 additive：运行索引分页 / 缓存与保留 dry-run（P16，2026-11-15）

不改变既有端点语义；新增可选参数与新端点，默认行为保持兼容。

### 11.1 `GET /api/runs`（索引缓存 + 分页 + 过滤）

- **无参数**：保持 legacy 形状 —— 裸 JSON 数组，按 `run_id` 降序（newest-first）。
  TUI / 前端 run picker 依赖此形状，不得改为对象。
- 任一识别参数出现（`limit` / `cursor` / `query` / `q` / `format`）时返回对象：

```text
GET /api/runs?limit=&cursor=&query=
{
  "schema": "mtagentlens.runs-index/v1",
  "data": [<legacy run summary element>...],
  "next_cursor": string|null,   // opaque base64url keyset；原样回传
  "exhausted": bool,
  "diagnostics": {
    "total": u64,        // query 过滤后的总数
    "returned": u64,     // 本页行数
    "truncated": bool,   // 目录扫描上限命中（默认 1000 个 run）
    "cache_age_ms": u64, // 本次结果来自多久前的缓存
    "errors": u64        // 被跳过的畸形 summary 数
  }
}
```

- `limit` 默认 100，最大 500（超出 clamp）；`limit=0` 或非数字 → `400 {"error":"invalid_limit"}`。
- `cursor` 为不透明 keyset（内部 `v1:<run_id>` 的 base64url）；非法/空 → `400 {"error":"invalid_cursor"}`；
  换 `query` 后旧 cursor 语义未定义（客户端应丢弃 cursor 重新请求）。
- `query` 是对 `run_id` + summary 文本（含 agent/model/status，如有）的**大小写不敏感子串**过滤；不是表达式、不分词。
- 索引扫描有界：最多 1000 个 run 目录、summary.json ≤ 2 MiB；畸形 summary 跳过并计入 `errors`，
  不让整个索引失败；目录读取失败 → 500（`read_error`）。扫描在 blocking 线程执行，不在 async reactor 上做目录/DB I/O。
- 缓存：TTL `MTL_RUNS_INDEX_TTL_MS`（默认 3000 ms，clamp 0–60000），`cache_age_ms` 可审计；缓存按 runs root
  失效（切换工作目录/多 run 目录不会串数据）。无写路径，因此无需主动 invalidate。
- 已知边界：legacy 无参形状不携带 diagnostics；>1000 run 时 legacy 数组也只含前 1000（需用分页参数读取 `truncated`）。

### 11.2 `GET /api/retention`（dry-run，只读）

- 鉴权：与其他 `/api/**` 一致 —— 默认回环绑定；配置 `MTAGENTLENS_AUTH_TOKEN` 时必须 `Authorization: Bearer`。
- 只有 GET。**没有**删除端点；响应硬编码 `dry_run=true`、`deletion_performed=false`，
  并在 `note` 声明 "no files were deleted"。真实清理是运维显式操作（见 `docs/operations/deployment.md`）。
- 策略来自环境变量（空/0 = 关闭；非法值记录在 `policy.errors` 并视为关闭）：
  `MTL_RETENTION_MAX_RUNS`、`MTL_RETENTION_MAX_AGE_DAYS`、`MTL_RETENTION_MAX_BYTES`（字节）。

```text
GET /api/retention
{
  "schema": "mtagentlens.retention/v1",
  "generated_at_ns": u64,
  "dry_run": true,
  "deletion_performed": false,
  "note": "dry-run only: no files were deleted or modified; pruning is an operator action with a backup",
  "policy": {"enabled": bool, "max_runs": u64|null, "max_age_days": u64|null,
             "max_bytes": u64|null, "errors": string[]},
  "scanned": {"runs": u64, "bytes": u64, "index_truncated": bool,
              "index_errors": u64, "cache_age_ms": u64},
  "eligible": {"count": u64, "bytes": u64},
  "candidates": [{
    "run_id": string, "path": string, "size_bytes": u64, "last_modified_ns": u64,
    "run_timestamp_ns": u64|null, "age_days": u64|null,
    "reasons": ["older_than_max_age_days"|"exceeds_max_run_count"|"exceeds_max_total_bytes"]
  }],
  "operator_action": {"automatic": false, "requires_backup": true, "dry_run_only": true}
}
```

- 策略语义：`max_runs` 保留 newest-first 前 N；`max_bytes` 从最新开始累加，首次超预算之后的 run 全部候选；
  `max_age_days` 按 run_id 时间戳（不可解析时退回目录 mtime）判断。一个 run 可同时命中多个 reasons。
- 候选只来自索引元数据（run_id/大小/mtime），不读取敏感明文；dry-run 请求不修改任何文件（有测试断言）。
- 大小统计是有界目录 walk（每个 run 最多 10,000 个 entries、不跟随 symlink）；超大目录的
  `size_bytes` 是下界，`max_bytes` 判断可能偏保守/偏松，运维需结合 `du -sb` 复核。

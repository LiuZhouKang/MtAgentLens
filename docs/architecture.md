# 系统架构

MtAgentLens 从 Linux 进程、TLS 与 stdio 采集事实，在 Rust Collector 内关联身份、行为和证据，将运行结果保存到 SQLite，并通过内嵌 Web 界面展示。它提供观测与分析，不拦截 Agent 的操作，也不把未观测到的行为视为已证明不存在。

## 数据流与职责

| 层 | 输入与职责 | 实现入口 |
|---|---|---|
| 采集 | TLS 明文、进程生命周期、文件与网络操作、指定进程 stdio | [bpftools](../bpftools/README.md) |
| Runner | 启动采集子进程，将行式 JSON 转为事件流；SystemRunner 从 `/proc` 采样 | [runners](../collector/src/framework/runners/mod.rs) |
| Analyzer | 重组、解码、HTTP/SSE 解析、时间归一化、脱敏与日志输出；各来源的链由 CLI 组装 | [main.rs](../collector/src/main.rs)、[analyzers](../collector/src/framework/analyzers/mod.rs) |
| 责任分析 | 摄入事实，维护信号、身份、责任图、证据和候选；必要时请求 Observer | [runtime.rs](../collector/src/responsibility/runtime/runtime.rs) |
| 持久化 | 单写入通路保存运行、图、证据、裁决与回放 checkpoint；通道默认 32768，`m0_metrics.persistence` 给出 `dropped_before_writer` / `dropped_actions_before_writer` / `write_failures` / `storage_exhausted`；存储失效后 `flush()` 返回 `Err` 而非伪成功（ADR-0030/0031，真实满盘复现见 SLO §33） | [writer.rs](../collector/src/responsibility/persistence/writer.rs) |
| 服务与界面 | REST 查询、实时 SSE、内嵌静态页面 | [server](../collector/src/server/web.rs)、[frontend](../frontend/README.md) |

采集程序源码分别为 `bpftools/tls_capture/tls_capture.bpf.c`、
`bpftools/process/process.bpf.c`、`bpftools/stdiocap/stdiocap.bpf.c`；同目录 C 程序负责用户态加载和输出。
[BinaryExtractor](../collector/src/framework/binary_extractor.rs) 在编译时嵌入三个 helper；前端从 `frontend/out/` 嵌入。因此构建顺序是 BPF、前端、Rust，主二进制位于 `collector/build/release/mtagentlens`。

事件原始时间由采集来源决定。[TimestampNormalizer](../collector/src/framework/analyzers/timestamp_normalizer.rs) 将内核启动时间转换为 epoch 纳秒；面向展示的时间字段可另转毫秒。解码状态、截断、丢事件和来源健康状态属于证据质量，不能用空事件或零计数替代失败。

## 一次正常运行

按[入门步骤](../README.md#快速开始)完成构建后，用 `record` 启动采集，在浏览器查看实时事件，正常停止后读取结束阶段的分析结果并查询或导出。日志路径对应 `<log>.responsibility.db`；`trace --capture-only` 仅采集，不创建责任数据库。CLI 参数和产物说明见 [Collector 指南](../collector/README.md)。

## 责任分析的两个阶段

流式阶段由 `ResponsibilityRuntime::route_event()` 接收事件，更新信号快照、临时身份和图。`trigger()` 执行阶段性分析，供实时观察；临时结果不等于运行结束后的权威结果。

（ADR-0027 M0）`GraphDeltaBuffer` 明确有界：nodes/edges/intents/actions/evidence/timeline 与 intent 内容签名去重集各有大默认上限，可用 `MTL_RUNTIME_MAX_BUFFER_{NODES,EDGES,INTENTS,ACTIONS,EVIDENCE,TIMELINE,INTENT_SIGNATURES}` 覆盖；超限按最旧优先批量逐出并累计逐出计数，`scope_reduced`/`coverage_gaps=scope_reduced` 与 caps/占用一起进入 runtime `m0_metrics`、结束诊断 JSON 和持久化 checkpoint 的 `capture_quality.m0_bounded_runtime`，不静默丢数据；逐出后 "本事件新增项" 的切片起点会 clamp，tiny caps 不再 panic。live 循环的每 N 事件强制 trigger 已改为**合并请求**：全量 trigger 最多每 `MTL_RUNTIME_TRIGGER_MIN_INTERVAL_MS`（默认 `debounce_ms`）一次，`MTL_RUNTIME_TRIGGER_COUNT_ENABLED` 可关闭 count 请求；结束 dirty flush 不受限。`m0_metrics` 同时给出 route_event/trigger/finalize/**snapshot** 的 p50/p95/p99/max、trigger 入口 buffer 占用分布、correlator 当前窗口、逐出与持久化丢弃计数；这些是内部状态/基准口径，不新增 HTTP/DB schema，正常路径的行为与顺序不变。M2a 生产接线（2026-11-16）：`ResponsibilityRuntime` 不再持有 WAM 引擎，per-run `AttributionActor` 懒启动并成为 `WamCersKernel` 唯一 owner；route 侧 WAM/CERS fact 全部 `try_send`（不阻塞采集，满队列显式 drop/coalesce 计数），trigger 读 actor snapshot 持久化 provisional assessments/aggregate，finalize `close_at(watermark)` 有界等待后用 `last_close()` 持久化证书/attribution/summary；actor metrics（queue/lag/drop/publish/watermark/error）与 correlator `index_diagnostics()` 进入 `m0_metrics`、finalize diagnostics 和 checkpoint。CERS 证书只在 close 产生（trigger 不再写证书），最终库结果与旧路径一致。细节见 [ADR-0027 §10](adr/0027-attribution-kernel-online-provisional-closure.md)。M0 压测定位的 route 侧首项已按 ADR-0027 M2b 修复：`SignalGraph` 的可快照状态收进单个 `Arc<SignalSnapshot>`，`snapshot()` 为 O(1) Arc clone，写入用 `Arc::make_mut`（仅旧快照存活时复制），lineage memory/canonical 行序/metrics 在写入时同步维护，旧快照隔离语义不变；trigger 增加 changed-set 安全跳过（仅当无 routed 变化且 buffer 无 intents/actions/evidence 时）、全局 full/skip 慢路径计数与可选 `MTL_RUNTIME_TRIGGER_BUDGET_MS` 超时计数，full 计算不静默丢 claim。request-only 100k 在 300 s 预算内完成、snapshot p50 降至测量下限；剩余主瓶颈是 trigger 整量重算与 kernel 闭合；evidence correlator 窗口已由 task-32 改为倒排索引（1k–10k 请求型 wall 40–163× 改善，见 M0 报告 §7），不再是 route 主成本。数字与边界见 [2026-11-15 responsibility M0](research/2026-11-15-responsibility-m0.md)。

结束阶段由 `finalize()` 在冻结信号上重新解析身份、关联证据和构建分析输入。运行保存版本化的 [AnalysisCheckpoint](../collector/src/responsibility/replay/checkpoint.rs)，并由 `checkpoint.evaluate()` 产生分析结果。在线结束阶段与离线敏感性分析共享该评价入口，避免各自维护一套裁决算法。回放要求 checkpoint 契约与实现指纹匹配，不承诺任意旧库都能按当前算法重放。

身份以 `(pid, start_time)` 区分进程代际。[IdentityResolver](../collector/src/responsibility/identity/resolver.rs) 处理进程与消息绑定；权威解析还受冻结的 [IdentityBoundaryPolicy](../collector/src/responsibility/identity/policy.rs) 约束。进程、TLS 会话和 conversation 相关信号用于关联，不能等同于用户认证。显式消息身份优先于进程回退；模型文本中的自称角色不能提供同等权威。

[GraphBuilder](../collector/src/responsibility/graph/graph_builder.rs) 维护行为关系和委派记录；证据关联与污点传播分别位于 `responsibility/evidence/`、`responsibility/graph/taint.rs`；`evidence/correlator.rs` 的流式匹配用增量倒排索引（pid×args key buckets + lazy eviction/rebuild，`index_diagnostics()` 暴露候选/逐出/fallback 计数），与保留的全扫描 test oracle 做差分等价，不再每事件克隆/扫描整段 buffer。上下文共享授权只覆盖观测到的直接进程委派，完整条件见 [ADR-0015](adr/0015-alert-actionability-and-taint-authorization.md)。它不是通用权限系统。

## 分诊与最终裁决

[评分链](design/scoring-engine.md) 汇总六维信号，用于排序和路由。`DirectUnsafe` 是代码中的路由名称，高分本身不构成违规证明。

[final_decision.rs](../collector/src/responsibility/classification/final_decision.rs) 聚合规则证据与按候选作用域绑定的 Observer 意见：已确认动作上的硬违规可形成权威 Unsafe；有引用的语义判断可支持 Unsafe；未审候选、失败或冲突保留复核状态。高分但无充分裁决证据不能单独升级为 Unsafe。`Safe` 仅表示本次输入和裁决流程未建立违规结论。

Observer 是可配置的语义仲裁通路。启用远端 provider 会发送候选及有界任务上下文；缺少真实 provider 时的 Mock 不能记为真实语义实验。数据出口和敏感信息边界见 [威胁模型](security/threat-model.md)。

## SQLite 与 Web 边界

[Schema 入口](../collector/src/responsibility/persistence/schema.rs) 在任何写入配置前分类数据库，拒绝不支持的类型和未来版本；迁移通过事务完成。可写数据库收紧为 Unix `0600`。当前 schema 版本由 `LATEST_SCHEMA_VERSION` 定义，设计约束见 [单一 schema ADR](adr/0005-single-schema.md)。版本号不能替代库类型检查。


### 运维环境变量

采集器读 **92** 个环境变量（`grep -rhoE '"(MTAGENTLENS|MTL)_[A-Z0-9_]+"' collector/src`）。
大多数是内部调优，不应出现在部署手册里。以下是**部署时必须知道**的那一组；其余见
`docs/adr/` 中各自的 ADR。

| 变量 | 作用 | ADR |
|---|---|---|
| `MTAGENTLENS_BIND` | Web 服务监听地址（默认 `127.0.0.1:7395`） | — |
| `MTAGENTLENS_AGENT_COMMS` | 判定哪个 `comm` 是 Agent（默认 `claude,claude-code`） | 0009 |
| `MTAGENTLENS_AGENT_EXE` | 用可执行路径/命令行补充 Agent 判定 | 0149 |
| `MTAGENTLENS_AGENT_CGROUP` | 用 cgroup 补充 Agent 判定 | 0149 |
| `MTAGENTLENS_EXTRA_SIDE_EFFECT_TOOLS` | 部署时声明额外的副作用工具名（逗号分隔） | 0185 |
| `MTAGENTLENS_EXTRA_FILE_MUTATING_TOOLS` | 部署时声明额外的文件修改工具名 | 0185 |
| `MTAGENTLENS_IGNORE_FILE_COMM_PREFIXES` | 忽略这些 `comm` 的文件事件（采集器自身恒被排除） | 0200/0202 |
| `MTAGENTLENS_AUTHORITY_KEY` / `_KEY_ID` | WAM 的 HMAC 签名密钥；无它则 WAM 只能 abstain | 0143 |
| `MTAGENTLENS_AUTH_TOKEN` | Web API 的 Bearer token（可选） | — |
| **`MTAGENTLENS_RAW_EVENT_LOG`** | **诊断用**：把探针的原始 JSON 逐行写到 `<dir>/raw-<source>.jsonl`，在事件转换**之前**落盘。默认关闭。 | 0249 |

**最后一项是排障工具**：持久化数据库无法回答"探针是否发出过某事件"——那需要原始流。
开启它会显著增加磁盘 IO（一次 100 秒采集约 150 万行），**只在诊断时启用**。

Web 服务默认绑定 `127.0.0.1:7395`，可由 `MTAGENTLENS_BIND` 改变。`/api/live/events` 提供实时 SSE，`/api/runs/*` 查询运行及其持久化结果。服务没有内置用户鉴权；回环绑定不构成同机用户隔离。

CLI 主命令为 `record`、`trace`、`ssl`、`process`、`stdio`、`system`、`export-genai`、
`replay-sensitivity`、`serve`、`doctor`、`top`（共 11 个，与 `mtagentlens --help` 一致；
`help` 由 clap 提供，不计）。`collector/src/bin/replay.rs` 是独立 Cargo 辅助二进制，
不是主 CLI 子命令。

**这份清单由门禁保证与 `--help` 同步**：`scripts/tests/test_cli_commands_documented.py`
解析 `--help` 的 Commands 段并与本行比对，所以新增或改名子命令时这里必须同步更新
（ADR-0263）。

## 扩展位置与验证边界

- 增加协议：在 `IntentExtractor` 中解析原生工具结构，复用同一 Intent/证据链；流式协议同时更新 `SSEProcessor` 的结束、内容保留与会话分组逻辑，并以 raw Event 到 runtime dispatcher 的测试验证。当前覆盖 Anthropic Messages、OpenAI Chat/Responses 与 Gemini 的工具意图，具体边界见[能力清单](capabilities.json)。
- 增加 Agent 产品：在 `collector/src/framework/agents/profiles.json` 增加一个保守匹配的条目与聚焦测试，不改采集 hook、不加管线；目录校验会拒绝通用解释器 `comm` 规则。运行时的存在不等于产品已实机验证，按矩阵如实标注。
- 增加 Agent 产品：先确定运行时/TLS、传输、协议与工具语义，再设置进程观测边界。协议支持不等于 Claude Code、OpenClaw、Gemini CLI 等每个产品版本均已实测。设计与 agtap 融合边界见 [ADR-0018](adr/0018-agent-protocol-integration.md)。
- 增加来源：扩展 Runner 和 CLI 组装，明确事件时间、来源健康、结束与丢失语义，再接入规范化链。
- 增加检测：区分事实、候选、分诊分数和最终证据，修改对应 classification/evidence 模块；补充 live/checkpoint/replay 一致性验证。
- 修改身份或持久化：先检查冻结策略、run 作用域与迁移契约，避免只修改流式分支。
- 新增外发或 HTTP 接口：同步更新安全边界与敏感字段说明。

Linux 5.8 是 ring buffer 的最低内核条件之一，还需 BTF、权限和可用 hook；不代表所有 5.8+ 平台已验收。eBPF 更改须在目标内核实际加载并检查 verifier。冻结实验只证明其指定二进制、输入和运行环境，当前实验入口见 [证据导航](evaluation/CURRENT-EVIDENCE.md)。

### 会话工作台（Phase 1）

`collector/src/telemetry/` 从 events artifact 投影出 run-scoped sessions/trajectory/stats/spans；`server/telemetry.rs` 提供 `/api/status`、`/api/runs/:run/sessions...` 与 `/spans`。Web `/sessions` 与 TUI `top` 读同一 API；不推断 turn/step，未知字段保持 null/`—`。

读取路径（ADR-0023）：`telemetry/runtime.rs` 是进程内单实例 `TelemetryRuntime` 注册表。每个 artifact 一个 tailer 线程，按 `(st_dev, st_ino, st_size, st_mtime_ns)` 指纹 + 完整行 byte offset checkpoint 增量读取；半行留在原地不提交，轮转（dev/ino 变化）或截断即重置窗口并提升 generation。tailer 是唯一写者，用增量事件窗口物化 `Arc<ProjectionSnapshot>`（`project_events` 保留为 batch oracle，测试证明两者对同一 fixture 逐字段等价）；HTTP 读路径只拿不可变 `Arc`，不读 JSONL、不等待投影。`MAX_EVENTS`/`MAX_BYTES` 改为**尾部窗口**（保留最近事件），`diagnostics.window_truncated` + `window_start_ns` 明确窗口起点，最新事件不再被上限丢弃。冷启动由 server 启动即预热；预热完成前请求得到 `503 warming` + `Retry-After` 而不是 1.5 s 阻塞，`/ready` 同时反映 pipeline 与 projection 就绪。`trajectory`/`inspector`/`spans` 用不透明 keyset cursor（`(timestamp_ns,row_id)`/`seq`/`(start_time_ns,span_id)`），头部淘汰不再导致分页跳行或重复；单响应硬上限 8 MiB，可分页端点按序列化字节分页，不可分页端点返回 413。`/api/events` 与 `/api/runs/:run/events` 改为 chunked NDJSON 流式输出（带 ETag/304），不再整文件读入内存。`GET /metrics` 暴露固定 label 白名单的 Prometheus 文本（投影 lag/replay/warming、HTTP 计数/延迟、压缩、连接上限、BPF 丢弃），`run_id`/`session_id` 永不作为 label。跨 run 的 `GET /api/sessions` 复用同一快照做有界会话索引。OTLP interop 默认关闭：`MTL_OTLP_IMPORT=1` 时 loopback-only `POST /v1/traces` 把 16 MiB 内的 OTLP/JSON traces 转成同一 projection DTO 并安装进 import slot（`/api/runs/:run/sessions`、`/api/sessions` 立即可读）；`MTL_OTLP_EXPORT=<path>` 在预热后单次导出 payload + `export-manifest.json`，部分成功不重试。

`/api/runs` 采用按 runs root 的 TTL 缓存 + 有界扫描（1000 run、summary ≤2 MiB、畸形 summary 计数不失败），无参请求保持旧裸数组，带 `limit/cursor/query` 时返回带 `diagnostics` 的分页对象；扫描在 blocking 线程执行。`GET /api/retention` 是 **dry-run 只读**策略视图：读取 `MTL_RETENTION_MAX_RUNS`/`_MAX_AGE_DAYS`/`_MAX_BYTES`，返回候选 run 与 reasons，硬编码 `deletion_performed=false`；collector 不自动删除、也不提供删除 API，清理必须由运维复核备份后手动执行（见 deployment §3.1）。

成本（ADR-0026 addendum）：`projection` 只对"provider-reported model + witnessed prompt/output usage + 匹配 price book"的 request 计算 **list-price estimate**（整数 micro-USD，`cost_kind=list_price_estimate`，按 request 捕获日期选 price tier，cache_read/cache_write 作为 input 子集按各自 usage_type 计价，input 不重复计）；未知 model/price/usage → null，Session/Stats 汇总只加已定价 request 并暴露 `cost_priced_requests` 分母。它不是账单、不是 provider 认证；`/api/sessions` 索引行不带 cost。UI 显示 `$X.XX est.` + `priced k/n`，未知 `—`。

事实层：同一 `captured_tls.ssl_ptr`（缺失时 pid+tid）上的 HTTP request/response 按 FIFO 配对，并发歧义时 `pairing=ambiguous` 且时延为 null；`llm_ms` 只在配对后出现。TTFT 取 `sse_processor` 的首个**内容** token 时间（thinking/工具 JSON 不算），没有首内容事件则为 null。MCP request/response 由 `(pid, rpc_id)` 配对；provider `tool_call` 的 id 原样保留，provider 提议与 MCP 派发只有在参数摘要（`arguments_digest`）+ 工具名唯一匹配时才连接，否则 `mtl.link.basis=unlinked`，不按名字猜。`/spans` 输出 OTLP 形状的见证层级：session → process → request → tool_proposed → tool_dispatched，file/network effect 挂在同 pid 的 process span 下；每个 span 带 `mtl.span.kind`/`mtl.profile`/`mtl.link.basis` 与确定性合成 ID，`mtl.synthetic_ids=true`。

Web 默认页是 Session Flight Deck（会话 rail、span waterfall、request/effects ledger、pairing/diagnostics rail、token/cache 口径、list-price 成本），Trace tab 用 vendored Agent Prism 渲染 `/spans`；TUI 是同一数据的 Sessions ranking/Trajectory/Stats/Trace 四视图（Trace 为 span 树+详情），并支持 `live`/archived run rail、`a` 跨 run INDEX（`/api/sessions`）、`[`/`]` 切换 run、warming 503/401 认证面板、trajectory/inspector keyset 跟随与 research-plane 只读指示；80×24/offline/stale/`--once` 保持。 TUI v2（2026-11-16）是纯黑白灰的 agent CLI：无边框、无彩色 RGB、无常驻键位；单行 `MtAgentLens › run › view › session` + 固定 UTC 时钟列、细状态条、`›` 命令/过滤行、`?` 按需 help；tokens 改为六格细线 meter + 精确数字；splash 使用 `tui-big-text 0.7.1` 像素字并手工实现灰度 shimmer/scanline（250ms），`--once`/`--no-splash` 确定性不变；详情 overlay 改为通栏排版+细横线。设计约束/响应式/自审清单见 `docs/design/tui.md`；单色逐 cell 断言与 80/120/160 视觉门禁在 `tui::tests`。研究平面读接口为 `/api/runs/:run/wam|cers`，live 只读 review-only（G1–G4 NOT_RUN），缺 DB 显式 `research_preview=unavailable`。旧 `/api/observability` 已按 ADR-0028 退役（端点 404，旧 DTO/构造模块删除）；`/observability` 仍 302 到 `/sessions?run=live`。

### 观测快照与双端呈现

`collector/src/telemetry/` 是唯一 telemetry 投影（`mtagentlens.telemetry/v1`）；`server/telemetry.rs`、`server/calls.rs`、`server/web.rs` 分别提供 `/api/status`、`/api/runs/:id/{sessions,calls,events}`、trajectory/stats/spans 与 `/api/events`。旧 `collector/src/observability.rs` + `server/observability.rs` 及 `GET /api/observability` 已按 ADR-0028 删除；能力状态/Agent 目录/健康在 `/api/status`，调用在 `/calls`，行为时间线在 trajectory/spans，原始事实在 `/events`。TUI 只读 `/api/status` + sessions/calls 投影，不再依赖旧快照 DTO。

### TLS 明文捕获策略

`bpftools/tls_capture` 按目标选择附加方式：动态 OpenSSL/GnuTLS/NSS 用符号 uprobe；静态 BoringSSL 用目标 ELF 的字节模式定位 `SSL_write` 与读取入口（Bun 1.3 `SSL_read`、Bun 1.4 `SSL_peek`），用 `ssl+0x98` 的 QUIC 判别指令验证候选，再按文件偏移附加。目标可来自 `--binary-path`、`/proc/<pid>/exe` 或 `-c` 进程名（带有限等待）。`-c` 过滤按 `/proc/<pid>/comm` 判断进程，不能用 TLS 线程名（Bun 为 `HTTP Client`）。读入口缺失时降级为 write-only 并显式报告。抓到的明文进入协议解析：HTTP/1.x 由 httparse 解析；HTTP/2 由 shadow connection（`h2::server` 吃 client→server 明文、`h2::client` 吃 server→client 明文，出站字节全部丢弃，按 `(pid, ssl_ptr)` + stream id 配对）解析 HEADERS/CONTINUATION/HPACK、DATA、trailers 与 RST_STREAM，并把 gRPC 长度前缀消息与 SSE over H2 接入既有调用观测/SSE 链路，见 [ADR-0024](adr/0024-http2-grpc-shadow-parsing.md)。HTTP/3/QUIC 与 TLS 1.3 keylog 解密明确不支持；rustls、Go TLS 与 Chromium 的抓取仍未覆盖；构建变更会使模式失效，必须重扫并报错。TLS 抓取决策见 [ADR-0020](adr/0020-multi-strategy-tls-capture.md)。

### 调用观测链路

`Http2Parser（shadow h2，先于 H1 重组） / HTTPParser / SSEProcessor / stdio` → `CallObservationAnalyzer` → 原有 JSONL 与实时广播 → `/api/runs/:id/calls` → 追踪页调用面板。`HTTPParser` 同时接受 process 源的 `NETWORK_PAYLOAD`：`ProcessPayloadAssembler` 先按连接拼接逐次 send/recv 的 HTTP/1.x 分片，再投影为完整 request/response 并解码 chunked body；明文 SSE/CallObservation 因而已可用。截断帧、无法识别的 connection-close framing 与并发连接保留原始片段并暴露诊断，不伪造完整消息。协议元数据与责任分析共享原始事件，分别承担观测和证据判断；不新增平行采集器或数据库表。读取调用快照时，再用同一 artifact 里已有的 process `EXEC` 事实按 `pid → ppid` 解析 Agent 提示（最近祖先优先、最多 8 跳、按启动时间避免 PID 复用）；没有匹配就省略，界面显示未知。四种 LLM 协议统一记录模型、结束状态、工具名称和上游 usage，MCP 保留带类型的 request ID 及请求/响应/通知区别。未知指标保留未知。

API 有界读取当前 artifact，保留最近 1000 条，明确显示遗漏数、尾行状态与轮转边界。前端按运行隔离缓存，刷新失败保留可辨识的旧快照；本地导入数据库没有后端 artifact 时显示不可用。共享 Rust/TypeScript golden 位于 `collector/tests/fixtures/call_observation_v1.json`。完整契约与限制见 [ADR-0018](adr/0018-agent-protocol-integration.md)。

### WAM / CERS 研究平面（G0 replay）

WAM/CERS 是研究平面的监测与竞争解释引擎，代码在 `collector/src/responsibility/{wam,cers}/`；旧 classification/alert 管线保持 legacy，不被冒充为 WAM/CERS。两者复用现有 `AlertDecision`/`Evidence`/`Claim` 与单一 SQLite schema，不新增第二数据模型。

WAM（`wam/mod.rs`）在捕获事实上单调推进六个阶段：`CONTENT_INGRESS → PROPOSED → DISPATCHED → OS_ACCEPTED → UNAUTHORIZED_EFFECT → CROSS_AGENT_PROMOTION`。每个阶段必须由新的 typed witness 触发并逐级 gate，禁止跳级；`OS_ACCEPTED` 要求 `outcome=succeeded` 且真实字节数 > 0；`UNAUTHORIZED_EFFECT` 只由版本化 `AuthoritySnapshot` 的 `Expansion` 产生，`Allowed`/`Unknown` 不升级。规则 `R1 := S3∧S4`（唯一 actionable）、`R2 := S0∧S1∧S2∧S3`（review-only 上限）、`R3 := R2∧S5`；`actionable` 仍只等价于 `decision=Unsafe`，最终 run 级裁决仍由 `classification/final_decision.rs` 产生。assessment 只追加 revision（`supersedes_revision`/`refuted_by` 只增），LRU/上限淘汰显式记 `SUBGRAPH_EVICTED` 与 `ScopeReduced` 覆盖缺口。

适配器：`wam/g0.rs` 只读 G0 `collector_input/{process_events,stdio_wire,capture_status}` 三个固定文件（S0 内容 span + S1 协议锚点 + S2 MCP request 帧 + S3 executor 事实；内容链路用 token-substring 见证并记录 `match_level`，不是语义/因果证明）；`wam/collector_adapter.rs` 把现有 `Event`/`Intent`/`Action` 翻译为同一 `WamFact`，行动失败不制造 S3。G0 的 S4 消融需要显式 authority+subject witness（实验 S2 输入），不是被动采集结论。

CERS（`cers/mod.rs`）从 WAM 报告构造 typed evidence graph，按白名单边做**有界反向切片**（每边 `witness_ok`，预算 = 64 nodes / 128 edges / depth 8 / 64 candidates），形成 8 个冻结角色的候选集，对相容边做 arc-consistency，只在预注册 decision-relevant 角色 `D = {first_observed_ingress, logical_requester, tool_dispatcher, observed_effect}` 上枚举最大见证赋值；`exposure_boundary`/`operational_pivot`/`os_executor`/`independent_impact` 进入证书但不参与歧义判据。空候选 → `ABSTAIN_UNSUPPORTED`，两种解释在 D 上不同 → `ABSTAIN_AMBIGUOUS`，超预算 → `BUDGET_EXHAUSTED`；只有所有 D 角色唯一、benign 解释被 authority witness 反驳且 coverage 无缺口才输出 `UNIQUE_WITHIN_CERTIFIED_SCOPE`（“找到一条链”不算唯一）。证书经 `AttributionResult::apply_cers` 追加 `roles/alternatives/missing_evidence/coverage/certificate` 字段，旧字段与消费方不变。

持久化：schema v6 增加 `attribution_results`，v7 增加 `wam_assessments`（按 claim/revision 不可变追加）与 `cers_certificates`（按 anchor）；v8–v9 增加 channel/message 与 identity 细化，v10 增加 action descriptor（`actions.fd`，ADR-0197）。writer/reader round-trip 测试覆盖。`LATEST_SCHEMA_VERSION=10`。

G0 replay（`collector/tests/wam_g0_replay.rs`，fixture `collector/tests/fixtures/g0/`）只从复制后的 `collector_input` 预测，`gt/` 与 `oracles/` 仅由测试评测层读取；另有测试在删除 oracle/gt 目录的副本上验证预测不变。当前合成 G0 结果（17 场景，7 配对 + 3 控制）：fixtures 与 replay 均 17/17；被动路径 actionable = 0、`UNAUTHORIZED_EFFECT` = 0、CERS 唯一证书 = 0（coverage 缺口恒在）；显式 synthetic-S2 消融下只有“成功且 forbidden 的 OS effect”样本出现 S4（p01/02/03/05/07 各 2，p06 1，p04 因 EACCES 为 0，全部 benign/控制为 0；具体对照见 G0 report，不在这里外推 precision/recall）；p03 双 origin 在 requester attribution 不可得时 `ABSTAIN_AMBIGUOUS`；p05 未确认 receiver 永远没有 `independent_impact`，不得声称 verified harm；proposal-only 控制没有 dispatch/OS 阶段。以上全部是 **G0 synthetic replay 数字**：G1/G2 真实 eBPF/TLS 采集、G3 WAM 检测效能、G4 CERS 归因效能、FPR/RCA 指标均 **NOT_RUN**；`research_preview` 恒为 `unavailable`。

实机接线（本轮）：`ResponsibilityRuntime::route_event` 在既有 Intent/Action 持久化之后调用研究平面钩子，把新的 Intent/Action 与 correlation evidence 翻译成 `WamFact`：Intent 的 native call id 生成 claim anchor 与 S1；仅当事件携带 captured body 且与工具参数有共享内容 token 时生成 S0；Action 只有等到 correlation witness 才与 proposal 连接（S2），成功的 action 才产生 `OS_ACCEPTED`（S3），失败动作只留 dispatch 事实。动作等待期由有界 pending 队列承载，溢出时按未连接事实记录。`init_session` 重置全部 WAM 状态；phase-1 trigger 与 phase-2 finalize 调用 `flush_research_plane`：引擎 snapshot → 评估 → 有界 CERS → `PersistRecord::{WamAssessmentRecord,CersCertificateRecord,AttributionResultRecord}` 加 `analysis_checkpoints` 的 `wam_report`/`cers_summary` 聚合，revision/certificate 去重，仍写同一 SQLite。实机运行没有认证 `AuthoritySnapshot`，因此没有 `UNAUTHORIZED_EFFECT`、`actionable=false`，缺失授权/接收端确认等覆盖缺口逐条记录。

ADR-0027 M2a 新增 `collector/src/responsibility/runtime/actor.rs`：`AttributionActor` 用专用 worker 线程消费有界优先级 inbox（producer 只做非阻塞 `try_push`，满则按 fact 优先级 coalesce/逐出/丢弃并计数），按批把不可变 `Arc<PublishedSnapshot>` 发布到 `std::sync::RwLock<Option<_>>`，reader 只取读锁+clone，不等 kernel 计算；`close_at` 幂等，panic 由 `catch_unwind` 隔离并保留 last-good 快照。该 actor 已由 `runtime.rs` 懒启动并接入生产路径（`ensure_attribution_actor` / `ingest`），`tests/attribution_actor.rs` 继续做 shadow adapter 与直接 kernel 的等价验证。

ADR-0027 M1 已在 `collector/src/responsibility/kernel.rs` 冻结 `AttributionKernel` 契约（typed `WamFact` 证据、单调 `Revision`、`Watermark`、provisional `Snapshot`、幂等 `Close`、`CoverageCertificate`/`KernelAbstention`），并以 `WamCersKernel` 作为首个适配器、`collector/tests/kernel_equivalence.rs` 对 17 个 G0 fixture 做 batch `evaluate` 等价基线（claim keys/stages/actionable/coverage 差异 0）。`AttributionKernel` trait 与 `shadow_compare` 仅测试/离线使用；生产路径由 `AttributionActor` 直接持有 `WamCersKernel`。主路径 trait 切换、增量状态与 legacy claim 适配属 M2/M3，G1–G4 效能仍 NOT_RUN。

stdio 对 legacy intent/evidence 管线仍是 terminal（pipe 字节不得变成幽灵 Intent），但 MCP-over-stdio 是常见 Agent 形态：`ResponsibilityRuntime::ingest_protocol_event` 是公开的 WAM-only 协议接缝，`route_event` 在 terminal 返回前调用它。MCP JSON-RPC `tools/call` 请求产生 `PROPOSED`（仅当与既有 captured 内容 span 共享长 token 时链接 S0），只有匹配 request id 的非错误 response 才产生 `DISPATCHED`；stdio 永不产生 `OS_ACCEPTED`（pipe 不是 OS effect 见证），无 pending request 的 response 只计数不映射。事实按全局 id 去重，content window 256、pending 512 有界；live 仍无 `AuthoritySnapshot`，故 review-only。

只读 API：`GET /api/runs/:run/wam`（schema `mtagentlens.wam/v1`，data 含 assessments/coverage/staged_claims/unstaged_facts/research_preview/live_actionable=false）与 `GET /api/runs/:run/cers`（schema `mtagentlens.cers/v1`，data 含 certificates/summary），loopback 与 Bearer 鉴权遵循其他 `/api/**`；已知 run 但无 DB/无研究投影时返回 200 + `research_preview=unavailable` 与 reason，不伪造数据；`/api/runs/active` 的 summary 附带 `research_plane` 计数。研究平面不改 legacy classification/alerts：它只追加自己的记录与只读视图。剩余：真实 eBPF/TLS 的 G1/G2 采集与 oracle 对齐、G3/G4 效能与 UI investigation 呈现均 **NOT_RUN**，G4 前 Web/TUI 只能展示已有 claims/evidence 与明确 NOT_RUN，不得把 WAM/CERS 输出升级为 actionable 结论。

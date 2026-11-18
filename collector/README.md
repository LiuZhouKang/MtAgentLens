# Collector

MtAgentLens 的 Rust 核心引擎。编译为单个静态二进制 `mtagentlens`，内嵌 eBPF 程序和前端静态资源，无外部运行时依赖。

要观察完整的进程启动过程，请先启动采集，再启动目标程序。支持 task iterator 的内核会在挂载探针后
枚举已有用户进程，以独立 PROCESS_SNAPSHOT 元数据建立初始谱系；快照不是 EXEC，不补造命令参数或动作。
`-p` 接受采集器所在 PID namespace 的编号，经内核快照转换后跟踪；无法唯一对应时拒绝启动。
枚举并非原子快照；不支持、传输失败或过期事件跳过都会显式报告，不能视为无损采集。
EXEC 的 PGID 与原始 cgroup ID 直接来自内核；
未核验的 cgroup unit 名称保持未知。不会按裸内核 PID 读取 procfs 或把 proc ticks 换算成内核身份。
当前实验状态与证据边界见 [当前证据入口](../docs/evaluation/CURRENT-EVIDENCE.md)，测量方法见 [实验设计](../docs/evaluation/experimental-design.md)。

## 观测面板（Web + 终端）

- Web：运行 `record`/`trace --server` 后打开 `/sessions?run=live`；页面轮询 `/api/status`、`/api/runs/:run/sessions[/trajectory|/stats|/spans]` 与 `/api/runs/:run/calls`。旧 `/observability` 只保留 302 到 `/sessions`，`/api/observability` 已按 ADR-0028 退役（404）。
- 终端：`mtagentlens top --port 7395`（`--once` 输出一帧，适合脚本/CI）。TUI 只读本机 HTTP API，不需要 root，不直接读探针、SQLite 或 JSONL。
- 数据模型只有一份：`collector/src/telemetry/`（`mtagentlens.telemetry/v1` 及 `/spans` 的 OTLP 形状子集）；Web/TUI/API 消费同一投影。无 artifact 时明确显示无数据（warming/空态），不伪造零风险。
- 行为时间线带证据层：L0 进程、L1 HTTP/LLM、L2 MCP、L5 文件/网络效果；它只能证明“观察到什么”，不能单独证明工具已执行或行为有害。

## 接入其他 Agent

接入按三个独立条件检查；产品名称本身不决定支持状态。

| 条件 | 检查及扩展位置 |
|---|---|
| 采集 | 动态 OpenSSL/GnuTLS/NSS 走符号 uprobe；静态 BoringSSL 由字节模式 + 偏移自动识别，也可显式 `--binary-path`。未知构建必须报失败；纯 rustls、Go TLS、Chromium 不能因 API 格式兼容而被捕获 |
| 传输解析 | TLS 明文按 HTTP/1.x 与 HTTP/2（含 gRPC、SSE over H2）解析，见 [ADR-0024](../docs/adr/0024-http2-grpc-shadow-parsing.md) 与[能力清单](../docs/capabilities.json)。HTTP/3/QUIC 与 TLS 1.3 keylog 解密明确不支持 |
| 协议 | 工具意图支持 Anthropic Messages、OpenAI Chat/Responses、Gemini 的结构化响应；流式边界与限制见[能力清单](../docs/capabilities.json) |
| 语义与归属 | 检查进程代际、Agent 边界和工具名；未知工具保留原名并标记 Unknown，不能凭名称猜测授权 |

先用 `ps -p <PID> -o comm=` 确定实际进程名。对具有独立进程名的目标，可从仓库根目录执行：

```bash
sudo env MTAGENTLENS_AGENT_COMMS=my-agent \
  ./collector/build/release/mtagentlens record -c my-agent
```

将 `my-agent` 替换为实际 comm；该配置会扩展 Agent 边界和进程探针过滤。`MTAGENTLENS_AGENT_EXE` 可按可执行路径或完整命令行子串扩展边界；两者是扩展条件，组合使用不构成更严格的交集。`node`、`MainThread` 等共享名称不能区分同名程序。先检查捕获来源、进程身份和诊断，再判断目标是否真正进入分析链。

OpenClaw 还可以显式配置 `MTAGENTLENS_OPENCLAW_STATE` 为当前用户的状态目录、`MTAGENTLENS_OPENCLAW_AGENTS` 为要读取的 Agent 列表，以启用已有的只读轨迹 runner。这些工具调用保留 `OutOfBandAsserted` 来源；它们不替代内核执行事实，也不提供独立认证的逻辑身份。内核流量与带外事件的边界仍需分别配置。

新增协议优先扩展 `responsibility/evidence/intent_extractor/`，复用共享参数规范化和来源规则；新增传输扩展 Runner/解帧层。完整设计见 [ADR-0018](../docs/adr/0018-agent-protocol-integration.md) 与 [telemetry API 契约](../docs/contracts/telemetry-api-v1.md)。本轮协议回归使用合成输入，不代表上述产品的各个版本都经过实机验证。

## 流水线

```
  eBPF programs (include_bytes! embedded at compile time)
    |
    v
+---------------------------------------------------------------+
| Runner Layer                                                  |
|                                                               |
| SslRunner . ProcessRunner . StdioRunner . SystemRunner        |
| AgentRunner (composes multiple runners + global analyzer)     |
|                                                               |
| -> Pin<Box<dyn Stream<Item = Event> + Send>>                 |
+-------------------------------+-------------------------------+
                                | EventStream { id, timestamp, source, event_type, data }
                                v
+---------------------------------------------------------------+
| Analyzer Pipeline (add_analyzer() chain)                      |
|                                                               |
|  +-------------+  +-----------+  +------------------------+   |
|  | SSEProcessor|->| HTTPParser|->| TimestampNormalizer   |   |
|  | (chunk reass)|  | (req/resp)|  | (btime -> epoch ms)   |   |
|  +------+------+  +-----+-----+  +-----------+------------+   |
|         +---------------+---------------------+                |
|                         v                                      |
|  +------------------------------------------+                 |
|  | ResponsibilityRuntime                    |                 |
|  |                                          |                 |
|  |  Phase 1 (streaming, per-event)          |                 |
|  |  +------------------------------------+  |                 |
|  |  | ClassificationEngine          |  |                 |
|  |  | GraphBuilder                       |  |                 |
|  |  | IdentityResolver (UnionFind)       |  |                 |
|  |  | TaintTracker                       |  |                 |
|  |  | Observer (on conflict signals)     |  |                 |
|  |  +------------------------------------+  |                 |
|  |                                          |                 |
|  |  Phase 2 (on SIGINT, batch finalize)     |                 |
|  |  +------------------------------------+  |                 |
|  |  | TracebackBuilder                   |  |                 |
|  |  | ClaimBuilder                       |  |                 |
|  |  | AlertBuilder                       |  |                 |
|  |  +------------------------------------+  |                 |
|  +------------------------------------------+                 |
|                                                               |
|  +----------+  +----------+  +----------------------------+   |
|  |FileLogger|  |  Output  |  | Additional Analyzers         |   |
|  |(rotation)|  |(console) |  | HandoffInjection .         |   |
|  +----------+  +----------+  | MultiAgentAnomaly .        |   |
|                              | AuthHeaderRemover .        |   |
|                              | HTTPFilter . SSLFilter ... |   |
|                              +----------------------------+   |
+-------------------------------+-------------------------------+
                                |
                 +--------------+--------------+
                 v                             v
  SQLite (responsibility.db)        JSONL (streaming push)
  structured query . replay         SSE -> frontend real-time
                 |                             |
                 +--------------+--------------+
                                v
+---------------------------------------------------------------+
| Output Layer                                                  |
|                                                               |
| HTTP Server (Hyper 1.0)  .  :7395                            |
| Embedded frontend (rust-embed) . Next.js 16 static export     |
| Live SSE                  .  /api/live/events                |
| Legacy log response       .  /api/events                     |
| REST API                  .  /api/runs/{id}/alerts          |
|                           .  /api/runs/{id}/evidence        |
|                           .  /api/runs/{id}/events          |
|                           .  /api/runs/{id}/snapshots       |
+---------------------------------------------------------------+
```

## 模块导航

```
src/
├── main.rs                     clap derive CLI，9 个子命令路由
├── framework/                  流式数据采集管线
│   ├── runners/                SSL、Process、Stdio、System、Agent、OpenClaw 与 Fake
│   │   ├── outofband.rs        OpenClaw 旁路轨迹读取
│   │   └── fake.rs             合成事件流（测试/性能基准）
│   ├── analyzers/              SSE、HTTP、时间戳、脱敏、检测与日志处理
│   ├── normalize/              事件规范化
│   ├── core/                   Event 类型与时间戳工具
│   └── binary_extractor.rs     include_bytes! 内嵌 BPF 二进制
├── responsibility/             因果分析引擎
│   ├── graph/                  图构建、污点传播、模式匹配与快照
│   ├── identity/               身份解析与并查集
│   ├── classification/         规则、评分与最终裁决（final_decision.rs）
│   ├── scoring/                风险因子与分数融合
│   ├── claims/                 声明、回溯与告警构建
│   ├── evidence/               证据关联、质量与留存
│   ├── provenance/             来源标签、权限包络与 span
│   ├── outofband/              OpenClaw asserted intent
│   ├── observer/               Observer LLM、缓存与提供者
│   ├── persistence/            SQLite schema、写入与只读查询
│   ├── replay/                 回放、消融、敏感性与跨 run 差异
│   ├── judgment/               策略评估与委派追踪
│   ├── runtime/                事件循环与批量终结
│   ├── signals/                实时信号图与快照
│   └── types/                  共享类型
└── server/                     HTTP API 与静态资源
    ├── web.rs                  路由处理与实时 SSE
    ├── assets.rs               rust-embed 前端内嵌
    └── api_types.rs            请求/响应类型
```

## 开发

以下命令从仓库根目录开始；构建前需已有 eBPF 与前端产物（根目录 `make build` 会按顺序生成）。

```bash
cd collector

cargo build              # 调试构建
cargo build --release    # 发布构建 → build/release/mtagentlens
cargo test               # 测试数量以本次输出为准
cargo fmt -- --check     # 格式检查 (edition 2024)
cargo clippy             # Lint
```

`.cargo/config.toml` 将构建目录重定向为 `build/` 以保持项目根目录整洁。

## 附加二进制（Cargo 自动发现）

| 文件 | 用途 |
|------|------|
| `src/bin/replay.rs` | 对已落盘的 `collector.responsibility.db` 重跑权威回放并输出报告 |
| `src/bin/perf_throughput.rs` | 用 FakeRunner 注入合成 SSL 事件测量管道吞吐 |
| `src/bin/covert-channel.rs` | 文件元数据隐写信道演示（协议见 `env/scenarios/fixtures/covert-channel/comm-protocol.md`） |

## 配置

- `../env/config/observer.toml.example` — Observer LLM 配置模板（flat schema）；
  真实配置在 `env/config/vendors/*/observer.toml`（本地、gitignored）

## 相关文档

- [系统架构](../docs/architecture.md)
- [评分引擎设计](../docs/design/scoring-engine.md)
- [SAFI 攻击框架](../docs/materials/safi/README.md)
- [文档索引](../docs/README.md)

## 调用元数据

`trace`、`raw-ssl` 与 `raw-stdio` 在日志输出前挂载 `CallObservationAnalyzer`，`--capture-only` 同样保留该能力。启动服务后可在追踪页查看所选运行，或访问 `GET /api/runs/<run-id>/calls`。接口读取单个 events artifact，最多保留最近 1000 条，不自动合并轮转文件。

支持四种 LLM 响应协议的模型、usage、结束状态与工具名称，以及 stdio/HTTP/SSE 的 MCP JSON-RPC 元数据。工具声明不证明执行；未知值不补零，latency/TTFT 尚未实现可靠配对。详细边界见 [ADR-0018](../docs/adr/0018-agent-protocol-integration.md)。

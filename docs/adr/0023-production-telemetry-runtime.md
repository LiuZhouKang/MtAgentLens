---
status: accepted
date: 2026-11-15
---

# 0023 — 生产级 Telemetry 运行时：增量投影、有界查询与自观测

## Context

2026-11-15 对当前实现的实测（12.5 MB / 19 994 事件的合成 artifact，本仓二进制）：

| 端点 | 冷启动 | 说明 |
|---|---|---|
| `/api/runs/live/sessions` | 1.54 s | 每次请求都 `project_events()` 重扫全文件 |
| `/spans`（无压缩） | 1.9 s / 5.5 MB | 单 session 约 5 000 span |
| 进程 RSS | 246–415 MB | 投影 + 响应克隆叠加 |

根因与边界事实：

- `project_events` 是纯 O(文件) 重建，没有偏移记忆；dashboard 每 5 s 发 6 个请求，并发 reader 各建一份。
- `MAX_BYTES=64 MiB` + `MAX_EVENTS=20_000` 从文件**头部**截断：实时录制超过上限时丢的是**最新**事件，`truncated` 只作为响应字段出现，UI 仍展示错误的"当前状态"。
- `/api/events` 整文件读入内存后返回一个 JSON 数组；`trajectory/inspector` 的 cursor 是数组下标，且投影会从头部 `drain`，同一个 cursor 会跳数据。
- 无响应压缩、无 ETag/304、无 `/metrics`、无连接数上限；hyper `http1::Builder` 未安装 timer，`header_read_timeout` 不生效。
- 现状没有业务鉴权；`MTAGENTLENS_BIND` 可绑非回环，仅打印提示。

同类系统的一手做法（详见 `docs/research/2026-11-15-rust-capture-scale.md`、`2026-11-15-oss-observability-architecture.md`）：DSH session-projection-cache 的 `log leads cache`/`asOfSeq`；Jaeger 的尾部优先查询；SQLite WAL 的单写多读；MLflow/DSH 的 rollup 与虚拟化；OpenTelemetry/Jaeger 的 `/metrics` 自观测。可复用者均为 MIT/Apache-2.0；不引入第二个 daemon、第二套 DTO 或 ClickHouse。

## Decision

### 1. 单写者增量投影 + 不可变快照

- 新增 `TelemetryRuntime`（collector 进程内，单实例）：
  - **tailer** 按 `(st_dev, st_ino, st_size, st_mtime_ns)` 指纹 + byte offset checkpoint 读取 JSONL；只提交完整行；轮转（dev/ino 变化）→ 视为新 artifact，重置 offset 并 sealed 旧投影。
  - **增量 projector** 在单写者线程内消费事件，维护 sessions/exchanges/spans/metrics/inspector 的增量状态；不重新打开/解析历史行。
  - 发布 `ArcSwap<ProjectionSnapshot>`；HTTP 读路径只拿不可变 `Arc`，永不读 JSONL、永不加锁等待投影。
  - 冷启动：首次请求前由 server 启动线程预热（也可 `--server` 启动即预热）；冷启动期间的请求得到明确的 `warming` 状态而不是 1.5 s 阻塞（`Retry-After`/`diagnostics.warming=true`）。
  - 拓扑变化（新 root/进程）只在**新事件**上影响后续归属；不回溯改写已发布快照。若确需回溯，重建只发生在启动或 rotation。
- **尾部窗口语义**：`MAX_EVENTS`/`MAX_BYTES` 改为**保留最近 N 条/N 字节**的滑动窗口（ring），并设置 `diagnostics.window_truncated=true` + 明确 `window_start_ns`；禁止再从头部截断。
- **持久化**：同一 run 的 SQLite（单 schema，ADR-0005）保存 checkpoint + session/span/trajectory rollup 表；服务端/TUI/CLI 跨进程读取同一投影。SQLite 只做持久化与恢复，不取代内存快照。WAL 增长设置上限与 `wal_bytes` 指标；checkpoint starvation 用 reader gap/`CHECKPOINT_RESTART` 处理。

### 2. 有界查询契约（v1 additive）

- `trajectory` / `inspector` / `spans` / `/api/events` 一律有硬上限（默认 8 MiB/响应，超出返回 `413` 或分页，不静默截断）。
- cursor 改为**keyset**：`trajectory` 用 `(timestamp_ns,row_id)`，`inspector` 用 `(seq)`，`spans` 用 `(start_time_ns,span_id)`；cursor 是不透明字符串。投影淘汰头部不再影响分页正确性。
- `spans` 每 session 上限 5 000（pre-order 截断保留祖先），并新增 `diagnostics.spans_truncated`；前端必须显示截断事实。
- `/api/events` 改为流式（NDJSON/SSE 二选一，默认 streaming chunked），禁止整文件 `Value::Array`。
- JSON 响应 >1 KiB 支持 gzip（已完成初级实现）；静态资源提供预压缩变体与 ETag/304；HTTP 连接安装 timer 与并发上限。
- 多 run 查询：`/api/runs` 索引包含 artifact_availability、时间、场景与健康；跨 run sessions 查询只读同一 projection 接口。

### 3. Collector 自观测

- `GET /metrics`（Prometheus text format）：ringbuf 丢包、事件解析错误、analyzers p50/p99、projection replay/lag、cache 命中、HTTP 请求数/延迟、SQLite/WAL bytes、response compression bytes。
- 指标 label cardinality 上限固定；**不得把 run_id/session_id 放 label**。
- `/health` 与 `/ready` 区分：capture 健康、projection 进度、artifact 可读、DB 可写。

### 4. 非回环绑定 fail-closed

- 默认仍只绑 `127.0.0.1`。绑定非回环地址时必须提供 `MTAGENTLENS_AUTH_TOKEN`（Bearer）；否则启动失败并给出可执行错误，不允许"仅打印提示"。
- 威胁模型与安全文档同步；token 只从环境/文件读，不落日志。

## Consequences

- `telemetry/cache.rs` 的进程级缓存是过渡实现；稳定收敛为 `TelemetryRuntime`（同一语义：删除缓存永远安全）。
- `projection.rs` 需要拆成 `ingest`（增量）与 `snapshot`（物化）两层；现有 batch 函数保留为 fixture/回归 oracle。
- 性能目标（M2 Mac / 本机 Linux，单二进制）：1 GB artifact 冷投影 ≤ 5 s；热读 p95 ≤ 20 ms；RSS ≤ 250 MB；无界 WAL 告警。
- 仍需 ADR：HTTP/2/gRPC（0024）、WAM/CERS（0025）、OTLP 导出（0026）。

## Confirmation

- `cargo test` 新增：tailer 半行/轮转/回退、增量与 batch 投影对同一 fixture 的 **等价性**、keyset 分页不重不漏、`MAX_EVENTS` 尾部窗口、压缩 round-trip、非回环无 token 启动失败。
- 基准脚本 `scripts/bench-telemetry.sh`：12.5 MB / 200 MB / 1 GB 三档，记录 cold、warm p50/p95/p99、RSS、gzip 大小；数字写入 `docs/verification/`。
- `/metrics` 契约测试：必需指标存在、label 白名单、run/session 不进 label。
- 每个有界字段都有 UI 可见的截断/窗口提示；任何未知仍为 null/`—`。

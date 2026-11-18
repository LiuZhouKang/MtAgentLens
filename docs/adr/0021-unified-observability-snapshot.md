---
status: superseded
date: 2026-11-10
superseded_by: 0022
---
> **Superseded (observation snapshot portion):** the `/api/observability` snapshot/product contract is superseded by [ADR-0022](0022-unified-telemetry-and-investigation.md). The TLS/Agent capability evidence in this record remains valid.

# 0021 — 单一观测快照，双端呈现（Web + 终端）

## Context

到本轮为止，MtAgentLens 已有多条事实与能力：TLS 多策略捕获（ADR-0020）、协议调用观测（ADR-0018）、Agent 目录（ADR-0019）、责任分析、SQLite 与 Web API。Web 页面、终端工具、文档和 API 各自可以拼装这些事实，但一旦各写一套，就会重新制造“多套系统”：字段漂移、能力状态不一致、证据边界被不同界面各自解释。

目标不是再加一个页面，而是给 Web 与终端一个**唯一的数据模型**，让“捕获能力、Agent 覆盖、调用观测、证据层”在同一张快照里被一致呈现；同时不复制原始载荷、不引入第二个 daemon、不让终端工具绕过 API。

## Options

1. Web 与终端各自调用多个 API 再拼装：字段与空态容易分叉，新增能力要改多处。
2. 终端直接读 SQLite/JSONL：绕过 API 的边界与脱敏，制造第二套读取路径。
3. 一个版本化快照 API，Web 与终端只消费它：实现一次、测试一次、两处呈现。

采用第 3 项。

## Outcome

### 契约

`GET /api/observability` 返回 `mtagentlens.observability/v1`：

- `runtime`：`health`、`uptime_seconds`、`active_run`、`events_artifact`；
- `capture`：TLS 策略列表（`verified/available/candidate/unavailable/planned`、机制、证据、适用范围、限制）、stdio 机制与限制、已支持协议族；
- `agents`：Agent 目录的紧凑卡片（runtime、TLS 路径、证据、协议、工具数、限制数），来源仍是 `profiles.json`；
- `calls`：当前 live artifact 的有界调用观测摘要（总数、保留/遗漏、尾行/进程事实截断、按协议/状态/Agent 计数、最近 50 条元数据）；
- `activity`：同一 artifact 的有界行为视图——进程生命周期、文件写入/读取、网络目标、HTTP 消息、协议调用，以及按 Agent 的汇总与统一时间线；每条时间线带 `layer`，且只报**保守下界**：进程/文件/网络当前为 L0（访问/连接事实，不升级为 L5 成功返回），HTTP/LLM 为 L1 内容见证，MCP 为 L2 候选；L3 提议、L4 派发、L5 系统调用接受、L6 独立影响不由此面板自动声明。`detail` 只含路径/主机/模型/工具名摘要，不复制正文或参数；
- `research`：L0–L6 证据层及其“能支持/不能支持”。

快照在 `collector/src/observability.rs` 定义一次，服务端 `server/observability.rs` 构造，终端 `tui.rs` 反序列化后渲染。快照只含元数据；不读正文、不返回 artifact 绝对路径。

### 双端

- Web：`/observability` 使用同一个快照，以 `activity` 的行为时间线为主视图，配合 `/api/live/events` 的实时事件作为补充，不另造指标。
- 终端：`mtagentlens top --port <port> [--once] [--interval N]` 通过本机 HTTP 读取同一快照，使用 ratatui/crossterm 渲染；不打开 eBPF、不读数据库、不需要 root。
- 失败语义：无 artifact 时 `calls.available=false` 且空态明确；快照读取失败时终端显示错误并重试，Web 保留旧快照并标记 stale；不把“无数据”显示成“零风险”。

### 边界

- `calls` 来自单个 live events artifact，可能追加多次采集；接口不声称与数据库 run 严格一一对应。
- 最近 50 条仅用于呈现；完整调用查询仍走 `/api/runs/:id/calls`（1000 条、64 MiB 上限）。
- 终端与 Web 都是只读消费面；不新增采集 hook、数据库表、外部发送或第二个事件模型。
- live 调用/行为摘要每次请求重新读取有界 artifact；面向本机约 2s 刷新的面板，不是高频外部轮询接口。
- `activity` 是**观察事实**，不是因果或伤害结论：进程/文件/网络是 L0/L5 事实，HTTP/LLM 是 L1 明文，MCP 是 L2 候选；不能据此声称“工具已执行”或“行为有害”（该边界由 L6/独立验证承担）。
- TLS/Agent 状态是能力描述与已验证范围，不是产品认证；`planned` 能力不会被呈现为可用。

## Confirmation

- `cargo test --lib server::observability`：schema、15 个 Agent、TLS verified、空 calls、调用计数/Agent 提示、无本机路径。
- `cargo test --bin mtagentlens tui::`：TestBackend 在 80x24 下不 panic，Overview/Activity/Agents/Calls 包含行为、层与 Agent；交互 smoke 验证 q/Ctrl-C 恢复终端。
- 本机 smoke：`trace --system --server` + `top --once` 读取同一快照；`/api/observability` JSON 字段与 DTO 一致。
- 前端：`/observability` 解析、空态、错误、e2e；`npm run build`。
- `./scripts/verify.sh` 全绿，预算不上调。
- 终端/网页均不代表产品实机认证；真实流量证据仍以对应 ADR 的验证记录为准。

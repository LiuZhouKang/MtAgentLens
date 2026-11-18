---
status: accepted
date: 2026-11-15
---

# 0028 — 退役 legacy `/api/observability` 快照（parity 记录）

## Context

- ADR-0021 的“统一观测快照”产品契约已被 [ADR-0022](0022-unified-telemetry-and-investigation.md)
  取代：telemetry 平面改为 `mtagentlens.telemetry/v1`（run-scoped sessions/trajectory/stats/spans），
  L0–L6 从产品 UI/TUI 移除。
- 自 2026-11-12 起 `/observability` 页面已 302 → `/sessions?run=live`，导航不再暴露；
  前端旧页面/组件/测试已由 P24 删除（task-29），后端 `/api/observability` 无消费者。
- 用户于 2026-11-15 明确批准清理：先写 parity 映射，再退役端点与两个旧模块。
- 本次不删除任何数据库表、artifact、run 目录；只删除代码与文档中的 legacy 展示路径。

## Decision

1. 删除 `GET /api/observability` 端点、`collector/src/observability.rs`（DTO）与
   `collector/src/server/observability.rs`（构造器），并从 `lib.rs`/`server/mod.rs` 移除模块声明。
2. 保留 `GET /observability` → `302 Location: /sessions?run=live`（无页面实现）。
3. 旧快照的**数据类**由现有端点覆盖（下表）；无法逐字映射的字段在 §“显式退役”列出，
   不静默丢弃、也不为它们保留第二套 DTO。
4. 不新增第二数据模型、不新增端点、不改 DB/schema。

## Parity 映射（旧字段类 → 当前来源）

| 旧快照类/字段 | 当前来源 | 说明 |
|---|---|---|
| `runtime.health` | `GET /api/status.runtime.health`（+ `/health`、`/ready`） | `ready/starting/degraded/unknown` 与 projection warming 分离 |
| `runtime.uptime_seconds` | `GET /metrics` → `mtl_process_uptime_seconds` | 非 JSON 字段；UI 旧页已删，无消费者 |
| `runtime.active_run` / `events_artifact` | `GET /api/runs/active`、`/api/status.artifacts{events,source}`、`/api/status.projection` | artifact 可用性显式化，warming 不再是 0 |
| `capture.protocols` / `capture.stdio.status` / `capture.tls[].id,status` | `GET /api/status.capture` | 能力状态一等公民 |
| `capture.tls[].mechanism/evidence/applies_to/limits`、`capture.stdio.mechanism/limits` | `GET /api/agents/catalog` 的 `profiles[].capture`、`limits`、`sources`（+ ADR-0020 文档） | 旧字段是静态文档副本；未逐字重发（见“显式退役”） |
| `agents.total` / `agents.profiles[].id,display_name,runtime,tls,evidence,protocols,tool_count,limits_count` | `GET /api/status.agents` | 相同字段集 |
| `agents.profiles[].vendor` | `GET /api/agents/catalog.profiles[].vendor` | catalog 是唯一静态能力真源 |
| `calls.available` | `GET /api/runs/:run/calls` 的 HTTP 状态（200 vs `artifact_unavailable` 404/503） | 不再用布尔字段伪装可用性 |
| `calls.total/retained/omitted/incomplete_tail` | `calls.total_observations`、`omitted_observations`、`incomplete_tail` | 字段改名，语义一致 |
| `calls.process_facts_truncated` | `calls.process_facts_truncated`（仅 true 时出现） | 同一语义 |
| `calls.recent[]`（id/timestamp/pid/comm/protocol/status/model/tool_names/agent） | `GET /api/runs/:run/calls.observations[]` | observation 行含 id/timestamp_ns/pid/comm/source/observation/agent；`recent` 只是 50 行截断视图，消费方可自行截断 |
| `calls.by_protocol/by_status/by_agent` | 从 `/api/runs/:run/calls.observations[]` 按 `observation.protocol/status`、`agent.id` 归约；per-session 汇总见 `/sessions` 与 `/stats` | 纯聚合，无新事实；不再由服务端提供第二份聚合计数 |
| `activity.counts.processes/files/network` | `GET /api/runs/:run/sessions[].processes/files/network` + `GET /api/status.activity` | 同一投影的计数 |
| `activity.counts.llm_calls` | `sessions[].requests` / `stats.requests` | LLM 请求计数 |
| `activity.counts.mcp_calls` / `http_messages` | `/api/runs/:run/calls`（按 protocol 过滤）+ `/api/runs/:run/events`（原始 http_parser/stdio 事件） | 派生；无独立 HTTP 计数端点 |
| `activity.processes[]`（pid/ppid/comm/exe/start_time_ns/agent） | `GET /api/runs/:run/sessions/:id/spans` 的 process spans（`process.pid`、`process.executable.name`、start、`mtl.agent.*`、`mtl.link.basis`）；`ppid`/`exe` 精确值来自 `GET /api/runs/:run/events` 的 process EXEC 原始事件 | 结构化视图 + 原始见证双路径 |
| `activity.agents[]`（per-agent process/llm/mcp/tool/file/network 计数、last_seen） | `sessions`/`stats`/`trajectory`/`spans` 按 session→agent 归约 | 派生；旧页已删除，无消费者 |
| `activity.timeline[]`（kind/layer/agent/title/detail/outcome） | `GET /api/runs/:run/sessions/:id/trajectory`（kind/title/status/detail/provenance/timestamps）+ `/spans` | `layer` 字段按设计退役（见下） |
| `activity.scanned_events/truncated` | `GET /api/status.activity.truncated/window_truncated` + 各端点 `diagnostics`（`window_truncated`/`truncated`） | 有界窗口语义已明确 |
| effects（file/network） | `/spans` 的 effect spans（`mtl.effect.kind/outcome`、`mtl.link.basis`）+ `/trajectory` effect 行 + `/events` 原始事件 | 证据链完整 |
| `artifact-only` 可用性（无 live run 时仍返回静态能力） | `GET /api/status`（无 artifact 时 activity 为 null/0 且 artifacts.events=false）+ `GET /api/agents/catalog` | 不再 404；不用空列表伪装未知 |
| `generated_at_ns` | 由消费方记录请求时间；端点响应自身不含生成时间 | 旧页删除后无消费者 |
| `research.layers[L0..L6]` | **无替代，显式退役** | 见下 |

### 显式退役（无替代，不是静默丢弃）

以下字段**没有**逐字替代；它们是产品契约主动移除的内容，且当前无消费者（旧 Web 页已删，
TUI 只用 `/api/status` + sessions，后端测试不引用旧快照）：

1. `research.layers` / `ActivityEvent.layer`（L0–L6）：ADR-0022 与 spec §2 明确从产品
   UI/TUI 移除；L0–L6 不是科学标准，也不进入 Investigation 口径。不得以任何新端点复活。
2. `capture.tls[].mechanism/evidence/applies_to/limits` 与 `capture.stdio.mechanism/limits`
   的逐字 prose：属于静态文档副本，现由 `/api/agents/catalog` + ADR-0020 承载；不承诺逐字一致。
3. `runtime.uptime_seconds`：仅 `/metrics` 有等价 gauge，无 JSON 字段；旧页删除后无消费者。
4. `generated_at_ns`、`calls.recent` 的 50 行展示截断、`activity.timeline` 的 200 行展示截断：
   展示层参数，不再由 API 固化；消费方可按 `limit`/分页自行决定。

**Non-claims**：该快照从不认证 provider/agent/session，也不证明工具执行、授权、合法性、
危害或独立影响；退役不改变任何证据等级或研究结论。

## Consequences

- 删除文件：`collector/src/observability.rs`、`collector/src/server/observability.rs`；
  移除 `lib.rs`/`server/mod.rs` 模块声明、`web.rs` 路由与 import、demo 脚本 legacy 行。
- `/observability` 302 保留；`/api/observability` 改为静态资源 catch-all → 404。
- `docs/capabilities.json` 的 `observability_snapshot` 改为 retired 记录 + 映射指针；
  README/architecture 删除“parity 窗口保留”措辞。
- 不删除旧数据库表/artifact/run 目录；历史数据仍可通过 `/api/runs/*` 只读访问。

## Confirmation

- `collector/src/server/web.rs` 测试：`/api/observability` → 404；
  `/observability` → 302 `Location: /sessions?run=live`；`/api/status` 含
  capture/agents/activity/projection/artifacts/runtime；`/api/runs/:run/calls` 含
  total/omitted/incomplete_tail/process_facts_truncated 与 observations；
  sessions 含 processes/files/network/requests；源码扫描无 `observability` 旧模块引用。
- gate：`cargo fmt -- --check`、`cargo test`（full）、`cargo test --bin mtagentlens`、
  clippy ≤99；`rg -n "api/observability|mod observability|serve_observability" collector/src`
  除本 ADR/文档外无命中。
- 运维证据：本机 collector 上 `GET /api/observability` = 404、`GET /observability` = 302，
  `/api/status` 200 且字段齐全。

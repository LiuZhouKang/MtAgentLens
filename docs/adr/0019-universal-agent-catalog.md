---
status: accepted
date: 2026-11-10
---

# 0019 — 通用 Agent 目录与调用上下文：一份数据、一条解析链

## Context

ADR-0018 把 Anthropic Messages、OpenAI Chat/Responses、Gemini 与 MCP 接入了同一条采集与分析链，但“支持哪些 Agent 产品”仍然散落在 `-c` 进程名、OpenClaw 带外开关、README 表格和人工经验里。结果是：

- 每加一个产品都容易滑向一条新管线或一个新的特判分支；
- 同一个 `node`/`python` 进程无法说明它属于哪个 Agent，界面只能显示 `comm`；
- 已知盲区（BoringSSL、rustls、Go `crypto/tls`、容器 PID 命名空间）没有和具体产品绑定，容易被误读为“已支持”。

本轮要求是“通用、方便扩展、单一系统”。因此需要把 Agent 产品知识集中成一份可审阅的数据，并让调用观测在不新增采集 hook、不新增 daemon、不改数据库 schema 的前提下获得一个有出处的 Agent 提示。

## Options

1. **按产品写模块/管线**：每个 Agent 一份解析与展示逻辑。重复、不可维护，且会制造多套事实来源。
2. **只靠 `comm`/`-c` 过滤**：Claude Code、OpenClaw、Gemini CLI 的共享运行时都是 `node`，无法区分；把 `-c` 当身份还会把配置误当证据。
3. **静态目录 + 读取时祖先解析**：一份内嵌 JSON 描述产品安装族、传输/协议/工具方言与限制；调用 API 在读取 artifact 时用既有 process `EXEC` 事实按 `pid → ppid` 解析，输出带依据的提示；未知保持未知。

采用第 3 项。目录是文档化数据，不是认证；解析是推断，不是身份升级。

## Outcome

### 目录

`collector/src/framework/agents/profiles.json` 是唯一的产品知识来源，schema 为 `mtagentlens.agent-profiles/v1`。每项包含：

- `id`、`display_name`、`vendor`、`runtime`；
- `capture`：TLS 路径（`openssl_uprobe` / `blind_boring_ssl` / `blind_rustls` / `blind_go_tls` / 未知），以及 stdio MCP / plain HTTP / 带外来源的 `candidate|documented|unsupported|unknown` 状态；
- `protocols`：复用既有 `CallProtocol` 枚举，不引入第二套协议词汇；
- `tool_dialect` 与 `tools`：工具名方言的稳定标识与名称目录；名称是语义标签，不证明派发、执行或授权；
- `match`：保守规则，只允许 `exe_basename`、`exe_path_contains`、`comm`、`argv_contains`；
- `evidence`：`documented` / `protocol_regression` / `product_run_verified` / `unknown`；
- `limits`、`sources`。

校验在加载时执行：schema 固定、id 唯一且为小写标识符、必须有非空限制、协议必须属于既有枚举、documented 产品至少声明一个协议族、**通用解释器 comm（`node`、`python3`、`bun` 等）不得作为匹配规则**。匹配规则可以为空：VS Code 扩展这类没有独立产品进程的条目只作目录说明，永远不由进程事实归因。新增一个产品 = 新增一个 JSON 条目 + 聚焦测试，不新增 Rust 模块。

### 解析

`ProcessTable` 只消费 artifact 中已有的 `source=process`、`event∈{EXEC,PROCESS_SNAPSHOT}` 事实：`pid`、`ppid`、`comm`、`filename`、`full_command`、`start_time_ns`。解析顺序：

1. 事件自身进程的 executable/argv；
2. 事件自身 `comm`（记录里或事件里）；
3. 祖先链（最近优先，最多 8 跳，环检测）。

PID 可复用，因此每条事实只在 `start_time_ns <= 观测时间` 时才能解释该行；解析在整段 artifact 读完后进行，后出现的进程启动不能回头解释更早的行。缺少 `start_time_ns` 的旧生产者事实以事件观测时间作为保守下界，晚于该行的事实同样不得解释它。祖先还必须不晚于其子进程启动；每跳都收紧这个上界，避免把复用 PID 的新一代及其祖先当成旧一行的祖先。同一 `pid + start_time` 的 `PROCESS_SNAPSHOT` 与 `EXEC` 合并，信息更少的事实不得遮蔽更丰富的 EXEC；但 `execve` 不改变内核 start_time，所以同一 `pid + start_time` 也可能是 re-exec 后的新镜像，此时按 `observed_at` 保留并选择该行时刻实际存在的镜像，不能把新镜像误并进旧镜像。表有全局与每 PID 上限，超限置 `truncated` 并通过快照字段暴露，不静默成功。

输出 `AgentRef { id, display_name, basis, depth }`，`basis ∈ {own_exec, own_comm, ancestor_exec, ancestor_comm, event_comm}`。**没有任何匹配时字段完全省略**，前端显示“未知 Agent”，不根据模型名、域名、文件名或时间接近猜测。

### 接口

- `GET /api/runs/:id/calls`：row 增加可选 `agent`；未匹配时字段不存在，既有 `mtagentlens.calls/v1` 的其他字段不变（附加字段，不升版本、不改 golden）。进程事实表被全局/每 PID 上限截断时，快照额外带 `process_facts_truncated: true`（未截断时字段省略，golden 不变），前端据此提示 Agent 提示可能缺失。
- `GET /api/agents/catalog`：`mtagentlens.agent-catalog/v1`，只返回静态目录（含限制与来源），不含任何进程、路径、凭据或载荷。
- 前端调用面板显示 Agent 与依据，并支持按 Agent 过滤；导出视图携带同一个提示，未知导出为 `null`。

### 明确不做

- 不做产品认证、不把 `agent.id` 当授权主体、不把协议形状当产品身份；
- 不新增采集 hook、daemon、Aya 依赖、数据库表或外部发送；
- 不从模型名、hostname、payload 文件名、trace header 推断 Agent；
- 不迁移 agtap 的 TUI、OTLP/Prometheus、正文落盘与请求/响应配对；这些仍按 ADR-0018 的准入条件逐项验收。

## Consequences

- Agent 覆盖面成为可审阅的数据与文档，而不是散落的代码分支；新增产品不会制造第二套系统。
- 归因能力受限于已有 OS 事实：采集开始前已存在的祖先、跨 PID 命名空间（容器）、被清理的进程表、伪造的 `filename`/`argv` 都会让提示缺失或错误；`basis` 与 `depth` 让读者知道结论强度。
- 进程 probe 按 `comm` 过滤；Node/Bun 安装的 `comm` 是 `node`，因此需要把运行时 comm 加入过滤（`-c node,openclaw` 或 `MTAGENTLENS_AGENT_COMMS`），否则既没有 EXEC 事实可用于解析，也不会命中该运行时。目录与矩阵必须把这条写成使用条件，而不是默认成立。
- 目录中的产品列表**不代表**每个产品版本都已实机验证；`evidence` 与 `limits` 必须如实维护，研究矩阵（`docs/research/agent-observability-matrix.md`）给出逐项边界。
- `full_command` 仅在内存中参与匹配，不进入 API 响应；它仍可能含敏感参数，因此不得写入日志或派生导出。

## Confirmation

- `cargo test --lib agents`：目录校验、通用 comm 拒绝、自有/祖先匹配、深度上限、环、PID 复用、未知保持未知。
- `cargo test --lib server::calls`：row 的 `agent` 解析、未知时字段省略、后出现的进程不解释更早的行、共享 golden 不变。
- `cargo test --lib server::agents`：catalog schema 与“不含本机路径”断言。
- 前端 vitest：解析/过滤/导出/组件渲染。
- `./scripts/verify.sh` 全绿，预算不上调。
- 产品实机、内核加载、浏览器交互与科研数据仍需分别取证；目录与协议回归不等于产品认证。

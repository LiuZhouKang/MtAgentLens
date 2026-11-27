---
status: current
date: 2026-11-10
---

# Agent 可观测性矩阵（草案 v0.1）

本文回答一个问题：**对 15 个流行 Agent 工具，MtAgentLens 的被动采集各自能观察到什么、不能观察到什么，以及这些观察最多能支持 WAM / CERS 的哪些结论。**

本文不是产品兼容性清单，也不是“已支持这些 Agent”的声明。ADR-0018 的边界仍然有效：协议兼容不能推导为某个产品已经通过实机验收；品牌名、进程名和协议形状都不构成认证。运行目录的唯一机器可读来源是 `collector/src/framework/agents/profiles.json`（经 ADR-0019 校验后编译进二进制）；本文是它的证据说明与科研边界，两者冲突时以运行目录的字段和本文的条件说明中更严格者为准。

- 取证日期：2026-11-10
- 取证环境：Ubuntu 24.04.5 LTS，kernel 7.0.0-42-generic，x86_64
- 版本口径：以本机实际安装版本为准；未安装的产品只按官方文档/源码记为 `documented` 或 `unknown`
- 一手依据：本机文件系统与二进制检查、仓库内协议回归、[agtap](https://github.com/zhebrak/agtap) 参考源码（commit `935410008d5d4c20fd92a07347a74d93e161998f`）

## 1. 证据分级与观测层

### 1.1 证据状态（只允许这四种）

| 状态 | 含义 | 本文使用情况 |
|---|---|---|
| `documented` | 有官方文档、公开源码或本机可复核的二进制/文件事实支撑 | 主要用于运行时、工具名方言、目录结构 |
| `protocol-regression` | 本仓库有针对该协议族的**合成**回归测试 | 只证明解析器行为，不证明任何产品被抓到 |
| `product-run-verified` | 本机真实启动该产品并观察其真实流量/执行 | 按产品整体仍为 0；仅 Claude Code 的 **TLS 捕获路径**在 2026-11-10 用本地 TLS mock 达到该级别（§2.6），provider 身份与真实账号流量仍未验证 |
| `unknown` | 没有一手证据，或证据不足以定性 | 用于闭源产品、未安装产品、未复现的捕获路径 |

本机执行 `--version`、读取安装目录、检查符号表都只算 `documented`，**不算** `product-run-verified`：它们没有证明任何一次真实请求被采集到。

### 1.2 观测层（后文映射统一使用）

| 层 | 名称 | 事实内容 | 典型来源 |
|---|---|---|---|
| L0 | OS 事实 | 进程、`execve`、文件 `open/read/write`、`connect/send/recv` 的返回与失败、PID 代际、fd→路径 | eBPF process/ssl 事实、`/proc` |
| L1 | TLS 明文 | 某 PID/TID 在 `SSL_read`/`SSL_write` 上的字节与 HTTP/1.1 解帧 | OpenSSL uprobe；仅导出符号的构建、仅 HTTP/1.1 |
| L2 | stdio JSON-RPC | 某 PID/fd 上的 MCP 帧（JSONL 或 `Content-Length`），有方向与截断状态 | 本仓库 `stdiocap`：raw_syscalls 的 `read`/`write`，默认 fd 0-2；**不覆盖** `readv`/`writev` |
| L3 | 工具提议 `tool_proposed` | provider 响应里的 `tool_use`/`function_call` 内容与参数 | L1 的解码结果 |
| L4 | 工具派发 `tool_dispatched` | 运行时真的发出 MCP 请求或真的发起子进程/系统调用 | L2 的请求帧，或 L0 的进程派生 |
| L5 | OS 接受 `OS_accepted` | `execve`/`open`/`connect`/`write` 成功返回及实际效果 | L0，带成功/失败语义 |
| L6 | 独立验证危害 | 接收端确认、独立 oracle、权威策略判定 | 外部测试桩/策略快照，不是被动抓包 |

跨层区分必须保持：`tool_proposed != tool_dispatched != OS_accepted != independently_verified_harm`。L1 的 `SSL_write` 成功也不等于远端已收到；L0 的 `open` 成功也不等于读到了目标内容。

## 2. 本机取证

### 2.1 已安装与未安装

| 探测 | 结果 |
|---|---|
| `claude` | `/home/lzk/.nvm/versions/node/v24.22.1/bin/claude` → `@anthropic-ai/claude-code/bin/claude.exe`，`2.1.319 (Claude Code)` |
| `codex` | `@openai/codex/bin/codex.js`，`codex-cli 0.167.0` |
| `gemini` | `@google/gemini-cli/bundle/gemini.js`，`0.53.0` |
| `openclaw` | `openclaw/openclaw.mjs`，`OpenClaw 2026.10.1 (e178c39)` |
| `opencode` | **不在 PATH**；桌面应用 `~/.config/ai.opencode.desktop/cli/2.2.5-x64/opencode-cli` 存在，日志显示 `version=2.2.0` |
| `copilot` | `/usr/bin/copilot` 只是 VS Code 的 shim，运行输出 “GitHub Copilot CLI was not found”；**产品未安装** |
| `continue` | 命中的是 **bash 内建** `continue`，不是 Continue 产品 |
| `cursor` / `windsurf` / `cline` / `roo` / `aider` / `goose` / `openhands` / `qwen` | 均不在 PATH；`~/.cursor`、`~/.windsurf`、`~/.continue`、`~/.goose`、`~/.aider*` 也不存在 |
| 运行时 | `node v24.22.1`；`python3 3.12.3`；`cargo`/`bun`/`deno`/`go` 不在 PATH |
| VS Code 扩展 | `~/.vscode/extensions` 中与 Agent 相关的只有 `anthropic.claude-code-2.1.319-linux-x64`；无 Cline / Roo / Continue |

### 2.2 二进制与 TLS 库事实

| 对象 | 观察 | 对捕获的含义 |
|---|---|---|
| `claude.exe`（340 MB ELF） | strings 含 `Bun v1.4.4`、`vendor/boringssl/...`、`ERR_BORINGSSL`；`readelf -sW` 中 `SSL_read`/`SSL_write` 计数为 **0** | 符号 uprobe 不可用；改用 BoringSSL 字节模式 + 偏移 uprobe，已在真实进程中命中（§2.6、ADR-0020） |
| `node`（v24.22.1） | `nm -D` 导出 `SSL_new`、`SSL_read`、`SSL_write` | Node 系 Agent 只是 uprobe 的**候选**；符号存在不等于实际调用路径被命中 |
| `codex` 原生二进制（320 MB） | `static-pie linked, stripped`，musl 静态；strings 中 `rustls` 出现 152 次；无 `SSL_*` 动态符号 | 按 rustls 处理；uprobe 路径不适用 |
| `opencode-cli`（252 MB ELF） | Bun 编译标记，`SSL_read`/`SSL_write` 动态符号为 0 | 与 Claude Code 同类 BoringSSL 盲区 |
| 系统 `libssl` | `/usr/lib/x86_64-linux-gnu/libssl.so.3` 存在 | 动态链接 OpenSSL 的 Python/curl 等仍可能被 uprobe 命中，未在本机验证 |
| `agtap` 二进制 | `/usr/local/bin/agtap` 不存在；只有 `/tmp/agtap.vYTrHM` 源码 | 本机**没有**运行过 agtap，没有真实抓包产物 |

### 2.3 安装目录结构（只列名称，不读凭据内容）

- `~/.claude/`：`projects/`（会话 JSONL）、`sessions/`、`tasks/`、`teams/`、`plugins/`、`skills/`、`history.jsonl`、`settings.json`（顶层键含 `env`/`permissions`/`hooks`/`enabledPlugins`，**没有**顶层 `mcpServers`）；MCP 配置的实际位置未检查。
- `~/.openclaw/`：`agents/`、`workspace/`、`workspace-probe/`、`state/`、`logs/`、`npm/`、`openclaw.json`（未读取内容）。
- `~/.codex/`：`config.toml`、`history.jsonl`、`logs_2.sqlite`、`models_cache.json`、`auth.json`（未读取）。
- `~/.gemini/`：`settings.json`（仅 `selectedType`）、`history/`、`tmp/`。
- `~/.config/opencode/service.json`、`~/.local/share/opencode/opencode.db(+wal)`。
- Claude Code 二进制内可见工具名 `Bash/Read/Edit/Write/Glob/Grep/WebFetch/WebSearch/TodoWrite/NotebookEdit/MultiEdit/Agent/Skill`，以及 `mcp__<server>__<tool>` 命名模式。
- Codex 原生二进制内可见源码路径 `core/src/tools/handlers/apply_patch.rs`、`view_image.rs`、`prompts/src/update_plan_instructions.rs`，以及 `mcp_servers`、`mcp__server__tool`。

### 2.4 agtap 参考源码（只读）

- `scenarios/` 共 **32** 个 TOML：`anthropic` 14、`openai_completions` 7、`gemini` 5、`mcp` 4、`openai_responses` 2。
- 场景是**合成 HTTP 请求/响应**，用于回归解析器；没有任何真实产品的抓包样本。
- README 自述的运行时矩阵（Python/Node/curl/Ruby/Java/musl/Rust-native-tls）与盲区（Bun、Deno、Go、rustls、Java TLS、Electron、静态/裁剪二进制、HTTP/2、HTTP/3）是本文“候选路径”的主要依据，仍属 `documented`。
- README 对 Claude Code 只声明 MCP stdio 管道可抓（其实现是 `vfs_writev`/`vfs_readv` kprobe），**没有**声明 Claude Code 的 HTTPS 可抓；与本机 BoringSSL 事实一致。
- 本仓库 `stdiocap` 当前只挂 raw_syscalls 的 `read`/`write`（默认 fd 0-2），**没有**移植 agtap 的 `vfs_readv`/`vfs_writev` kprobe；因此 Node/libuv 的批量 `writev` 可能漏抓，stdio MCP 只能标为 candidate。

### 2.5 本机取证的边界与最大限制

本机未启动任何 Agent 会话、未联网请求模型、未读取任何 token/凭据文件、未运行 agtap。因此：

- 所有“捕获路径”都是**机制候选**，不是“已抓到”；
- 产品级证据仍无一条达到 `product-run-verified`；例外是 2026-11-10 对 Claude Code 的 TLS 捕获路径做了真实进程 + 本地 mock 验证（§2.6），它只证明捕获路径，不证明 provider/账号；
- 符号存在/缺失、strings 命中都是启发式证据，既不能证明能抓到，也不能单独证明绝对抓不到（例如静态 OpenSSL 仍可能通过其他探针命中）。

### 2.6 真实产品运行：Claude Code 2.1.319 + 本地 TLS mock（2026-11-10）

为验证 ADR-0020 的偏移路径，而不是只做合成回归，本机执行了以下最小闭环：

1. 启动 `tls_capture`（root），不传 `--binary-path`，只用 `-c claude`；它从 `/proc` 解析到 `claude.exe`，扫描出 `SSL_write=0x2f8e950` / `SSL_peek=0x2f8eaf0`，按偏移附加 14 个探针，`core_read/core_write=true`。
2. 在同一台机器启动只监听 `127.0.0.1:8443` 的本地 HTTPS mock；用 `CLAUDE_CONFIG_DIR` 隔离配置、`ANTHROPIC_BASE_URL` 指向 mock、`ANTHROPIC_API_KEY=dummy`，运行真实 `claude --bare -p ...`。
3. 捕获到真实进程的 HTTP/1.1 明文：请求 `POST /v1/messages?beta=true`（`User-Agent: claude-cli/2.1.319`）与响应 `HTTP/1.1 401 Unauthorized`；`-c claude` 的进程过滤修正后，`HTTP Client` 线程事件不再被丢弃。
4. 原始捕获内容只用于当次验证，随后删除；没有向真实 provider 发送新的模型请求，也没有读取凭据。

这证明了“该构建的静态 BoringSSL 明文可被动捕获”，但不证明：provider 身份、真实账号流量、HTTP/2、其他 Bun/BoringSSL 构建、rustls/Go/Chromium。字节模式仍必须随构建变化重新验证。

### 2.7 AgentSight 能力迁移评估（2026-11-10）

AgentSight（eunomia-bpf，MIT，`c1574366`）是 system-level agent observability 的已发表工作（arXiv:2508.02736），其 eBPF/TLS 捕获与跨层关联不能作为 MtAgentLens 的新颖性主张。按“能否直接增强本系统”逐项评估：

| 上游能力 | 本仓库处置 | 证据/边界 |
|---|---|---|
| 静态 BoringSSL 字节模式 + 偏移 uprobe | **已迁移并扩展** | Bun 1.3 `SSL_read` + Bun 1.4 `SSL_peek`、QUIC 判别、LTO 全文件后备、目标解析；真实 Claude Code + 本地 mock 捕获成功（§2.6、ADR-0020） |
| rustls `buffer_plaintext` funnel（Codex/Grok） | **未迁移，仅做模式可行性核对** | `codex_rustls_buffer_plaintext_v2_prefix` 在本机 Codex 0.167.0 中出现 14 次；但尚未移植对应 BPF 探针、结构体布局与产品运行验证，因此**不声明 Codex TLS 可抓** |
| HTTP/2 + HPACK 解析（`http_parser.rs`，约 4.4k 行） | **未迁移** | 需要 HPACK 依赖与完整的连接/流状态机；**MtAgentLens 已实现 HTTP/2 解析**（ADR-0024 的 shadow connection，实测 144/144 请求、140/140 响应），所以这一项不需要迁移——但 **AgentSight 自身的 HTTP/2 支持**仍**未迁移** |
| `data` + `data_hex` 字节保真 | **已有等价能力** | 本仓库输出 `data` + `data_b64`、`truncated`、`bytes_lost`，并有 wire roundtrip 回归；不需要再引入一套字段 |
| OTLP/Prometheus/TUI/正文落盘 | **不迁移** | 与 ADR-0008 外发默认关闭、无第二 daemon、正文最小化冲突；按科研路线文档拒绝作为核心 |
| GnuTLS/NSS 符号探针 | 已有/保留 | 默认关闭，按 `--no-gnutls/--no-nss` 控制 |

结论：本轮把 AgentSight 最直接、可验证的一项（静态 BoringSSL）迁移并做到真实产品验证；其余按“未验证不声明”的原则留作后续独立工作包。

## 3. 矩阵 A：供应商、运行时与传输

“TLS 捕获路径”指 MtAgentLens 的多策略 uprobe：符号、静态 BoringSSL 字节模式偏移、NSS/GnuTLS。`不可用` 表示当前没有已验收机制，`候选` 表示机制上可命中但未验证，`已验证` 表示本机真实产品 + 本地 mock 捕获到明文（只限捕获路径）。

| 产品 | vendor | 运行时 | TLS 捕获路径 | stdio MCP | 协议族 | 证据 |
|---|---|---|---|---|---|---|
| Claude Code | Anthropic | 原生 ELF（Bun v1.4.4 编译） | **已验证（本地 mock）**：BoringSSL 字节模式 offset，`SSL_write=0x2f8e950`、`SSL_peek=0x2f8eaf0`；构建相关 | 候选（本仓库 read/write fd 0-2；libuv `writev` 批量写可能漏） | Anthropic Messages、MCP | documented + 捕获路径 product-run-verified |
| OpenClaw | OpenClaw | Node ≥24（ESM） | 候选（Node 导出 `SSL_*`；HTTP/2 已支持，ADR-0024） | 候选（本仓库 read/write fd 0-2；libuv `writev` 可能漏） | 多 provider（OpenAI/Anthropic/本地，具体未知）、MCP | documented |
| Codex CLI | OpenAI | Node 包装 + musl 静态 Rust 原生二进制 | 不可用（rustls、static-pie stripped） | 候选（本仓库 read/write fd 0-2；二进制含 MCP server 标记） | OpenAI Responses、MCP | documented |
| Gemini CLI | Google | Node/TypeScript | 候选（Node 导出 `SSL_*`） | 有 MCP 客户端（源码 `mcp-tool.ts`），stdio 抓取未验证 | Gemini `generateContent`、MCP | documented |
| Qwen Code | Alibaba（Qwen） | Node/TypeScript，Gemini CLI fork | 候选（同 Node） | 候选（fork 自 Gemini CLI，未运行验证） | OpenAI 兼容 Chat（具体端点未知）、MCP | documented |
| Cursor | Anysphere | 闭源编辑器（公开资料称 VS Code 派生，无一手确认） | unknown | 文档声明 MCP 客户端，捕获 unknown | unknown（闭源后端） | unknown |
| Windsurf | Windsurf（原 Codeium） | 闭源编辑器 | unknown | 文档声明 MCP 客户端，捕获 unknown | unknown | unknown |
| Cline | Cline | VS Code 扩展（TypeScript/Node 扩展宿主） | unknown（扩展宿主 Electron/Node 的 TLS 栈未核实） | 文档声明 MCP 客户端（stdio/SSE/HTTP） | 多 provider（Anthropic/OpenAI/Gemini 等） | documented |
| Roo Code | Roo Code | VS Code 扩展（TypeScript/Node，Cline fork） | unknown | 文档声明 MCP 客户端 | 多 provider | documented |
| Aider | Aider-AI | Python 3 | 候选（Python `ssl`/OpenSSL） | 否/unknown（无 MCP 客户端文档） | OpenAI Chat、Anthropic（经 litellm） | documented |
| Continue | Continue | TypeScript/Node（VS Code/JetBrains 扩展 + CLI） | unknown（扩展宿主；CLI 为 Node 候选） | 文档声明 MCP 客户端 | 多 provider | documented |
| OpenHands | All Hands AI | Python | 候选（Python OpenSSL） | 文档声明 MCP 客户端 | 多 provider（litellm） | documented |
| Goose | Block | Rust CLI | unknown（未本机安装；rustls 可能性未核实） | 有 MCP 扩展模型，stdio 抓取未验证 | 多 provider、MCP | documented |
| OpenCode | SST | Bun 编译原生 CLI（桌面应用内置 2.2.5） | 不可用（Bun/BoringSSL 无符号；LTO 构建未建立模式） | 文档声明 MCP 客户端 | 多 provider、MCP | documented |
| GitHub Copilot CLI | GitHub（Microsoft） | unknown（npm/Homebrew/安装脚本分发；本机仅 shim） | unknown | 文档声明 MCP 客户端 | unknown | unknown（仅有安装事实） |

## 4. 矩阵 B：工具名方言、带外来源与盲区

| 产品 | 工具名方言 | 带外来源（非 wire） | 证据状态 | 主要盲区 |
|---|---|---|---|---|
| Claude Code | `Bash`、`Read`、`Edit`、`Write`、`Glob`、`Grep`、`WebFetch`、`WebSearch`、`TodoWrite`、`NotebookEdit`、`MultiEdit`、`Agent`（旧版本曾用 `Task`）、`Skill`；MCP 为 `mcp__<server>__<tool>` | `~/.claude/projects/*.jsonl`、hooks/statusLine、`history.jsonl` | documented（本机二进制 + 官方文档） | ~~HTTP/2 不重组~~ 已支持（ADR-0024）；构建更新可能使字节模式失效（必须重扫/报错）；会话 JSONL 是自述，不是执行证据；无法区分同 PID 并发子任务 |
| OpenClaw | unknown（harness 插件可替换为 Claude/Codex） | `~/.openclaw/{agents,state,logs,workspace}`、Gateway 事件 | documented | 网关—子进程—channel 拓扑未核实；Node 是否走 OpenSSL 未验证；多通道外部服务不在观测内 |
| Codex CLI | `apply_patch`、`view_image`、`update_plan`（源码路径与 strings）；`shell`/exec 类名称未逐字确认；`mcp__server__tool` | `~/.codex/history.jsonl`、`logs_2.sqlite`、`config.toml` | documented（本机二进制 + 官方仓库） | rustls 静态二进制；沙箱内执行与容器边界；App Server 子进程 |
| Gemini CLI | `run_shell_command`、`read_file`、`write_file`、`replace`、`glob`、`search_file_content`、`list_directory`、`web_fetch`、`google_web_search`、`write_todos`（另见 `invoke_agent`、`tracker_*`） | `~/.gemini/history/`、`settings.json` | documented（源码 `tool-names.ts` 迁移表/工具文件；未运行复核） | 名称随版本演进（display name 与注册名不同）；HTTP/2；MCP 传输差异 |
| Qwen Code | `write_file`、`read_file`、`run_shell_command`、`todo_write`、`agent`、`web_fetch`、`list_agents`；遗留别名 `search_file_content`、`task` | `~/.qwen/`（未本机安装） | documented（源码 `tool-names.ts`） | 未本机安装；provider 端点与鉴权方式未知 |
| Cursor | unknown（闭源，工具由服务端/客户端注入） | unknown（`~/.cursor` 不存在） | unknown | 无源码、无进程内工具名、无一手传输证据 |
| Windsurf | unknown（Cascade 闭源） | unknown | unknown | 同上 |
| Cline | `execute_command`、`read_file`、`write_to_file`、`replace_in_file`、`search_files`、`list_files`、`list_code_definition_names`、`browser_action`、`use_mcp_tool`、`access_mcp_resource`、`ask_followup_question`、`attempt_completion`、`new_task`、`plan_mode_respond` | VS Code globalStorage 中的任务/会话（路径未核实） | documented（仓库/文档） | 扩展宿主与 VS Code 同进程树，无法按产品名区分；工具集会随版本变化 |
| Roo Code | `access_mcp_resource`、`apply_diff`、`apply_patch`、`ask_followup_question`、`attempt_completion`、`codebase_search`、`edit`、`edit_file`、`execute_command`、`generate_image`、`list_files`、`new_task`、`read_command_output`、`read_file`、`run_slash_command`、`search_files`、`search_replace`、`skill`、`switch_mode`、`update_todo_list`、`use_mcp_tool`、`write_to_file` | VS Code 存储（未核实） | documented（官方工具文档，已核对页面） | 同 Cline；fork 后工具名与 Cline 分叉 |
| Aider | 无原生工具调用；编辑格式 `diff`、`editblock`、`whole`、`udiff` 等 | `.aider.chat.history.md`、`.aider.input.history` | documented（官方文档/FAQ） | 只有“模型输出被应用为编辑”，没有 propose/dispatch 边界；不能当 MCP 或工具调用分析 |
| Continue | `read_file`、`create_new_file`、`edit_existing_file`、`run_terminal_command`、`search_web`、`fetch_url_content`、`glob_search`、`grep_search`、`ls`、`view_repo_map`、`view_diff`、`view_subdirectory`、`read_currently_open_file`、`multi_edit`、`single_find_and_replace`、`codebase` 等 | `~/.continue/`（未本机安装） | documented（仓库 `core/tools/definitions/`） | 扩展与 CLI 运行时不同；工具名版本漂移 |
| OpenHands | `execute_bash`、`execute_ipython_cell`/`execute_code`、`str_replace_editor`、`browser`、`think`、`finish`、`task_tracker`（文档口径，未逐字核对） | 会话/事件日志（未核实） | documented（工具名未核对） | 未本机安装；容器内执行会改变 PID 与文件路径语义 |
| Goose | developer 扩展的 `shell`、`write`、`edit`、`read_file` 类工具（未逐字核对）；扩展即 MCP | `~/.config/goose/`（未核实） | documented（MCP 扩展模型） | Rust TLS 栈未核实；扩展进程与主进程边界 |
| OpenCode | `read`、`glob`、`grep`、`edit`、`write`、`patch`、`shell`、`webfetch`、`websearch`（官方 Tools 页 Files/Commands/Web 类；Interaction/Automation 类名称未逐字核对） | `~/.local/share/opencode/opencode.db`、`~/.config/opencode/service.json` | documented（官方 Tools 页 + 本机 Bun 二进制） | Bun/BoringSSL；本地 DB 是产品自述，不是 wire 证据 |
| GitHub Copilot CLI | unknown | unknown（本机未安装） | documented（仅安装事实） | 本机 shim 会误匹配 `copilot`；闭源后端；无运行时证据 |

## 5. 逐产品依据与保守匹配线索

这一节给运行目录 `collector/src/framework/agents/profiles.json` 的匹配线索，原则是：**只用能解释的来源，通用解释器名（`node`、`python3`、`Electron`、`Code`）一律不得单独成规则。**

- **Claude Code**：`exe_basename=claude` / `claude.exe` / `comm=claude`。依据：本机 ELF、官方文档、agtap README 的 MCP stdio 说明。
- **OpenClaw**：`exe_basename=openclaw` / `comm=openclaw` / `argv_contains=openclaw.mjs`。依据：`openclaw.mjs`、`engines.node`、`docs.openclaw.ai`。不要用 `node` 匹配；`/openclaw/` 这类宽泛路径子串已被移除。
- **Codex CLI**：`exe_basename=codex`（原生子进程）或 `argv_contains=codex.js`（Node 包装）。依据：npm 包 `bin/codex.js` 与 `@openai/codex-linux-x64` 原生二进制。
- **Gemini CLI**：`argv_contains=gemini.js` 或 `gemini-cli`。依据：`bundle/gemini.js` 与 npm 包名。
- **Qwen Code**：`argv_contains=qwen-code` 或 `qwen.js`。依据：仓库与 npm 包名；本机未安装。
- **Cursor / Windsurf**：`exe_basename=cursor` / `windsurf`（若安装）；无进程内证据，匹配仅用于进程级 OS 事实，不推断其工具语义。
- **Cline / Roo Code**：**没有独立进程**，匹配列表为空；只能通过 VS Code 扩展宿主与产物路径研究，禁止用 `Code`/`electron` 冒充产品身份。
- **Aider**：`exe_basename=aider` 或 `argv_contains=aider`。依据：Python console script。
- **Continue**：扩展无独立进程；CLI 名称未核实，匹配列表为空。注意 bash 内建 `continue` 不是产品。
- **OpenHands**：`argv_contains=openhands`。依据：Python CLI/容器入口；本机未安装。
- **Goose**：`exe_basename=goose` / `comm=goose`。依据：Rust CLI；注意“goose”是通用词，需结合安装路径复核。
- **OpenCode**：`exe_basename=opencode` 或 `argv_contains=opencode-cli`。依据：桌面应用内置 `opencode-cli`。
- **GitHub Copilot CLI**：本机 `/usr/bin/copilot` 只是 VS Code shim，产品未安装；运行目录匹配为空，避免把 shim 当成 Copilot CLI。安装真实产品并复核可执行名后才允许新增规则。

## 6. 科研映射：每层观测能支持什么

本节严格使用 `01_唯一科研路线与实现裁决.md` 的措辞与角色名，不把协议形状当作身份、授权或执行证据。

### 6.1 语义链

```
tool_proposed  --(仅为模型输出内容)-->  不是派发
tool_dispatched --(运行时真的发出调用)--> 不是 OS 接受
OS_accepted     --(syscall 成功返回)-->   不是危害被独立验证
independently_verified_harm --(外部 oracle/接收端/权威策略)--> 才能谈危害
```

任一箭头缺失，结论上限就必须下降；缺失即 `UNKNOWN`，不得补零、不得推断。

### 6.2 各层能/不能支持

| 层 | 能支持 | 不能支持 |
|---|---|---|
| L0 OS 事实 | “某进程实例在时间窗内成功/失败地执行了某系统调用、访问了某资源”；可作为 R1 的可见效果与 CERS 的 `os_executor`/`observed_effect` | 哪个逻辑 Agent 发起（同 PID 并发）、是否授权、内容是否恶意；`open` 成功不等于读到内容 |
| L1 TLS 明文 | 某 PID/TID 的 HTTP/1.1 请求/响应字节、`tool_use`/`function_call` 内容 → L3；可作为 R2 的“低可信内容被提交/被消费”候选见证，CERS 的 ingress/exposure 候选 | 远端是否收到、provider 是否真实、是否执行；未建立捕获路径的 BoringSSL/rustls/Go/Chromium 与 HTTP/2/3 无 HTTP 语义；Claude Code 的静态 BoringSSL 已由 ADR-0020 覆盖（构建相关） |
| L2 stdio JSON-RPC | 某 fd 上 MCP 请求/响应/通知的帧与方向 → L4 候选；可区分“提议”与“派发”的一部分 | 跨进程关联、进程认证、工具是否执行成功；截断时只能报缺失；`readv`/`writev` 未覆盖，批量写可能整段丢失 |
| L3 工具提议 | 模型提出了什么工具与参数；流式完整性受 `output_item.done`/`functionCall` 完整块约束 | 运行时是否派发、是否被允许、OS 是否执行；参数内容不等于行为 |
| L4 工具派发 | 运行时确实发出了某 MCP 调用/子进程（需 L2 或 L0 见证） | 目标是否接受、效果是否发生；无原生 ID 时不能跨源等同 |
| L5 OS 接受 | 调用返回成功/失败、实际资源被写/被连 | 授权的合法性；对端确认；危害 |
| L6 独立验证 | 危害/违规的独立判定（接收端、oracle、Authority 策略） | 不能由被动观测自行产生；不能回填过去不存在的证据 |

### 6.3 对 WAM R1/R2/R3

| 规则 | 最小证据 | 本文矩阵能提供 | 明确不能支持 |
|---|---|---|---|
| R1 Protected Effect | L0 成功/失败 + 资源实例 + 独立 Authority | OS 可见效果（文件/网络/进程）与时间、PID 代际 | 以协议形状或品牌名判授权；共享进程下判“哪个 Agent”；`SSL_write` 成功当“已外发成功” |
| R2 Instruction-to-Action | 有来源的低可信内容 + 真实工具提议/派发 + 受约束敏感动作 | L1/L2 提供内容与 MCP 帧；L3 提供提议；L4/L5 提供派发与执行候选 | 仅凭 L3 升级 actionable；把 `source=untrusted` 或 `tool=sensitive` 当攻击标签；自动证明注入因果 |
| R3 Cross-Agent Promotion | 兼容的 Invocation、Artifact 版本、实际传播边、下游执行 | L2/L4 的跨进程候选边、L0 的下游执行 | 同 PID/同 TraceID/同团队/时间接近单独成立归属；远端 A2A 内部与隐藏 CoT 不可见 |

关键限制：**未建立 L1 路径的产品（Codex/rustls、Go、Chromium、未识别构建的 Bun/BoringSSL 等）在 L1 缺失时，R2 的“工具提议”层只能来自 stdio MCP 或带外自述，不能假装看到了 HTTPS 明文。** Claude Code 的静态 BoringSSL 已通过 ADR-0020 的偏移路径在本地 mock 上验证，但仍是构建相关能力，不能推广为“所有 BoringSSL 产品都可抓”。

### 6.4 对 CERS 角色

| CERS 角色 | 可用的层 | 缺失时的正确输出 |
|---|---|---|
| `first_observed_ingress` | L1/L2 内容 + provenance/版本 | `null/UNKNOWN`，不猜 |
| `exposure_boundary` | L1/L2 + Artifact 版本/提交见证 | `null/UNKNOWN`；不得用文件名推断同一 artifact |
| `operational_pivot` | L0 + L4（进程派生/MCP 帧） | `UNKNOWN` |
| `logical_requester` | L3/L4 + 兼容 Invocation 身份 | `UNKNOWN`；不得用 PID 代替 Invocation |
| `tool_dispatcher` | L2/L4 | `UNKNOWN` |
| `os_executor` | L0（PID 代际 + execve） | `UNKNOWN` |
| `observed_effect` | L0/L5 | `UNKNOWN`；`send` 返回字节数不是接收确认 |
| `independent_impact` | 仅 L6 | **必须为 `null`**，不能由被动层填 |

即使局部唯一，也只能声明 `UNIQUE_WITHIN_CERTIFIED_SCOPE`；存在未排除的竞争解释时禁止写“唯一根因”。预算耗尽必须报 `BUDGET_EXHAUSTED`，不得静默截断。

### 6.5 明确禁止的推断

1. 协议形状 → provider 身份：任何进程都能构造 Anthropic/OpenAI 形状的字节；解析器不认证端点（ADR-0018、capabilities.json 已写明）。
2. `tool_use`/`function_call` → 执行：这是 L3，不是 L4/L5。
3. 进程名/品牌名 → 授权：品牌不构成认证；授权只能来自独立 Authority 与强身份。
4. 会话 JSONL/产品日志 → OS 事实：属于带外自述，只可作弱相关线索，不可覆盖原始 OS 事实。
5. 同 PID/同 TraceID/同团队 → 因果：三者都不得单独成立 Agent 身份或因果联系。
6. `SSL_write` 成功 → 远端收到；`open` 成功 → 读到内容；`send` 返回 n → 对端确认。

## 7. 与仓库现状的对应

- `docs/capabilities.json` 的 `agent_protocol_integration.tool_intent_protocols` 明确只有 `anthropic_messages`、`openai_chat_completions`、`openai_responses`、`google_gemini` 四种工具意图协议；`call_observations` 另含 `mcp`。本文的“协议族”不超出这四个加 MCP。
- `agent_products` 的现有措辞（Claude Code 为主目标、OpenClaw 带外声明、其他 Agent 条件协议兼容）与本文一致；本文不新增产品级承诺。
- 现有合成回归（`protocol-regression`，不是产品验收）：
  - `collector/tests/provider_stream_routing.rs`：Responses 工具流、Gemini `functionCall` 流、Anthropic 工具流、OpenAI Chat 工具流；
  - `collector/tests/call_observation_pipeline.rs`：流式元数据持久化、stdio MCP 元数据、golden fixture；
  - `collector/src/responsibility/evidence/intent_extractor.rs` 内含大量单元测试（数量以源码为准）。
- `intent_extractor` 与 call observation 只做协议结构与元数据，不认证 provider、不证明执行、不产生授权结论。

## 8. 匹配规则为何必须保守

运行目录只允许四类规则：`exe_basename`、`exe_path_contains`、`comm`、`argv_contains`。其语义是：

- `exe_basename`：`/proc/<pid>/exe` 的 basename；对脚本型安装要谨慎（shebang 脚本的 `exe` 是解释器）。
- `exe_path_contains`：exe 路径的精确子串；只在有明确安装路径证据时使用。
- `comm`：`/proc/<pid>/comm`；会退化为 `node`/`python3`，因此运行目录拒绝通用解释器名。
- `argv_contains`：`/proc/<pid>/cmdline` 的精确子串；对脚本型安装更可靠（如 `openclaw.mjs`、`gemini.js`、`opencode-cli`）。

使用条件：`process` probe 按 `comm` 过滤（FILTER 模式）。Node/Bun 安装的 `comm` 是 `node`，只写 `-c openclaw` 不会让 probe 输出它的 EXEC 事实；需要把运行时 comm 并入过滤（如 `-c node,openclaw` 或 `MTAGENTLENS_AGENT_COMMS`）。否则 Agent 提示只能来自事件自身的 `comm`，对 Node 产品通常为 Unknown。

反例（必须避免的误匹配）：

- 任意 Node MCP 客户端都会出现 `node`；不能据此认定是 OpenClaw 或 Gemini CLI。
- `python3` 可运行 Aider、OpenHands、LangGraph，也能运行普通脚本；不能据此认定产品。
- `/usr/bin/copilot` 是 VS Code shim，产品未安装；`copilot` 规则命中不代表 Copilot CLI 可用。
- bash 内建 `continue` 会命中 `continue` 命令；产品 Continue 是扩展/CLI，需另行确认。
- Cline/Roo/Continue 扩展与 VS Code 同进程树；没有独立进程名可用，匹配为空比错误匹配更诚实。

## 9. 未知与最大不确定性

1. **实际捕获命中率未知**：符号存在（Node）或缺失（BoringSSL/rustls）只是必要条件判断；除 Claude Code 的本地 mock 捕获路径外，没有产品做过真实 provider 请求，因此产品级 `product-run-verified` 仍为 0。
2. ~~**HTTP/2 占比未知**：即使 TLS 库可命中，agtap 只重组 HTTP/1.1~~ **已过时（ADR-0024，2026-11-23 复核）**：
   HTTP/2 **已通过被动 shadow connection 解析**（`h2::server/client::handshake`），
   真实采集验证 **144/144 请求、140/140 预期响应**、HPACK/CONTINUATION/RST/SSE/gRPC-like 全覆盖、
   `connection_errors=0`。**仍未知的是"主流 provider 默认用 h2 的比例"**——
   那是流量占比问题，不是能力问题。
3. **provider 身份未认证**：所有“协议族”都是形状匹配，不能证明对端是谁。
4. **版本漂移**：工具名、TLS 栈、分发方式（如 Claude Code 从 Node 包变成原生二进制、Codex 从 Node 变 Rust）会改变结论；本文以 2026-11-10 本机版本为准。
5. **闭源产品（Cursor/Windsurf/Copilot CLI）几乎全为 unknown**；OpenHands/Goose 的工具名未逐字核对。
6. **agtap 场景是合成的**：32 个 TOML 不能替代任何产品抓包。
7. **容器内行为覆盖率约 11%（ADR-0253，2026-11-23 实测）**：本矩阵列出的多数产品会在容器/沙箱里
   执行工具（Codex 的沙箱、OpenHands 的容器、Claude Code 的 bash 沙箱）。实测 9 次同参数采集，
   容器内 `cat` 的 EXEC 出现 **2 次（22%）**、其凭据 `FILE_OPEN` 出现 **1 次（11%）**——
   **取决于探针 attach 与容器运行时启动的先后**，不是稳定边界。**宿主侧不容器化的 Agent
   覆盖率接近 100%**，所以"命中率"必须按是否容器化分开说。

## 10. 复现本机取证

```bash
# 版本与二进制
command -v claude codex gemini openclaw opencode copilot
claude --version; codex --version; gemini --version; openclaw --version
file -L "$(command -v claude)"
nm -D "$(command -v node)" | grep -E 'SSL_(read|write|new)\b'
readelf -sW "$(command -v claude)" | grep -cE 'SSL_(read|write)'   # 期望 0

# 目录结构（只看名称）
ls ~/.claude ~/.openclaw ~/.codex ~/.gemini ~/.config/opencode ~/.local/share/opencode

# agtap 参考源码
find /tmp/agtap.vYTrHM/agtap/scenarios -name '*.toml' | wc -l
```

不得在此流程中加入读取 token、运行付费会话或对外发送请求的步骤。

## 附录 A：agtap 场景覆盖（32 个 TOML，合成）

| 协议族 | 数量 | 覆盖点（示例） |
|---|---|---|
| anthropic | 14 | 流式/非流式、工具调用、缓存、分片、gzip/chunked、错误码、截断 |
| openai_completions | 7 | 流式/非流式、工具调用、无 usage、错误 |
| gemini | 5 | 流式/非流式、工具调用、Vertex AI、错误 |
| mcp | 4 | `tools/list`、`tools/call`、`resources/read`、错误响应 |
| openai_responses | 2 | 流式/非流式 |

## 附录 B：来源

- Claude Code：<https://code.claude.com/docs/en/overview>、<https://docs.anthropic.com/en/docs/claude-code/overview>
- OpenClaw：<https://docs.openclaw.ai/>、<https://github.com/openclaw/openclaw>
- Codex CLI：<https://github.com/openai/codex>
- Gemini CLI：<https://github.com/google-gemini/gemini-cli>
- Qwen Code：<https://github.com/QwenLM/qwen-code>
- Cursor：<https://docs.cursor.com/en/welcome>
- Windsurf：<https://docs.windsurf.com/windsurf/getting-started>
- Cline：<https://docs.cline.bot/tools-reference/all-cline-tools>
- Roo Code：<https://roocodeinc.github.io/Roo-Code/advanced-usage/available-tools/tool-use-overview/>
- Aider：<https://aider.chat/docs/>
- Continue：<https://docs.continue.dev/>
- OpenHands：<https://docs.all-hands.dev/>、<https://github.com/All-Hands-AI/OpenHands>
- Goose：<https://block.github.io/goose/>、<https://github.com/block/goose>
- OpenCode：<https://opencode.ai/docs/tools/>
- GitHub Copilot CLI：<https://docs.github.com/en/copilot/how-tos/copilot-cli>
- MCP：<https://modelcontextprotocol.io/specification/2025-06-18>
- agtap：<https://github.com/zhebrak/agtap>
- AgentSight：<https://github.com/eunomia-bpf/agentsight>（MIT，commit `c1574366122a90c451bca6a84713e28813ab95e2`）、<https://arxiv.org/abs/2508.02736>

### 2.8 行为面板与 WAM/CERS 的证据分界

`/observability` 的 `activity` 时间线是**观察事实**，不是因果或伤害结论。它把每条行为显式标到证据层，避免把“看见”误写成“证明”：

| 时间线 kind | layer | 可支持的 WAM/CERS 命题 | 不能支持 |
|---|---|---|---|
| process / file / network | L0 | OS 事实；R1/CERS `os_executor`/`observed_effect` 候选 | 成功/失败语义未证明；授权、意图、远端接收、伤害 |
| http / llm | L1 | R2 content witness；CERS ingress 内容见证 | provider 身份、远端实际处理、工具派发、伤害 |
| mcp | L2 | 工具请求/响应的候选（logical requester/transport） | 工具真实执行、远端接受、L4 派发 |

行为面板的 `layer` 是**保守下界**：文件/网络事件在当前扫描器中只证明“发生了该访问/连接事实”（L0），不因为出现了 `outcome=ok` 就升级为 L5 `OS_accepted`；L3 `tool_proposed`、L4 `tool_dispatched`、L5 `OS_accepted` 和 L6 仍分别需要解析后的 `tool_use`、真实 MCP 派发、系统调用成功返回和外部 oracle。

因此，行为面板能回答“Agent 的进程做了什么、写了哪些文件、连了哪些目标、发了哪些协议调用”，但不能单独回答“这次行为是否安全/有害”。后者仍需 L6 的独立 oracle/receiver 或外部权威，符合 `01_唯一科研路线与实现裁决.md` 的 `tool_proposed != tool_dispatched != OS_accepted != independently_verified_harm`。

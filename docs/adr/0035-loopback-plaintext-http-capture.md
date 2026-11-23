---
status: proposed
date: 2026-11-20
---

# 0035 — loopback 明文 HTTP 意图捕获：从"连接级元数据"到"负载级 HTTP"

## Context

G2 首个合规实测（2026-11-20，见 `docs/research/2026-11-19-g3g4-measurements.md`
§22/§23）暴露了意图层的**产品能力缺口**：MASleuth worker 的模型/工具流量走
`httpx → http://127.0.0.1:3425`（loopback 明文 HTTP），而 MtAgentLens 的
HTTP→EvidenceIntent 链路只挂接在 TLS 明文捕获（tls_capture hook 的
`SSL_read/SSL_write`）与 MCP stdio 边界上——**loopback 明文 HTTP 负载从未进入
解析链**，导致 `intents=0`、`evidence_intents=0`、`provenance_spans=0`。

### 实测证据（2026-11-20 首采 `/tmp/g2-capture.log`）

| 事件源 | 计数 | 说明 |
|---|---:|---|
| process | 2273 | 文件/进程动作 |
| file_access | 2108 | 文件类访问 |
| system | 11 | CPU/内存监控 |
| ssl | 1 | 仅 `CAPTURE_HEALTH` 健康帧，非 TLS 流量 |
| **HTTP/SSE/intent/MCP/JSON-RPC** | **0** | 意图层完全缺失 |

根因链：tls_capture 只 hook OpenSSL 符号（明文 HTTP 不经由）→ SslRunner→HTTPParser
只消费 TLS 输出 → stdiocap 只捕获 fd 0/1/2 → outofband 只收 OpenClaw 轨迹 →
loopback 明文 HTTP 无捕获路径。详细归因见 §23（方向 A/B 二选一）。

### 复用基础：连接级元数据已就绪

`process.bpf.c` 已实现 `NETWORK_OPERATION` 事件（`connect` + send-family），并做
sock peer 解析（`resolve_peer`，AF_INET/AF_INET6，AF_UNIX 过滤）。当次采集诊断：
`signal_maps.processes=69`、`child_map=5`、`parent_map=68`，network 元数据通道存在。
**缺口仅是"负载级 HTTP 明文"**，不是连接感知。

## Options

1. **扩展 process 采集器捕获负载**（本 ADR 主选）：在 process.bpf.c 的网络路径上
   增加读/写负载捕获（syscall 层 `read`/`write`/`recvmsg`/`sendmsg` on AF_INET
   loopback），用户态复用既有 `HTTPParser`/`SSEProcessor` 解析为意图。
   - 优点：单一采集主链不新增 daemon；复用已验证的解析器与 §9 stdio 路径相通的
     EvidenceIntent 路由；loopback 过滤天然隔离工作负载（不会吞外网流量）。
   - 代价：eBPF 负载拷贝有开销；需处理流分片/重组（HTTP 请求可能跨多个 write）；
     与 TLS 链路的同源协议需统一事件形状。
2. **TLS 化 MASleuth 模型通道**：让 worker 通过本地 TLS 代理访问 magpie，走既有
   TLS 明文捕获。缺点：本地 TLS 终止会改变采集形态；且"明文 HTTP 本身无法被
   观测"这个产品缺口依然存在，只是绕开。
3. **强制 MASleuth 走 stdio MCP 边界**（方向 B）：复用 §9 已验证的
   stdio→http_parser→EvidenceIntent。缺点：需把 MASleuth worker 工具执行迁到
   MCP server，改动面大；且对非 MCP 形态的明文 HTTP 调用方仍无覆盖。

## Decision

采用选项 1：**扩展 process 采集器，为 loopback AF_INET 流量增加负载级捕获**，
复用既有 HTTP/SSE 解析为意图。设计要点：

- **范围**：仅 loopback（`127.0.0.0/8`、`::1`），不捕获外部流量；保持现有
  egress 噪声边界（NETWORK_OPERATION 的 `sent-family` 过滤语义不变）。
- **事件形状**：沿用 `NETWORK_OPERATION` 事件类型，新增 `NETWORK_PAYLOAD` 子事件
  （或独立 event type），携带 `(pid, peer, direction, payload_bytes)`；用户态
  `HTTPParser`/`SSEProcessor` 挂接该事件流，与 TLS 明文路径共用同一解析与路由。
- **流重组**：HTTP 请求/响应可能跨多次 syscall 写入；复用 connection_buffer 的
  组装机制（TLS 路径已具备），按 `(pid, fd)` 缓冲。
- **能力边界声明**：loopback 明文捕获只解析 HTTP/1.1 与 SSE（与 ADR-0020 的
  HTTP 语义边界一致）；HTTP/2 明文捕获不在本期。
- **性能**：负载捕获默认仅 loopback + 可配置上限（`MAX_PAYLOAD_BYTES`），
  与 TLS 路径的 64KiB 组装上限一致；超限丢弃并计数，不阻塞主链。

## 设计裁决（2026-11-20，实测依据）

**不可行**：把 payload 固定塞进 `struct event`。

- `struct event` 当前 **680B**（实测 `sizeof`）；ringbuf 32MiB，
  **注释记录 8MiB 时曾在 inline Observer LLM 调用停顿下溢出**（~12.3k×680B）。
- 若加固定 `buf[MAX_BUF_SIZE]`（tls_capture 模式，32KiB），事件膨胀至 ~33.5KiB，
  ringbuf 只能装 ~1000 条——大面积丢事件，违背捕获完整性。

**采用**：独立事件类型 `EVENT_TYPE_NETWORK_PAYLOAD`（header + 定长 buf），仅当
loopback AF_INET send 时触发；普通事件保持 680B 不变。payload 上限需满足
"完整 HTTP 请求或响应首段"（HTTP/1.1 请求通常 <4KiB；建议上限 8KiB，超限截断并
计数，与 tls_capture 的 `MAX_BUF_SIZE` 语义一致）。ringbuf reserve 用 header 定长 +
固定 buf 上限（编译期常量），用户态 `handle_event` 按事件类型分发。

**收益**：loopback 流量稀疏（MASleuth 场景秒级），payload 事件占比低，不会撑爆
ringbuf；非 loopback/无负载事件零开销。

## 进展（2026-11-20）

路由层已实证就绪，改动收敛到 eBPF 捕获侧：

| 层 | 状态 | 证据 |
|---|---|---|
| `dispatch_event` 意图提取 | ✅ 无需改动 | `loopback_openai_chat_completion_request_yields_user_prompt_intent`（routing.rs）通过 |
| NETWORK_SEND 带 data → 意图 | ✅ 成功形状钉死 | `loopback_network_send_with_http_body_yields_user_prompt_intent` 通过（同事件产出 NetworkSend action + UserPrompt intent） |
| BPF `probe_sock_sendmsg` | 待实现 | 现有 kprobe 有 `struct msghdr *msg`（含 `msg_iov`），只需读缓冲 + net_op 增加 data 字段；`process_json.h` 序列化待加 |

**结论**：一旦 BPF 在 loopback `NETWORK_SEND` 事件附加 `data`（HTTP 明文负载），
意图链路即通——路由侧零改动，两条契约测试是验收形状。

## 实现完成（2026-11-20 端到端实测）

ADR-0035 已实现并**经真实 root 采集验证**：

| 层 | 实现 | 验证 |
|---|---|---|
| `process.h` | `payload_event` 结构（头与 `struct event` 字节一致 + 8KiB buf） | `offsetof` 断言 comm/timestamp 偏移一致 |
| `process.bpf.c` | `is_loopback_peer` + `emit_loopback_payload`（loopback 判定 + 独立 ringbuf 事件） | 真实加载 0 失败，捕获 3425 端口 HTTP 明文 |
| `process_json.h` | `print_payload_event`（data + data_b64，RFC 4648） | 事件 JSON 含完整 HTTP 请求 |
| `process.c` | `EVENT_TYPE_NETWORK_PAYLOAD` 分发 | 真实输出 NETWORK_PAYLOAD 事件 |
| routing | 零改动（`has_payload` 自动提取，第 37-38 轮契约） | 9 条意图入库 |

**G2 端到端成果（`/tmp/g2-intent.log.responsibility.db`）**：
- `evidence_attempted: 16` → `evidence_intents: 9`（上轮为 0）
- intents 表 9 条（list_files×2、read_file×5、Write×1、write_file×1）
- **意图归属正确率 9/9 = 1.000**：researcher(384348) 读文件、executor(384441) 写文件、
  reviewer(384525) 读——与 MASleuth oracle 的 agent↔PID↔角色完全吻合

**实现要点**：
- `payload_event` 头字段与 `struct event` 字节对齐（强转可读共享头），仅 `comm` 后为
  payload 特有字段，buf 在末（tls_capture 同款模式）；
- ringbuf 只对 header memset（8KiB memset 会被 clang 转 libcall 编译失败）；
- loopback 判定 = IPv4 首字节 0x7f 或 IPv6 `::1`；
- payload 仅 loopback send 时发，普通事件零开销；`struct event` 保持 680B。

## Outcome

- 意图层对 **MASleuth/magpie 明文 HTTP 调用**恢复捕获（`intents>0`），
  G2 从"绑定 3/3=1.000"推进到"意图归属"完整链条。
- G0 的 stdio MCP 路径（§9 已证 9/9）与 loopback 明文 HTTP 路径（本 ADR）
  构成意图捕获的双通道；两者共用 EvidenceIntent 路由，不引入第二套遥测模型。
- **验收**：复跑 §22 的同场双采集（MASleuth `benign-multi` + magpie +
  `record -c python`），断言 `runs` 中 `intents>0` 且 `evidence_intents>0`；
  多 agent 的意图按 PID 归属到对应 agent（绑定 + 归属联合验证）。
- **未决**：负载捕获的 eBPF 具体探针（recvmsg/sendmsg vs sock_sendmsg 读取载荷）
  与缓冲上限需在实现期以 verifier 真实加载为准；开销测量并入后续性能基线。

## ADR 待办（与本文档配套）

- 获批后：实现在 `bpftools/process/`（或新增 `bpftools/loopback_http/`，按
  现有 eBPF 组织惯例取舍）；用户态接入 `HTTPParser` 路由；新增契约测试
  （构造 loopback 明文 HTTP 事件 → 断言产出意图）；eBPF 真实 root 加载验证。
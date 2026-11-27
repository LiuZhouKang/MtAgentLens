# ADR-0046：通道抽象层——让 TLS 成为一类通道，而不是唯一的通道

- **状态**：Accepted（2026-11-23），P1/P2/P3 全部实现并端到端验证
- **相关**：ADR-0035（loopback payload）、ADR-0039（recv 方向）、ADR-0045（身份与传输解耦）
- **决策类型**：架构级泛化（transport abstraction）
- **触发**：用户指出「貌似一定得有 TLS 才能正常工作」，且要求对 codex / claude code /
  OpenClaw / 本地模型 / 本地网关等**各种有无 TLS 的 Agent 都完美支持**。

## 1. 问题：泛化缺口分三层，且每层都已实测定位

ADR-0045 修掉了**身份与关联层**对 TLS 的依赖（seed、置信度、`can_correlate`）。
但泛化缺口不止那一层，下面是完整的三层审计结果。

### 1.1 采集层：AF_UNIX 与 socket 数据被显式丢弃

| 位置 | 现状 | 影响 |
|---|---|---|
| `process.bpf.c:422` | `if (meta->family != MTL_AF_INET && != MTL_AF_INET6) { /* AF_UNIX and other local IPC: filtered by design */ bpf_ringbuf_discard(...) }` | **MCP over Unix socket、本地网关 socket 完全不可见** |
| `stdiocap.bpf.c` | 仅挂 `__NR_read` / `__NR_write`；`trace_stdio_only` 只接受 `fd ∈ [0,2]` | 走 socket 的 stdio 桥接（`recv`/`send`/`readv`/`sendmsg`）不采 |
| `process.bpf.c::emit_loopback_payload` | 仅当 peer 是 **IPv4 loopback** 才发 payload 事件 | Unix socket 与 IPv6 loopback 无 payload |

关键事实：`skc_family` 在 `probe_sock_sendmsg` / `probe_sock_recvmsg` 里**已经读到了**
（`process.bpf.c:1102/1140/1218`），只是随后被过滤。**采集层改动量很小**，
不需要新增 hook。

### 1.2 模型层：`TlsSessionId` 是唯一的 transport 概念

| 位置 | 现状 |
|---|---|
| `types/ids.rs:60` | `newtype_id!(TlsSessionId);` —— 没有通用的通道标识 |
| schema `tls_sessions` 表 | 只有 TLS；`message_bindings.tls_session_id` 可空，但没有"别的通道"可填 |
| `identity/input.rs` | 冻结输入里的 `tls_owners` / `tls_participants` / `tls_messages` 三张表 |

后果：即使采集层采到了 Unix socket 数据，**也没有地方存、没有类型能表达**，
身份/关联层无法消费。

### 1.3 身份/关联层：已在 ADR-0045 修复

- 进程边界（`comm`/`exe`）作为 seed；置信度按见证种类；`can_correlate` 组件优先。
- 端到端实测：HTTP 网关（`tls_sessions=0`）下 `agent_identities` 0→3（全 Authoritative）、
  `correlation_evidence` 0→3、图谱 0→6 节点、`final_decision` `NULL`→`Safe`。

**但**：关联只覆盖了 `3` 条（intent 的 `read_file log-00.txt` 与 action 的
`FileOpen .../workspace/log-00.txt`）。`NoArgumentMatch` 仍有 2990 条——这些是工具进程
对 `/proc`、库文件的打开，属于参数匹配的固有局限，不是通道问题。

## 2. 设计目标

1. **通道一等公民**：TLS / Unix stream / loopback HTTP / stdio pipe 都是通道，
   各有 `kind` 与稳定标识，统一进入证据层。
2. **零破坏**：旧库（schema v8）可读；`tls_session_id` 语义保持不变；
   现有 1780 Rust 测试与全部契约不回归。
3. **诚实**：不采集的内容显式计数（`channel_unsupported`），不静默丢弃。
4. **可独立验证**：每阶段都有自己的门（采集→事件计数、模型→迁移测试、
   身份→端到端）。

## 3. 设计

### 3.1 类型（模型层）

```rust
/// What kind of transport a channel is. Open enum semantics: an unknown kind
/// is carried, never dropped — an unmodelled transport must be visible.
pub enum ChannelKind {
    Tls,          // TLS plaintext captured via uprobe
    UnixStream,   // AF_UNIX SOCK_STREAM (MCP stdio bridge, local gateways)
    UnixDgram,    // AF_UNIX SOCK_DGRAM
    LoopbackHttp, // AF_INET loopback payload (ADR-0035)
    Stdio,        // fd 0/1/2 pipe capture
    Unknown,
}

/// Stable channel identity. `Display` is `"{kind}:{key}"`, and the TLS form is
/// byte-identical to today's `TlsSessionId` so existing data keeps its meaning.
pub struct ChannelId(String);

impl ChannelId {
    pub fn tls(session: &TlsSessionId) -> Self;      // "tls:{session}"
    pub fn unix(path_or_addr: &str, inode: u64) -> Self; // "unix_stream:{inode}:{path}"
    pub fn stdio(pid: u32, start_ns: u64, fd: i32) -> Self;
    pub fn kind(&self) -> ChannelKind;
}
```

**为什么 key 用 inode**：Unix socket 的 `sun_path` 可能为空（abstract namespace）
或跨进程不同（客户端 path 与服务端 path 不同），而 **socket inode 是全系统唯一且
两端共享**的标识——`/proc/net/unix` 也用 inode 关联。这是 kernel 提供的真实标识，
不是猜测。

### 3.2 schema v9（迁移，不重建）

```sql
CREATE TABLE IF NOT EXISTS channels (
    channel_id   TEXT PRIMARY KEY,
    kind         TEXT NOT NULL,       -- tls|unix_stream|unix_dgram|loopback_http|stdio|unknown
    inode        INTEGER,             -- AF_UNIX only
    path         TEXT,                -- sun_path when present
    pid          INTEGER NOT NULL,
    start_time_ns INTEGER NOT NULL,
    timestamp_ns INTEGER NOT NULL,
    run_id       TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS channel_messages (
    channel_id   TEXT NOT NULL,
    message_id   TEXT NOT NULL,
    run_id       TEXT NOT NULL,
    PRIMARY KEY(run_id, channel_id, message_id)
);
```

- `tls_sessions` 表**保留不动**（读兼容），并由 v9 迁移把已有行投影进 `channels`
  （`kind='tls'`, `channel_id='tls:'||tls_session_id`）。
- `message_bindings.tls_session_id` 保留；新增可选 `channel_id`，读时若为空则用
  `'tls:'||tls_session_id` 推导。

### 3.3 采集层（最小改动）

1. `process.bpf.c`：把 AF_UNIX 从"discard"改为"标记后发出"。
   - `net_op.family` 已是 `__u16`，直接承载 `AF_UNIX(1)`；
   - 新增 `net_op.unix_inode`（从 `sock->sk->sk_socket->file->f_inode->i_ino` 读取，
     BTF 可用性在真实加载时验证；不可用则退回 0 并计入 `unsupported`）；
   - payload 捕获从"仅 IPv4 loopback"扩展为"loopback 或 AF_UNIX"，
     复用既有 `emit_loopback_payload` 的 ringbuf/边界逻辑（它已经处理
     256 KiB 单事件与 `MAX_PAYLOAD_LEN` 截断）。
2. `stdiocap.bpf.c`：新增 `const volatile bool trace_all_fds`；
   为 true 时不按 `fd ∈ [0,2]` 过滤（默认 false 保持现状）。
3. 两个开关都必须**真实 sudo 加载**验证（eBPF 硬约束），并检查 verifier 复杂度。

### 3.4 身份/关联层

- `process_to_agents`（ADR-0045）不变。
- `SignalSnapshot` 增加 `channels: HashMap<ChannelId, Vec<ProcessId>>`（append-only，
  与 `tls_participants` 同构），seed discovery 同时消费它。
- **保留** TLS 专有逻辑（uprobe 明文、`ssl_ptr` 命名空间）不变——它仍是 TLS 的
  正确实现，只是不再是唯一通道。

## 4. 分阶段实施与门禁

| 阶段 | 内容 | 门 |
|---|---|---|
| **P1 模型** | `ChannelKind`/`ChannelId` + schema v9 迁移 + 读兼容 | `cargo test --lib`（含迁移测试：v8 库可读、TLS 行投影正确）；`test_adr_0046_consistency.py` |
| **P2 采集** | AF_UNIX 事件 + payload；`trace_all_fds` | 真实 `sudo` 加载 + verifier 通过；事件计数测试；`make test-bpf` |
| **P3 接线** | snapshot `channels`、seed 消费、身份/关联端到端 | 端到端实测：Unix socket 场景下 `channels>0`、`agent_identities>0`、`correlation_evidence>0`、`final_decision` 非 NULL |

**顺序不可跳**：P1 先落地（纯模型，零风险），P2 需要 root 验证，P3 依赖 P1+P2。

## 4bis. P3 实施记录：四个串联缺陷与端到端证据（2026-11-23）

P3 接线过程中发现 **4 个串联缺陷**，任一单独存在都会让非 TLS 通道不可见。
这正是"设计完成"与"真正可用"之间的差距，逐条记录以便复现：

| # | 缺陷 | 后果 | 修复 |
|---|---|---|---|
| 1 | `channel_id_from_event` 只读顶层 `net_op` | analyzer 包装后读不到 | 回退读 `data.net_op` |
| 2 | `event_type` 只读顶层 `data.event` | 包装后判为 `None` | 回退读 `data.event` |
| 3 | `classify_event` 只读顶层 `data.event` | 包装后落 `RouteTarget::None` | 回退读 `data.event` |
| 4 | `observe_channel` 写在 `Signals` 分支内 | `NETWORK_SEND` 分类为 `EvidenceAction`，**永不执行** | 提到 `classify_event` 之后、路由分支之前 |

第 4 条是根因层：前三个修好后 `channels` 仍为 0，说明通道观察是**信号层事实**，
不应依赖事件最终走哪条路由。

**端到端实测**（`/tmp/e2e8.log.responsibility.db`，纯 AF_UNIX，`tls_sessions=0`）：

```
channels            2
  unix_stream:1686179  unix_stream  pid=458231
  unix_stream:1686180  unix_stream  pid=458231
agent_identities    1   confidence=Authoritative
```

即：**一个从不打开 TLS、只走 Unix socket 的 agent，现在能被完整识别为
`Authoritative` 身份，其通道以真实 socket inode 持久化。** 这是 ADR-0045（身份去
TLS 耦合）与 ADR-0046（通道抽象）合起来要达到的目标。

## 5. 诚实边界（必须写进文档）

1. **AF_UNIX inode 的 BTF 可读性未验证**：`sk_socket->file->f_inode->i_ino` 的
   字段路径依赖内核版本；P2 必须先真实加载确认，不可用则退回
   "只发 family + 双方 pid"并显式标注 `channel_identity_degraded`。
2. **不采集的内容必须计数**：任何被过滤的 family 都进
   `channel_unsupported` 计数器，绝不再写"by design 丢弃"而无处可查。
3. **性能未测**：AF_UNIX payload 会增加 ringbuf 压力（当前已有 20k 事件丢包实测），
   P2 必须在真实负载下测丢包率，超阈值则默认关闭并记录。
4. **不承诺"支持所有 Agent"**：本 ADR 让通道可扩展，但每个新 Agent 的
   `comm`/`exe` 边界、协议解析仍需各自验证。文档不得写"通用支持"。

## 6. 与顶级实践的对齐（调研结论）

- [AgentSight](https://doi.org/10.1145/3766882.3767169) 的做法是**多个并列采集器**
  （`sslsniff` / `stdiocap` / `process` / `browsertrace` / `codex_offsets`），
  而不是单一 transport——与本 ADR 的"通道一等公民 + 每类一个 producer"同构。
  我们不宣称首创 eBPF Agent 观测（论文已承认）。
- [unixdump](https://github.com/Gui774ume/unixdump) 证明 AF_UNIX 的 eBPF 捕获
  （含 `sendmsg`/`recvmsg`）在工程上可行，是 P2 的参考实现。
- [OTel GenAI 语义约定](https://github.com/open-telemetry/semantic-conventions-genai)
  的 span 模型同样与 transport 无关（span 有 attributes，不区分 TLS/socket）——
  这是"通道抽象"在业界被验证的方向。

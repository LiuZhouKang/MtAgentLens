---
title: Rust 采集→投影→查询链路的规模化生产化研究（2026-11）
status: research
date: 2026-11-15
scope: collector (capture → projection → query), bpftools/tls_capture
audience: collector maintainers, ADR reviewers
---

# 采集→投影→查询链路的生产级规模化：需要什么、复用谁

> 研究方法：一手来源（本仓源码、crates.io API 元数据、docs.rs、内核官方文档、
> OpenSSL 官方手册、上游仓库源码/文档、SQLite 官方文档、IETF RFC）。
> 版本与许可证快照时间：**2026-11-15**。凡是二手博客的结论一律不作为依据。

---

## 0. 结论摘要（TL;DR）

当前链路在"单机、单 run、几十万事件"范围内是正确且克制的；但在**规模化**上存在
**三个结构性瓶颈**，它们都不是"加个缓存"能解决的：

1. **每个 API 请求都重新全量投影整份 JSONL**。`project_events()` 被
   `serve_sessions/serve_session_detail/serve_trajectory/serve_stats/serve_spans/serve_inspector`
   **每一个**调用一次，且没有缓存、没有增量、没有 `spawn_blocking`
   （`collector/src/server/telemetry.rs:62,115,132,163,187,244,280`）。
   单次投影的上限是 **64 MiB / 20 000 events**，超出即静默 `truncated=true`
   （`collector/src/telemetry/projection.rs:27-31`）。1 GB 产物只有前 **6.25%**（64 MiB）可见，且每个请求都要把这 64 MiB 重新解析一遍。
2. **事件回放接口把整份产物读进内存并返回一个 JSON 数组**。
   `serve_events_file()` 用 `tokio::fs::read_to_string()` 全量读入，逐行 parse，再
   `json_response(Value::Array(events))` 一次性序列化
   （`collector/src/server/web.rs:1643,1689`）。没有分页、没有 limit、没有流式。
3. **协议层只认 HTTP/1.1 文本行**。`http_parser.rs` 手写 `split("HTTP/1.1")` 式的行解析
   （`collector/src/framework/analyzers/http_parser.rs:92-162`），
   `connection_buffer.rs` 用"请求行/状态行首字节"猜方向并做 64 KiB 拼接
   （`connection_buffer.rs:77,272`）。**HTTP/2 的明文在 SSL_read 里是二进制帧**，
   当前实现既不会解析也不会显式拒绝——它会退化成"看起来像垃圾的单次 SSL 调用"，
   这与 ADR-0020 的自我声明一致（`docs/adr/0020-multi-strategy-tls-capture.md:40`）。

**推荐的落点**（详见 §7 架构与 §9 ADR）：

- **投影层**：内存 materialized projection（每个 run 一份，单向追加）+ SQLite WAL 单文件做
  持久化/跨进程共享；两者用同一个 schema 版本；API 只读投影，**永不**在请求路径重放 JSONL。
- **协议层**：引入 `h2` 0.4.20 做 **shadow connection**（把 SSL 明文喂给一个内存 duplex，
  跑 h2 的 server handshake），白拿帧解析 + HPACK 动态表 + stream 多路复用；
  保留 `httparse` 1.10.1 做 HTTP/1.1。
- **捕获层**：把"字节模式指纹"从代码里的常量升级为**可版本化、可分发的 fingerprint registry**，
  补齐 `SSL_write_ex/_ex2`、`SSL_read_ex`、`SSL_peek`、`SSL_sendfile` 覆盖，
  并为 rustls / Go / NSS 各建独立 funnel。
- **服务层**：`/metrics`（`metrics` 0.24.6 + Prometheus text）、连接数上限、
  header read timeout（**hyper 需要显式 `timer()` 否则超时不生效**）、
  所有同步 I/O 进 `spawn_blocking`、静态资产 ETag + zstd。

---

## 1. 现状实测基线（本仓证据，非推测）

### 1.1 内存预算与硬上限（散落在 6 个文件里，没有统一 budget）

| 环节 | 上限 | 位置 | 超限行为 |
|---|---|---|---|
| BPF ringbuf | 64 MiB（约 256 个 256 KiB 在飞事件） | `bpftools/tls_capture/tls_capture.h:19` | `TLS_DROP_RINGBUF_FULL` 计数后丢 |
| BPF pending table | 10 240 entries | `tls_capture.bpf.c:20` | 计数后丢 |
| 单 BPF 事件 | 256 KiB | `CLAUDE.md`、`probe_SSL_data_t` | 截断 |
| 连接重组 | 64 KiB/连接 × 64 连接 = 4 MiB | `connection_buffer.rs:77,79` | `partial:true` + `decode_status:"incomplete"` |
| Payload 归一化 | 64 MiB/连接、128 MiB 总计、64 连接 | `payload_normalizer.rs:35-37` | diagnostic + drop |
| SSE 帧 | 64 stream、2 MiB/帧、4 MiB 总 | `sse_processor.rs:21-23` | `drop_stream` + diagnostic |
| LLM 累加器 | 64 个、2 MiB/消息、4 MiB 总 | `sse_processor.rs:24-26` | 驱逐最旧 |
| 投影 | 64 MiB 文件、4 MiB/行、20 000 事件 | `projection.rs:27-31` | `truncated=true`（**静默**） |
| 会话内行数 | trajectory 2 000、inspector 500 | `projection.rs:30-31` | 静默裁剪 |
| API 分页 | default 200、MAX 1000 | `telemetry.rs:21,31` | 静默截断 |
| 实时广播 | 1000 events / 256 alerts | `main.rs:1261,1951` | `BroadcastStream` Lagged → `event_type:"lag"` |

**问题不是这些数字本身**，而是：
（a）它们互不关联，没有一个"总内存预算"概念；
（b）`truncated`/`partial` 这类降级只体现在响应体的 `diagnostics` 里，
**没有变成可抓取的 metric**，运维无法告警；
（c）64 KiB/连接对 LLM 场景明显偏小——一个 20 万 token 的 prompt 序列化后远超 1 MiB，
当前会走 `partial` 分支把请求体放弃解析。

### 1.2 值得保留的正确设计

- `export_run_snapshot()` 用 `rusqlite::backup` + `BEGIN DEFERRED` 冻结读事务 + 20 s deadline +
  `spawn_blocking`，并**在冻结副本上**再做 run 选择以避免与并发 `RunStart` 竞争
  （`web.rs:1803-1875,1882`）。这是全仓最接近生产级的存储代码，应作为范式推广。
- `host_is_allowed()` 的 DNS rebinding 防护、`assets.rs` 的 `..`/symlink 逃逸防护
  （`web.rs:279-295`，`assets.rs:61-95`）——安全边界做得比性能好。
- 实时流**不**发 `Access-Control-Allow-Origin: *`（`web.rs:258-260`），这是正确的。

### 1.3 已确认的缺口

- **无 `/metrics`**：`/health` 返回 stage metrics + `capture_quality` + terminal 快照
  （`web.rs:2053-2128`），但格式是自定义 JSON，Prometheus 抓不了；BPF 的
  `loss_reasons{ringbuf_full,pending_table,user_read}` 只被解析进事件行
  （`runners/common.rs:381-383`），没有成为 metric。
- **无连接数上限、无 header 读超时**：`start()` 里 `tokio::spawn` 无约束地接受连接，
  且 `http1::Builder::new()` **没有调用 `.timer()`**
  （`web.rs:148-218`）。hyper 文档明确：`header_read_timeout` 默认 30 s 但
  **必须**有 `Timer` 才生效，否则 `serve_connection` panic——
  未注册 timer 即意味着超时通道完全不可用（见 §6.4 引用）。
- **静态资产无压缩、无 ETag**：`zstd/flate2/brotli` 三个依赖**只用于解码上游响应**
  （`normalize/coding.rs`），响应侧一个都没用；`serve_asset` 只设
  `Cache-Control` + `Content-Length`，没有 `Content-Encoding`、没有 `ETag`、
  没有 `If-None-Match`/`304`（`web.rs:465-500`）。且启动时把整包 rust-embed 资产
  解压到临时目录再每请求 `fs::read`（`assets.rs:39-52,100`）。
- **多 run 索引靠 `read_dir` 全扫**：`serve_runs_index_api()` 同步遍历
  `env/runs/*`、逐个读 `summary.json`（`web.rs:569-621`），在 async 上下文里做同步 I/O。

---

## 2. TLS 明文捕获：极限与 SOTA

### 2.1 明文边界不止一种，这是第一性事实

AgentSight 官方文档把失败分成三类：**attach 错目标 / 明文 hook 缺失 / 协议解析不匹配**，
并强调"MCP over stdio 根本没有 TLS"，此时空 TLS 轨迹是预期结果
（<https://agentsight.us/blog/why-ai-agent-tls-traffic-is-hard-to-trace/>，AgentSight v1.0.31，
commit `bb99b66f8f98e4b9f8b1769a3da0a8fbbe26b6c3`）。它的直接推论是：
**不存在"挂上 SSL_read 就完事"的方案**，必须做 runtime 解析 + 每个 runtime 一条 funnel。

### 2.2 各 runtime 的真实边界（2026 目标矩阵）

| Runtime | TLS 实现 | 明文函数 | 抓法 | 一手依据 |
|---|---|---|---|---|
| Node.js / Claude Code 之外的 JS CLI | **静态链接 OpenSSL 进 node 二进制** | `SSL_read/_ex`, `SSL_write/_ex/_ex2` | 按 `/proc/pid/exe` + **文件偏移** uprobe（不是 `libssl.so` 符号） | AgentSight docs（同上）："Node.js … statically linking OpenSSL into the node binary"；Node 官方 addons 文档 |
| Bun（Claude Code 2.1.x） | **静态 BoringSSL，符号被 strip** | 读入口可能是 `SSL_peek` | 字节序言 + 相对距离指纹 + QUIC 判别指令 | `adr/0020:10,29-33`；AgentSight："Bun 1.3.x … 0x6f0 read-to-handshake、0xca0 write-to-read" |
| Codex CLI / Grok | **rustls 0.23** | `PlaintextSink::write` / `write_vectored` / `CommonState::buffer_plaintext` | 独立的 rustls 指令序列指纹 | `bpf/codex_offsets.h`（AgentSight，见 §2.4） |
| Python（requests/httpx） | 动态 `libssl.so` | `SSL_write`, `SSL_read` | 符号 uprobe | ecapture 架构文档 |
| Go（`crypto/tls`） | 静态进 Go 二进制 | `crypto/tls.(*Conn).Write/Read` | Go ABI 感知的 uprobe（栈式 <1.17 / 寄存器式 ≥1.17） | ecapture `kern/go_argument.h:18-128`、`kern/gotls_kern.c:110-187` |
| GnuTLS / NSS | 动态库 | `gnutls_record_send/recv`、NSS 对应符号 | 符号 uprobe | ecapture `internal/probe/gnutls/gnutls_probe.go:210-212` |
| Electron（Cursor 等） | BoringSSL 在巨大 stripped framework 内，且网络在 **helper 进程** | 视版本 | 多进程解析 + 可能不可行；AgentSight 改为读本地 session 文件 | AgentSight docs：Cursor 走 `native session files` |
| 浏览器 | 自有封装 | — | `browsertrace` 专用工具 | AgentSight docs |
| 容器 / K8s | 同上 | — | 容器进程树下钻到真正持有 TLS 的 host 可执行文件 | AgentSight `docker://` `k8s://` resolver |

ecapture 的 GO wiki 页面（生成自 commit `8c9caada`）把 attach 生命周期、CO-RE 选择、
C↔Go 二进制 ABI 写得很清楚：`go_tls_event` 结构体字段偏移必须与 Go 侧
`binary.Read` 顺序**逐字节对齐**，任何宽度/符号/填充变化都会破坏解码
（<https://ecapture.cnxct.com/en/5-architecture-and-probe-development/5.1-tls-capture-architecture>）。
对我们的启示：**BPF→用户态的事件 ABI 必须有显式版本号 + 长度前缀**，否则
"升级了 BPF 忘了升级解析器"就是静默乱码。

### 2.3 我们当前漏掉的 API 覆盖面（高优先级，成本极低）

OpenSSL 官方 `SSL_write(3)` 手册（OpenSSL master，2026-11 快照，
<https://docs.openssl.org/master/man3/SSL_sendfile/>）明确列出同族 API：

- `SSL_write_ex`（1.1.1+）、`SSL_write_ex2`（**3.3+**，带 flags，QUIC 的
  `SSL_WRITE_FLAG_CONCLUDE` 就在这里）、`SSL_write`
- `SSL_read_ex`、`SSL_read`、`SSL_peek`
- `SSL_sendfile()`（**3.0+，仅在启用 kTLS 时可用**，走 `BIO_get_ktls_send()` 判定）——
  **零拷贝，完全不经过 `SSL_write`**

后果：只挂 `SSL_write` + `SSL_read` 的探针，在两类现代目标上会**看不到任何明文**：

1. 用 `SSL_write_ex/SSL_write_ex2` 的应用（OpenSSL 3.x 生态里普遍存在）；
2. 启用 **kTLS** 且用 `SSL_sendfile` 发送的场景（大文件下载、部分代理）。

ADR-0020 的 `SSL_peek` 兜底是对的（`adr/0020:32`），但**必须把 `_ex/_ex2` 与
`SSL_sendfile` 一起列进 attach 清单与诊断**，否则"attach 成功 + 零事件"无法区分
"目标没流量"和"我们挂错了函数"。

### 2.4 字节模式指纹的工程化（可直接借鉴的具体做法）

AgentSight 的 `bpf/codex_offsets.h`（commit `bb99b66f…`）是当前最完整的公开实现，
值得逐条吸收：

- **`CODEX_MAX_RUSTLS_OFFSETS = 64`**：每个二进制最多记录 64 个候选偏移
  （`write` 与 `write_vectored` 两类，`vectored:bool` 区分），attah 全部候选而非只挑一个。
- **主干前缀 + 邻域校验**：不只匹配函数序言，还要求
  `offset+19` 命中 `codex_rustls_writev_iov`（`49 89 fe 48 83 fa 01 75`）、
  `offset+28` 命中 `codex_rustls_writev_copy`（`f3 0f 6f 06 …`）。
  注释写明理由："Branch displacements differ between compiler releases,
  so validate the stable blocks around them"。
- **结构体字段偏移白名单**：Grok 的 `OutboundChunks` 用
  `TAG_OFFSET 0xd7 / RANGE_OFFSET 0xe7 / DATA_OFFSET 0x3f1` 三个常量 + 三段字节模式交叉验证。
- **二进制身份前置判定**：先用滑动窗口（8 KiB + 32 B carry）确认二进制里同时存在
  `"codex-cli"`/`"@openai/codex"` 和 `"rustls"` 字面量，才进入指纹扫描。
- **失败即显式**：任何一步 memcmp 不过就 `found = -1`，不做"最接近匹配"。

**对我们的直接建议**：把 `tls_capture.c` 里的 Bun 常量抽成一个
**fingerprint registry**（TOML/JSON + 内嵌默认表），每条记录带
`{runtime, version_range, arch, offsets[], guards[], evidence_url}`，
加载时校验 `sha256` 前缀并与 `/proc/pid/exe` 的 build-id 关联。
这样"新增一个 Bun 版本"是**加数据**而不是改代码，也天然满足 ADR-0020 的
"构建更新后必须重新扫描，不能复用旧偏移"（`adr/0020:43`）。

### 2.5 TLS 1.3、QUIC、kTLS：分别的结论

- **TLS 1.3 本身不改变 uprobe 方案**：录层加密发生在 `SSL_write` 之后的 record layer，
  明文在调用参数里。真正的差异是 1.3 的 **KeyUpdate**：对 kTLS 场景，内核会在收到
  KeyUpdate 后**暂停解密**直到用户态通过 `TLS_RX` 送新密钥，期间读操作返回
  `EKEYEXPIRED`（内核文档 `networking/tls.html` §"TLS 1.3 Key Updates"）。
  这与 uprobe 无关，但**如果将来我们走 kTLS 密钥卸载路线，必须处理 rekey**。
- **QUIC**：BoringSSL/OpenSSL 的 QUIC 路径里，`SSL_write` 作用在 QUIC **stream SSL 对象**上，
  数据在 SSL 对象内部仍是明文（加密由 QUIC packetizer 做）。所以针对 QUIC 的
  SSL 对象仍然可以抓明文，但**必须能区分 QUIC 与 TCP 的 SSL 对象**——ADR-0020 用
  `cmp qword ptr [ssl+0x98], 0` 做判别正是为此（`adr/0020:30`）。
  OpenSSL 3.3+ 引入了 `SSL_write_ex2` + `SSL_WRITE_FLAG_CONCLUDE`，
  QUIC 场景会走这条新 API，**进一步印证 §2.3 的覆盖面缺口**。
- **kTLS**：内核文档明确 "The kernel will need to allocate a buffer for the encrypted data"
  且 `sendfile()` 会"over TLS records of maximum length (2^14)"
  （<https://docs.kernel.org/networking/tls.html>）。关键判断：
  **kTLS 是 record layer 下移，不是绕过 `SSL_write`**，所以正常情况下 uprobe 仍有效；
  真正的绕过是 `SSL_sendfile()` 与"应用自己 `send()` 到已装 `TLS_TX` 的 socket"这两条路。
- **eBPF sockmap / 内核内替代方案：不能解决问题**。sockmap 是 socket 层的
  重定向/加速原语，它操作的是**密文流**或明文 TCP 流，不提供"某个 TLS 会话的明文语义"；
  要在内核拿明文只能靠 kTLS（需要密钥）或 uprobe（需要用户态函数）。**没有第三条路。**
  这也意味着 **memory/密钥提取路线（`SSLKEYLOGFILE`、master key uprobe）** 才是
  "无 uprobe 依赖"的唯一备选，但它需要额外密文抓取 + 解密链，且违反零插桩被动边界
  （ADR-0020 已排除，`adr/0020:16`）。

### 2.6 多进程 fanout 与 ringbuf 边界

当前 `tls_capture` 是**单 ringbuf / 单用户态读者**（`RING_BUFFER_SIZE = 64 MiB`）。
规模化下的两个硬问题：

1. **丢失的可见性**：`bpf_ringbuf_reserve` 失败只做 `inc_dropped(TLS_DROP_RINGBUF_FULL)`
   （`tls_capture.bpf.c:171,306,431`），而用户态只把它塞进事件行
   （`runners/common.rs:381-383`）。**必须变成 `/metrics` 的 counter**，并设
   `rate(ringbuf_full_total) > 0` 告警——否则"生产级"无从谈起。
2. **fanout 只能靠多实例**：BPF 侧没有"按 CPU 分片 ringbuf"的官方机制
   （`BPF_MAP_TYPE_RINGBUF` 是 MPSC 的单一缓冲）。多进程 fanout 的现实做法是
   **一个采集 helper 进程服务多个目标进程**（当前就是这个模型），
   或**按目标进程分片启动多个 helper**（每个 helper 独立 ringbuf + 独立 uprobe 集合）。
   后者的代价是 uprobe 重复 attach 与事件重复上报；建议**以 pid 为分片键**，
   helper 内部用 `HashMap<pid, ConnState>`，而不是再加一层进程。

**现实结论**：要在 2026 覆盖 Claude Code(Bun/BoringSSL) + Codex(rustls) + Node/Python(OpenSSL) +
Go，最少需要 **4 条 funnel**（symbol / static-boringssl / rustls / go）+ **1 条 stdio**，
并且每条 funnel 都要有"attach 成功但零事件"的可诊断路径。

---

## 3. HTTP/2 over TLS：怎么解析、复用谁

### 3.1 明文 H2 在 SSL_read/SSL_write 里长什么样

TLS 只负责把字节流加密；H2 的**帧格式完全暴露在明文中**。一次 `SSL_read` 可能返回：

- 半个帧头（9 字节 `length(24) | type(8) | flags(8) | R+stream_id(31)`）；
- 若干完整帧 + 半个；
- `HEADERS` + `CONTINUATION`（**RFC 9113 §6.2 要求 CONTINUATION 必须紧跟 HEADERS，
  中间不得插入任何其他帧**）；
- 与另一条 stream 交错的 `DATA`（多路复用）。

因此**沿用 HTTP/1.1 的"按连接拼接再找 `\r\n\r\n`"必然失败**。

### 3.2 关键判断：能不能复用 `h2` 的 frame decoder 而不开 socket？

`h2` 0.4.20（MIT，<https://crates.io/crates/h2>）的公开 API 只有 `client` / `server` / `ext`
三个模块，**没有**公开 `frame` 模块；docs.rs 首页明确：

> "The implementation is also decoupled from TCP or TLS details.
> The user must handle ALPN and HTTP/1.1 upgrades themselves."

它的解耦方式是 **`AsyncRead + AsyncWrite`**，不是"给我一个 frame parser"。所以**不能**
`h2::frame::Frame::parse(buf)` 这样用。**但可以这样用**：

```
 SSL 明文 (Bytes)  ──write──▶  tokio::io::duplex(N)  ──read──▶  h2::server::handshake
        (shadow 输入)                                                   │
                                                                        ▼
                                                          Accept<RecvStream> 事件流
                                                                        │
                     ◀──drain（丢弃所有 write）────────  SETTINGS ACK / WINDOW_UPDATE
```

即：**把捕获到的客户端→服务端明文字节，写进一个内存 duplex 的一端；
在另一端跑 `h2::server::handshake`，让我们扮演"服务端"**。
客户端是真实发起方，它发 preface + SETTINGS，我们作为 server 正确解析；
我们产生的所有出站字节（SETTINGS ACK、WINDOW_UPDATE、PING ACK）**全部丢弃**，
因为我们只是影子观察者，不能也不能影响真实连接。

这样白拿：

- 帧解析 + `CONTINUATION` 组装 + 帧大小校验；
- **HPACK 动态表**（`SETTINGS_HEADER_TABLE_SIZE`、`HEADER_TABLE_SIZE` 更新、
  `HPACK` 索引/字面量/Huffman 全部由 h2 内部实现维护）；
- **stream id 语义**（客户端发起的奇数 id、单调递增）→ 天然得到 request/response 配对键；
- 流控状态机（见下）。

**必须处理的三个坑**（这是"能不能用"的关键）：

1. **流控会 stall**。h2 作为接收方会消耗 connection/stream window；
   我们从不真正回 `WINDOW_UPDATE` 给对端（也不需要），但**必须在自己这一侧
   `release_capacity`**，否则 h2 的内部接收窗口耗尽后会拒绝继续读。
   做法：拿到 `RecvStream` 后立刻 `recv_data()` 循环消费，并
   `flow_control().release_capacity(len)`。
2. **被动观测拿不到真实 SETTINGS 的语义保证**。真实服务端的
   `MAX_CONCURRENT_STREAMS` / `INITIAL_WINDOW_SIZE` 我们看不到（那是服务端→客户端方向）。
   影子连接用的是**我们自己的默认 SETTINGS**，可能与真实值不同 →
   对"合法性判定"（比如真实服务端会 RST_STREAM 的请求）我们的结论可能与现实不符。
   **结论：只把 h2 用于"解析出事实"，绝不用于"判定协议违规"。**
3. **单方向可见性**。我们只能看到客户端发出的明文（`SSL_write`）与服务端返回的明文
   （`SSL_read`），这是**两个独立的 H2 端点视角**。正确做法：
   **两条独立的 h2 连接**——一条以 server 角色吃客户端字节，一条以 client 角色吃服务端字节，
   然后用 **connection key + stream id** 把两侧的 HEADERS/DATA 配对。
   ADR-0020 的 `ssl_ptr` 已经是天然的 connection key（`connection_buffer.rs:55-58`），
   只需在 key 里加 `direction` 与 `stream_id`。

### 3.3 crates 评估与结论

| crate | 最新版 | 许可证 | 结论 |
|---|---|---|---|
| `h2` | **0.4.20**（2026-10-06） | **MIT** | ✅ 采用。shadow connection 方案；不要试图找公开 frame API |
| `httparse` | **1.10.1**（2025-03-03） | **MIT OR Apache-2.0** | ✅ HTTP/1.1 解析替换手写行解析 |
| `hpack` | **0.3.0**（**2015-12-16**） | MIT | ❌ **不要用**。11 年未更新，只支持静态表 + 有限动态表语义；HPACK 动态表正确性恰恰是最容易错的部分，交给 h2 |
| 自研 H2 parser | — | — | ❌ 明确否决。HPACK Huffman 表 + 动态表 + CONTINUATION 状态机的正确性成本远超收益 |

> 注：`h2` 内部自带 hpack 实现（未单独发布），所以"用 h2"等于"用经过 hyper 生产验证的 HPACK"。

### 3.4 SSE over H2 与 gRPC

- **SSE over H2**：`text/event-stream` 在 H2 里**没有 chunked transfer-encoding**——
  分帧由 DATA 帧边界完成，`Content-Length` 通常缺失。当前 `sse_processor` 按
  `\n\n` 切帧（`sse_processor.rs:652` `find_frame_boundary`），这个逻辑**本身与传输无关，
  可以保留**；但**入流必须是解复用后的单 stream 字节流**，不能再把整条连接的字节丢给它。
- **gRPC**：gRPC = H2 + `content-type: application/grpc` + 5 字节长度前缀消息
  （1 B compressed flag + 4 B big-endian length）+ `trailers`。
  两个额外要求：（a）必须读 **trailers**（`grpc-status`/`grpc-message` 在 trailers 里，
  不在 headers）；（b）`DATA` 帧里是**多个** `Length-Prefixed-Message`，
  必须按前缀切分，不能当连续 SSE 文本。
  当前 `projection.rs` 完全没有 gRPC 概念，这是 2026 年 MCP/agent 流量的现实缺口。

---

## 4. 增量投影与存储

### 4.1 现状为什么不可扩展

`project_events(run_id, path)` 的语义是"从零重建整个世界"：
打开文件 → `BufReader::take(64 MiB+1)` → 逐行 `serde_json::from_str` → 建
`HashMap<pid, Proc>` → 配对 → 构造 sessions/trajectories/spans/stats/inspectors
（`projection.rs:654-980`）。**每次调用都是 O(文件大小 + 事件数)**，没有记忆。

这带来三个具体后果：

1. **API 延迟随 run 时长线性增长**（p95 直接由产物大小决定）；
2. **1 GB 产物永远只能看到前 64 MiB / 20 000 事件**，且 `truncated` 只在响应里提示，
   用户看到的 `stats` 是**错的但不报错**（`telemetry.rs:218-221` 直接把
   `projected.diagnostics` 附在 200 响应上）；
3. **同一进程内多个并发请求各自重建一份**，内存峰值 = 请求数 × 投影大小。

### 4.2 必须实现的机制（逐项）

| 机制 | 具体要求 |
|---|---|
| **文件指纹** | `(st_dev, st_ino, st_size, st_mtime_ns)` 四元组。**必须含 dev+ino**——只看 size/mtime 会把"轮转后同名新文件"误判为"旧文件追加" |
| **偏移 checkpoint** | 记录 `byte_offset` + **最后一条完整行的结束位置**。绝不在半行处提交 |
| **半行处理** | 读到 EOF 时若尾部无 `\n`，回退到最后一个 `\n`，剩余字节留在 carry buffer |
| **轮转检测** | 每轮 `stat` 一次；若 `(dev,ino)` 变化 → 视为新文件，`offset=0`，旧投影标记为 `sealed` |
| **崩溃恢复** | checkpoint 只在**投影事务提交之后**更新；启动时校验 checkpoint 与 fingerprint 一致，不一致则**从 0 重建**（而不是从可疑偏移续读） |
| **原子快照** | SQLite：`BEGIN IMMEDIATE … COMMIT`；文件：`write tmp + fsync + rename`（同目录） |
| **有界内存** | 投影按 session 分片，每 session 有明确行数上限（现在 2000/500 是合理的），超限**换出**到 SQLite 而不是丢弃 |
| **背压** | tailer 用有界 channel（如 4096）连接 analyzer → projector；满了**阻塞 BPF 读者**而不是丢事件；同时把"阻塞时长"记为 metric |

### 4.3 存储选型对比（面向"单二进制 + 单机"约束）

| 方案 | 单二进制 | 并发读 | 崩溃恢复 | 全文检索 | 写入放大 | 主要风险 |
|---|---|---|---|---|---|---|
| **内存投影** | ✅ | ✅（`RwLock`/`arc-swap`） | ❌ 全丢 | ❌ | 无 | 内存峰值 = 全部 run |
| **SQLite WAL** | ✅（`rusqlite` bundled） | ✅ 读写不互阻 | ✅ WAL replay | ⚠️ 需 FTS5 编译特性 | 低 | **checkpoint starvation** → WAL 无界增长 |
| **DuckDB** | ⚠️ 单个二进制，但 +~30 MB 且引入 C++ 工具链 | ✅ MVCC | ✅ | ❌（需另配） | 中 | 嵌入模式仍是**单写进程**；查询期内存不设限 |
| **Parquet 文件** | ✅（`parquet` 60.1.0） | ✅ 只读 | ✅（不可变） | ❌ | 极低 | **不可变**：每次都要重写，不适合"边跑边查" |
| **ClickHouse local** | ❌ 独立进程/二进制 | ✅ | ✅ | ✅ | 低 | 部署复杂度直接违反"单二进制" |
| **Tantivy** | ✅ | ✅（reader reload） | ✅（commit/merge） | ✅ 强 | 中 | segment merge 的 CPU/IO 毛刺；schema 演进麻烦 |

一手依据：

- **SQLite WAL**：读不阻塞写、写不阻塞读；但官方明确警告 **checkpoint starvation**——
  "if a database has many concurrent overlapping readers and there is always at least one
  active reader, then no checkpoints will be able to complete and hence the WAL file will grow
  without bound"，缓解手段是制造 "reader gaps" 或用 `SQLITE_CHECKPOINT_RESTART`/`TRUNCATE`
  （<https://www.sqlite.org/wal.html> §2.2, §6）。另外 3.51.3 修复了一个
  **WAL-reset 数据损坏 bug**（影响 3.7.0–3.51.2，需要多连接并发写/checkpoint 才触发），
  `rusqlite` **bundled** 特性会打包 SQLite 源码 → **必须确认 bundled 的 SQLite ≥ 3.51.3**。
- **OpenObserve**：Rust + **Parquet 列存 + S3-native + 单二进制**，但它选择的是
  **不可变**语义（"All data in OpenObserve is immutable — once ingested, it cannot be
  modified or deleted"），许可证 **AGPL-3.0**
  （<https://github.com/openobserve/openobserve> README, main）。
  → **代码不可抄（AGPL 传染），架构思想可借鉴**（列存 + 分区裁剪 + 缓存）。
- **Quickwit**：Tantivy 之上做 **split**（不可变小索引）+ **fast field**（列存，等价于
  Lucene doc values）+ **hotcache**（"open a split in less than 60ms, even on high latency
  storage"），单机可用本地盘 + 本地文件 metastore
  （<https://quickwit.io/docs/overview/architecture>，v0.9.0 文档）。
  注意：**Quickwit 已被 Datadog 收购**，长期独立维护存在不确定性 → 借鉴 split/hotcache 设计，
  不要把产品当依赖。
- **Datasette**：以 SQLite **immutable** 模式打开数据库，因此可以安全接受任意 SQL；
  只读、不支持 INSERT/UPDATE（<https://docs.datasette.io/en/latest/sql_queries.html>）。
  → 印证"**只读快照 + 不可变文件**"是最省心的并发模型。
- **Tantivy 0.27.0**（MIT）：segment 化倒排索引，新文档写新 segment，
  后台线程合并（`quickwit-oss/tantivy` ARCHITECTURE.md）。

### 4.4 推荐落点

```
                    ┌──────────────────────────────────────────┐
  JSONL (trace.log) │  Tailer: fingerprint(dev,ino,size,mtime) │
  + rotation        │          + byte_offset checkpoint        │
                    └───────────────┬──────────────────────────┘
                                    │ 有界 channel（背压）
                                    ▼
                    ┌──────────────────────────────────────────┐
                    │  Incremental Projector（单写者）          │
                    │  sessions / exchanges / spans / stats     │
                    └───────┬──────────────────────┬───────────┘
                            │ 提交事务              │ 快照发布
                            ▼                      ▼
              ┌───────────────────────┐   ┌──────────────────────┐
              │ SQLite WAL (单文件)    │   │ ArcSwap<Projection>  │
              │ schema_version +      │   │  (只读, 无锁读路径)   │
              │ checkpoint 表         │   └──────────┬───────────┘
              └───────────────────────┘              │
                                                     ▼
                                        HTTP API 只读 ArcSwap 快照
```

**关键设计决策**：

- **写入侧只有一个 owner**（projector），读侧通过 `ArcSwap` 拿不可变快照 →
  彻底消除"每请求重建"，也天然满足并发读。
- **SQLite 是持久化 + 跨进程共享（CLI/TUI 也能读），不是查询加速器**。
  查询加速靠内存里的 materialized 结构。
- **全文检索先不做**。当前查询都是"按 run/session/时间取结构化行"，
  不是"在 prompt 文本里搜关键词"。**Tantivy 是 v2 需求**，
  引入时机 = 出现"跨 run 搜 '那个报错的 tool result'"这类需求。届时**单独一个 .tantivy 目录**，
  与投影解耦（Quickwit 的 split 思路），不要塞进同一个 SQLite。
- **DuckDB / Parquet 不进 v1**：我们的事件是**高基数、低列数、强时间序**，
  且需要"边跑边查最新"；Parquet 不可变 + DuckDB 单写进程都不匹配。
  只有当出现"跨 100 个 run 做聚合分析"时才考虑导出 Parquet 供离线分析（`parquet` 60.1.0，Apache-2.0）。

---

## 5. 查询 / API 规模化

### 5.1 分页与游标稳定性（当前是坏的）

`serve_trajectory` / `serve_inspector` 的 cursor 是**数组下标**：

```rust
let cursor = cursor.unwrap_or(0).min(rows.len());
rows = rows.split_off(cursor);
```

（`telemetry.rs:169-170,286-287`）。这意味着：

- 直播中新增事件会让**同一 cursor 返回不同行**（行在数组尾部追加，问题尚可）；
- 但 `MAX_TRAJECTORY_PER_SESSION` 的 `rows.drain(..rows.len()-2000)` 会**从头部丢弃**
  （`projection.rs:950`）→ 数组整体左移 → **同一 cursor 直接跳过一整段数据**；
- `truncated` 变化时 cursor 语义完全改变。

**必须改成 keyset（seek）分页**：cursor = `(timestamp_ns, event_seq)` 的不透明编码
（base64url 或 `<ts>_<seq>`），查询语义是 `WHERE (ts,seq) > (?,?) ORDER BY ts,seq LIMIT n`。
这也是 Datasette 的 `_next` 与所有大规模 API 的通行做法——**偏移分页在写入型数据集上永远不稳**。

### 5.2 事件回放必须流式化

`serve_events_file()` 的 `Value::Array(events)` 在 1 GB 产物上等于 OOM。
替换为：

- `GET /api/runs/{id}/events?cursor=<opaque>&limit=500` → 返回
  `{items:[...], next_cursor, exhausted}`（与现有 `InspectorResponse` 形状一致，前端改动小）；
- 或 `text/event-stream` 逐行推送（已有 SSE 基础设施）；
- **绝不**在响应里构造巨型 `serde_json::Value` 树——用 `Serialize` 直接写
  `hyper::body::StreamBody`，边读文件边发。

### 5.3 聚合缓存

`serve_stats` / `serve_sessions` 的结果是**纯函数**（run 内容 → 投影）。
在 `ArcSwap<Projection>` 之上，stats/sessions **零额外计算**（投影时已算好）。
不要引入通用缓存层（`moka` 0.12.16 等）——那是给"无法预计算"的场景用的；
我们是"本来就该增量算"的场景。**缓存是投影的替代品，不是补充品。**

若确有昂贵聚合（如跨 session 的 token 直方图），用
`(projection_version, query_hash)` 做 key，`moka` 的 `policy.max_capacity` 给定上界。

### 5.4 SSE / WebSocket push

当前 SSE 已具备：`broadcast(1000)` → `BroadcastStream` → `Lagged` 转
`event_type:"lag"`（`live_sse.rs:18`；`main.rs:1261`）。这个设计是对的，
**lag 事件让客户端知道自己漏了**，比静默丢好。

需要补的：

1. **心跳已有 30 s**（`web.rs:229-231` 注释），但要确保 heartbeat 不占用 broadcast 容量
   （它应该是 stream 侧的 `tokio::time::interval`，不是事件）；
2. **每连接有界缓冲**：SSE 是慢消费者，`broadcast` 满了会拖累生产者。
   当前 `broadcast` 满时 `send()` 返回 `Err` 而非阻塞 → 生产者不受影响，✅ 正确；
   但**必须计数 `sse_lagged_total`**，否则前端看不到的丢失在服务端也无痕；
3. **WebSocket 不必要**。SSE 单向足够（所有推送都是 server→client），
   WS 只增加握手、ping/pong、帧掩码的复杂度。**明确不建议引入**。

### 5.5 ETag / 条件请求 / 压缩

- **静态资产**：Next.js export 的 `/_next/static/**` 文件名带 content hash →
  可以 `Cache-Control: public, max-age=31536000, immutable`（现在已经是，`web.rs:483-487` ✅）
  **再加 `ETag`**（用文件内容的 sha256 前 16 字节，**启动时算一次**并缓存，
  不要每请求算）。命中 `If-None-Match` 直接 `304`，省掉 body。
  对 `.html`（`no-cache`）尤其有价值：每次导航都重传 HTML 是纯浪费。
- **压缩**：资产在**构建时**预压缩成 `.br`/`.zst` 并随 rust-embed 打包，
  运行时按 `Accept-Encoding` 选一个直接发（`Content-Encoding: br`）。
  **不要运行时压缩**——一次 gzip 一个 500 KB 的 JS chunk 是几十毫秒 CPU，
  而构建时压缩是零成本。这一点 `zstd` 0.14.4（BSD-3-Clause）、`brotli` 9.1.1
  （BSD-3-Clause AND MIT）、`flate2` 1.1.11（MIT OR Apache-2.0）都能做，
  但**只有 zstd/brotli 值得用**（gzip 已被 brotli 全面压制）。
- **API 响应**：JSON 响应 > 4 KiB 时才压。**注意**：`/api/live/events` 是
  `text/event-stream`，**压缩会破坏增量刷出**（压缩器要缓冲），必须跳过。
- **`Vary: Accept-Encoding`** 必须加，否则中间缓存会串味。

### 5.6 多 run 索引

`serve_runs_index_api()` 每次请求扫目录（`web.rs:569-621`）。改为：

- SQLite 里一张 `runs(run_id PK, started_at, summary_json, has_db, has_events, size_bytes)`；
- `RunStart` 时 INSERT，`RunEnd` 时 UPDATE；
- 扫描目录只在**启动时**做一次 reconcile（发现"磁盘上有但表里没有"的 run 补登记）。

### 5.7 并发读者与 DoS 边界

| 边界 | 现状 | 要求 |
|---|---|---|
| 最大并发连接 | ❌ 无限制（`web.rs:148-159` 无约束 spawn） | `Semaphore`，默认 256，超限回 `503` |
| header 读超时 | ❌ 未注册 `Timer`，hyper 无法生效 | `.timer(TokioTimer::new()).header_read_timeout(Duration::from_secs(10))` |
| header 大小 | 默认 `max_buf_size ~400kb`、`max_headers 100` | 显式设 `max_header_size(16*1024)`，否则 400 KB/连接的慢速攻击可行 |
| 请求体大小 | GET-only，风险低 | 保持 GET-only；若将来加 POST，设 `Content-Length` 上限 |
| 响应体大小 | ❌ 无上限（整文件回放） | 单响应 ≤ 8 MiB，超出必须分页 |
| 单 IP 速率 | ❌ 无 | loopback 单用户场景可后置；但**至少**要有全局 QPS 上限 |
| 慢查询 | ❌ 无 | 投影读是内存操作，天然快；但 DB 回退路径要有 20 s deadline（已有范式，`web.rs:1833`） |

### 5.8 hyper 1.x vs axum

**结论：保留 hyper 1.12.0，不引入 axum 0.8.9。**

理由（基于现状，不是偏好）：

1. 现有路由是**手写 match**（`web.rs:412-432`、`match_session_route`、`match_run_route`），
   只有 ~20 条路径，引 axum 的收益（提取器、中间件、路由宏）边际；
2. axum 会带来 `tower` 0.5.3 + `tower-http` 0.7.1 依赖树，而我们需要的那几个中间件
   （压缩、ETag、限流、超时）**每个都是 20-40 行手写代码**，且手写能精确控制
   "SSE 不压缩"这类例外；
3. **但**如果要引入 `tower-http` 的 `CompressionLayer`/`SetResponseHeaderLayer`，
   就等于半只脚进了 tower 生态——此时 axum 的边际成本才变低。
   **建议：先手写（复用 `hyper-util` 0.1.21 的 `TokioTimer`/`TokioIo`），
   如果中间件超过 5 个再评估 axum。**

必须显式设置的两项（hyper 1.12.0 文档）：
`.timer(...)` 与 `.header_read_timeout(...)`，否则"默认 30 s"形同虚设
（见 §6.4 引用原文）。

---

## 6. Collector 自观测

### 6.1 必须暴露的指标（Prometheus text format）

```
# 采集侧（来自 BPF map + runner 解析）
mtl_bpf_dropped_total{reason="ringbuf_full"|"pending_table"|"user_read"}
mtl_bpf_events_total{source="ssl"|"process"|"stdio"|"system"}
mtl_bpf_event_bytes{quantile="0.5"|"0.99"}        # 事件大小分布
mtl_probe_attach{target="claude",funnel="boring_ssl",state="attached"|"failed"}
mtl_probe_events_silent_seconds{funnel="rustls"}   # attach 成功但零事件的时长 ← 关键

# 分析链
mtl_analyzer_latency_seconds{stage="sse"|"http"|"connbuf"|"normalize",quantile="0.5"|"0.95"|"0.99"}
mtl_analyzer_dropped_total{stage,reason}           # partial/incomplete/cap
mtl_pipeline_backpressure_seconds_total{stage}     # 有界 channel 阻塞时长

# 投影
mtl_projection_events_total{run}
mtl_projection_lag_bytes{run}                      # 未消费的 JSONL 字节数
mtl_projection_truncated{run}                      # 0/1
mtl_projection_checkpoint_resets_total{run}

# 服务
http_requests_total{route,status}
http_request_duration_seconds{route,quantile}
mtl_sse_clients
mtl_sse_lagged_total                              # 前端漏事件
mtl_sqlite_wal_bytes{db}                          # ≥ 阈值即告警
```

### 6.2 OpenTelemetry Rust SDK 的可行性（一手状态）

OpenTelemetry Rust 官方 README 的项目状态表（main 分支，2026-11 快照）：

| 组件 | 状态 |
|---|---|
| Metrics-API / Metrics-SDK / Metrics-OTLP Exporter | **Stable** |
| **Metrics-Prometheus Exporter** | **Beta** |
| Traces-API / SDK / OTLP Exporter | **Beta** |
| Logs-API / SDK / OTLP Exporter | Stable |

（<https://github.com/open-telemetry/opentelemetry-rust> README "Project Status"）

**判断**：

- 我们要的是**本地 `/metrics` 端点被 Prometheus 抓**，不是 OTLP 推远端。
  这条路上 OTel 的 Prometheus exporter 是 **Beta**，而 API/SDK 是 Stable——
  **为了一个 Beta exporter 引入 `opentelemetry` 0.33.1 + `opentelemetry_sdk` 0.33.1
  （均 Apache-2.0）整棵树，性价比低**。
- **推荐**：`metrics` 0.24.6（MIT）门面 + `metrics-exporter-prometheus` 0.18.3
  （MIT AND Apache-2.0）。约 2 个 crate，`/metrics` 端点 15 行代码，
  完全满足"counter/gauge/histogram + text exposition"。
- **何时切 OTel**：当需要 OTLP 推送到远端 collector、或需要 W3C traceparent 跨进程传播时。
  届时 `opentelemetry-otlp` 是 Stable，且**只替换 exporter，不动埋点代码**（metrics 门面模式的优势）。

### 6.3 日志采样

`web.rs:315` 对**每个请求**打 `log::info!("📨 {} {}", method, path)`。
SSE 长连接 + 健康检查轮询会把日志打爆。要求：

- 访问日志改为**结构化 + 采样**：`/health` `/live` `/ready` 降为 `debug`；
  `/api/live/events` 只在连接建立/断开时打；
- 提供 `MTL_LOG_SAMPLE_RATE`（默认 1.0，生产 0.1）；
- **敏感面**：不可 log 明文（`web.rs:258-260` 已有安全注释，日志侧要同样对待）。

### 6.4 引用：hyper 超时的真实语义

> "Set a timeout for reading client request headers. … Requires a [`Timer`] set by
> [`Builder::timer`] to take effect. Panics if `header_read_timeout` is configured
> without a [`Timer`]. … Default is 30 seconds."
> — hyper 1.12.0 `server::conn::http1::Builder::header_read_timeout`
> (<https://docs.rs/hyper/latest/hyper/server/conn/http1/struct.Builder.html>)

即：**不调用 `.timer()` = 没有 header 超时**（默认值需要一个 Timer 才能被驱动）。

---

## 7. 目标架构

```
┌─────────────────────────────── 内核侧 ───────────────────────────────┐
│  tls_capture.bpf.c                                                   │
│   ├── symbol uprobes      (OpenSSL/GnuTLS/NSS: SSL_read/_ex,         │
│   │                        SSL_write/_ex/_ex2, SSL_peek)             │
│   ├── static BoringSSL    (offset uprobes, fingerprint registry)     │
│   ├── rustls funnel       (PlaintextSink::write/_vectored,           │
│   │                        CommonState::buffer_plaintext)            │
│   └── go funnel           (crypto/tls Conn.Write/Read, ABI-aware)    │
│   ringbuf 64 MiB ── drop counters (per-reason) ──┐                   │
└──────────────────────────────────────────────────┼───────────────────┘
                                                   │
┌──────────────────────────── 用户态 ──────────────▼───────────────────┐
│  Runner (per target pid)                                             │
│   → EventStream（有界 channel，背压）                                 │
│        │                                                             │
│        ▼                                                             │
│  Analyzer chain (顺序、无锁、单线程 per run)                          │
│   PayloadNormalizer → ConnectionBuffer → ProtocolRouter              │
│        ├── HTTP/1.1  → httparse 1.10.1                               │
│        └── HTTP/2    → h2 0.4.20 shadow connection (per direction)   │
│              └── HPACK / stream-id / gRPC / SSE                      │
│   → SSEProcessor → HTTPParser → CallObservation → …                  │
│        │                                                             │
│        ▼                                                             │
│  Projector（单写者）                                                  │
│   ├── ArcSwap<Projection>  ← 读路径（零锁、零重算）                    │
│   └── SQLite WAL           ← 持久化 + CLI/TUI 共享                    │
│        (schema_version, file_checkpoint, runs)                       │
│                                                                      │
│  Server (hyper 1.12.0 + TokioTimer)                                  │
│   /metrics  /health  /ready                                          │
│   /api/runs/{id}/*   ← keyset 游标 + 流式回放 + ETag                  │
│   /api/live/events   ← SSE（不压缩、lag 计数）                         │
│   /_next/static/**   ← 预压缩 brotli + ETag + 304                    │
└──────────────────────────────────────────────────────────────────────┘
```

### 7.1 模块边界（新增/改造）

| 模块 | 路径 | 职责 | 状态 |
|---|---|---|---|
| `capture/fingerprint` | `collector/src/capture/fingerprint.rs` | 指纹 registry 加载/校验/匹配 | **新增** |
| `protocol/h2_shadow` | `collector/src/framework/analyzers/h2_shadow.rs` | duplex + h2 handshake + 流控释放 + gRPC 切分 | **新增** |
| `protocol/router` | `.../analyzer/protocol_router.rs` | 按首帧字节判别 H1/H2/gRPC/SSE | **新增** |
| `projection/checkpoint` | `collector/src/telemetry/checkpoint.rs` | fingerprint + offset + 崩溃恢复 | **新增** |
| `projection/incremental` | `collector/src/telemetry/projector.rs` | 增量投影 + ArcSwap 发布 | **新增** |
| `projection/store` | `collector/src/telemetry/store.rs` | SQLite WAL schema/migration/事务 | **新增** |
| `server/metrics` | `collector/src/server/metrics.rs` | `/metrics` text exposition | **新增** |
| `server/limits` | `collector/src/server/limits.rs` | Semaphore + 超时 + 响应上限 | **新增** |
| `telemetry::project_events` | 现有 | **降级**为"一次性/测试用全量重建"，请求路径禁止调用 | **改造** |
| `connection_buffer` | 现有 | key 加 `direction`/`stream_id`；cap 可配置 | **改造** |
| `http_parser` | 现有 | 换成 `httparse`，保留 `HTTPMessage` 输出类型 | **改造** |

### 7.2 关键数据结构

```rust
/// 每个目标进程一条捕获会话
struct CaptureSession {
    pid: u32,
    binary: BinaryIdentity,        // dev, ino, build_id, sha256_prefix
    funnel: FunnelKind,            // Symbol | StaticBoringSsl | Rustls | Go | Stdio
    hooks: Vec<HookState>,         // addr, kind(Enter/Return), function, hits
    conns: HashMap<ConnKey, Conn>,
}

/// 连接键：必须含方向，否则 H2 两侧视角会互相覆盖
#[derive(Hash, Eq, PartialEq)]
struct ConnKey { pid: u32, ssl_ptr: u64, direction: Direction }

/// H2 影子连接的 per-connection 状态
struct H2Shadow {
    tx: DuplexWrite,               // 喂入捕获到的明文字节
    streams: HashMap<u32, StreamState>,
    hpack: HpackState,             // 由 h2 内部维护，这里只持句柄
}

/// 投影检查点（崩溃恢复的最小状态）
struct FileCheckpoint {
    dev: u64, ino: u64, size: u64, mtime_ns: i128,
    committed_offset: u64,         // 最后一个完整行之后
    schema_version: u32,
}

/// 不可变投影快照（读路径唯一入口）
struct Projection {
    version: u64,                  // 单调递增，用于 ETag / 缓存失效
    run_id: String,
    sessions: HashMap<String, SessionView>,
    exchanges: HashMap<String, Vec<ExchangeView>>,
    stats: HashMap<String, SessionStats>,
    diagnostics: Diagnostics,      // truncated / dropped / lagged
}
```

### 7.3 Crate 清单（版本/许可证快照 2026-11-15，均来自 crates.io API）

**已用、建议升级**（当前 `collector/Cargo.toml` 版本已落后）：

| crate | 当前 | 建议 | 许可证 | 说明 |
|---|---|---|---|---|
| `rusqlite` | 0.31 | **0.42.0** | MIT | bundled SQLite 需 ≥ 3.51.3（WAL-reset bug） |
| `zstd` | 0.13 | **0.14.4** | BSD-3-Clause | 仅解码用；若做响应压缩需重新评估 |
| `brotli` | 7 | **9.1.1** | BSD-3-Clause AND MIT | 构建时预压缩 |
| `sha2` | 0.11.0 | **0.11.1** | MIT OR Apache-2.0 | ETag |
| `hyper` | 1.0 | **1.12.0** | MIT | 需配 `timer()` |
| `rust-embed` | 8.7 | **8.14.0** | MIT | 支持预压缩资产 |

**新增**：

| crate | 版本 | 许可证 | 用途 | 风险 |
|---|---|---|---|---|
| `h2` | **0.4.20** | **MIT** | H2 影子连接（帧/HPACK/多路复用） | 需处理流控与双方向 |
| `httparse` | **1.10.1** | **MIT OR Apache-2.0** | HTTP/1.1 解析 | 低 |
| `metrics` | **0.24.6** | **MIT** | 指标门面 | 低 |
| `metrics-exporter-prometheus` | **0.18.3** | **MIT AND Apache-2.0** | `/metrics` | 低 |
| `arc-swap` | **1.9.5** | MIT OR Apache-2.0 | `ArcSwap<Projection>` 无锁读 | 低 |
| `notify` | **8.2.2** | **CC0-1.0** | 文件变更监听（可选，轮询兜底） | **CC0 不是 OSI 批准但无专利/署名负担**；仍建议默认用 `stat` 轮询 |
| `memmap2` | **0.9.12** | **MIT OR Apache-2.0** | 大 JSONL 顺序读 | 低 |
| `tokio-util` | **0.7.20** | **MIT** | `io::duplex`、`LengthDelimitedCodec` | 低 |
| `bytes` | **1.12.1** | **MIT** | 零拷贝切片 | 低 |

**明确不引入**：

| crate | 为什么不 |
|---|---|
| `axum` 0.8.9 (MIT) | 20 条手写路由不需要；见 §5.8 |
| `duckdb` 1.20000.2 (MIT) | 单写进程 + C++ 工具链 + ~30 MB；不匹配"边跑边查" |
| `parquet` 60.1.0 / `arrow` 60.1.0 (Apache-2.0) | 不可变；仅在离线导出时用 |
| `tantivy` 0.27.0 (MIT) | v1 无全文检索需求；v2 再评估 |
| `opentelemetry` 0.33.1 (Apache-2.0) | Prometheus exporter 仍是 Beta；`metrics` 门面够用 |
| `hpack` 0.3.0 (MIT) | **2015 年后未更新**，HPACK 动态表正确性不可赌 |
| `moka` 0.12.16 | 投影已是预计算，缓存是替代品不是补充 |

**复用上游代码的许可证边界（重要）**：

| 上游 | 许可证 | 能否复制代码 | 依据 |
|---|---|---|---|
| `gojue/ecapture` | **Apache-2.0** | ✅ 可以（保留 NOTICE） | `LICENSE` 原文 |
| `eunomia-bpf/agentsight` | ADR-0020 记为 MIT，但 **`bpf/codex_offsets.h` 头显式 `SPDX-License-Identifier: (LGPL-2.1 OR BSD-2-Clause)`** | ⚠️ **逐文件核对** | 该文件首行 |
| `openobserve/openobserve` | **AGPL-3.0** | ❌ **不可复制**（网络分发传染） | README "License" |
| `quickwit-oss/tantivy` | MIT | ✅ | crates.io |
| SQLite | Public Domain | ✅ | sqlite.org/copyright |

> **行动项**：在 `scripts/audit_deps.py` 里加一条"上游源码引用清单"检查，
> 记录每个借鉴文件的 repo + commit + SPDX，避免 LGPL/AGPL 文件被无意吸收。

---

## 8. 性能测试计划

### 8.1 基线场景

| 场景 | 输入 | 目的 |
|---|---|---|
| S1 空载 | 无流量，服务启动 | 内存地板、启动时间、资产解压耗时 |
| S2 单 agent 交互 | Claude Code 跑 100 轮 tool call | 端到端正确性 + p95 |
| S3 H2 流式 | mock H2 服务端，1 个长 SSE（>2 MiB） | SSE over H2 分帧 + 内存 |
| S4 gRPC | mock gRPC，100 个 unary + 1 个 stream | trailers + 长度前缀切分 |
| S5 高吞吐 | 合成 SSL 事件 50k eps，持续 10 min | 丢包率、背压、CPU |
| S6 大产物 | **1 GB JSONL**（≈ 400 万事件） | 投影时间、API 延迟、内存天花板 |
| S7 多 run | 100 个 run 目录 | run 索引、切换、并发读 |
| S8 慢客户端 | 100 个 SSE 客户端只读不消费 | broadcast 满、lag 计数、生产者不受影响 |

### 8.2 硬指标（建议写进 `scripts/verify.sh` 的预算文件）

| 指标 | 目标 | 测量方法 |
|---|---|---|
| 捕获吞吐 | **≥ 50 000 events/s**，`ringbuf_full` 丢包 < 0.01% | S5，`/metrics` 前后差值 |
| 投影延迟 | 1 GB 产物**增量**投影 ≤ 60 s（后台完成，不阻塞 API）；API 首个可用响应 ≤ 200 ms | S6，先跑 `project` 子命令预热 |
| API p95 | 单 run、10 万事件：**p95 ≤ 50 ms**；100 并发读者下 **p95 ≤ 150 ms** | `oha`/`wrk`，route 维度 |
| API 内存 | **稳态 RSS ≤ 512 MiB**；1 GB 产物投影后 **≤ 1.2 GiB** | `/proc/self/status` VmRSS + `heaptrack` |
| 单响应体 | **≤ 8 MiB**（强制分页） | 断言 `Content-Length` |
| 服务启动 | **≤ 800 ms**（含资产解压；预压缩后应 ≤ 300 ms） | S1 |
| SSE 内存 | 100 客户端 ≤ 20 MiB 额外内存 | S8 |
| SQLite WAL | 稳态 **≤ 64 MiB**，且 `wal_bytes` 不单调增长 | `/metrics` + 持续 1 h |
| 崩溃恢复 | kill -9 后重启，**数据不丢已提交部分、不重复计数** | 注入测试 |

### 8.3 测试工具与前置

- **合成事件生成器**：`env/` 下加一个 Rust bin，直接产 JSONL（绕开 BPF，纯投影压测）。
- **H2/gRPC mock**：用 `h2` 自己写 mock 服务端（顺便验证 shadow 解析的对偶性）。
- **故障注入**：文件轮转、半行截断、checkpoint 不匹配、SQLite busy、广播满。
- **回归门**：把 S5/S6 的关键数字写进预算文件，**只降不升**（遵循仓库既有预算规则）。

---

## 9. 需要 ADR 的事项

| # | 事项 | 为什么必须 ADR |
|---|---|---|
| **ADR-A** | **投影架构变更**：`project_events` 从"每请求全量"改为"增量 projector + ArcSwap 快照 + SQLite WAL" | 改变数据流主链路与内存模型；引入新的持久化 schema；影响 CLI/TUI/前端三处读者 |
| **ADR-B** | **HTTP/2 影子连接**（h2 0.4.20 + duplex）作为 H2/gRPC 解析方案 | 引入"被动观察者跑协议状态机"这一新范式；明确"不用于协议违规判定"的边界；涉及流控与双方向配对语义 |
| **ADR-C** | **TLS 指纹 registry** 化（Bun/rustls/Go 的 offset 表外置 + 版本化 + 校验） | 把"构建相关常量"提升为"可分发的数据资产"，涉及供应链与安全（指纹错误 = 错误归因）；需定义校验与失败诊断契约 |
| **ADR-D** | **API 契约变更**：cursor 从数组下标改 keyset；`/api/events` 全量回放改分页 | 破坏性 API 变更，前端同步改造；需定义 cursor 不透明编码与兼容期 |
| **ADR-E** | **自观测契约**：`/metrics` 指标名/标签集合冻结 + 关键 SLO 门 | 指标名一旦发布即为契约；需定义 cardinality 上限（避免 `run_id` 进 label 导致基数爆炸） |
| **ADR-F** | **上游代码复用许可边界**（ecapture Apache-2.0 / AgentSight 逐文件 SPDX / OpenObserve AGPL 禁用） | 法务边界，且已有 ADR-0020 引用 AgentSight 但未记录逐文件 SPDX 差异 |

**ADR-0020 需要补的一处**：其 Outcome 只声明"只重组 HTTP/1.1"，
**而那句话本身已过时**（ADR-0024 实现了 HTTP/2 解析，实测 144/144 请求、140/140 响应，
见 ADR-0264/0265 的清理）。**仍然成立的缺口**是未记录
**`SSL_write_ex/_ex2`、`SSL_sendfile`、`SSL_read_ex` 的覆盖面缺口**（§2.3）——
建议在 ADR-0020 追加"已知 API 覆盖缺口"小节，否则未来"零事件"仍无法归因。

---

## 10. 来源

### 本仓源码（2026-11-15 工作区快照）

- `collector/src/server/web.rs`（4515 行）：路由、SSE、资产、DB 快照导出
- `collector/src/server/telemetry.rs`：per-request 全量投影
- `collector/src/server/assets.rs`：rust-embed + 临时目录解压
- `collector/src/telemetry/projection.rs`：`MAX_BYTES=64MiB`/`MAX_EVENTS=20_000`
- `collector/src/framework/analyzers/connection_buffer.rs`：`MAX_ASSEMBLY_BYTES=64KiB`、`MAX_CONNECTIONS=64`
- `collector/src/framework/analyzers/http_parser.rs`：手写 HTTP/1.1 行解析
- `collector/src/framework/analyzers/sse_processor.rs`：帧/累加器上限
- `bpftools/tls_capture/tls_capture.h`：`RING_BUFFER_SIZE (64*1024*1024)`、`tls_drop_reason`
- `bpftools/tls_capture/tls_capture.bpf.c`：`bpf_ringbuf_reserve` + `inc_dropped`
- `docs/adr/0020-multi-strategy-tls-capture.md`：多策略 TLS 捕获决策与边界

### 上游实现

1. **AgentSight**（eunomia-bpf），commit `bb99b66f8f98e4b9f8b1769a3da0a8fbbe26b6c3`，v1.0.31
   - `bpf/codex_offsets.h`：rustls 0.23 `PlaintextSink::write`/`write_vectored` 指纹、
     Grok `CommonState::buffer_plaintext`、`CODEX_MAX_RUSTLS_OFFSETS=64`、
     文件头 `SPDX-License-Identifier: (LGPL-2.1 OR BSD-2-Clause)`
     <https://raw.githubusercontent.com/eunomia-bpf/agentsight/bb99b66f8f98e4b9f8b1769a3da0a8fbbe26b6c3/bpf/codex_offsets.h>
   - 运行时/容器/浏览器/MCP 的捕获边界说明
     <https://agentsight.us/blog/why-ai-agent-tls-traffic-is-hard-to-trace/>
2. **AgentSight 论文**，arXiv:2508.02736v2（PACMI'2025），"<3% performance overhead"、
   boundary tracing 定义 <https://arxiv.org/abs/2508.02736>
3. **eCapture**（gojue），commit `8c9caada`，**Apache-2.0**
   - TLS 捕获架构、Go ABI（`kern/go_argument.h:18-128`）、C↔Go 事件 ABI
     <https://ecapture.cnxct.com/en/5-architecture-and-probe-development/5.1-tls-capture-architecture>
   - 许可证 <https://raw.githubusercontent.com/gojue/ecapture/master/LICENSE>
4. **OpenSSL** `SSL_write(3)` master：`SSL_write_ex`(1.1.1)、`SSL_write_ex2`(3.3)、
   `SSL_sendfile`(3.0, 需 kTLS)、`SSL_WRITE_FLAG_CONCLUDE`（QUIC）
   <https://docs.openssl.org/master/man3/SSL_sendfile/>
5. **Linux 内核** kTLS：`networking/tls.html`（内核 7.4.0-rc2 文档树）——
   record layer 下移、`sendfile()` 走 kTLS、TLS 1.3 KeyUpdate 的 `EKEYEXPIRED`、
   `/proc/net/tls_stat` 计数器 <https://docs.kernel.org/networking/tls.html>
6. **SQLite** WAL：读不阻塞写、checkpoint starvation、WAL-reset bug（3.51.3 修复）
   <https://www.sqlite.org/wal.html>
7. **crates.io API**（版本/许可证，2026-11-15 查询）：
   `h2` 0.4.20 MIT · `httparse` 1.10.1 MIT OR Apache-2.0 · `hpack` 0.3.0 MIT（2015）·
   `hyper` 1.12.0 MIT · `hyper-util` 0.1.21 MIT · `http-body-util` 0.1.5 MIT ·
   `axum` 0.8.9 MIT · `tower` 0.5.3 MIT · `tower-http` 0.7.1 MIT ·
   `tokio` 1.54.1 MIT · `tokio-util` 0.7.20 MIT · `bytes` 1.12.1 MIT ·
   `rusqlite` 0.42.0 MIT · `tantivy` 0.27.0 MIT · `duckdb` 1.20000.2 MIT ·
   `parquet` 60.1.0 Apache-2.0 · `arrow` 60.1.0 Apache-2.0 ·
   `opentelemetry`/`opentelemetry_sdk` 0.33.1 Apache-2.0 ·
   `metrics` 0.24.6 MIT · `metrics-exporter-prometheus` 0.18.3 MIT AND Apache-2.0 ·
   `notify` 8.2.2 CC0-1.0 · `memmap2` 0.9.12 MIT OR Apache-2.0 ·
   `crc32fast` 1.5.5 MIT OR Apache-2.0 · `zstd` 0.14.4 BSD-3-Clause ·
   `flate2` 1.1.11 MIT OR Apache-2.0 · `brotli` 9.1.1 BSD-3-Clause AND MIT ·
   `rust-embed` 8.14.0 MIT · `sha2` 0.11.1 MIT OR Apache-2.0 ·
   `base64` 0.23.1 MIT OR Apache-2.0 · `uuid` 1.29.2 Apache-2.0 OR MIT ·
   `nix` 0.32.0 MIT · `libbpf-rs`/`libbpf-cargo` 0.27.2 LGPL-2.1-only OR BSD-2-Clause ·
   `aya` 0.16.0 MIT OR Apache-2.0 · `governor` 0.10.4 MIT · `moka` 0.12.16
8. **hyper 1.12.0** `http1::Builder`：`header_read_timeout` 需 `Timer`（默认 30 s）、
   `max_buf_size ~400kb`、`max_headers 100`
   <https://docs.rs/hyper/latest/hyper/server/conn/http1/struct.Builder.html>
9. **h2 0.4.20**：仅 `client`/`server`/`ext` 公开；"decoupled from TCP or TLS details"
   <https://docs.rs/h2/latest/h2/>
10. **OpenTelemetry Rust** 项目状态表（Metrics Stable、Prometheus Exporter Beta、Traces Beta）
    <https://github.com/open-telemetry/opentelemetry-rust>
11. **OpenObserve** README（main）：Parquet 列存 + S3-native + 单二进制 + **AGPL-3.0** + 数据不可变
    <https://github.com/openobserve/openobserve>
12. **Quickwit** 架构 v0.9.0：splits / fast fields / hotcache（<60 ms 打开 split）/ 本地 metastore
    <https://quickwit.io/docs/overview/architecture>
13. **Datasette**：SQLite immutable 只读模式 <https://docs.datasette.io/en/latest/sql_queries.html>
14. **IETF**：RFC 9113（HTTP/2，帧格式、stream id、`CONTINUATION` 相邻性、SETTINGS）、
    RFC 7541（HPACK 动态表）<https://www.rfc-editor.org/rfc/rfc9113> /
    <https://www.rfc-editor.org/rfc/rfc7541>

> 说明：本文件所有版本号与许可证均于 **2026-11-15** 从上述一手来源直接读取；
> 时间推移后需重新核对，尤其是 Beta 状态的组件与 bundled SQLite 版本。

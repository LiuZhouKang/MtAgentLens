---
status: accepted
date: 2026-11-15
---

# 0024 — HTTP/2 与 gRPC 的被动解析（shadow connection）

## Context

当前 TLS 明文解析只支持 HTTP/1.1（`http_parser.rs` 手写行切分）。2026 年主流 Agent 运行时（Node/OpenSSL、Go、Python、gRPC 工具）大量使用 HTTP/2；SSE over H2 没有 chunked 编码，gRPC 的 status 在 trailers 里。若不解析 H2，实际用户会看到"TLS 命中了但没有任何请求"的静默盲区。

一手调研（`docs/research/2026-11-15-rust-capture-scale.md` §3）：`h2` 0.4.20（MIT）不暴露 frame parser，但可把捕获明文接到 `tokio::io::duplex`，以 server/client 角色跑 shadow handshake，从而复用生产验证过的 frame/HPACK/CONTINUATION/stream-id 实现。`hpack` 0.3.0 十一年未更新，明确否决；自研 HPACK 否决。`httparse` 1.10.1（MIT/Apache-2.0）替代手写 H1 行解析。

## Decision

1. **两个方向的 shadow connection**：
   - 客户端→服务端明文（`SSL_write`）喂给一个 `h2::server::handshake` 影子端；
   - 服务端→客户端明文（`SSL_read`）喂给一个 `h2::client::handshake` 影子端；
   - 两侧都以 `(pid, ssl_ptr, direction)` 为 connection key，以 **stream id** 作为请求/响应配对键；`HEADERS` 解码后的 `:method/:path/:status`、`content-type` 与 DATA 字节进入既有 `CallObservation` 路径。
2. **只解析事实，不判定协议违规**：影子连接看不到真实对端 SETTINGS 的语义约束；不得据此生成"协议错误/攻击"结论，只做字段与配对。
3. **流控必须消费**：每个 `RecvStream` 立即 `recv_data()` 循环并 `flow_control().release_capacity(len)`；否则影子端窗口耗尽会 stall。出站字节全部丢弃，不写回真实连接。
4. **SSE over H2**：把单 stream 的 DATA 字节流交给现有 `sse_processor` 的 `\n\n` 切帧逻辑；不得把整条连接字节混入。
5. **gRPC**：识别 `content-type: application/grpc*`；按 5 字节长度前缀切分 Length-Prefixed-Message；读取 trailers 的 `grpc-status`/`grpc-message`。gRPC 消息体默认只保留元数据与长度，不保留 protobuf 内容（除非显式 capture policy）。
6. **资源边界**：每连接 HPACK 动态表由 h2 管理；每连接 header 上限、并发 stream 上限、duplex buffer 上限全部显式配置；超限记录 diagnostics/drop 计数，不得无界增长。
7. **回退**：H2 解析失败（非 preface、非法帧）时保留原始 TLS 事件与诊断，不得回退成 H1 猜测，也不得丢弃真实 H1 路径。

## Consequences

- 新增 analyzer 阶段（`http2`）与连接状态；H1 与 H2 共用 `CallObservation`/pairing/span 投影，不新增第二套 telemetry DTO。
- 需要在本地用 nghttp2/h2 mock（TLS 明文录制 fixture）做 round-trip 测试；真实 provider 流量仍是环境边界。
- 依赖新增：`h2 = "0.4.20"`、`httparse = "1.10.1"`（均 MIT/Apache-2.0，登记 THIRD-PARTY-NOTICES）。
- 覆盖不到 HTTP/3/QUIC（TLS 之后仍加密且 0-RTT 边界不同）；在 UI/TUI 明确显示 transport 覆盖。

## Confirmation

- fixture：单 stream GET/POST、多路并发 stream、CONTINUATION、HPACK 动态表复用、SSE、gRPC unary/streaming、RST_STREAM、半包/乱序。
- 断言：stream id 配对不串流；SSE 内容不被 H2 DATA 边界切断；gRPC status 从 trailers 读取；H1 回归不退化。
- 性能：每 MB 明文的 CPU/内存上限写入基准；超过连接/stream/header 上限时返回诊断而不是静默丢。

## Addendum 2026-11-15（长连接槽位加固）

- 旧实现把"每请求预开一个 dummy 本地流"的生命周期累计量当并发量，单连接第 101 个累计 stream 后停止 response 投影。现拆成两个显式边界：
  - 并发打开的 dummy map ≤ `max_open_shadow_streams`（默认 128），最旧 stream id 淘汰并产出 `shadow_stream_evicted` 诊断；
  - 生命周期预开 stream 上限（默认 8192），超限产出一次性 `stream_preopen_cumulative_limit` 诊断，原始字节仍完整保留。
- peer `RST_STREAM`/stream error 与已完成响应体都会释放 dummy 槽位并 `send_reset(CANCEL)` 归还服务端并发预算；未预开的 reset id 记入有界 FIFO，槽位打开时立即取消。
- 测试：130 顺序请求在同一条 shadow 连接上 request/response id 完全一致；含 1/3 RST 的 45 请求长连接最后 id 仍配对；有界淘汰与 reset 记忆均有单元测试。剩余边界：100 并发 tracked streams、64 连接、既有 header/frame/DATA/pipe 上限不变。

## Addendum — 2026-11-16：真实 eBPF TLS 捕获验证（G1）

证据：`docs/research/2026-11-15-g1-http2-real.md`（本地 artifact `/tmp/mtl-g1/`）。
被测进程为 Node 24（静态 OpenSSL 3.0.13，导出 `SSL_*` 符号），`tls_capture`
`attach_mode=symbol`、`attached=24`、`core_read/write=true`；单条 TLS 连接内执行
144 个请求（含 6 路复用、真实 CONTINUATION、SSE、gRPC metadata+trailers、130 个
顺序请求、4 个延迟 RST_STREAM）。

结论：**本轮覆盖矩阵内为 PASS（真实捕获 full），矩阵外仍为 partial**。

- 投影与双侧 ground truth 一致：144/144 request facts、140/140 期望 response facts、
  144/144 stream id；method/path/status/content-type 0 mismatch。多路复用、真实
  CONTINUATION（stream 13，16384 B 首帧 + 1 CONTINUATION）、HPACK Huffman/动态表
  （20,000 B 请求/响应头精确还原）、SSE over H2（`sse_processor` 6 帧、
  `text_content="hello real h2"`）、gRPC `grpc-status/grpc-message` trailers、
  130 顺序 streams 全部按 stream id 配对。
- 真实捕获暴露出 3 个 fixture 未覆盖的缺陷，均已修复并带“旧行为必失败”的回归测试：
  1. 首个 server chunk 合并 SETTINGS+响应 HEADERS 时 pre-open target 未在首次 feed
     前设置 → h2 PROTOCOL_ERROR；修复为先 `ensure_streams` 再 feed。
  2. 正常 GOAWAY（`Connection` future `Ok(())`）被误报 `connection_error`；
     现在只有 `Err` 才是捕获损失。
  3. 请求 END_STREAM 之后到达的延迟 RST_STREAM 因 `SendResponse` 被提前丢弃而
     丢失；现在保留到有界 RST observer map（512，超出最旧淘汰并在结束时以
     `reset_observer_evicted` 精确计数诊断），并把 shadow server 的
     `SETTINGS_MAX_CONCURRENT_STREAMS` 提高为
     `max_streams_per_connection + max_reset_observers`（只写入被丢弃的 shadow
     出站管道，真实对端不可见）。
- 原始字节仍逐字节保留（client preface 在原始事件中恰好出现一次，`data_b64`
  可逐帧还原抓到的 CONTINUATION/RST/GOAWAY），`connection_errors=0`、
  `data_bytes_dropped=0`、per-source `lost=0 / dropped_events=0 / ringbuf=0`。
- 仍未覆盖/未验证（不改变本 ADR 的既有边界声明）：HTTP/3+QUIC 不支持；动态
  `libssl` 与 stripped 静态构建的真实 H2 捕获、连接中途 attach 语义、gRPC
  streaming/bidi、以及“每 MB 明文的 CPU/内存上限”性能基准，均留待后续工作包；
  `SSL_sendfile` kTLS 零拷贝仍是明文不可恢复的显式 gap。

# ADR-0188：能力档案自相矛盾——"HTTP/2 未解析" vs "144/144 验证通过"

- **状态**：Accepted（2026-11-23），已修正
- **相关**：ADR-0024（HTTP/2 shadow parsing）
- **决策类型**：文档一致性（同一文件内的矛盾）

## 1. 矛盾

`docs/capabilities.json` 同一份文件里：

**`known_limitations[1]`**：

> HTTP/2 is not parsed (only HTTP/1.1 plaintext). HTTP/3/QUIC is structurally
> unreachable via SSL_read/SSL_write.

**`http2_transport.real_capture_validation`**：

> PASS within tested matrix (Node v24 static OpenSSL symbol attach, real eBPF TLS):
> **144/144 request, 140/140 expected response**, 144 stream ids,
> HPACK/CONTINUATION/130 sequential/RST/SSE/gRPC-like; connection_errors=0;
> 3 real-only bugs fixed

**两个声明互相否定。**

## 2. 代码证据

| 检查 | 结果 |
|---|---|
| `http2.rs` 存在 | ✅ 1,000+ 行，含完整文档 |
| 测试数 | ✅ 6 个 |
| 已接线 | ✅ `http_parser.rs:78` 调用 `looks_like_http2_start` |
| 导出 | ✅ `mod.rs:62` `pub use http2::Http2Parser` |

**HTTP/2 解析是已实现、已接线、已测试、已真实验证的。**

## 3. 修正

条目 1 改为：

> HTTP/2 **is** parsed via passive shadow connections (ADR-0024, see `http2_transport`):
> captured plaintext is driven through `h2::server/client::handshake` in a private
> in-memory pipe... Validated on real captures: 144/144 requests, 140/140 expected
> responses... **HTTP/3 / QUIC remains structurally unreachable** — it does not use
> SSL_read/SSL_write, so the TLS plaintext hook never sees it.

**保留了真正成立的局限（HTTP/3/QUIC），删掉了错误的（HTTP/2）。**

## 4. 为什么这个矛盾能存在

`known_limitations` 是手写的条目列表；`http2_transport` 是另一个手写章节。
**两者独立维护，没有交叉校验。**

这与 ADR-0167（两条局限同源但不互相引用）是同类问题：
**同一份档案里的不同章节可以互相矛盾。**

## 5. 这可能误导什么

**这个矛盾会直接影响论文**：

- 若论文引用 `known_limitations`，会声称"不支持 HTTP/2"——**低估自己的能力**；
- 若审稿人查到 `http2_transport`，会发现矛盾——**损害可信度**。

**低估自己与高估自己一样是错误。**

## 6. 诚实边界

1. ~~只修正了这一个矛盾~~ **已系统检查 10 个能力章节**（§8.1），
   `http2_transport` 是唯一被错误否定的。
2. **`real_capture_validation` 的 PASS 未复核**：我引用它作为证据，
   但**没有重跑那个验证**。
3. **未查 `http2.rs` 的 6 个测试是否覆盖真实场景**：只看了数量。
4. **HTTP/3/QUIC 的"结构不可达"未验证**：这是既有声明，我保留了它。
5. **无机制防止未来再出现同类矛盾**。

## 7. 第 1、5 条是可系统化的

**`capabilities.json` 有 20+ 个章节，每个都可能与其他章节矛盾。**

**可能的检查**：写一个契约测试，扫描 `known_limitations` 里的否定断言
（"is not X"、"does not X"），与对应能力章节的存在性对比。

**但这是脆弱的**（自然语言）。**本轮未做。**

## 8. 下一步

第 1 条已完成（§8.1）：10 个章节全部检查，无其他矛盾。

**剩余**：第 5 条——**无机制防止未来再出现同类矛盾**。
两个手写章节独立维护，仍可能再次冲突。**本轮未解决。**

## 8.1 已审计：其余 9 个能力章节无同类矛盾

对每个能力章节检查其关键词是否在 `known_limitations` 中被否定：

| 章节 | 关键词在局限中出现 | 判断 |
|---|---|---|
| `analyzers` | 否 | ✅ |
| `agent_registry` | 否 | ✅ |
| `tls_capture` | 是 | ✅ 正确的局部否定（脱敏、过滤器语法） |
| **`http2_transport`** | **是** | ❌ **曾是错误否定，已修** |
| `telemetry_runtime` | 否 | ✅ |
| `runs_index_and_retention` | 否 | ✅ |
| `telemetry_interop` | 否 | ✅ |
| `realtime_attribution_architecture` | 否 | ✅ |
| `agent_protocol_integration` | 是 | ✅ 正确的局部否定（部分工具名 `Unknown`） |
| `session_workbench` | 否 | ✅ |

**结论：`http2_transport` 是唯一被错误否定的章节，其余无同类矛盾。**

## 9. Confirmation

- 矛盾：§1。
- 代码证据：§2。
- 修正：§3。

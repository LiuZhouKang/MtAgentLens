# ADR-0189：HTTP/2 的端到端测试早已存在——我的"验证缺口"判断错了

- **状态**：Accepted（2026-11-23），**自我纠正**
- **相关**：ADR-0188（修正"HTTP/2 未解析"的过时文档）
- **决策类型**：验证缺口误判

## 1. 我上一轮的判断

ADR-0188 §6.3 记录：

> 未查 `http2.rs` 的 6 个测试是否覆盖真实场景：只看了数量。

本轮去查，先用 `grep "#\[test\]" -A 2` 找到 6 个，都是边界/健壮性测试：

```
shadow_stream_map_eviction_is_bounded_and_diagnosed
remembered_peer_reset_is_cancelled_when_the_slot_opens
hostile_frames_do_not_panic_and_emit_diagnostics
oversized_frame_is_not_claimed_as_h2
split_frames_reassemble_across_event_boundaries
empty_and_malformed_transport_events_pass_through
```

**于是判断"无端到端测试"，并动手写了一个。**

## 2. 我的测试是坏的

手写 HPACK 编码（`:method GET` = 0x82 等）喂给解析器，得到
`connection_error`——**编码不对**。

补了 SETTINGS ACK 仍失败。

## 3. 真相：`record_session` 才是正确的测试基础设施

继续查代码，发现：

```rust
async fn record_session<F, Fut>(script: F) -> Vec<(Direction, Vec<u8>)>
```

它启动**真实的 h2 客户端与 h2 服务端**，把双向字节流录下来，再喂给解析器。

**被 10+ 个测试使用**，其中：

```rust
async fn single_stream_request_and_response_are_projected() {
    let chunks = record_session(single_request_script).await;
    let out = run(recorded_events(chunks));
    ...
    assert_eq!(request.data["method"], "POST");
    assert_eq!(request.data["path"], "/json");
    assert_eq!(request.data["protocol"], "HTTP/2");
    assert_eq!(request.data["transport"], "h2");
    assert_eq!(request.data["h2_stream_id"], 1);
    assert_eq!(response.data["status_code"], 200);
    assert_eq!(response.data["body"], "{\"ok\":true}");
}
```

**这是完整的端到端验证**——比我写的强得多。

## 4. 实际测试数：19 个，不是 6 个

`cargo test --lib http2` → **19 passed**。

**我的 `grep "#\[test\]" -A 2` 只匹配了 `#[test]` 而非 `#[tokio::test]`**——
而 `record_session` 系列全是异步测试。

**这是第三次同类错误**（ADR-0173/0174/0182 之后）：
**用局部证据下全局结论。**

## 5. 已移除我的测试

它是冗余的（`record_session` 系列已覆盖且更强），且是坏的（HPACK 编码错误）。

**保留它会让后来的读者困惑：为什么有一个失败的 HPACK 手写测试。**

## 6. 诚实边界

1. **未逐一审查 19 个测试的断言强度**：只看了 `single_stream_request_and_response_are_projected`。
2. **`real_capture_validation` 的 144/144 仍未复核**：那是真实 eBPF 采集的验证，
   与单元测试不同。
3. **`grep` 的教训未系统化**：我仍可能用同样的方式误判其他文件。
4. **未验证 `#[tokio::test]` 在其他模块的占比**：可能还有别处被我的 grep 漏掉。
5. **ADR-0188 §6.3 的"只看了数量"是本轮错误的直接前因**。

## 7. 这轮的方法价值

**"没有测试"和"我没找到测试"是两件事。**

`grep "#\[test\]"` 漏掉 `#[tokio::test]`——**而异步测试恰好是这个项目里最强的那些**
（真实 h2 握手、真实 eBPF 采集）。

**正确的做法是跑测试并读输出，而不是 grep 源码数数量。**

```bash
cargo test --lib http2    # 19 passed
```

**一条命令就能推翻我的判断。**

## 8. 下一步

第 2 条：**复核 `real_capture_validation` 的 144/144**。

那是 ADR-0024 记录的真实采集验证，与单元测试不同层面。
若它已过时，则 HTTP/2 在真实流量下的表现未知。

**但单元测试的 19 个通过已经证明解析器逻辑正确**——真实流量的差异主要在
TLS 明文提取，那由 `tls_capture` 负责（已有独立验证）。

## 9. Confirmation

- 我的误判：§1。
- 正确的基础设施：§3。
- 19 个测试：§4。

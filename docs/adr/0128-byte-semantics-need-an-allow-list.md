# ADR-0128：字节语义必须用白名单，不能用黑名单

- **状态**：Accepted（2026-11-23），已实现并验证
- **相关**：ADR-0127（fd 不是字节数）
- **决策类型**：防御性设计（fail-closed vs fail-open）

## 1. ADR-0127 的修复不完整

ADR-0127 加的门控是**黑名单**：

```rust
if name is "open" | "openat" | "openat2" { return 0; }
// 其余一律当字节数
```

**这只能挡住已经想到的情况。**

## 2. 漏掉的情况

若 `FileRead` / `FileWrite` / `NetworkSend` 由以下 syscall 派生，返回值被当字节数：

| syscall | `syscall_ret` 实际含义 |
|---|---|
| `mmap` | **映射地址**（一个指针） |
| `sendfile` | 实际字节数（对，但未列入） |
| `splice` | 实际字节数（对，但未列入） |
| `readlink` | **写入缓冲区的字节数**（对，但语义是路径长度） |
| `copy_file_range` | 字节数（对，但未列入） |

`mmap` 最危险：它返回一个**内存地址**（如 `0x7f...`），若被当字节数就是
**几十 TB 的伪造传输量**。

而且这个清单**永远不完整**——每加一个 syscall 都要记得同步黑名单。

## 3. 修复：白名单 + fail-closed

```rust
let byte_carrying_syscall = action.syscall_name.as_deref().is_some_and(|name| {
    matches!(name,
        "read" | "pread64" | "preadv" | "preadv2"
        | "write" | "pwrite64" | "pwritev" | "pwritev2"
        | "send" | "sendto" | "sendmsg" | "sendmmsg")
});
if !byte_carrying_syscall { return 0; }
```

**未知 syscall → 0 字节**。这**低估**而不是**伪造**。

在证据系统里，低估是可接受的（系统会保守地停在 Uncertain）；伪造会让系统自信地
推进到错误结论。

## 4. 验证测试确实有效

新增 `an_unknown_syscall_reports_no_bytes`，覆盖 `mmap`、`sendfile`、`splice`、
`readlink`、`copy_file_range`、`some_future_syscall`。

**临时恢复黑名单验证测试会失败**：

```
assertion `left == right` failed: mmap does not prove bytes were transferred
  left: 4096
 right: 0
```

测试有效——它能捕获旧行为。

## 5. 实测

| 检查 | 结果 |
|---|---|
| 全量测试 | **1849 passed** |
| 白名单测试（6 种字节 syscall） | ✅ |
| 非字节测试（6 种，含 `openat` 派生的 `FileRead`） | ✅ |
| fail-closed 测试（6 种未知 syscall） | ✅ 且能捕获旧行为 |

## 6. 诚实边界

1. **`sendfile`/`splice`/`copy_file_range` 未纳入白名单**：它们确实返回字节数，
   但当前采集器不产生这些 action。**若将来加入，必须同步白名单**——这是白名单的
   代价（漏掉真字节数而非伪造）。
2. **`syscall_name` 为空时返回 0**：历史数据因此不再有字节数。这**降低了 WAM 的
   证据量**（可能让一些 claim 停在 `Dispatched` 而非 `OsAccepted`）。
   **未测量影响面。**
3. **未审计 `object_witness` 是否也有类似的开放清单问题**。
4. **`FileOverwrite` 仍在 `byte_semantics` 里**：它通常来自 `openat` + `O_TRUNC`，
   而 `openat` 不在白名单 → 返回 0。**这与 ADR-0127 的意图一致**（不伪造），
   但意味着 `FileOverwrite` 永远没有字节数。
5. **未测对判决的实际影响**：WAM 在本语料贡献 0 个 verdict token。

## 7. 这轮的方法价值

**黑名单 vs 白名单是安全设计的经典选择**，但在证据系统里有特殊含义：

- 黑名单 fail-open：未知情况被当作"有证据" → **伪造**；
- 白名单 fail-closed：未知情况被当作"无证据" → **保守**。

**在"证明某件事发生过"的系统里，fail-closed 是唯一正确的默认。**

## 8. Confirmation

- 白名单实现：§3。
- 测试有效性的反证：§4。
- 门禁：`cargo test --lib`（1849）、`scripts/verify.sh`。

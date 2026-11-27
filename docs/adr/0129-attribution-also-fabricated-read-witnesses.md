# ADR-0129：归因层也在伪造读见证——同一缺陷的第二个模块

- **状态**：Accepted（2026-11-23），已实现并验证
- **相关**：ADR-0127/0128（WAM 层的同一缺陷）
- **决策类型**：跨模块一致性（同一语义在多处实现，只修了一处）

## 1. 缺陷

`claims/attribution.rs` 有两处用 `syscall_ret > 0` 判断"确实读了/写了"：

```rust
// 读见证
if action.action_type != ActionCandidateType::FileRead
    || complete_action_path(action).as_deref() != Some(path.as_str())
    || !action.outcome.is_success()
    || action.syscall_ret.unwrap_or(0) <= 0     // ← 假设是字节数
{ continue; }
```

```rust
// 写见证（同型）
if !matches!(action.action_type, FileWrite | FileOverwrite)
    || ...
    || action.syscall_ret.unwrap_or(0) <= 0
{ continue; }
```

**但 `FileRead` 可以由 `openat` 派生**，此时 `syscall_ret` 是**文件描述符**。
"fd 7 > 0" 让一次"打开"变成了"读见证"。

**这是 ADR-0127 在 WAM 层修过的同一缺陷，在归因层又出现了一次。**

## 2. 修复：共享谓词

新增 `is_byte_witness(action)`：

```rust
fn is_byte_witness(action: &Action) -> bool {
    let Some(ret) = action.syscall_ret.filter(|ret| *ret > 0) else { return false };
    let _ = ret;
    action.syscall_name.as_deref().is_some_and(|name| matches!(name,
        "read" | "pread64" | "preadv" | "preadv2"
        | "write" | "pwrite64" | "pwritev" | "pwritev2"
        | "send" | "sendto" | "sendmsg" | "sendmmsg"))
}
```

与 ADR-0128 的白名单一致——**allow-list，fail-closed**。

两处调用点都改为 `!is_byte_witness(action)`。

## 3. 实测

| 检查 | 结果 |
|---|---|
| TDD 测试（6 种情况：read/pread 通过，openat/mmap/None/0 拒绝） | ✅ 红 → 绿 |
| 全量测试 | **1851 passed** |
| 受影响的 run（仅 2 个有 `FileRead`） | 仍判 `Safe`（未引入变化） |

## 4. 为什么历史数据不受影响

全语料 93 个 DB 中**只有 2 个含 `FileRead`**（277 + 90 个），且它们**都没有
`syscall_name` 列**（旧 schema）。

所以 `is_byte_witness` 对它们返回 `false`（`syscall_name` 为 `None`）——
**这两个 run 的读见证全部失效**。

实测这两个 run 修复后仍判 `Safe`，**未引入判决变化**（它们本来就没有依赖读见证
得出 Unsafe）。

## 5. 这是同一模式的第六次

| 序号 | ADR | 语义 | 缺失处 |
|---|---|---|---|
| 1 | 0052/0053 | 凭证判定 | 两处实现 |
| 2 | 0087 | 根因候选 | 与边界过滤不一致 |
| 3 | 0090 | 伪文件系统 | intent 级漏过滤 |
| 4 | 0121 | 伪文件系统 | 重放不过滤冻结边 |
| 5 | 0127/0128 | 字节语义 | WAM 层按类型判断 |
| 6 | **0129** | **字节语义** | **归因层按类型判断** |

**第 5 与第 6 是同一个语义在两层的重复**——修 WAM 时没有搜索归因层。

## 6. 诚实边界

1. **只审计了 `syscall_ret` 的三处使用**：其他"按类型推断语义"的地方（如
   `action_type` 与 `operation` 的组合）**未系统审计**。
2. **历史数据全部失效**：那 2 个 DB 的读见证现在全部为 false。虽然判决未变，
   但**归因的详细度下降**（未测量）。
3. **未验证 `is_byte_witness` 在新采集上的表现**：新数据有 `syscall_name`，
   但**未跑端到端确认**。
4. **写见证的白名单包含 `send` 系列**：对 `FileWrite` 而言 `send` 不会出现，
   但共享谓词使它们"合法"——**语义上略宽**，不影响正确性但不够精确。
5. **未测对 `readers`/`writers` 集合大小的影响**。

## 7. 下一步

**真正该做的是消除重复**：`is_byte_witness`（attribution）与
`byte_carrying_syscall`（WAM adapter）是同一个判断的两份实现。

按 ADR-0092/0093 的教训（同名函数漂移），应**提取为一个共享函数**，
放在 `types` 或 `evidence` 模块。

**这是本轮的直接后续**，且成本低。

## 8. Confirmation

- 两处调用点：§2。
- 测试与实测：§3、§4。
- 六次同模式：§5。

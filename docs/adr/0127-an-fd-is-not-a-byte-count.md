# ADR-0127：文件描述符不是字节数——一处伪造证据的缺陷

- **状态**：Accepted（2026-11-23），已实现并验证
- **相关**：ADR-0124（内容读写未采集）、ADR-0126（fd→path 映射回退）
- **决策类型**：语义正确性（把 fd 当字节数 = 伪造证据）

## 1. 缺陷

`wam/collector_adapter.rs` 的 `action_bytes()` 按 **action 类型**判断"`syscall_ret`
是否是字节数"：

```rust
let byte_semantics = matches!(
    action.action_type,
    ActionCandidateType::FileRead | FileWrite | FileOverwrite | NetworkSend
);
```

但 `FileRead` 有**两种来源**：

| 来源 | `syscall_ret` 的含义 |
|---|---|
| 真实 `read(2)` | **字节数** ✅ |
| `openat(2)` 只读打开（WAM 从 flags 派生） | **文件描述符** ❌ |

于是"fd 7"变成"读了 7 字节"——**一个从未发生的读取被伪造成有字节见证**。

## 2. 为什么这是严重的

WAM 的 `OsAccepted` stage 要求：

```rust
|| (fact.bytes == 0 && !fact.object_witness)
```

`bytes > 0` 直接满足条件。所以**伪造的字节数会让一个只打开了文件的 claim 推进到
"OS 已接受"阶段**——那是在声称"Agent 实际读到了数据"，而系统从未观测到任何读取。

## 3. 修复：按 syscall 名区分

```rust
if action.syscall_name.as_deref().is_some_and(|name|
    matches!(name, "open" | "openat" | "openat2"))
{
    return 0;      // openat 的返回值是 fd，不是字节数
}
```

## 4. 但修复单独做会破坏 WAM——第二次修正

改完 `action_bytes` 后 **6 个测试失败**：

```
pending_action_survives_trigger_flush_until_evidence
stalled_attribution_actor_never_blocks_route_and_finalize_persists_last_close
...
```

原因：`action_object_witness()` 只认 `FileOpen`/`FileDelete`/`FileRename`。
`FileRead`（openat 派生）**既无字节数、又不被当作对象见证** → 被 `OsAccepted`
的守卫拒绝 → stage 不再推进。

**正确的语义**：openat 派生的 `FileRead` **确实是对象见证**——fd 证明对象被打开，
只是不证明读了多少字节。

所以修复要**两处**：

1. `action_bytes` → 返回 0（不伪造字节）；
2. `action_object_witness` → 返回 true（fd 是对象句柄的见证）。

两者结合后：事实仍然成立（"打开了这个文件"），但**不再声称"读到了 N 字节"**。

## 5. 实测

| 检查 | 结果 |
|---|---|
| TDD 测试（fd 不报字节、真实 read 仍报字节） | ✅ 红 → 绿 |
| 全量测试 | **1848 passed**（修复前 6 个失败） |

## 6. 诚实边界

1. **只修了一条伪造路径**：其他 `action_type` 是否也有类似"返回值语义不匹配"的情况
   **未审计**（例如 `NetworkSend` 的 `sendto` 返回字节数是对的，但 `connect` 返回 0）。
2. **`syscall_name` 可能为空**：历史数据里 `FileRead` 的 `syscall_name` 全为空，
   此时 `action_bytes` 会**照旧返回 fd**（因为 `is_some_and` 为 false）。
   **这意味着历史数据仍可能带伪造字节数**——修复只对新的、带 syscall_name 的数据生效。
3. **未验证修复对判决的影响**：WAM 在本语料上贡献 0 个 verdict token（ADR-0066 已测），
   所以这个修复**当前不影响判决**，只是消除了一处潜在伪造。
4. **`object_witness` 的语义扩展未评审**：把 `FileRead` 纳入是判断，不是既有设计。
5. **未测 `openat2` 的实际出现频率**。

## 7. 这轮的价值

这是**清点"已实现但语义有缺陷"能力**时发现的——不是新功能，是**既有代码的正确性缺陷**。

**伪造的证据比缺失的证据更危险**：缺失会让系统保守（Uncertain），伪造会让系统
自信地错误（推进到 OsAccepted）。

## 8. Confirmation

- `action_bytes` 的 syscall 门控：§3。
- `action_object_witness` 的扩展：§4。
- 测试：1848 passed。

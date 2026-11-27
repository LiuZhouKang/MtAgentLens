# ADR-0130：字节数判定收敛为一处定义

- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0127、0128、0129（同一判断的三次实现）
- **决策类型**：消除重复（第六次同模式的收尾）

## 1. 问题：三份实现

"这个 syscall 的返回值是不是字节数"这个判断被实现了三次：

| 位置 | ADR | 形式 |
|---|---|---|
| `wam/collector_adapter.rs::action_bytes` | 0127/0128 | 按类型 + 白名单 |
| `claims/attribution.rs`（读见证） | 0129 | 按类型 + 白名单 |
| `claims/attribution.rs`（写见证） | 0129 | 按类型 + 白名单 |

**每一份都独立演化**：0127 加了 open 家族的黑名单，0128 改成白名单，
而 0129 才发现归因层还留着一份**原始的** `syscall_ret > 0` 判断。

这正是 ADR-0092/0093 记录的模式：**同一语义多处实现，必然漂移**。

## 2. 修复：`Action::byte_count()`

放在 `types/evidence_types.rs` 的 `Action` 上——**语义的归属地**：

```rust
impl Action {
    pub fn byte_count(&self) -> u64 {
        let Some(ret) = self.syscall_ret.filter(|ret| *ret > 0) else { return 0 };
        let byte_carrying = self.syscall_name.as_deref().is_some_and(|name| matches!(name,
            "read" | "pread64" | "preadv" | "preadv2"
            | "write" | "pwrite64" | "pwritev" | "pwritev2"
            | "send" | "sendto" | "sendmsg" | "sendmmsg"));
        if byte_carrying { ret as u64 } else { 0 }
    }
}
```

三处调用点全部改为委托：

- `action_bytes(action)` → `action.byte_count()`
- `is_byte_witness(action)` → `action.byte_count() > 0`

**白名单只有一个副本，新增 syscall 只需改一处。**

## 3. 实测

| 检查 | 结果 |
|---|---|
| 全量测试 | **1851 passed**（委托后无回归） |
| 三处调用点 | 全部委托，无独立判断残留 |

## 4. 诚实边界

1. **`is_byte_witness` 保留为薄包装**：它是 `byte_count() > 0`，没有额外逻辑。
   保留是为了让调用点的意图更明确（"这是见证"而非"这是字节数"），
   但也多了一层间接。**可考虑内联。**
2. **未审计其他"多处实现"的语义**：本 ADR 只处理了字节数。项目里可能还有
   `is_sensitive_path` 之外的类似情况（ADR-0092 只处理了那一个）。
3. **`byte_count` 放在 `types` 层**：它需要知道 syscall 名与返回值的语义，
   严格说属于"证据解释"而非"类型定义"。放这里是因为 `Action` 是唯一的
   自然归属，且避免新建模块。
4. **未测新采集的端到端表现**：新数据有 `syscall_name`，理论上正确，
   但**未跑完整采集验证**。
5. **`FileOverwrite` 仍永远返回 0**：它来自 `openat`+`O_TRUNC`，而 `openat`
   不在白名单。这是有意的（不伪造），但意味着"覆写"类证据永远无字节数。

## 5. 这轮的完整链条

| 步骤 | 发现 |
|---|---|
| 0127 | WAM 层把 fd 当字节数 |
| 0128 | 黑名单不够，改白名单 |
| 0129 | 归因层有同样缺陷（第三次实现） |
| **0130** | **收敛为一处定义** |

**四轮才走完"发现→修正→再发现→收敛"。** 如果 0127 时就搜索"还有谁在判断字节数"，
可以一轮完成。

## 6. 下一步

第 2 条是明确的方向：**系统搜索其他"同一语义多处实现"**。

方法：对每个核心谓词（`is_sensitive_path`、`byte_count`、`is_workspace_path`…），
用 `grep` 找所有实现点，确认是否只有一处。

这可以做成一个**契约测试**：断言关键谓词在代码库中只有一处定义。

## 7. Confirmation

- `Action::byte_count`：§2。
- 三处委托：§2。
- 门禁：`cargo test --lib`（1851）。

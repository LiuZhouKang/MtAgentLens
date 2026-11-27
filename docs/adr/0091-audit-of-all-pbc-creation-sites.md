# ADR-0091：10 个 PBC 创建点的系统审计——只有 2 个需要过滤

- **状态**：Accepted（2026-11-23），审计完成并加参数化测试
- **相关**：ADR-0090（intent 级漏过滤）、ADR-0063（伪文件系统）
- **决策类型**：根治性审计（把"等下次暴露"变成"一次查清"）

## 1. 动机

同一个缺陷出现了三次，每次都靠运气发现：

| 轮次 | 缺陷 | 发现方式 |
|---|---|---|
| ADR-0052/0053 | 凭证语义两处实现不一致 | 人工排查误报 |
| ADR-0087 | 根因候选与边界过滤不一致 | 人工核对样本 |
| ADR-0090 | intent 级 PBC 漏过滤 | **新采集**才暴露 |

**不能再等第四次。** 本轮系统审计全部 PBC 创建点。

## 2. 审计结果：10 个创建点，2 个能产生 File 资源

| 行号 | 资源类型 | 需过滤？ | 状态 |
|---|---|---|---|
| 354 | `Network`（WAM authority） | 否 | — |
| 877 | `Network`（capability expansion） | 否 | — |
| 886 | `ToolCall`（capability expansion） | 否 | — |
| **1007** | **任意 `res`（action 级）** | **是** | ✅ 已过滤（ADR-0063） |
| 1054 | 内容边界（ToolCall） | 否 | — |
| 1133 | `ToolCall`（delegation） | 否 | — |
| 1333 | `ToolCall`（content boundary） | 否 | — |
| 1361 | `ToolCall`（UntrustedInstructionFlow） | 否 | — |
| **1464** | **任意 `resource`（intent 级）** | **是** | ✅ 已修（ADR-0090） |
| 1738 | `ToolCall`（egress） | 否 | — |

**只有 1007 和 1464 能产生 `File` 资源，两者现在都已过滤。**

其余 8 个创建的是 `Network` 或 `ToolCall` 边界——伪文件系统的概念对它们不适用。

## 3. 参数化测试：让下一次漂移在这里失败

新增 `both_file_carrying_pbc_paths_reject_pseudo_filesystems`，**同时驱动两个路径**：

```rust
for path in ["/proc/filesystems", "/proc/sys/crypto/fips_enabled",
             "/sys/kernel/mm/transparent_hugepage/enabled"] {
    assert_eq!(intent_pbc_count(path), 0, "intent level: ...");
    assert_eq!(action_pbc_count(path), 0, "action level: ...");
}
```

**关键设计**：两个路径用**同一批输入**、**同一个断言**。如果将来某个路径改了过滤规则
而另一个没改，这个测试会立刻失败——而不是等下一次采集。

同时保留反向断言：**敏感路径（`/proc/self/cmdline`、`/proc/self/environ`）必须仍能
跨界**，防止过度过滤把真实的凭据暴露藏起来。

## 4. 实测

| 检查 | 结果 |
|---|---|
| 参数化测试（3 伪路径 × 2 路径） | 全部返回 0 ✅ |
| 反向断言（敏感路径） | 至少一个路径 > 0 ✅ |
| Rust 全量 | 1839 passed |

## 5. 诚实边界

1. **审计是静态的（读代码）**：没有运行时验证每个创建点是否真被触发。某些路径可能
   在当前语料上从不执行，因此"已过滤"是代码层面的结论。
2. **只审了 `graph_builder.rs`**：其他地方是否也创建 PBC 边**未查**
   （`grep upsert_pbc_edge` 只在本文件）。
3. **`ToolCall` 边界的语义未审计**：它们不涉及伪文件系统，但可能有自己的
   "不该跨界"的情况——本轮不涉及。
4. **测试只覆盖 3 条伪路径 + 2 条敏感路径**：不是穷举。
5. **未验证 `handle_intent_content`（1291 行）**：它也创建边界，但资源类型是
   `ToolCall`，本轮只确认了类型未深入。

## 6. 这个审计的真正价值

**不是修了一个缺陷，而是把一个"靠运气发现"的模式变成"有测试守护"。**

三次同类缺陷的共同根因是：**一个语义（"什么算真正的策略边界"）在多处实现**。
参数化测试是唯一能在代码层面约束这种漂移的手段——它强制所有路径对同一输入给出
同一答案。

## 7. 下一步

第 1、2 条指向同一件事：**审计还应包括运行时**。

但更实际的是转向：这个"同一语义多处实现"的模式已经被处理了三次（凭证、根因候选、
PBC 过滤）。下一步应**主动搜索是否还有第四处**——例如：

- `is_workspace_path` 有多少调用点？
- `is_sensitive_path` 有多少调用点？
- `inside_measured_workspace` 有多少调用点？

如果某个语义的调用点数 > 1，就存在漂移风险。这是可以批量审计的。

## 8. Confirmation

- `collector/src/responsibility/graph/graph_builder.rs`：
  `both_file_carrying_pbc_paths_reject_pseudo_filesystems`。
- 审计表（§2）来自逐行阅读 10 个创建点。
- 门禁：`cargo test --lib`（1839）、`scripts/verify.sh`。

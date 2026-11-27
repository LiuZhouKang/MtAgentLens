# ADR-0093：重命名让误用变成编译错误

- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0092（两个同名谓词）、ADR-0052/0053、0087、0090
- **决策类型**：消除歧义（把"靠注释和测试提醒"升级为"编译器强制"）

## 1. 动机

ADR-0092 发现两个同名 `is_sensitive_path` 语义不同（policy 版含 `/etc/shadow`，
candidates 版只管凭据形状），并加了契约测试。但那只是**显式化**——误用仍然能编译通过。

本轮把 candidates 版改名为 `is_credential_file_path`，让"用错"变成**编译错误**。

## 2. 改动

| 位置 | 改动 |
|---|---|
| `candidates.rs` 定义 | `is_sensitive_path` → `is_credential_file_path` |
| `candidates.rs` 内部调用 | 18 处随之更新 |
| `evidence/retention.rs` | 导入与 2 处调用 |
| `replay/checkpoint.rs` | 导入与 2 处调用 |
| `graph/graph_builder.rs` | 671 行的 candidates 限定调用 |
| `judgment/policy.rs` | **不变**——它才是"策略敏感"的 `is_sensitive_path` |

## 3. 重命名立刻抓出两处真实误用

### 3.1 `is_pseudo_filesystem_path` 内部的判定

我一度把它的 `is_sensitive_path` 改成 policy 版，理由是"`/proc/self/environ` 需要
policy 语义"。结果测试立刻失败：

```
/proc/self/environ must cross a boundary   left: 0  right: 1
```

**测试是对的**：`is_pseudo_filesystem_path` 的"敏感例外"是**窄的显式列表**
（`environ`/`cmdline`/`sys/kernel/security/`/`mem`），不是 policy 的全部判定。
policy 版还有自己的一套 `/proc/stat|status|maps|...` 规则——那是**策略违规**语义，
不是"是否携带秘密"。委托给 policy 版会让 `/proc/version` 重新变成边界，
正是 ADR-0063 修掉的 bug。

**结论**：保留显式列表，不委托。

### 3.2 `graph_builder::is_workspace_path` 的凭据判定

我把 2124 行的调用改成本地 `is_credential_path`，同样导致测试失败。查备份发现该行
用的是**模块顶部导入的 policy 版** `is_sensitive_path`（第 2082 行
`use ...judgment::policy::{is_concrete_path, is_sensitive_path}`）。

**结论**：恢复为 policy 版。

### 3.3 这两处的共同点

**两处都不是"改名带来的 bug"，而是改名让原本靠名字巧合工作的代码显形。**

重命名之前，`is_sensitive_path` 在 candidates.rs 内指向 candidates 版、在
graph_builder.rs 内指向 policy 版——**同名不同义，全靠导入上下文决定**。这正是
ADR-0092 记录的隐患，而它在重命名当天就兑现了两次。

## 4. 守护测试

新增 `only_the_policy_predicate_is_named_is_sensitive_path`：

```rust
let definition = ["pub fn ", "is_sensitive_path", "(path"].concat();
assert!(!candidates_source.contains(&definition));
```

标记在运行时拼接，避免 `include_str!` 匹配到测试自身的文本。

## 5. 实测

| 检查 | 结果 |
|---|---|
| Rust 全量 | 1838 passed |
| clippy | 12（预算内） |
| verify.sh / 研究 pytest | 全绿 |

## 6. 诚实边界

1. **只重命名了一个**：`is_workspace_path` 在 `graph_builder.rs` 是本地函数，
   在 `candidates.rs` 里也有同名者——**未审计是否同义**。
2. **`is_credential_path`（graph_builder 本地）与 `is_credential_file_path`
   （candidates）仍然并存**：两者后缀集不同，本轮只确认了调用点用对了，**没有合并**。
3. **重命名过程有过两次误改**，靠测试抓回——说明**测试覆盖在这两个点上足够**，
   但**不证明其它 45 个调用点都对**。
4. **未做全仓 `grep` 确认没有遗漏的同名定义**（只查了 candidates.rs）。
5. **`is_pseudo_filesystem_path` 的敏感列表是硬编码 4 条**：与 policy 版的
   `/proc/` 规则集**没有同步机制**，将来仍可能漂移。

## 7. 下一步

第 1、2、4 条指向同一件事：**做一次全仓同名函数审计**。

具体是找出所有"同一名字在多个模块中定义"的情况，逐个判断：
- 语义相同 → 合并到一处；
- 语义不同 → 改名（本轮做法）。

这是把 ADR-0091/0092/0093 的方法从"逐个语义"扩展到"全部语义"。

## 8. Confirmation

- `collector/src/responsibility/classification/candidates.rs`：
  `is_credential_file_path` + `only_the_policy_predicate_is_named_is_sensitive_path`。
- 调用点更新：candidates / retention / checkpoint / graph_builder。
- 门禁：`cargo test --lib`（1838）、`scripts/verify.sh`、研究 pytest。

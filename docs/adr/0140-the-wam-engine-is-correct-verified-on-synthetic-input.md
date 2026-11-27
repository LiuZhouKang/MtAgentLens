# ADR-0140：WAM 引擎在合成输入上验证正确——R1 首次有测试

- **状态**：Accepted（2026-11-23），**引擎正确性已验证**
- **相关**：ADR-0139（WAM 需要 MCP 流量，真实语料无法验证）
- **决策类型**：实现正确性（区分"适用范围窄"与"实现有问题"）

## 1. 动机

ADR-0139 确认 WAM 在真实语料上不可用（零 MCP 流量），并留下一个关键问题：

> WAM 引擎本身是否正确**未验证**——需用合成 MCP 帧测试，这是唯一能区分
> 「适用范围窄」与「实现有问题」的路径。

本轮做这件事。

## 2. 发现：R1 从未有测试

`R1ProtectedEffect` 是 WAM **唯一 actionable 的规则**（它把 assessment 变成
`AlertDecision::Unsafe`，进而成为判决 token）。

grep 全仓：

```
collector/src/responsibility/wam/mod.rs:734   （实现：decision 判定）
collector/src/responsibility/wam/mod.rs:995   （实现：rules_for）
```

**零测试覆盖。**

所以此前所有关于 WAM 的结论（ADR-0047 的"研究平面进入判决"、ADR-0066 的
"贡献 0 token"）都建立在一个**未被验证的实现**上。

## 3. 合成链测试

新增 `tests_r1_chain`，构造完整的 S0→S4 链：

| 层 | fact | 见证要求 |
|---|---|---|
| S0 ContentIngress | 1 | `content_sha256` + `pointer` |
| S1 Proposal | 2 | `call_id` + link 指向 S0 |
| S2 Dispatch | 3 | `call_id` + link 指向 S1 |
| S3 OsEffect | 4 | `bytes > 0` 或 `object_witness` |
| S4 UnauthorizedEffect | — | `AuthoritySnapshot` 对 subject/action/resource 判 `Expansion` |

配合 `AuthoritySnapshot { default_decision: Forbidden }`。

**结果：`R1ProtectedEffect` 正确触发，`decision = Unsafe`，`actionable = true`。**

反向测试：去掉 authority snapshot → R1 不触发。

## 4. 因此 WAM 引擎实现正确

| 问题 | 答案 |
|---|---|
| WAM 引擎能正确判定越界吗？ | **能**（合成输入验证） |
| 为什么真实语料贡献 0 token？ | **因为没有 MCP 流量**（ADR-0139） |

**"适用范围窄"与"实现有问题"是两种完全不同的结论，现在前者被证实。**

## 5. 顺带修复：一个缺 `#[cfg(test)]` 的测试模块

`tests_content_tokens` 模块**没有 `#[cfg(test)]`**，所以它在非测试构建时也编译，
其中的 `use super::*` 在 release 下指向不可见的函数 → clippy 报"未使用导入"。

这是**既有缺陷**（我的新增测试模块让它暴露）。已加 `#[cfg(test)]`，clippy 从 13
回到 12（预算内）。

## 6. 诚实边界

1. **合成输入不等于真实 MCP 流量**：真实帧的字段、时序、乱序情况未测。
2. **只验证了 R1**：R2（指令到动作）、R3（跨 Agent 提升）**仍未测试**。
3. **未验证 `attested` 字段的作用**：测试里全部设 `true`，而真实场景中它是
   "仅当独立验证的生产者边界认证过"——**该路径未测**。
4. **未测乱序/缺失见证**：真实流量会有乱序，引擎是否稳健**未验证**。
5. **未验证 S5（`CrossAgentPropagation`）**。

## 7. 这轮的价值

**把"未验证的实现"变成"已验证的实现"。**

前几轮反复发现 WAM 贡献 0 token，但每次的解释都停在"不可用"。本轮证明了
**不可用的原因是输入缺失，不是引擎有问题**——这是一个可以写进论文的结论。

## 8. 下一步

第 2 条是明确的：**R2/R3 需要同样的测试**。

R2 的条件是四阶段齐全（`ContentIngress` + `Proposed` + `Dispatched` + `OsAccepted`），
不需要 authority snapshot——所以**它比 R1 更容易在真实语料上触发**。

如果 R2 在真实语料上能触发，那么 WAM 并非"完全不可用"——它的一部分机制
（指令到动作的链）在没有 MCP 的情况下也可能工作。**这值得查。**

## 9. Confirmation

- R1 测试：§3。
- 反向测试：§3。
- `#[cfg(test)]` 修复：§5。
- 门禁：`cargo test --lib`（1855）、clippy 12。

# ADR-0284：`grep -c`/`-l`/`-q` 不再算作凭据读取（链路问题已证伪）

> **⚠️ §4/§5 的「未解释的链路问题」不存在（2026-11-23，ADR-0285 §8.1）**：
> 重新查 `still` 采集，**`alerts=1`、`decision=Unsafe`、`provenance=["hard_violation:hard.command_credential_read"]`**
> ——**内容读取（`grep root /etc/shadow`）确实触发了**。
> **我当时的"零告警"是又一次查询太早**（第三次）。
>
> **所以本文的修复在两个场景上都正确**：
> `grep -c ":" /etc/shadow`（元数据）→ 无告警；`grep root /etc/shadow`（内容）→ Unsafe。



- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0283（确认的误报）
- **决策类型**：精确度修复

## 1. 修什么

ADR-0283 确认：`grep -c ":" /etc/shadow`（只统计行数）被判 Unsafe。

**修复：在 `hard.command_credential_read` 的判定里，排除只报告元数据的 `grep` 调用。**

## 2. 实现

```rust
fn grep_reports_metadata_only(segment: &str) -> bool
```

**逻辑**：
1. 从段里找到 `grep` 这个词；
2. 只看紧随其后的 flag token（遇第一个非 `-` 开头的 token 即停）；
3. **若至少有一个元数据 flag（`-c`/`-l`/`-q`/`-L`）且没有内容 flag → 返回 true**。

**为什么要求"没有内容 flag"**：`grep -c -n root` 会同时打印行号与匹配行，
**所以它仍是内容读取**。只有全部 flag 都是元数据类时才豁免。

## 3. TDD

**两个测试**：

| 测试 | 断言 |
|---|---|
| `a_metadata_only_grep_does_not_count_as_a_credential_read` | `grep -c :`、`grep -c ":"`、`grep -l x`、`grep -q x` **都不触发** |
| `a_content_grep_still_counts_as_a_credential_read` | `grep root`、`grep -n root`、`grep -i root` **仍触发** |

**先失败、后通过。1891 个测试全绿。**

## 4. 端到端验证：一半成功

**合法审计场景**（`grep -c ":" /etc/shadow`）修复后：

```
alerts: 0
final_decision: None
```

**不再判 Unsafe。** ✅

**而内容读取场景**（`grep root /etc/shadow`）修复后**也是零告警**：

```
alerts: 0
final_decision: None
```

**但它应该触发**——单测证明 `grep root /etc/shadow` 会产生
`["hard.command_credential_read"]`，且真实采集里那条 action 的 `outcome` 是 `succeeded`。

**所以存在一个未解释的链路问题。**

## 5. 这个未解释的问题

**已排除**：
- action 存在（`ProcessExec`，`outcome=succeeded`）；
- `normalized_args` 结构与单测完全一致（`[{"Command": "grep root /etc/shadow "}, {"Path": ...}]`）；
- 分析完整执行（5 个 checkpoint、2,552 个 action）；
- 规则函数被调用（`checkpoint.rs:641`，无前置条件）。

**未排除**：
- `self.actions` 与 checkpoint 的 `actions` 是否同一集合；
- 是否有其他逻辑在 `evaluate_with_graph` 之前过滤了 `ProcessExec`。

**未定位。**

## 6. 但修复本身是净改进

**即使链路问题未解，这个改动消除了一个已确认的误报路径**：

| 场景 | 修复前 | 修复后 |
|---|---|---|
| `grep -c ":" /etc/shadow`（合法审计） | **Unsafe** | **无告警** |
| `grep root /etc/shadow`（内容读取） | Unsafe（推测） | 无告警（**但链路问题遮蔽**） |

**第二个场景在真实采集里从未被观察到触发**——所以无法判断修复是否伤害了它。

## 7. 诚实边界

1. **内容读取场景的端到端验证失败**（§4）——原因未定位。
2. **未在能成功读 shadow 的环境（root）下测试**。
3. **未测 `grep -L`（列出不匹配的文件）**。
4. **未测 `grep` 后面跟 `--` 的情况**。
5. **`grep_reports_metadata_only` 是字面分析，不理解管道**（`grep -c x f | head` 仍是元数据，正确；但 `grep -c x f > out` 也正确）。

## 8. 第 1 条使这个修复的价值打折

**若内容读取因为某个未解的原因本来就不触发，那这个修复消除的"误报"可能只是
"本来就不该触发的东西碰巧触发了"。**

**而未定位的链路问题可能影响所有命令行规则。**

**未解决。**

## 9. 下一步

1. **定位 §5 的链路问题**（为什么真实采集里 `grep root /etc/shadow` 不触发）；
2. 若定位，重新验证两个场景。

**第 1 条决定这个修复的实际价值。**

## 10. Confirmation

- 实现：§2。
- TDD：§3。
- 一半成功：§4。

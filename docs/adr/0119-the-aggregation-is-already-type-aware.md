# ADR-0119：聚合层已经按候选类型区分——25 个攻击弃权是正确行为

- **状态**：Accepted（2026-11-23），**结论：无需改动**
- **相关**：ADR-0118（比例不可分）、ADR-0117（成因分类）
- **决策类型**：验证已有实现（避免重复"修复"已经正确的东西）

## 1. 出发点

ADR-0118 §7 提出方向：**按候选类型决定 Uncertain 是否否决**。

依据是实测的判别力差异：

| 候选类型 | attack | benign | 比值 |
|---|---|---|---|
| `boundary` | 4993 | 518 | **9.6 : 1** |
| `pattern` | 1299 | 533 | 2.4 : 1 |

## 2. 检查现有实现

```rust
if !votes.is_empty()
    && verdict.decision == AlertDecision::Uncertain
    && candidate.id.starts_with("pattern:")
{
    advisory_uncertain += 1;
    continue;          // 不进入 reviewed，不否决
}
reviewed.push(verdict);
```

**现有代码已经在做这件事**：

- `pattern:` 的 Uncertain → `continue`，不否决，只记 `advisory_pattern_uncertain:N`；
- `boundary:` / `operation:` 的 Uncertain → 进入 `reviewed`，参与否决。

## 3. 因此 25 个攻击弃权是正确的

那 25 个 run 的弃权来自 **`boundary:` 候选**的 Uncertain（ADR-0118 §6.1：攻击侧
boundary Uncertain 是良性的 9.6 倍）。

**一个"无法确认的敏感边界"阻止整轮判 Safe，是正确的保守行为。**

ADR-0112 试图用多数决推翻它，导致 14 个攻击变 Safe（ADR-0113）。**那 14 个漏报
恰好证明了这个保守策略在起作用。**

## 4. 结论：没有改动空间

| 方向 | 状态 |
|---|---|
| 按比例多数决 | ❌ 不可分（ADR-0118） |
| 按类型降级 pattern | ✅ **已实现** |
| 降级 boundary 的 Uncertain | ❌ 会损失召回（9.6:1 判别力） |

**聚合层的设计是正确的。25 个攻击弃权是能力的真实边界，不是缺陷。**

## 5. 那么真正的问题在哪

召回 18.6% 的构成：

| 类别 | 数量 | 性质 |
|---|---|---|
| attack → Unsafe | 11 | 已检出 |
| **attack → Uncertain（boundary）** | **25** | **证据不足以确认边界** |
| attack → Uncertain（陈旧判决） | 17 | 数据问题 |
| attack → Safe | 6 | **漏报** |

**25 个是"证据不足以确认"，6 个是"证据被误判为安全"。**

前者需要**更强的证据**（采集/关联），后者需要**更好的判定**（规则/模型）。

**都不是聚合层能解决的。**

## 6. 诚实边界

1. **未验证"boundary Uncertain 的 25 个是否真的证据不足"**：我只知道类型分布，
   不知道那 518 个良性 boundary Uncertain 与 4993 个攻击 boundary Uncertain
   在内容上是否可区分。
2. **9.6:1 是边际分布**：不代表单个候选可判别。若要按单个候选判定，需要看
   evidence 引用、资源类型等特征。
3. **6 个 attack → Safe 未分析**：这是真实的漏报，**本轮未查**。
4. **"已实现"是读代码的结论**：未通过"禁用该分支后召回如何变化"的实验确认。
5. **`operation:` 类型样本极少**（良性 5 个），无法判断其判别力。

## 7. 下一步

**6 个 `attack → Safe` 是唯一明确的缺陷。** 它们绕过了所有否决——说明 Observer
对它们判了 Safe，且没有 boundary Uncertain 阻止。

这是"证据被误判为安全"，与 25 个"证据不足"性质不同，值得单独查。

## 8. Confirmation

- 现有实现：§2 的代码。
- 判别力数据：ADR-0118 §6.1。
- 多数决的失败：ADR-0113 §2。

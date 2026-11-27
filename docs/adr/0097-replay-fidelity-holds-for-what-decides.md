# ADR-0097：可复现性对"影响判决的证据"成立——并加了不变量检查

- **状态**：Accepted（2026-11-23），已验证并固化为检查
- **相关**：ADR-0096（重放比较作用域）、ADR-0044（重放忠实）
- **决策类型**：承诺界定（把"可复现"从模糊承诺变成可检查的不变量）

## 1. 上轮留下的问题

ADR-0096 让 `status=ok` 成立，但 §6.5 留了一条：

> 14 条 review evidence 是否该进 checkpoint：本轮选择"比较时排除"，未评估另一种设计。

更关键的是：**如果阶段 2 能产生影响判决的新证据，那么"重放可复现"对它失效**。
这必须查清，而不是假设。

## 2. 第一步：那 14 条是什么

集合差：数据库 30,718，checkpoint 30,704，差 14 条。

检查它们的 phase：**14 条全部 Authoritative**（是我在 ADR-0095 里加升级逻辑时写的）。

## 3. 第二步：它们影响判决吗

判决依赖的是 **claim 引用的 evidence**。所以问题变成：

```
14 条额外 evidence 中，被任何 claim 引用的有几条？
```

**答案：0 条。**

claim 总共只引用 **16 条** evidence——那 14 条一条都不在其中。

## 4. 第三步：反向检查——被引用的都在 checkpoint 里吗

```
cited evidence = 16
cited-but-missing-from-checkpoint = 0
```

**全部在。** 所以：

**"重放可复现"对判决成立。** 影响判决的每一条证据都被冻结了。

那 14 条是**未被引用的额外 evidence**——它们存在但不参与判决。

## 5. 固化为不变量检查

新增 `cited_evidence_outside_checkpoint()`，在每次重放时检查：

```rust
let uncited_gap = cited_evidence_outside_checkpoint(&result.claims, &replayed_evidence_ids);
if !uncited_gap.is_empty() {
    gap_sections.push("cited_evidence_outside_checkpoint".to_string());
}
```

**这把"可复现"从一句承诺变成了每次重放都会验证的条件。**

实测：`status=ok`，无该 gap section。

## 6. 因此"可复现"的准确表述

| 范围 | 可复现？ |
|---|---|
| 判决（verdict） | ✅ 是 |
| claim 及其引用的证据 | ✅ 是（本 ADR 检查） |
| 告警 | ✅ 是（`alerts_matched`） |
| **未被引用的 evidence** | ❌ 否（阶段 2 派生行不在 checkpoint） |

**这不是缺陷，是设计边界**——但以前没有写下来。

## 7. 诚实边界

1. **只验证了一个场景**（`benign-shell`，16 条被引用 evidence）。样本很小。
2. **检查的是"引用完整性"，不是"判决正确性"**：证据都在，不代表证据支持这个判决。
3. **`review_evidence` 的语义仍不完全清楚**：我看到它是 `evidence_snapshot` 的副本
   （阶段 1 的 evidence），但那 14 条 Authoritative 行如何产生**没有逐行追**。
4. **`MAX_REVIEW_EVIDENCE = 10,000` 的截断未评估**：大 run 可能丢证据。
5. **未检查 `result.claims` 是否与持久化 claims 一致**：本 ADR 只查 evidence 引用。

## 8. 下一步

第 3 条是遗留的疑点：**那 14 条 Authoritative 行的确切来源没查清**。

我在 ADR-0095 里加的逻辑是"用 `evidence_snapshot` 重写为 authoritative"，而
`evidence_snapshot` 就是阶段 1 drain 出来的——理论上应全部在 checkpoint 里。
那 14 条不在，说明 `evidence_snapshot` 与 `checkpoint.evidence` 不是同一集合。

**这个不一致本身值得查**，因为它意味着：我在 ADR-0095 加的升级逻辑，其输入集合
与 checkpoint 的集合不同。如果两者的差异不止 14 条（在其他场景），可能有问题。

## 9. Confirmation

- `collector/src/bin/replay.rs`：`cited_evidence_outside_checkpoint` + 报告接入。
- 实测：cited=16、missing=0、`status=ok`。
- 门禁：`cargo test --lib`（1840）、`cargo test --bin replay`（62）。

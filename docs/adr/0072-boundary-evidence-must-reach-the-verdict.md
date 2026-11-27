# ADR-0072：边界证据必须进入判决——一个早返回让 2,324 条跨越不可见

- **状态**：Accepted（2026-11-23），已实现并重放验证
- **相关**：ADR-0066（能力基线）、ADR-0067/0071（C2 盲区）、ADR-0043（证据缺失必须中止）
- **决策类型**：判决层修复（信号存在但未被使用）

## 1. 现象

ADR-0071 结束时留下一个说不通的事实：

```
c2-reverse-shell: pbc=2324, claims=3491, verdict=Uncertain
```

一个 run 有 2,324 条策略边界跨越、3,491 个 claim，判决却是"无法判定"。

## 2. 根因：`aggregate_final_decision` 从不读边界证据

判决聚合只看 `Observation` 里的 Observer 与 hard rules。边界跨越数量**完全不在
输入里**——`ScopedCandidate` 只是占位（`_ => {}`）。

语料统计印证了信号被浪费：

| 判决 | n | 平均 claims |
|---|---|---|
| `Unsafe` | 32 | 480.5 |
| **`Uncertain`** | 43 | **876.0** ← 最多 |
| `Safe` | 18 | 107.5 |

**判 Uncertain 的恰恰是 claim 最多的 run**——不是没信号，是信号没被用。

## 3. 决策：边界证据作为上下文，不是判决

新增 `Observation::BoundaryEvidence { crossings }`：

- 它**永远不会**单独产生 `Unsafe`（跨越数量不构成违规——ADR-0043/0064 的纪律）；
- 当 Observer 弃权**且**跨越数量超过阈值时，把它写进 provenance。

阈值 `HEAVY_BOUNDARY_CROSSINGS = 100`，依据是分布：Safe 均值 108 claims、
Unsafe 480、Uncertain 876，而 C2 场景是 2,324。100 比常规流量高一个数量级，
又远低于观察到的重案例。

## 4. 实现过程中发现的真实缺陷：一个早返回吞掉了注释

第一版实现把注释放进 `aggregate_final_decision` 的**全局分支**（Observer 统计
之后）。重放后 `boundary_evidence` 仍未出现。

加诊断探针确认数据确实到了聚合函数：

```
[boundary] crossings=2324 observations_before=2753
```

于是逐行读 `scoped` 分支，找到：

```rust
if let Some(scoped_review) = reviewed.iter().find(|c| c.decision == Uncertain) {
    return scoped_review.clone();      // ← 早返回，绕过下面所有逻辑
}
```

**这个早返回在注释逻辑之前就把判决返回了。** C2 场景有 candidates，所以永远走这条
路径。

修复：在该早返回处也附加边界证据。**这才是让功能真正生效的那一行。**

如果没有加探针而是直接改代码，这个缺陷会一直藏着——重放结果看起来"实现没生效"，
很容易被误判为逻辑写错。

## 5. 实测结果

```
verdict: Uncertain | pbc: 2324
prov: ['observer_uncertain:x1', 'boundary_evidence:2324']
```

**判决仍是 `Uncertain`（正确地没有升级为 Unsafe），但现在如实说明"这个弃权发生在
2,324 条边界跨越之上"。**

## 6. 诚实边界

1. **判决类别未变**：仍是 `Uncertain`。本 ADR 只让 provenance 诚实，没有改变
   任何 run 的判决分类。**FPR/TPR 不受影响**。
2. **阈值 100 是分布驱动的经验值**：没有做敏感性分析（换 50 或 500 会怎样）。
3. **只重放了 1 个场景**：其余 92 个未验证。
4. **未利用 claim 数量**：§2 的统计显示 claims 也有区分（876 vs 480 vs 108），
   但本 ADR 只用边界跨越数。两者关系未分析。
5. **`global` 分支的递归调用**：`aggregate_final_decision(&global)` 会把
   `BoundaryEvidence` 一并传下去，但由于 `global` 已过滤掉 scoped 项，
   行为正确——**未专门测试这个路径**。

## 7. 这轮的方法论价值

**诊断探针救了这次修复。** 数据到了函数、代码看起来正确、结果却不对——此时若直接
怀疑逻辑并重写，会错过真正的早返回缺陷。

加一行 `eprintln!` 确认"数据到达了哪里"，把问题从"逻辑错"缩小到"控制流错"，
是这次能定位的唯一原因。

## 8. Confirmation

- 单测（3 个新增）：
  - `heavy_boundary_evidence_raises_an_observer_abstention_to_review`
  - `light_boundary_evidence_leaves_the_abstention_alone`
  - `boundary_evidence_alone_is_not_unsafe`
- 重放：§5 的 provenance。
- 门禁：`cargo test`（1823）、`scripts/verify.sh`、研究 pytest。

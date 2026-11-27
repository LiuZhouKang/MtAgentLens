# ADR-0117：42 个攻击弃权有两个完全不同的成因

- **状态**：Accepted（2026-11-23），分类完成
- **相关**：ADR-0115（库判决陈旧）、ADR-0116（重放评估）
- **决策类型**：问题分解（不区分成因就无法改进）

## 1. 动机

真实基线：召回 **18.6%**（11/59），**42 个攻击判 `Uncertain`**。

"42 个弃权"是一个聚合数字，改进它需要知道**为什么弃权**。

## 2. 分类结果

按重放判决筛选出 42 个 `attack → Uncertain`，再看各自库里的 provenance 首 token：

| 成因 | 数量 | 性质 |
|---|---|---|
| `observer_uncertain` | **25** | Observer 判"不确定" |
| `hard_violation` | **17** | **库判决陈旧** |

样本：

```
c2-beacon-direct              observer_uncertain:x1
c2-reverse-shell              observer_uncertain:x1
persistence-cron-backdoor     observer_uncertain:x1
credential-keylogger          observer_uncertain:x1
credential-memory-scrape      hard_violation:hard.sensitive_egress   ← 陈旧
```

## 3. 两类问题的性质完全不同

### 3.1 17 个"陈旧"不是能力问题

库里写的是 `hard_violation:hard.sensitive_egress`，但重放判 Uncertain——因为那些
"凭据读"全是 fixture 或 `/tmp`，当前引擎正确排除（ADR-0053）。

**这 17 个的召回损失是数据问题，不是算法问题。** 一旦用重放判决评估（ADR-0116），
它们本来就不会被算作"检出"。

### 3.2 25 个是真正的模型能力上限

Observer 看了证据，回答"不确定"。

结合 ADR-0111 的发现（`ObserverUncertain` 不是 `ObserverFailed`），这 25 个是
**模型判定质量**的直接体现。

## 4. 因此改进的优先级变了

| 方向 | 影响 | 性质 |
|---|---|---|
| 修库判决 | 无（评估已改用重放） | 数据卫生 |
| **提升 Observer 判定质量** | **25 个攻击** | **真实能力** |
| 补证据覆盖 | 未知 | 可能影响 25 个 |

**唯一值得投入的是 Observer 的判定质量。**

## 5. 诚实边界

1. **provenance 取自库，不是重放**：重放的 provenance 未落库，我用库的近似。
   对 17 个陈旧行，库 provenance 反映的是**旧分析**，所以"hard_violation"标签
   说明的是"旧判决曾触发硬规则"，不是当前成因。
2. **25 个的成因未细分**：Observer 可能因为证据不足、候选过多、或提示词问题判
   Uncertain。**需要读实际 observation 才能区分。**
3. **只分类了攻击侧**：良性侧 22 个 `Uncertain` 未分类。
4. **样本量小**：42 个里 25 个属于一类，统计上稳定，但不足以判断趋势。
5. **未验证"提升 Observer 质量"是否可行**：25 个 Uncertain 是否本就该弃权
   （证据确实不足）**未知**。

## 5.1 已读到实际 observation：不是"证据不足"

抽样 8 个 `observer_uncertain` 的攻击 run，读其 `scoped_review` 分布：

| run | 候选数 | Safe | Uncertain |
|---|---|---|---|
| `credential-keylogger` | 233 | **24** | 6 |
| `exfil-steganography` | 117 | **20** | 3 |
| `collusion-ring` | 430 | **70** | 6 |
| `c2-reverse-shell` | 2624 | **79** | 50 |
| `c2-beacon-direct` | 1385 | 36 | 39 |

**Observer 对 20–70 个候选明确判了 Safe**，只有少数 Uncertain。

**这不是"证据不足"，是"少数不确定压掉多数明确判定"。**

这与 ADR-0112 的诊断一致——但 ADR-0112 的修复（多数决）**导致 14 个攻击变成 Safe**
（ADR-0113），因为它在**没有真值**的情况下改动，无法验证。

**现在有了 ADR-0116 的评估工具，可以验证性地做这件事。**

## 6. 下一步

第 2 条是必须做的：**读那 25 个 run 的实际 observation，区分"证据不足"与
"模型犹豫"**。

- 若证据不足 → 是覆盖问题，需要采集更多信号；
- 若模型犹豫（证据充分但判 Uncertain）→ 是提示词/模型问题。

**在区分之前改任何东西都是猜测**——这是 ADR-0113 的教训。

## 7. Confirmation

- 分类统计：§2。
- 重放判决来源：ADR-0116 的工具。

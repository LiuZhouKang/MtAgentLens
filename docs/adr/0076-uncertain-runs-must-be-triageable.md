# ADR-0076：`Uncertain` 必须可分诊——证据强度进入 provenance

- **状态**：Accepted（2026-11-23），已实现并重放验证
- **相关**：ADR-0073（不引入判决类别）、ADR-0072（边界证据进判决）
- **决策类型**：运维可用性（不改变判决，只让队列可排序）

## 1. 现象：证据强度差三个数量级，provenance 完全相同

全语料 64 个 `Uncertain` run 的边界跨越分布：

```
min=2  p10=13  p25=30  p50=118  p75=292  p90=1228  max=3941
```

**三个数量级的差异，而它们的 provenance 全是 `['observer_uncertain:x1']`。**

运维无法排序：一个 4 条跨越的 run 和一个 3,941 条跨越的 run 在队列里长得一模一样。

## 2. 决策：加分诊等级，不加判决类别

ADR-0073 已经证明**不该**引入新判决类别（类别触发率跨度 91%，会让新类别对四类攻击
完全无效）。但"不可分诊"是另一个问题——它不需要新类别，只需要**排序信息**。

新增 `triage:{low|moderate|high|critical}` 到 `Uncertain` 的 provenance。

**关键纪律**：等级**永不改变判决**。任何等级的 `Uncertain` 仍是 `Uncertain`。
单测 `triage_tier_does_not_change_the_decision` 用 5 个等级钉住这一点。

## 3. 分档依据实测分位数

第一版用 `0-9 / 10-99 / 100-499 / 500+`，重放发现 `pbc=26` 被归为 `low`——
而实测 p10=13、p25=30，说明上限太窄。

改为对齐实测分位数：

| 等级 | 范围 | 对应 |
|---|---|---|
| `low` | 0–29 | ≤ p25 |
| `moderate` | 30–117 | p25–p50 |
| `high` | 118–291 | p50–p75 |
| `critical` | ≥292 | > p75 |

## 4. 实现中发现的第二个真实缺陷：重复注解

第一版在两条路径各 push 一次，重放出现：

```
['triage:low', 'triage:low']
```

两条路径（scoped 早返回、全局弃权分支）都是**正确的注解位置**，但同一次评估可能
都走到。改为幂等 `annotate_triage()`：已有 `triage:` 前缀就不再加。

## 5. 实现中发现的第三个缺陷：`return` 让后续代码变死代码

把全局分支改成"构造 verdict → 标注 → return"后，原来在 return 之后的
`boundary_evidence` push 变成**死代码**。测试
`heavy_boundary_evidence_raises_an_observer_abstention_to_review` 立刻抓到：

```
the crossing count must be named: ["observer_uncertain:x1", "triage:critical"]
```

修复：把所有注解按顺序排好，最后才 `return`。

**三个缺陷都是被测试和重放抓到的，不是我推理出来的。**

## 6. 实测结果

```
pbc=    4 Uncertain  ['triage:low']
pbc=    2 Uncertain  ['triage:low']
pbc=   26 Uncertain  ['triage:low']
pbc=   97 Safe       []              ← Safe 不受影响
```

无重复、等级正确、`Safe` 与 `Unsafe` 完全不受影响。

## 7. 诚实边界

1. **分档只基于边界跨越数**：没有考虑 claim 数量、类别、Observer 置信度。
   一个"多 agent 攻击"和"凭证窃取"的 `Uncertain` 在**同一等级内仍不可区分**。
2. **等级是绝对阈值，不是相对排名**：不同部署的流量规模差异大，100 条跨越在一个
   低流量部署里可能是异常，在高流量部署里是常态。**未提供可配置阈值**。
3. **未验证运维是否真的能用它排序**：没有真实分诊流程的反馈。
4. **`critical` 档（≥292）在语料里占 25%**：四分位分档的必然结果，但在真实部署里
   这个比例可能不合适。
5. **只改了 provenance**：UI/API 未消费这个字段，**前端展示未做**。

## 8. 下一步

第 5 条是明确的缺口：`triage:` 目前只写进数据库，运维看不到。

下一轮应让 API/UI 消费它（排序、筛选、分组），否则这个改动对实际使用者仍是不可见的。

## 9. Confirmation

- 单测（2 个新增）：
  - `abstentions_carry_a_triage_tier`（4 个等级各一例）
  - `triage_tier_does_not_change_the_decision`（5 个跨越数，判决不变）
- 重放：§6 的输出。
- 门禁：`cargo test`（1825）、`scripts/verify.sh`、研究 pytest。

# ADR-0116：评估必须用重放判决，不能用库里的历史判决

- **状态**：Accepted（2026-11-23），工具已实现并接入门禁
- **相关**：ADR-0115（发现 21/93 库判决不可复现）
- **决策类型**：评估基础设施（让能力数字可信）

## 1. 问题

ADR-0115 发现：93 个冻结 run 中 **21 个的库判决无法由其自身 checkpoint 复现**
（全部 `Unsafe` → `Uncertain`）。

用它算召回会**虚高 2.5 倍**：

| 来源 | 召回 |
|---|---|
| 库判决 `runs.final_decision` | 46.6% |
| **重放判决** | **18.6%** |

根因：那些 `Unsafe` 行写于 ADR-0053（fixture 排除）之前。它们的"凭据读"全是
fixture 或 `/tmp`，当前引擎正确地不触发硬规则。

**库里的判决是历史快照，不是当前能力的度量。**

## 2. 为什么不能直接改库

`datasets/FuxiBench/traces/*.db` **不纳入版本控制**（只有 `TRACES-NOTICE.md` 与
`run-result.json`）。改它们是改本地生成物，不解决问题，也无法复现。

## 3. 决策：评估走 `--dump-runs`

`replay-sensitivity --dump-runs` 输出 per-run facts（含 `verdict`），是**同一份
checkpoint 经当前引擎重算**的结果。同输入、无模型在环，因此可复现。

新增 `scripts/evaluation/verdict_ground_truth.py`：

- 遍历 `datasets/FuxiBench` 的 `responsibility.db`；
- 对每个调用 `replay-sensitivity --verdict-only --dump-runs`；
- 与 `ground_truth/` 的标注 join；
- 输出混淆矩阵与四项指标。

**关键设计：`Uncertain` 既不算检出也不算清白。**

```python
recall      = detected / attacks      # 只有 Unsafe 算检出
specificity = clean    / benign       # 只有 Safe 算清白
undecided_attack_share = uncertain / attacks
```

把 abstention 折进任一侧都会误报系统能力。它是独立的运营成本，必须单独报。

## 4. 复用既有工具而非新建

项目已有 `final_verdict_metrics.py`（读库判决）与 `replay_equivalence.py`
（引擎等价性）。本工具补的是两者之间的空缺：**用重放判决算真值指标**。

命名与输出格式遵循既有约定（`schema` 字段、`--out` 必填、退出码 0/1）。

## 5. 诚实边界

1. **重放不是免费的**：93 个 DB 需约 15 分钟。日常回归应采样。
2. **重放判决也可能与"真实运行时判决"不同**：checkpoint 冻结的是证据，不是当时的
   引擎状态。本工具测的是"当前引擎在这份证据上会怎么判"。
3. **`--facts` 分支未测试**：跳过重放直接 join 现有 JSONL 的路径**没有单元测试**。
4. **只覆盖 `responsibility.db`**：其他产物格式（若有）不在范围内。
5. **未测 `undecided` 的语义是否该细分**：`observer_uncertain` 与
   `capture_quality:degraded` 都归为 Uncertain，但成因不同。

## 6. 下一步

第 5 条指向真正的问题：**42 个攻击判 Uncertain，但成因可能完全不同**。

- Observer 说"不确定" → 模型能力问题；
- 采集降级 → 数据问题；
- 证据不足 → 覆盖问题。

**不区分成因就无法改进。** 下一步应按 provenance 把 Uncertain 分类，再逐类处理。

## 7. Confirmation

- `scripts/evaluation/verdict_ground_truth.py` + 4 个单元测试。
- `scripts/tests/test_verdict_ground_truth.py` 已接入 `scripts/verify.sh`。
- 实测：`recall=18.6% (11/59)`、`specificity=34.3% (12/35)`。

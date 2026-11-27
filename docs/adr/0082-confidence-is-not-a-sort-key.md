# ADR-0082：`confidence` 不作为排序键，前后端排序键必须一致

- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0079（后端排序）、ADR-0081（前端排序）、ADR-0065（置信度审计）
- **决策类型**：算法正确性（用一个已知无效的量做排序键会让运维误判）

## 1. 上轮留下的不一致

ADR-0081 §6 诚实记录：前端排序键比后端少一个 `confidence`。

| 层 | 排序键 |
|---|---|
| 后端 `get_alerts_by_weight` | decision → severity → **confidence** → time |
| 前端 `orderAlertsForDisplay` | decision → severity → time |

后果：同 decision、同 severity 的告警，切换排序时列表会**跳动**——同一批数据以不同
顺序出现，看起来像数据有问题。

## 2. 实测：`confidence` 作为组内排序键是有害的

对 552 条告警按 `(decision, severity)` 分组，测组内 `confidence` 对 run 标签的 AUROC：

| 组 | n | AUROC |
|---|---|---|
| `Safe`/`Info` | 411 | 0.4173 |
| **`Uncertain`/`Warning`** | **91** | **0.3085** |
| `Unsafe`/`Critical` | 50 | 0.5967 |

**`Uncertain`/`Warning` 组只有 0.3085**——显著低于 0.5，意味着**高置信度反而更可能
是良性**。用它排序会把最该看的行排到后面，而且看起来很有道理。

这与 ADR-0065 的整体 AUROC 0.53 一致，但更精确：**在真正需要排序的组里，这个量
是反向的**。

## 3. 决策：两边都去掉 `confidence`

排序键统一为 **decision → severity → time**。

后端 SQL 同时改为**显式枚举**：

```sql
CASE decision WHEN 'Unsafe' THEN 0 WHEN 'Uncertain' THEN 1 WHEN 'Safe' THEN 2 ELSE 9 END
CASE severity WHEN 'Critical' THEN 0 WHEN 'Warning' THEN 1 WHEN 'Info' THEN 2 ELSE 9 END
```

原来用 `ELSE 2` 隐式兜底，会让任何未知 decision（未来的新枚举值、数据损坏）**静默
继承 `Safe` 的优先级**。改成 `ELSE 9` 让未知值排在最后且与 `Safe` 可区分。

**这个缺陷是被新写的一致性测试抓到的**，不是我推理出来的——测试断言"后端必须显式
rank `Safe`"，而它只用了 `ELSE`。

## 4. 跨层一致性测试

新增 `scripts/tests/test_alert_sort_consistency.py`（4 个断言）：

1. 两侧都**不含** `confidence` 排序键；
2. 两侧的键顺序都是 decision → severity → time；
3. 两侧都覆盖相同的枚举值（`Unsafe`/`Uncertain`/`Safe`、`Critical`/`Warning`/`Info`）；
4. 两侧都是组内时间倒序。

**为什么需要这个测试**：两份实现必然存在（后端供 API、前端供即时切换），
ADR-0081 的不一致是靠**读代码**发现的，不是靠测试。现在它是靠测试守护的。

## 5. 实测

| 层 | 验证 |
|---|---|
| 后端 | `alerts_by_weight_ignores_confidence`（高置信度的旧行**不得**排前） |
| 后端 | 4 个既有排序测试仍通过 |
| 跨层 | 4 个一致性断言全绿 |
| 前端 | 672 个测试全绿（含 ADR-0081 的 8 个） |

## 6. 诚实边界

1. **未做真实浏览器验证**：排序跳动的视觉效果**未在浏览器确认**——jsdom 不渲染
   滚动位置。
2. **AUROC 0.31 的样本只有 91 条**：95% 区间较宽，"反向"这个结论强度有限，但足以
   否定"它是有效排序键"。
3. **一致性测试是文本级的**：它比较源码中的键名与顺序，不是比较实际输出。两份实现
   若用不同方式表达同一顺序（例如后端改用整数 rank 列），测试会误报。
4. **`ELSE 9` 未测**：没有构造未知 decision/severity 的用例验证它排在最后。
5. **未重新评估 `confidence` 在其它场景的价值**：本 ADR 只说它不该作排序键，
   不否定它作为展示信息。

## 7. Confirmation

- `collector/src/responsibility/persistence/reader.rs`：排序键去掉 `confidence`、
  枚举显式化、`alerts_by_weight_ignores_confidence` 测试。
- `scripts/tests/test_alert_sort_consistency.py`：4 个跨层断言。
- 门禁：`cargo test`（1834）、`vitest`（672）、`scripts/verify.sh`、研究 pytest。

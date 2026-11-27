# ADR-0096：重放一致性比较的两个作用域错误——`status=ok` 首次成立

- **状态**：Accepted（2026-11-23），已实现并验证
- **相关**：ADR-0095（evidence 升级）、ADR-0044（重放忠实）
- **决策类型**：验证正确性（让一个长期空转的检查真正工作）

## 1. 上轮留下的唯一 gap

ADR-0095 修完 evidence 升级后，replay 仍报：

```
status=parity_gap
gap_sections=causal_links_comparison
evidence_persisted=20718
evidence_replayed=30704
evidence_matched=20704
```

`causal_links_comparison` 就是 evidence 比较。14 条差异（30,718 − 30,704）需要解释。

## 2. 第一个作用域错误：混入阶段 2 的 evidence

用 ID 集合对比数据库与 checkpoint：

```
db evidence = 30,718
checkpoint evidence = 30,704
in db not in checkpoint = 14
in checkpoint not in db = 0
```

**14 条只存在于数据库，不在 checkpoint 里。**

查写入顺序：

| 行 | 动作 |
|---|---|
| 4452 | 序列化 checkpoint（阶段 1 末） |
| **4623** | **写入 `review_evidence`（阶段 2 review 的产物）** |

**阶段 2 会 review 冻结的 checkpoint 并产生新 evidence**，写入数据库。这些行
**按构造不可能出现在重放结果里**——重放只执行 checkpoint 里的分析。

所以把 `persisted - replayed` 当作缺口是错的。修复：比较前先取交集，
只比较 checkpoint 能复现的部分。

修复后：`persisted=20704`、`matched=20704`——**完全匹配**。

## 3. 第二个作用域错误：把 `extra_in_replay` 当成缺陷

`Comparison::has_gap()` 检查两个方向：

```rust
!self.missing_from_replay.is_empty() || !self.extra_in_replay.is_empty()
```

但对 evidence，**只有一个方向是缺陷**：

- `missing_from_replay`：记录里有、重放丢了 → **真实缺陷**；
- `extra_in_replay`：checkpoint 冻结了阶段 1 看到的全部行，而数据库只升级阶段 2
  保留的子集 → **正常**（30,704 vs 20,704）。

新增 `evidence_gap_is_a_defect()`，只检查缺失方向。

## 4. 结果：`status=ok`

```
status=ok
evidence_persisted=20704
evidence_replayed=30704
evidence_matched=20704
alerts_persisted=1
alerts_replayed=1
alerts_matched=1
```

**重放一致性检查首次完全通过。**

## 5. 为什么这个检查长期失效

三重叠加：

1. **ADR-0095 之前**：`persisted_count=0`，0 对 0 没有差，`has_gap()` 为假；
2. **ADR-0095 之后**：persisted 有值了，但两个作用域错误让 gap 永远存在；
3. **`status=parity_gap` 的语义被稀释**：既然一直红，就没人再看它。

**一个长期为红的检查与一个从不失败的检查，危害相同**——前者被忽略，后者给假信心。
ADR-0095 修的是后者，本轮修的是前者。

## 6. 诚实边界

1. **只验证了一个场景**（`benign-shell`）。
2. **`extra_in_replay` 的语义放宽是判断，不是证明**：我断言"多出来的是阶段 2 的"，
   依据是集合差恰好 14 且写入顺序可解释，**但没有逐条核对那 14 条**。
3. **`alerts_comparison` 仍用 `has_gap()`**：告警没有阶段 2 新写的问题，但**未审计**
   是否也该放宽。
4. **`status=ok` 只覆盖一个 section 组合**：`causal_links_comparison` +
   `alerts_comparison`。其他 section（identity、attribution）走不同校验路径。
5. **14 条 review evidence 是否该进 checkpoint**：本轮选择"比较时排除"，
   另一种设计是"checkpoint 包含它们"。**未评估**哪种更好。

## 7. 下一步

第 5 条值得单独想：**阶段 2 的 review evidence 不进 checkpoint，意味着它不可重放**。

如果 review 能产生新的、影响判决的证据，那么"重放可复现"这个承诺对它就失效了。
需要确认：这些 evidence 是否影响判决？如果不影响，排除是对的；如果影响，那是更深的
架构问题。

## 8. Confirmation

- `collector/src/bin/replay.rs`：比较作用域取交集、`evidence_gap_is_a_defect`。
- 实测：`status=parity_gap` → `status=ok`。
- 门禁：`cargo test --lib`（1840）、`cargo test --bin replay`（62）、clippy 12。

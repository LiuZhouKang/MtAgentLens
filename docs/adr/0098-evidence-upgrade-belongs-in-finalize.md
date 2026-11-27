# ADR-0098：evidence 升级必须在 finalize，且以 checkpoint 为源

- **状态**：Accepted（2026-11-23），已实现并验证——数据库/checkpoint/Authoritative 三者完全对齐
- **相关**：ADR-0095（evidence 升级的引入）、ADR-0096/0097（重放比较）
- **决策类型**：位置纠正（一个"看起来对"的修复放错了函数）

## 1. 遗留问题

ADR-0097 §8 留了一条：那 14 条 `Authoritative` evidence 的来源没查清，而它说明
`evidence_snapshot` 与 `checkpoint.evidence` **不是同一集合**。

## 2. 查清：ADR-0095 的升级逻辑放错了函数

追调用栈：

| 行 | 函数 | 作用 |
|---|---|---|
| 1845 | `trigger_inner` | 每次 trigger 一批 evidence |
| 1955 | `trigger_inner` | `evidence_snapshot = graph_buffer.evidence.drain(..)` |
| **2706** | **`trigger_inner`** | **ADR-0095 加的升级逻辑** |
| 3762 | `finalize_inner` | 冻结 checkpoint（4175） |
| 4623 | `finalize_inner` | 写 Authoritative claims |

**升级逻辑在 `trigger_inner`**，而 claims 的升级在 `finalize_inner`。

后果：**每次 trigger 都用当次的 `evidence_snapshot` 写 Authoritative 行**。最后一次
trigger 发生在 checkpoint 冻结之后，它写下的 evidence 就不在 checkpoint 里——正是
那 14 条。

**ADR-0095 的注释写的是"finalize 中"，但代码在 trigger 里。注释与代码不一致，
而我只信了注释。**

## 3. 修复：移到 finalize，源改为 checkpoint

```rust
// 在 finalize_inner 中，claims 写完之后
for evidence in &checkpoint.evidence {          // ← 冻结的全集，不是当次快照
    let mut upgraded = evidence.clone();
    upgraded.phase = authoritative_phase.clone();
    self.persistence.write_blocking(PersistRecord::Evidence(upgraded)).await;
}
```

两个关键点：

1. **位置**：`finalize_inner`，与 claims 升级并列——同一个阶段做同一件事；
2. **源**：`checkpoint.evidence`（冻结的全集），不是 `evidence_snapshot`（当次批次）。
   否则数据库会包含 checkpoint 没有的行，两者对"这次 run 看到了什么"说法不一致。

## 4. 实测：三者完全对齐

| 指标 | 修复前 | 修复后 |
|---|---|---|
| 数据库 evidence | 30,718 | **30,366** |
| checkpoint evidence | 30,704 | **30,366** |
| Authoritative | 20,718 | **30,366** |
| **db 有 / checkpoint 无** | **14** | **0** |
| **checkpoint 有 / db 无** | 0 | **0** |

重放：

```
status=ok
evidence_persisted=30366
evidence_replayed=30366   ← 完全相等
evidence_matched=30366    ← 100%
```

**这是第一次三个数字完全相等**——此前它们分别是 20,718 / 30,704 / 30,366。

## 5. 这个错误说明了什么

ADR-0095 的修复**方向正确**（evidence 确实没升级），但：

1. **放错函数**：trigger 而非 finalize；
2. **用错源**：当次快照而非冻结全集；
3. **注释误导**：注释写"finalize 中"，我据此认为位置正确，**没有验证代码的实际缩进层级**。

**注释不是证据。** 判断一段代码在哪个函数里，必须看函数边界，不能看注释描述。

## 6. 诚实边界

1. **只验证了一个场景**（`benign-shell`）。
2. **性能未测**：finalize 现在要 upsert 全部 30,366 条 evidence。大 run（百万级 evidence）
   **可能明显变慢**——这是本轮引入的新风险。
3. **`MAX_REVIEW_EVIDENCE = 10,000` 截断仍在**：`review_evidence` 只留最新 1 万条，
   但升级现在走 checkpoint，**两者不再耦合**——这个截断是否还必要**未评估**。
4. **未审计 `trigger_inner` 里 2686 行的 Provisional claim 写入**：它与 finalize 的
   Authoritative 写入并存，是否有同类问题**未查**。
5. **ADR-0095 的描述现在是错的**：它说"在 finalize 中"，实际当时在 trigger。本轮
   修正了代码，但 ADR-0095 文本未改（保留为历史记录）。

## 7. 下一步

第 2 条是本轮引入的实际风险：**finalize 现在要写全部 evidence**。

对一个百万 evidence 的 run，这意味着百万次 upsert 在关闭路径上串行执行——可能把
finalize 从秒级推到分钟级。ADR-0049/0050 曾因 finalize 90.6 秒做过一轮优化。

**必须先测这个成本**，否则可能用一个正确性修复换来一个性能回归。

## 8. Confirmation

- `collector/src/responsibility/runtime/runtime.rs`：升级逻辑从 `trigger_inner` 移到
  `finalize_inner`，源改为 `checkpoint.evidence`。
- 实测：三者对齐、`status=ok`、100% 匹配。
- 门禁：`cargo test --lib`（1840）、`cargo test --bin replay`（62）、clippy 12。

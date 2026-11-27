# ADR-0101：refinements 是未实现的占位（已删除）；71 秒其实是 Observer LLM

- **状态**：Accepted（2026-11-23），占位已删除并验证；瓶颈归因再次纠正
- **相关**：ADR-0100（上轮归因：行写入）、ADR-0099（上上轮：序列化）
- **决策类型**：冗余消除 + 归因纠正

## 1. 三轮归因，两次错

| ADR | 结论 | 实测 |
|---|---|---|
| 0099 | 序列化 55.7 MB | ❌ 微基准：61 MB 只需 63 ms |
| 0100 | `flush()` 写 167k 行 | ❌ 删掉 40% 的行后，耗时不变 |
| **0101** | **Observer LLM review** | ✅ profile 点定位到 review 区间 |

**两轮都基于"看起来合理"的推断，都没有先隔离测量。**

## 2. 本轮先做的事：删掉确认为占位的 refinements

代码注释自己写着：

```rust
// Build refinements: for now, mark all Phase 2 evidence as Discovered
// (In future: compare with Phase 1 evidence to produce Confirmed/Upgraded/...)
```

生成的记录：

```
refinement_type    = "Discovered"           (全部相同)
phase1_evidence_id = "pending-refinement"   (固定占位符)
```

**30,710 条完全相同的记录**，且全代码库**无任何消费者读取其内容**
（只有赋值与 `vec![]` 初始化）。

删除后：

| 表 | 修复前 | 修复后 |
|---|---|---|
| `evidence_refinements` | 30,710 | **0** |
| `graph_refinements` | 30,717 | **7** |
| **总写入行数** | **167,088** | **99,823（-40%）** |

重放仍 `status=ok`、28,888/28,888 完全匹配。

## 3. 但耗时没变——所以瓶颈不在行写入

删掉 40% 的行后 `checkpoint_written` 仍是 71 秒。**ADR-0100 的归因也是错的。**

加 profile 点隔离：

```
[FM] flushed             elapsed_ms=14291
[FM] checkpoint_encoded  elapsed_ms=85314   ← 71,023 ms
[FM] checkpoint_written  elapsed_ms=85335   ← 写入仅 21 ms
```

再用真实 checkpoint 测序列化（`examples/bench_real.rs`）：

```
decode (zstd+base64): 26 ms
parse to Value:       170 ms
Value -> JSON:         57 ms
AnalysisCheckpoint -> encoded: 188 ms
```

**序列化只需 188 ms。** 那 71 秒在 `flushed` 与 `checkpoint_encoded` 之间——
**Observer 的分块 LLM review**。

日志确认：

```
[phase2] reviewing 16 candidate(s) that phase 1 never presented
```

16 个候选 × 约 4.4 秒 = 71 秒。**这是外部 LLM 调用，已有预算与熔断保护（ADR-0049/0050）。**

## 4. 因此 finalize 的时间构成

| 阶段 | 耗时 | 性质 |
|---|---|---|
| 行写入（`flushed` 前） | 14.3 s | 本地 SQLite |
| **Observer review** | **71.0 s** | **外部 LLM** |
| 序列化 + checkpoint 写入 | 0.2 s | 本地 |
| 求值 + evidence 升级 | 1.3 s | 本地 |

**本地计算合计约 16 秒，Observer 占 71 秒（81%）。**

## 5. 这轮真正的收获

1. **删掉了 40% 的冗余写入**（真实改善，虽然不体现在这个 profile 段）；
2. **纠正了两轮错误的归因**；
3. **建立了 `examples/bench_real.rs`**：以后可以直接测真实 checkpoint 的
   序列化/解析成本，而不是靠推断。

## 6. 诚实边界

1. **只测了一个场景**（`benign-shell`，16 个待 review 候选）。
2. **Observer 的 71 秒未优化**：这是外部 LLM 延迟。可以并行化或降预算，
   但那要权衡检测质量——**本轮不动**。
3. **`graph_refinements` 从 30,717 降到 7 是副作用**：我只改了 evidence 侧，
   graph 侧的减少可能来自"没有 evidence refinement 就没有对应 graph refinement"
   的连带效应，**未逐条验证语义是否等价**。
4. **删除 refinements 改变了下游可见数据**：任何读取 `evidence_refinements` 表的
   外部消费者（脚本、报告）会看到 0 行。**未审计外部消费者**。
5. **`RefinementBundle` 的类型与字段保留**：本轮只是不填充，将来实现真正的
   phase1↔phase2 对比时可直接启用。

## 7. 下一步

**Observer 占 finalize 81% 的时间，这是当前最大的单点延迟。**

值得测的是：16 个候选串行 review，若并行（`enrichment_concurrency` 默认 4）能
降到多少。ADR-0061 已有并发机制，但 review 路径可能没走它。

不过要先问：**这 71 秒是否值得优化？** 如果 Observer 提升检测质量，那它是必要
成本；如果它只增加 Uncertain，那应该降预算。这需要 A/B 测量，比盲目并行更有价值。

## 8. Confirmation

- `collector/src/responsibility/evidence/correlator.rs`：删除占位 refinements。
- `collector/examples/bench_real.rs`：真实 checkpoint 序列化基准。
- 实测：行数 -40%、`status=ok`、`[FM]` 隔离出 71 秒在 review 区间。
- 门禁：`cargo test --lib`（1841）、`scripts/verify.sh`。

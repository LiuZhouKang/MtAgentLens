# ADR-0100：finalize 瓶颈是行写入（167k 行 / 71 秒），不是序列化；且 37% 是冗余

- **状态**：Accepted（2026-11-23），诊断完成；修复未做
- **相关**：ADR-0099（上一轮的初步定位有误）、ADR-0049/0050
- **决策类型**：性能归因纠正（先量，再改）

## 1. 上一轮的定位是错的

ADR-0099 说瓶颈是"55.7 MB JSON 的单次序列化"，推断依据是 checkpoint 解压后 55.7 MB。

**本轮用微基准推翻了它**：

```
serde_json::to_vec: 61 MB in 63 ms
zstd-1: 61 MB -> 0 MB in 14 ms
```

**61 MB 序列化 63 ms、压缩 14 ms，合计 77 ms。** 而实测该阶段 71,116 ms——
**慢了 923 倍**。

序列化不可能是瓶颈。

## 2. 真正的瓶颈：`flush()` 等队列排空

profile 点的位置说明了问题：

```rust
let encoded_payload = encode_json_value(&checkpoint)?;   // 77 ms
self.persistence.write_blocking(...).await;               // 入队
let _ = self.persistence.flush().await;                   // ← 71 秒在这里
__mem!("checkpoint_written");
```

`flush()` 发送 `PersistRecord::Flush` 并等待写入任务排空队列。它要落盘的是
**整个 run 的全部积压行**：

| 表 | 行数 |
|---|---|
| actions | 40,078 |
| correlation_evidence | 30,710 |
| evidence_refinements | 30,710 |
| graph_refinements | 30,717 |
| graph_edges | 30,480 |
| graph_nodes | 4,393 |
| **合计** | **167,093** |

**71 秒 / 167,093 行 ≈ 2,353 行/秒。**

PRAGMA 已经是 `journal_mode=WAL` + `synchronous=NORMAL`，批次 500 条——**配置不差，
是行数和路径的问题**。

## 3. 发现：37% 的行是冗余

`evidence_refinements` 的 30,710 条：

```
refinement_type = "Discovered"          (全部相同)
phase1_evidence_id = "pending-refinement"  (全部相同，是占位符)
```

**30,710 条完全相同的记录。** 它们占了 6.45 MB 和 30,710 次写入，但不携带任何区分信息。

`graph_refinements` 的 30,710 条 `EdgeAdded` 与 evidence 一一对应，同样可疑。

## 4. 这意味着什么

finalize 的 71 秒里，至少 **61,420 行（37%）** 是"每条 evidence 都记一条 refinement"的
机械产物，而不是真实的状态变化。

如果 refinement 的语义是"阶段 2 对阶段 1 的修正"，那么：
- 30,710 条 `Discovered` 且 phase1 id 是占位符，**不是修正**；
- 它们更像是"把 evidence 又抄了一遍"。

## 5. 诚实边界

1. **只测了一个场景**（40,078 actions）。行数构成可能因场景而异。
2. **微基准是合成的**：61 MB 的 `serde_json::Value` 树，不是真实 `AnalysisCheckpoint`。
   真实结构的序列化可能慢一些，但**不可能慢 900 倍**。
3. **未逐行测量写入耗时**：2,353 行/秒是从总量倒推的，不知道哪张表最慢。
4. **未验证 refinements 是否被重放真正使用**：`executor.rs` 会 clone 它们，但**下游是否
   读取**未查。
5. **修复未做**：本轮只做诊断。ADR-0099 的错误结论保留在文档里作为记录。

## 6. 下一步

按价值排序：

1. **确认 refinements 的消费者**：如果没有任何逻辑读 `refinements.evidence` 的内容，
   那 30,710 条可以直接不写——省 37% 的写入。
2. **逐表测写入耗时**：找出 167k 行里哪张表最慢，而不是平均。
3. **考虑 checkpoint 的 incremental 写入**：现在是一次性全量，如果改成流式，
   `flush()` 就不必等全部积压。

第 1 条最可能立刻见效，且风险最低。

## 7. Confirmation

- 微基准：`collector/examples/bench_ser.rs`（61 MB → 63 ms + 14 ms）。
- 实测：`/tmp/rc-perf2` 的 `[FM]` 输出。
- 行数统计：§2 的表。
- 冗余统计：§3。
- 门禁：`cargo test --lib`（1840）、`scripts/verify.sh`。

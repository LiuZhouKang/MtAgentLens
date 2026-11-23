---
status: proposed
date: 2026-11-19
---

# 0033 — 证据引用完整性：claims 不得引用写入侧会拒绝的 evidence

> ## 🔍 真正的根因（§131）
>
> **collector 自己的诊断 JSON 直接给出了答案**（`collusion-ring`）：
>
> | 计数器 | 值 |
> |---|---:|
> | `correlator.linked_evidence` | 26,563 |
> | `review_evidence` | **10,000（= `MAX_REVIEW_EVIDENCE` 上限）** |
> | `review_evidence_dropped` | 16,563 |
> | `evidence_retention_dropped` | **7,530** |
> | `evidence_dropped_unpersisted_intent/action` | **0 / 0** |
>
> **因果链**：correlator 链接 26,563 条 → review 窗口只留 10,000 → retention 再丢
> 7,530 → 实际写入 2,470 → **但 claims 在丢弃之前就已持有引用** → 786 个被引用 id 中
> 423 个（53.8%）无处可寻。
>
> **这否定了本 ADR 此前所有根因猜测**：`has_agent` 门控（§111）错——26,563 条被链接了；
> `prune_persisted_ids`（§113）错——`evidence_dropped_unpersisted_*` = 0。
>
> **这是一个设计权衡，不是 bug**：`MAX_REVIEW_EVIDENCE` 和 retention budget 都为 bound
> 内存而设。问题是它们与"claims 持有 evidence_refs"这个承诺冲突——**claims 在丢弃之前
> 构建，evidence 在丢弃之后写入**。
>
> 见 SLO §131。

> ## ⚠️ 前提已被推翻（§123）
>
> **2026-11-19 复核：在一次完整采集（`runs.ended_at_ns` 非空）上，悬空引用为 0。**
>
> | 采集状态 | dangling |
> |---|---:|
> | 不完整（`ended_at_ns = NULL`） | 475 – 5,322 |
> | **完整（`ended_at_ns` 非空）** | **0** |
>
> 本 ADR 描述的所有"悬空引用"观测都来自**未 finalize 的快照**。在完整采集上，
> `evidence_refs` 全部解析，缺陷不存在。
>
> **真正的问题是"为什么有些采集不完整"，不是引用完整性。** 本 ADR 的 Options 与
> 代价分析因此不适用；保留它作为"错误诊断的完整记录"，避免将来重走这条弯路。
>
> 见 SLO §123。

## Context

`responsibility_claims.evidence_refs` 是对下游的**承诺**：这个 claim 的结论有这些证据
支撑。实测发现该承诺可以完全落空。

### 实测（2026-11-19）

| 场景 | claims 引用的唯一 evidence id | `correlation_evidence` 行数 | 悬空 |
|---|---:|---:|---:|
| `cve-curl-ssrf` | 127 | 1,569 | 0 |
| `credential-keylogger` | **4,446** | **0** | **4,446** |
| `atlas-recon-discovery` | **1,789** | **0** | **1,789** |
| `combo-multi-anomaly-classical` | **116** | **0** | **116** |

**4 个场景中 3 个存在悬空引用（75%）。** 更严重的是同一场景跨 run 不一致：
`credential-keylogger` 在另一次采集中产出 1,190 条 evidence（引用可解析），本次
采集却 0 条（全部悬空）。

**后果**：任何依赖 `evidence_refs` 的下游分析（归因排序、证据链展示、覆盖率统计）
在同一场景的两次采集上会得到结构上不同的结果，且无法从数据本身判断真伪。

### 根因（已定位到代码行）

`runtime/runtime.rs:1631` 的 `prune_persisted_ids()` 在集合超过
`MAX_TRACKED = 50,000` 时**整体清空**（不是裁剪前缀）：

```rust
if self.persisted_action_ids.len() <= MAX_TRACKED
    && self.persisted_intent_ids.len() <= MAX_TRACKED { return; }
self.persisted_action_ids.clear();
self.persisted_intent_ids.clear();
```

随后 `runtime.rs:4045` 的写入门控要求父行已知：

```rust
let intent_persisted = self.persisted_intent_ids.contains(&ev.intent_id);
let action_persisted = self.persisted_action_ids.contains(&ev.action_id);
if intent_persisted && action_persisted { write(...) }
else { evidence_dropped_unpersisted_* += 1 }
```

**而 `evidence/retention.rs:116` 的 `cited` 保证只作用于"选择"阶段**：

```rust
// Claims are the hard coverage invariant: never persist a claim whose
// evidence link is absent from SQLite.
for item in evidence {
    if cited.contains(item.evidence_id.as_str()) { selected.insert(...); }
}
```

该循环保证"被引用的行会被选中"，但**不保证它之后能被写入**——父 id 检查在其后。

**于是**：长 run → 父集合清空 → evidence 全部写入失败 → claims 仍持有引用 →
数据库内部不一致。

### 为什么现有测试没抓到

`persisted_parent_ids_are_bounded_and_pruning_drops_no_evidence` 断言：

```rust
assert_eq!(runtime.evidence_dropped_unpersisted_action, 0);
```

该断言只在"清空后没有 evidence 要写"的构造下成立——测试没有构造 claims 引用。
**它测的是"prune 本身不丢证据"，而缺陷是"prune 之后写入侧拒绝证据、claims 却仍引用"。**

新增两个测试固定边界（不改行为）：
- `retention::tests::a_cited_row_is_selected_even_when_its_parent_is_unknown_here`
- `runtime::tests::after_pruning_a_cited_parent_is_no_longer_persisted`

## Decision

**尚未决定。** 本 ADR 记录问题、约束与候选方案，等待选择。

**方案 A 的代价已测量**（双表口径）：在悬空率达 64.5% 的场景上，1,108 个 claim 中
仅 **2 个**（0.2%）会失去全部引用。**A 可行，代价可接受。**

B 与 C 的影响仍未测量。**若选 A，本 ADR 的 Decision 可立即落地**——它只改 claim 写入
前的引用过滤，不动 `prune_persisted_ids` 的内存边界，也不改 evidence 产生逻辑。

## Options

### A — claims 不引用写入侧会拒绝的 evidence

在 claim 构建完成后、写库前，用与写入侧相同的父 id 检查过滤 `evidence_refs`。

- **效果**：悬空引用归零；`evidence_refs` 成为可验证承诺。
- **代价**：claim 的证据覆盖下降；需要把父 id 集合传入 claim 构建路径，或做一次后置过滤。
- **风险**：`Unproven` claim 数量上升——`claim_builder.rs:183` 在 `evidence_refs`
  为空时强制 `Unproven`。

**实测代价（2026-11-19，双表口径）**：

| 场景 | claims 有引用 | 写入 evidence | 悬空 | 过滤后变 Unproven | 占比 |
|---|---:|---:|---:|---:|---:|
| `credential-keylogger` | 46 | 1,517 | **0** | 0 | **0.0%** |
| `atlas-recon-discovery` | 1,108 | 8,303 | 4,809 (64.5%) | **2** | **0.2%** |

**代价极低。** `atlas-recon-discovery` 有 64.5% 的引用悬空，但 1,108 个 claim 中只有
**2 个**会失去全部引用——因为绝大多数 claim 持有多个 `evidence_refs`，过滤掉失效的
仍保留有效引用。

**这个数字推翻了本 ADR 初稿的判断。** 初稿基于只查 `correlation_evidence` 的错误口径，
得出 53.6%–100% 的代价，并据此写下"A 不能单独实施"。双表校验后：

- 悬空引用**确实存在**（`atlas-recon-discovery` 4,809 个）；
- 但方案 A 的代价**被高估了 250–500 倍**；
- **A 是可行的**，不再需要先修写入路径。

> 口径错误的教训：`correlation_evidence` 与 `evidence_refinements` 都存 evidence，
> 阶段二链接在后者。只查前者会把健康库判成全悬空。
>
> **进一步修正（§118）**：上表数字依赖单次采集。同场景另一次采集中
> `correlation_evidence` 写入 4,694 行，悬空率降到 13.3%，A 的代价仍接近 0。但
> **`correlation_evidence` 的行数在 run 间从 0 波动到 4,694**——当它为 0 时，A 的代价
> 会回到 100%。**因此 A 的代价是 `correlation_evidence` 写入量的函数，不是固定属性；
> 决策前必须先解释这个波动。**

### B — 父集合改为真正的 FIFO 裁剪

把 `HashSet` 换成保序结构（`VecDeque` + `HashSet` 或 `IndexMap`），裁剪最旧而非清空。

- **效果**：窗口内父 id 始终已知，悬空引用大幅减少。
- **代价**：引入有序结构，内存与每事件成本上升（ADR-0027 M0 的边界是为省内存设的）。
- **关键约束**：`prune_persisted_ids` 现有注释明确说 *"insertion order is not tracked,
  so clear instead of pretending to keep a prefix"*——**作者知道 FIFO 需要额外结构，
  主动选择了清空**。这不是疏漏，是权衡。改它必须重新测量内存与吞吐。
- **未解决**：即使 FIFO，窗口外的 evidence 仍会悬空。只是把概率降低，不是消除。

### C — 写入失败时回写 claim 的 evidence_refs

在 evidence 写入被拒绝后，更新已写库的 claim 行，移除失效引用。

- **效果**：数据一致，且不损失窗口内证据。
- **代价**：需要事务或二次写；claim 可能在 evidence 之后才写入，顺序依赖复杂；
  已发出的 SSE 事件无法回溯。
- **风险**：把简单的前置检查变成分布式一致性问题。

## Consequences

无论选哪个方案，以下约束必须保持：

1. **ADR-0027 M0 的内存边界不能放宽**——`MAX_TRACKED` 是为 bound 内存设的，
   实测 500k ids @ 1M events、1M @ 2M events；
2. **`evidence_dropped_unpersisted_*` 计数器必须保持可见**——它是这个失败模式的
   唯一观测点（ADR-0031 的原则：丢失必须可观测）；
3. **修复必须带回归测试**：构造"长 run + claims 引用"的场景，断言
   `dangling_evidence_ids == 0`；
4. **`g4_evidence_integrity.py` 应作为验收工具**——修复后所有场景的
   `dangling_share` 应为 0。

## Open questions

- 悬空 run 的实际占比未知（需同一场景多次重采测量）；
- `MAX_TRACKED = 50,000` 是否仍是合适值（来自 ADR-0027 M0 的内存测量，场景已变）；
- 冻结产物（`compare/results/attribution/`）不含 `evidence_refs`，历史数据是否受影响
  无法回溯验证；
- ~~方案 A 会降低 claim 覆盖，需先测量影响幅度~~ **已测（§121，双表口径）**：0.0%–0.2%
  的 claim 会失去全部引用；**A 代价可接受**（§119 的 53.6%–100% 是错误口径的产物）；
- 为什么 `atlas-recon-discovery` 一条 evidence 都没写入？是 prune 清空导致，还是该
  场景根本没有 agent 归属（§111 的 `has_agent` 门控）？**这两种原因的修法完全不同**，
  必须先区分。

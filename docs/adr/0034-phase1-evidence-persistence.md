---
status: proposed
date: 2026-11-19
---

# 0034 — phase1 claims 的 evidence 引用：trigger 内持久化，或承认 phase1 无证据

## Context

`ResponsibilityClaim.evidence_refs` 是对下游的承诺：这个结论有这些证据支撑。
**phase1 的 claim 违反了该承诺，且无法通过修剪修复。**

### 实测（2026-11-19）

`collusion-ring`、`leader-betrayal`、`identity-replay` 三个场景，`capture_quality.py`
的 `references_resolve` **全部失败**，且是唯一稳定失败项（§139）。

分阶段测量（`collusion-ring`，§140）：

| 阶段 | claims | 引用总数 | 悬空引用 | 悬空率 |
|---|---:|---:|---:|---:|
| phase1 | 61（51.3%） | 281 | **35** | **12.5%** |
| **phase2** | 58 | 263 | **0** | **0.0%** |

**phase2 已由 §134 的修复彻底解决（0% 悬空）。phase1 的 12.5% 是剩余全部问题。**

### 根因：trigger 内不写 evidence

`runtime.rs` 的 `trigger()` 只有三处持久化调用：

| 行 | 记录 |
|---|---|
| 2544 | `PersistRecord::Claim` |
| 2552 | `PersistRecord::Traceback` |
| 2559 | `PersistRecord::Alert` |

**没有 `PersistRecord::Evidence`。** evidence 只在 finalize 写入。

于是 phase1 的因果链是：

```text
correlator 产出 evidence（内存）
  -> graph_builder 建边，edge.evidence_refs = [这些 id]
  -> ClaimBuilder 建 claim，claim.evidence_refs = edge.evidence_refs
  -> 写 claim 到 DB  ← 引用了尚未落盘的 id
evidence 本身: 不写
```

finalize 时 `review_evidence` 只剩最后 `MAX_REVIEW_EVIDENCE = 10_000` 条，retention
再丢一部分——**phase1 claim 引用的 evidence 在被写入前就被上限和 budget 淘汰**。

实测去向（`collusion-ring`，§141）：69 个 phase1 悬空 id 中，

| 位置 | 数量 |
|---|---:|
| `evidence_refinements.phase1_evidence_id` | 0 |
| `graph_snapshots` 节点 `evidence_refs` | 8 |
| **任何持久化结构都不存在** | **61（88.4%）** |

## Decision

**尚未决定。** 两个方案的代价都已测量，但选择涉及 claim 语义，需明确授权。

## Options

### A — trigger 内持久化 evidence

在 `trigger()` 的 claim 写入之前，把本轮 `evidence_snapshot` 中父行已知的 evidence 写入。

- **效果**：phase1 claim 引用的证据真实存在；`references_resolve` 通过；claim 语义不变。
- **代价**：evidence 写入从「finalize 一次」变成「每 trigger 一次」。
  - 实测 `collusion-ring`：`correlator.linked_evidence = 26,563`，`review_evidence` 上限
    10,000，retention 再丢 7,530，最终写 2,470 行。方案 A 会写接近 26,563 行——
    **约 10 倍写入量**。
  - DB 增长可按 `correlation_evidence` 单行大小估算，并已有 ADR-0032 的按 run 删除机制
    兜底。
- **风险**：finalize 时仍会重复写同一批 evidence（`ON CONFLICT DO UPDATE` 幂等，但仍有
  写入成本）。需要去重或改为「phase1 写、finalize 只补增量」。

### B — phase1 claim 不引用 evidence

phase1 claim 构建后清空 `evidence_refs`。

- **效果**：悬空引用归零。
- **代价（已实测，`leader-betrayal`，§139）**：

  | 指标 | 当前 | 方案 B 后 |
  |---|---:|---:|
  | `Unproven` | 36 | **125（3.5×）** |
  | `Ambiguous` | 137 | **48（−65%）** |

  phase1 的 89 个 `Ambiguous` claim **全部**有引用，全部会降为 `Unproven`。
- **语义问题**：phase1 的 `Ambiguous` 来自**置信度分级**
  （`claim_builder.rs:455` 的 `confidence_to_claim_state`），置信度来自 graph edge——
  **与 evidence 是否持久化无关**。方案 B 用「持久化可用性」覆盖「置信度」，两者语义不同。
- **结论**：这不是修 bug，而是改变 claim 语义。

## Consequences

无论选哪个方案，以下必须保持：

1. **phase2 的 0% 悬空不能回退**——§134 的修复（evidence 先写、按实际结果 prune claims）
   已验证，方案变更必须带回归测试；
2. **`claim_evidence_refs_pruned` / `claims_left_without_evidence` 计数器保持可见**——
   它们是引用修剪的唯一观测点；
3. **`capture_quality.py` 的 `references_resolve` 作为验收**——修复后三个场景都应通过；
4. **ADR-0032 的 retention 边界不能被方案 A 绕过**——写入量增加后，按 run 删除更必要。

## Measured option A cost (2026-11-19, §153)

实验实现（trigger 内写 evidence，已回滚）在 `collusion-ring` 上实测：

| 项 | finalize-only（现状） | **方案 A（实验）** |
|---|---:|---:|
| `correlation_evidence` 行数 | 2,441 | **25,788（约 10.6×）** |
| DB 文件大小 | 未测 | 30,476 KB |
| claims 引用悬空率 | phase2 0% / phase1 12.5% | **0.0%** |
| `capture_quality.py` verdict | `unusable`（references_resolve） | **`usable`** |

**关键结论：方案 A 完全消除 phase1 悬空引用（12.5% → 0），采集首次达到 `usable`。**
代价是 `correlation_evidence` 写入量约 10.6 倍（与 §131 的预估「约 10×」一致）。

**对 FPR/G3 的意义**：`usable` 意味着 G4 所需的「所有 claim 的 evidence 可解析」前提
首次成立——此前所有 `root@1` 测量都被这个前提阻塞。

## Measured option B is not a fix (2026-11-19, §154)

方案 B（清空 phase1 引用）会让 `capture_quality.py` 的 `references_resolve` **空洞通过**：

`references_resolve` 的判据是「被引用的 id 是否存在」。清空引用后 `cited = 0`、
`dangling = 0` → 判定通过 → verdict `usable`——**但没有任何 claim 有证据支撑**。

这是「让指标变绿而问题依旧」的典型模式，不是修复。

**已修**：`capture_quality.py` 现在把 `cited == 0` 判为 `unverified`（属性未被行使，
不是通过），并在 detail 里给出 `reason`。

对比实测（`collusion-ring`，§153）：

| 方案 | cited | dangling | verdict |
|---|---:|---:|---|
| finalize-only（现状） | 656 | ~82（12.5%） | `unusable` |
| **A（trigger 内写 evidence）** | 656 | **0** | **`usable`** |
| B（清空引用） | **0** | 0 | ~~`usable`~~ → 现在 `unverified` |

**结论：方案 B 不解决任何问题，只是把问题藏起来。方案 A 是唯一让属性真正成立的选择。**

## Open questions

- **方案 A 的 10.6 倍写入量已被实测确认**——DB 增长约 30.5 MB/run（collusion-ring），
  finalize 延迟未测得（日志 count=0，需补测）；
- **方案 A 的写入去重已实测（§155），结论与直觉相反**：去重只省掉**重复发送**，不减少
  **行数**。实测（`collusion-ring`）：`evidence_trigger_writes=26,237`、
  `evidence_finalize_skipped_already_written=5,118`（省下 5,118 次重复发送），但
  `correlation_evidence` 行数 **26,237（无去重 25,788，略增）**、DB **36,052 KB
  （无去重 30,476 KB，更大）**。**行数由不同 evidence id 的基数决定，与写入次数无关**；
  DB 略增是因为去重需要维护一个 id 集合。**所以「去重能让存储减半」是错的**——方案 A 的
  存储代价是证据基数的函数，无法通过去重降低；只能靠 ADR-0032 的按 run 删除控制；
- phase1 claim 的 `evidence_refs` 是否**本就该为空**——若 phase1 是 provisional 判断，
  「phase1 不引用 evidence」在语义上正确，但方案 A 保留引用且使它们真实存在；
- `identity-replay` 两次采集 traceback 差 12 倍（1,906 vs 153）的原因未查（§139），
  可能影响写入量的估计。

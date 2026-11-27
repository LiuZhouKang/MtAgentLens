# ADR-0144：WAM 的 pending 窗口 512 对 40k action 太小——11,165 个被丢弃

- **状态**：Accepted（2026-11-23），**缺陷确认**；修复评估中
- **相关**：ADR-0142（claim 归属瓶颈）、ADR-0143（`live_actionable` 是设计）
- **决策类型**：容量缺陷（有界队列过小导致真实数据丢失）

## 1. 数据

新采集的 `wam_report`：

| 字段 | 值 |
|---|---|
| `unlinked_actions_dropped` | **11,165** |
| actions（全量） | 40,385 |
| `staged_claims` | 3 |

**28% 的 action 在进入 WAM 之前就被丢弃了。**

## 2. 机制

`runtime.rs:2918`：

```rust
if self.wam_pending_actions.len() >= Self::WAM_MAX_PENDING_ACTIONS
    && let Some(oldest) = self.wam_pending_actions.keys().next().cloned()
{
    if let Some(action) = self.wam_pending_actions.remove(&oldest) {
        if self.wam_ingest_unlinked_actions {
            self.ingest_wam_action(&action, None);
        } else {
            self.wam_unlinked_actions_dropped += 1;   // ← 丢弃
        }
    }
}
```

| 参数 | 值 |
|---|---|
| `WAM_MAX_PENDING_ACTIONS` | **512** |
| `MTL_WAM_INGEST_UNLINKED_ACTIONS` | **false**（默认） |

pending 队列满时，最老的 action 被移除；默认配置下它被**计数后丢弃**。

## 3. 为什么 512 太小

pending 队列的作用是"等 action 与 intent 关联"——关联到达后 action 才被
`ingest_wam_action(action, Some(intent_id))` 消费。

在这个语料上：

- 40,385 个 action，5 个 intent；
- 大量 action 找不到 intent（`unlinked_actions_dropped` 是证据）；
- 512 的窗口在几秒内就填满。

**队列大小与数据规模不匹配。**

## 4. 两个可能的修复

| 方案 | 做法 | 代价 |
|---|---|---|
| **A. 提高上限** | `512 → 8192` 或按 action 速率自适应 | 内存增加（每 action 约 400 B → 3 MB） |
| **B. 打开 `MTL_WAM_INGEST_UNLINKED_ACTIONS`** | 丢弃改为 ingest 为独立 claim | 产生大量 `action:<id>` claim，加剧 ADR-0142 的碎片化 |

**A 更保守**：它只是让更多 action 有机会等待关联，不改变语义。

## 5. 但提高上限能改善什么

**需要先明确**：这些被丢弃的 action 即使保留，也未必能关联到 intent——
`unlinked_actions_dropped` 本身就是"没等到关联"的证据。

**提高上限会让 `unlinked_actions_dropped` 变小，但可能只是把丢弃推迟。**

真正的问题是**关联率**：40,385 个 action 只有少数能匹配到 intent。

## 6. 诚实边界

1. **未测关联率**：不知道 40,385 个 action 里有多少**理论上**能关联。
   `unlinked_actions_dropped` 只说明"等不到"，不说明"能否等到"。
2. **未测提高上限的效果**：可能只是推迟丢弃。
3. **未测内存影响**：8192 × 400 B ≈ 3 MB，**未验证**。
4. **`MTL_WAM_INGEST_UNLINKED_ACTIONS` 的语义未评估**：打开后会产生多少独立 claim、
   是否影响判决，**未测**。
5. **512 这个值没有文档说明来源**：可能是拍脑袋，也可能有依据（未查 git 历史）。

## 6.1 实测关联率 76%——提高上限收益有限

| 指标 | 值 |
|---|---|
| `correlation_evidence` | 30,705 |
| distinct actions | 40,385 |
| **能关联到 intent 的 action** | **30,705（76%）** |
| 未关联 | 9,680 |
| `unlinked_actions_dropped` | **11,165** |

**76% 的 action 能关联**，未关联的只有 9,680——而丢弃了 11,165。

**所以丢弃量（11,165）甚至超过未关联量（9,680）**，说明**部分本可关联的 action
也被丢弃了**（队列满时它们还没等到关联）。

**但收益有限**：即使把上限提到足够大、让所有 30,705 个可关联 action 都保留，
WAM 的 claim 数也不会暴涨——因为 ADR-0142 已证明瓶颈在 claim 归属，
而 claim 由 intent 决定（只有 5 个 intent）。

**所以提高队列上限不是关键路径。**

## 7. 下一步

第 1 条是必须先查的：**40,385 个 action 里有多少能关联到 intent？**

方法：统计 `evidence` 表里 `(intent_id, action_id)` 对的数量——那就是关联数。

如果关联率本来就很低（如 5%），那么提高队列上限**没有意义**——大部分 action
永远等不到关联。

**已测：76%（§6.1）。结论是提高上限收益有限——瓶颈在 claim 归属（ADR-0142），
不在队列容量。**

## 8. Confirmation

- `unlinked_actions_dropped: 11,165`：§1。
- 512 + false 的默认配置：§2。
- 两个方案：§4。

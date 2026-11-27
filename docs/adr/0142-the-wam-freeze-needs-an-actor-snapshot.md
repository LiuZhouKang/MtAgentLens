# ADR-0142：WAM 冻结需要 actor 快照——顺序缺陷不能简单修

- **状态**：Accepted（2026-11-23），**架构约束确认**；修复需 actor 支持
- **相关**：ADR-0138（顺序缺陷）、ADR-0141（更正：WAM 确实在工作）
- **决策类型**：架构约束（解释为什么简单移动代码行不通）

## 1. 缺陷确认（ADR-0141 实测）

新采集的 `wam_report`：

| 字段 | 值 |
|---|---|
| **`staged_claims`** | **3** |
| `unstaged_facts` | 62,111 |
| `protocol.requests` | 0（无 MCP） |
| `research_preview` | `g0_only` |

**WAM 确实工作了**——staged 了 3 个 claim。

但 `frozen-analysis.wam_assessments` 是 `None`。

## 2. 为什么简单移动代码行不通

`wam_engine` **不在 `ResponsibilityRuntime` 上**——它在 **attribution actor** 里
（`self.attribution_actor`）。

`close_research_plane` 的流程：

```rust
actor.close();                    // 关闭 actor
let close = actor.wait_closed(timeout);
self.persist_wam_aggregate(&close.snapshot, ...).await;
self.frozen_wam_assessments = Some(close.snapshot.assessments.clone());
```

**`snapshot` 只有在 `close()` + `wait_closed()` 之后才可得。**

而 checkpoint 序列化（`:4179`）在 `close_research_plane`（`:4817`）之前。

**所以要把 assessments 放进 checkpoint，必须让 actor 在关闭前能给出快照。**

## 3. 三个可能的方案

| 方案 | 做法 | 代价 |
|---|---|---|
| **A. actor 支持 `snapshot()`** | 加一个不关闭的只读快照方法 | 需改 actor 的线程模型（WAM 在 actor 线程上） |
| **B. 把 WAM 移出 actor** | runtime 自己持有 engine | 大重构 |
| **C. checkpoint 之后再写一次** | 二次序列化 55 MB | ADR-0099 已证明昂贵（71 秒） |

**A 最小**，但需要 actor 支持"读取当前状态"——如果 WAM 状态在 actor 独占，
就需要消息往返。

## 4. 为什么本轮不做

第 3 条的 A 方案需要改 actor 的通信协议（新增一个 Snapshot 消息类型），
并确保 `snapshot()` 与 `close()` 的语义不冲突。

**这不是一个小改动，且涉及并发正确性。**

按目标判定标准 (2)「优先修结构性缺陷，避免补丁式堆叠」——**方案 C 是补丁，A 是结构修复，但 A 需要设计**。

## 5. 影响评估：这个缺陷重要吗

`staged_claims: 3`，而 `live_actionable: false`。

**3 个 claim 里没有一个是 actionable**——所以即使修复顺序，判决也不会变
（因为 `WamActionableUnsafe` 需要 `actionable && Unsafe`）。

**因此这个缺陷当前不影响判决，只影响"WAM 的结论是否可见"。**

对产品能力的影响：**低**（判决不变）。
对可解释性的影响：**中**（用户看不到 WAM 的分析）。

## 6. 诚实边界

1. **只测了 1 个新采集**：`staged_claims: 3` 是否稳定**未验证**。
2. **未确认那 3 个 claim 的 assessment 内容**：它们可能是 `Safe` 或 `Uncertain`，
   即使可见也不改变判决。
3. **未测 A 方案的具体改动量**：actor 的消息协议**未读**。
4. **`live_actionable: false` 的原因未查**：可能是 WAM 判定保守，也可能是
   数据不足。**这比顺序缺陷更值得查。**
5. **`unstaged_facts: 62,111` 说明 99.99% 的 fact 被拒**：**原因未查**，
   这可能意味着 WAM 的 fact 接受条件过严。

## 6.1 实测：瓶颈不在 fact 产生，在 claim 归属

新采集的 action 统计：

| 指标 | 值 |
|---|---|
| actions | 40,385 |
| **满足 `succeeded && ret > 0`** | **39,895** |
| `staged_claims` | **3** |
| `unstaged_facts` | 62,111 |
| `unlinked_actions_dropped` | **11,165** |

**39,895 个 action 满足 `OsEffect` 的前置条件，但只有 3 个 claim 被 staged。**

所以瓶颈**不是** fact 产生，而是 **claim 归属**：

- `ingest_wam_action` 需要 `wam_intent_claims` 里有该 intent 的 claim；
- 没有时回落到 `format!("action:{}", action_id)` —— **每个 action 一个独立 claim**；
- 独立 claim 只有 `OsEffect` 一个 stage，**永远无法凑齐 R2 的四个 stage**。

`unlinked_actions_dropped: 11,165` 进一步说明大量 action 找不到对应 intent。

**因此 R2 的结构性障碍是"action 与 intent 的关联率"，不是 WAM 本身。**

## 7. 下一步

第 4、5 条比顺序缺陷更值得查：

- `live_actionable: false` — 为什么没有 actionable？
- `unstaged_facts: 62,111` — 为什么 99.99% 被拒？

**如果 WAM 在真实数据上系统性拒绝所有 fact，那顺序缺陷根本无关紧要**——
修了也看不到东西。

**先查这两个，再决定是否修顺序。**

## 8. Confirmation

- `staged_claims: 3`：§1。
- actor 独占 WAM 状态：§2。
- 三个方案：§3。

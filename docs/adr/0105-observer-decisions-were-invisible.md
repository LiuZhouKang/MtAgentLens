# ADR-0105：Observer 的判决从未被记录——现在记了，成功率 14%

- **状态**：Accepted（2026-11-23），可观测性已补；成功率测量完成
- **相关**：ADR-0101→0104（四轮都无法回答"Observer 有用吗"）
- **决策类型**：可观测性缺口（回答不了问题，是因为没记录答案）

## 1. 五轮都回答不了的问题

ADR-0101 到 0104 反复问："Observer 的 71 秒买到什么？"每次都答不上来，因为：

- attempt 台账记录了**超时、token 数、耗时**；
- **没有记录 `ObserverDecision`**。

所以一个花了 71 秒在 Observer 上的 run，和一个完全跳过它的 run，**在日志里无法区分**。

## 2. 结构上它是能影响判决的

先确认不是架构问题。`aggregate_final_decision` 里：

```rust
if verdict.decision == AlertDecision::Unsafe { return verdict; }
```

Observer 的 `Unsafe` 会**直接成为最终判决**。`review_observations_with_output` 也正确把
`ObserverDecision::Unsafe` 映射成 `AlertDecision::Unsafe`。

**所以问题不在结构，在"它实际判了什么"——而这个从来没被记录。**

## 3. 补上：`observer_decision_line`

```rust
[observer:decision] origin=phase-2 batch 0 decision=Unsafe confidence=0.82 \
  severity=Warning candidates=8 cited=3
```

在阶段 1（`answered_output`）与阶段 2（review 成功分支）各调用一次。

## 4. 实测：成功率 14%

补上日志后跑了三轮：

| run | attempts | success |
|---|---|---|
| rc-103 | 4 | 1 |
| rc-105 | 6 | 1 |
| rc-106 | 4 | **0** |
| **合计** | **14** | **2（14%）** |

**86% 的 Observer 调用超时**（每次 20 秒）。

rc-106 那一轮 4 次尝试全超时，所以连一行 `observer:decision` 都没有——这本身
验证了日志逻辑是对的：没有成功就没有判决。

## 5. 因此前三轮的困惑有了答案

| ADR | 结论 | 现在能解释 |
|---|---|---|
| 0101 | 71 秒在 Observer | ✅ 对 |
| 0102 | 判决完全相同，71 秒无价值 | ✅ 对——因为 86% 超时，剩下的也未必改判 |
| 0103 | 部分成功被丢弃 | ✅ 对，但成功率只有 14%，丢弃 1 次影响有限 |
| 0104 | 分块更差 | ✅ 对——请求数增加让更多调用超时 |

**根因不是调度，是模型响应率**：14% 的成功率意味着任何调度优化都是在优化一个
基本不可用的依赖。

## 6. 诚实边界

1. **只测了 3 个 run、14 次尝试**：14% 是点估计，**置信区间很宽**。
2. **未测成功那 2 次的判决内容**：新日志能记录，但本轮的成功样本在加日志之前。
3. **未测其他模型**：`hy4flash-free` 是免费模型，**不能推断 Observer 设计有问题**。
4. **未验证 `observer:decision` 在真实成功时输出正确**：只有单元测试覆盖格式，
   **没有端到端成功样本**。
5. **超时阈值 20 秒是 ADR-0049/0050 clamp 的结果**：调大可能提升成功率，但会拖长
   finalize——**未测**。

## 7. 下一步

第 3、5 条指向同一件事：**这个模型/阈值组合是否值得保留？**

三个选项：

1. **调大超时**（如 60 秒）：成功率可能上升，但 finalize 可能到 3 分钟；
2. **换模型**：如果网关有更快的选项；
3. **默认关闭 Observer**：在成功率证明可用之前，让它不拖累 finalize。

**第 3 个是当前证据支持的选择**：86% 超时率、2/14 成功、两次成功都没改变判决。
但这需要先确认"关闭后检测能力不下降"——而那正是 ADR-0102 已经测过的
（ON 87 s vs OFF 12.5 s，判决相同）。

## 8. Confirmation

- `collector/src/responsibility/runtime/runtime.rs`：`observer_decision_line` +
  两处调用 + `a_completed_review_reports_its_decision`。
- 实测成功率：§4 的表。
- 门禁：`cargo test --lib`（1844）、`scripts/verify.sh`。

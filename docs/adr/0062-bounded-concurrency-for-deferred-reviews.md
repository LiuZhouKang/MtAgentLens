# ADR-0062：deferred 评审的并发必须有界

- **状态**：Accepted（2026-11-23），已实现并端到端验证
- **相关**：ADR-0061（并发消费）、ADR-0050（Observer 熔断器）
- **决策类型**：投产韧性（把"能跑"变成"不会把自己打挂"）

## 1. 问题：ADR-0061 的无界并发是投产风险

ADR-0061 用 `join_all` 把队列里**所有**请求一次性发出去。队列容量默认 64，
所以一个积压的 run 会同时向网关发起 64 个请求。

后果不是"慢"，而是**级联失败**：

1. 网关限流 → 部分请求返回错误；
2. 熔断器（ADR-0050）把连续错误读成"依赖坏了" → 打开；
3. 打开的熔断器让后续所有评审都 fail-closed → `Uncertain`。

**吞吐优化因此变成了一次自伤。** 这在单机小并发实测（3 路）里完全看不出来。

## 2. 决策：固定大小的分块 fan-out

`drain_observer_enrichment_into` 改为按 `enrichment_concurrency()` 分块，
每块内部 `join_all`：

```rust
for chunk in active.chunks(concurrency) {
    let futures = chunk.iter().map(|request| timeout_at(deadline, review(request)));
    outcomes.extend(futures::future::join_all(futures).await);
}
```

- **默认并发 4**：足以重叠约 13 s 的模型延迟若干次，又不会像一个突发流量。
  可由 `MTAGENTLENS_ENRICHMENT_CONCURRENCY` 调整——端点宽裕就调高，会限流就调低。
- **为什么不用 `buffer_unordered`**：评审借用 `&self` 贯穿整个 future，把这个借用
  跨 `Send` 组合子传递不满足 analyzer 的 future bound（编译期实测报
  `implementation of Send is not general enough`）。分块让借用按块结束，同时保持
  "有界并发"与"位置配对"两个性质。
- **截止时间仍然逐 future 生效**，所以无论分多少块，phase 的墙钟时间都被预算约束。

## 3. 实测结果（`svf-008`）

```
enrichment: {submitted=3, coalesced=1, completed=2, abandoned=0, failed=0}
trigger: p50=1,653 µs  p95=2,744 µs
```

**`abandoned=0`** —— 有界并发保持了 ADR-0061 的 100% 覆盖率。

## 4. 顺带复现了 ADR-0061 里未复现的去重逻辑

ADR-0061 §6.3 诚实记录过：`coalesced` 计数器当时恒为 0，"它的价值要等到同一事实集
反复入队的场景才会体现——那个场景本轮未复现"。

本次实测 **`coalesced=1`**：3 个提交里有 1 个是重复 key，去重后 2 个唯一请求
全部完成。**那个场景现在被复现了**，去重逻辑的有效性得到实证。

## 5. 诚实边界

1. **限流场景仍未实测**：有界并发是"降低"而非"消除"限流风险。默认 4 是否安全，
   取决于具体网关——本机网关在 3 路并发下正常，**4 路及以上未系统测试**。
2. **并发上限是静态的**：不随网关实际表现自适应。ADR-0061 §6.1 提到的
   "自适应并发"**未实现**——那需要跟踪限流响应并动态调整，属于更大的改动。
3. **分块是串行推进的**：第 N 块必须全部完成才开始第 N+1 块，因此尾部会有
   "一块的等待"。`buffer_unordered` 会更平滑，但受上述借用约束。
4. **未测量对检测效果的影响**：覆盖率保持 100%，但 FPR/TPR 需重采比较。

## 6. Confirmation

- 单测：`observer/enrichment.rs` 的 9 个测试（去重与队列语义）。
- 契约测试：`scripts/tests/test_adr_0061_consistency.py` 新增
  `test_concurrency_is_bounded`（钉住 `chunks(concurrency)` 与默认值 4），
  并更新 `test_fail_closed_survives_concurrency` 到分块后的位置。
- 端到端：§3 的实测（`abandoned=0`、`coalesced=1`）。
- 门禁：`cargo test`（1817）、`scripts/verify.sh`、研究 pytest。

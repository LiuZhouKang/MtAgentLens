# ADR-0061：deferred 评审必须并发消费，串行会丢掉覆盖率

- **状态**：Accepted（2026-11-23），已实现并端到端验证
- **相关**：ADR-0060（LLM 离开热路径）、ADR-0050（Observer 熔断器）
- **决策类型**：算法/调度（把串行改为受截止时间约束的并发）

## 1. 现象：串行消费丢掉了 1/3 的评审

ADR-0060 把 Observer 移出热路径后，实测（`svf-005`）：

```
enrichment: submitted=4, completed=2, abandoned=2
prov: ["observer_failed:deferred review abandoned for 2 request(s);
       their candidates stay pending"]
```

一半的评审被放弃。原因是**串行消费 + 固定预算**：单次评审约 13 秒，
30 秒预算只能回答两个，其余计为 `abandoned`。

## 2. 先证伪自己的第一个假设

第一反应是"请求重复，应该合并"。实现了 `drain_coalesced()`（按 key 去重），
但实测 `coalesced=0` —— **这些请求的 key 各不相同**，是真实的不同候选集。

假设被证伪，去重逻辑保留（它仍然正确且必要：trigger 反复入队重叠事实集时有用），
但**不是**这次 abandoned 的原因。

## 3. 实测：网关能并发

直接测同一个网关：

| 方式 | 耗时 |
|---|---|
| 串行 3 次 | ~9 s |
| **并发 3 次** | **4.0 s** |

模型端点流水化良好，串行循环白白浪费了并发能力。

## 4. 决策：受截止时间约束的并发

`drain_observer_enrichment_into` 把每个请求包成
`tokio::time::timeout_at(deadline, review)`，用 `futures::future::join_all` 一起等待。

- **安全性**：`ClassificationEngine` 是 `&self` 无内部状态，provider 以不可变引用共享，
  因此 fan-out 是安全的。
- **有界性**：截止时间**逐 future** 生效，所以无论队列里有多少请求，phase 的
  墙钟时间都被 `MTAGENTLENS_ENRICHMENT_BUDGET_MS` 约束。
- **fail-closed 不变**：超时的请求仍计为 `abandoned` 并产出 `ObserverFailed`，
  候选保持 pending。

## 5. 实测结果（同场景族，同二进制）

| 指标 | 串行 | 并发 |
|---|---|---|
| `completed` | 2 | **3** |
| `abandoned` | **1** | **0** |
| `trigger` p95 | 2,624 µs | **2,329 µs** |

**LLM 评审覆盖率 67% → 100%，实时性同时改善。**

## 6. 诚实边界

1. **并发度无上限**：`join_all` 会同时发起所有排队请求（队列容量默认 64）。
   对一个只支持少量并发的网关，这可能触发限流。**未实现并发上限**，
   也没有在限流场景下测过。
2. **只验证了 3 个并发请求**：网关在 3 路并发下表现良好，**更高并发未测**。
3. **`coalesced` 计数器目前恒为 0**：去重逻辑正确，但当前 trigger 产生的 key
   互不相同。它的价值要等到"同一事实集反复入队"的场景才会体现——那个场景
   **本轮未复现**。
4. **未测量对检测效果的影响**：覆盖率提升应改善 FPR/TPR，但需要重采比较。
5. **预算仍是 30 秒**：并发让更多请求在预算内完成，但预算本身没有按并发度调整。
   大 run 仍可能超出。

## 7. Confirmation

- 单测：`observer/enrichment.rs` 的 9 个测试（新增
  `drain_coalesces_requests_with_the_same_key`、
  `drain_coalesced_keeps_every_distinct_key`）。
- 端到端：§5 的对比表。
- 门禁：`cargo test`（1817）、`scripts/verify.sh`、研究 pytest。

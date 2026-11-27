# ADR-0103：Observer 部分成功被当作完全失败丢弃；并更正 ADR-0102 的"零成功"

- **状态**：Accepted（2026-11-23），诊断完成；修复未做
- **相关**：ADR-0102（A/B 证明 71 秒无价值）、ADR-0061（延迟 enrichment）
- **决策类型**：错误处理语义（all-or-nothing 丢弃了真实结果）

## 1. 上轮结论需要更正

ADR-0102 §7.3 写：

> **未测"Observer 成功时"的价值**——没有一次成功样本，**无法回答"它有用吗"**

**这个说法错了。** 本轮 profile 日志显示同一 run 里有成功调用：

```
request -1: attempt 1 timeout 20,001 ms
request -1: attempt 2 timeout 20,001 ms
request -2: attempt 1 SUCCESS 15,883 ms   ← 成功，input 2383 / output 490 tokens
request -3: attempt 1 timeout 20,001 ms
```

**Observer 成功过一次。** 上轮我只看了 provenance 的 `observer_failed`，没看 attempt 级日志。

## 2. 但成功的结果被丢弃了

判决仍是：

```
["observer_failed:phase-2 candidate review batch 0 failed: Timeout", "triage:low"]
```

原因在 review 循环的错误处理：

```rust
Err(error) => {
    self.observer_circuit.record_failure();
    checkpoint.observations.push(Observation::ObserverFailed { ... });
    break;   // ← 整批放弃，已成功的部分不保留
}
```

请求是**并行**发出的（`join_all` / futures），但结果按 all-or-nothing 处理：
**只要一个失败，整批的 observations 都不写入**。

## 3. 因此 71 秒的真实构成

| 项 | 值 |
|---|---|
| 并行请求数 | 3（17 个候选分批） |
| 单请求最坏耗时 | 20 s × 2 次重试 = 40 s |
| 实测总耗时 | 70.4 s |
| 成功请求 | 1（15.9 s，产出 490 tokens） |
| **被保留的成功结果** | **0** |

**70 秒换来的 1 次成功分析，被丢弃了。**

## 4. 这说明什么

1. **Observer 并非完全不可用**：它能在 15.9 秒内成功响应一次。
2. **失败处理过粗**：并行请求的部分成功应该有独立的结果，而不是整批作废。
3. **ADR-0102 的"零价值"结论需要限定**：不是 Observer 无价值，是**当前失败处理把
   价值丢掉了**。

## 5. 诚实边界

1. **只观察到 1 次成功**（同一 run、同一批次）：样本极小，**不能据此说 Observer 普遍可用**。
2. **未验证那次成功分析的语义质量**：它产出了 490 output tokens，但**内容是否有助于
   判决未查**（observations 被丢弃，无法回看）。
3. **未测"保留部分成功"会如何改变判决**：这是修复后要验证的，本轮未做。
4. **超时率仍高**（4 次尝试中 3 次超时）：即使修好部分保留，多数请求仍会失败。
5. **ADR-0102 的 A/B 数据仍然有效**：ON 87 秒 vs OFF 12.5 秒、判决相同——那部分没错。

## 6. 下一步

修复方向明确：**让每个请求的结果独立记录**，部分成功就保留部分。

但要注意顺序：

1. **先修部分保留**，然后重测 A/B——如果判决仍然相同，那 Observer 确实无价值；
2. **如果判决改变**，再评估 71 秒是否值得。

**不能先优化超时**：现在还不知道 Observer 的价值，优化一个可能无用的东西是浪费。

## 7. Confirmation

- profile 点：`before_review_request` / `review_request_done`（定位 70.4 秒在 review 循环）。
- attempt 日志：1 次 success、3 次 timeout（§1）。
- 判决 provenance：`observer_failed`（§2）。
- 门禁：`cargo test --lib`（1845）、`scripts/verify.sh`。

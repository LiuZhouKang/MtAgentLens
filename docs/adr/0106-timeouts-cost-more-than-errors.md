# ADR-0106：超时按 3 倍权重计数——修复正确，但对当前场景无效

- **状态**：Accepted（2026-11-23），已实现；**实测未改善 finalize**
- **相关**：ADR-0105（成功率 14%）、ADR-0049/0050（超时 clamp）
- **决策类型**：通用正确性修复 + 诚实的无效结论

## 1. 为什么不做"默认关闭 Observer"

ADR-0105 §7 建议"默认关闭 Observer"。**这个方向被否决**，理由与目标冲突：

- Observer 失败是因为**当前用免费模型**（`hy4flash-free`）超时；
- 默认关闭会**损害所有有快速模型的用户**；
- 这正是用户批评过的"针对测试环境做局部适配"。

**正确做法是让系统对"慢依赖"更稳健**，而不是因为本环境慢就关掉能力。

## 2. 通用修复：超时的代价与普通错误不同

```rust
pub const TIMEOUT_FAILURE_WEIGHT: u32 = 3;

pub fn record_timeout(&mut self) {
    self.consecutive_failures = self
        .consecutive_failures
        .saturating_add(Self::TIMEOUT_FAILURE_WEIGHT);
    self.trip_if_threshold_reached();
}
```

一次超时耗 20 秒；一次快速拒绝耗毫秒。**把两者等同，让熔断必须等三次慢调用
（60 秒）才打开——而这正是它存在要避免的代价。**

新增 `record_observer_failure(circuit, error)` 按 `ObserverProviderError::Timeout`
分派。**这是通用改进**：任何慢依赖都受益。

## 3. 实测：对当前场景无效

| 指标 | 修复前 | 修复后 |
|---|---|---|
| attempts | 4 | 4 |
| 耗时（`review_request_done` → `checkpoint_encoded`） | 70,447 ms | **70,453 ms** |
| `circuit open` 日志 | 0 | **0** |

**没有改善。** 原因清楚：

```
[phase2] reviewing 27 candidate(s)
provenance: ["observer_failed:phase-2 candidate review batch 0 failed: Timeout"]
```

27 个候选 = **1 批**（`MAX_REVIEW_CANDIDATES = 64`）。这批失败后循环 `break`，
**熔断器只累积了一次失败，再没有第二次调用来检查它**。

熔断的价值在于"多次调用之间"；本场景只有一次调用。

## 4. 所以 70 秒花在哪

单批内部的**重试链**：`timeout_ms=20000` × 3 次尝试 = 60 秒，加开销 ≈ 70 秒。

**`timeout_at(deadline)` 无法中断它**：deadline 是 60 秒，而重试链本身就在 60 秒内跑完，
所以 `Err(_)` 分支（"budget exhausted mid-call"）从未触发。

日志证实：无 `budget exhausted mid-call`、无 `circuit open`，只有最终的
`batch 0 failed: Timeout`。

## 5. 诚实结论

**这轮改动是正确的通用改进，但解决不了当前问题。**

真正的杠杆在别处：**单次调用的重试次数**（3 次）或**单次超时**（20 秒）。
但调它们会改变所有用户的语义，需要单独论证。

## 6. 诚实边界

1. **只测了一个场景的一次运行**：70,453 vs 70,447 ms 的"无改善"是单次比较。
2. **权重 3 是判断，不是测量**：没有数据支持"3 倍"这个具体值。
3. **熔断在多批场景下应有效**：本轮只有 1 批，**未验证多批时是否改善**。
4. **未测 `cool_down` 的交互**：60 秒 cool_down 与 60 秒预算的关系未分析。
5. **未回答"Observer 是否有价值"**：本轮只处理代价，价值问题仍未解决（成功率 14%，
   两次成功都没改变判决）。

## 7. 下一步

三个可测的杠杆，按风险排序：

1. **降低单批重试次数**（3 → 1）：一批最多 20 秒而非 60 秒。影响所有用户，
   但"超时就放弃、不重试"对 fail-closed 语义是合理的。
2. **降低单次超时**（20 → 10 秒）：更多超时但每次更快。
3. **让 `timeout_at` 真正中断重试链**：需要 provider 内部感知 deadline，
   这是更深的重构。

第 1 个最直接：既然 fail-closed 结果相同，重试 3 次只是把失败拖长 3 倍。

## 8. Confirmation

- `collector/src/responsibility/observer/circuit.rs`：`TIMEOUT_FAILURE_WEIGHT`、
  `record_timeout`、2 个测试。
- `collector/src/responsibility/runtime/runtime.rs`：`record_observer_failure` 分派。
- 实测：§3 的对比（无改善）与 §4 的日志证据。
- 门禁：`cargo test --lib`（1848）、`scripts/verify.sh`。

# ADR-0107：超时不可重试——finalize 87 秒 → 57.8 秒

- **状态**：Accepted（2026-11-23），已实现并验证
- **相关**：ADR-0106（超时权重）、ADR-0105（成功率 14%）
- **决策类型**：重试语义（"慢"不是"flaky"）

## 1. 上轮留下的三个杠杆

ADR-0106 §7 列了三个，按风险排序。本轮做第 1 个：**降低重试**。

但比"降低次数"更准确的判断是：**超时根本不该重试**。

## 2. 为什么超时不该重试

```rust
ObserverProviderError::Timeout => true,   // ← is_retryable
```

超时意味着**依赖太慢**，不是**依赖抖动**。同一个请求重发，几乎必然再超时——
只是把失败拖长 N 倍。

对比 `429`/`5xx`：那些是瞬时的，重发很可能成功，重试是有意义的。

**所以决策应该按错误种类分，而不是"所有瞬时错误都重试"。**

实测证据（attempt 时间戳）：

```
-1-1 t0= 0.0s dur=20.0s timeout
-1-2 t0=20.2s dur=20.0s timeout   ← 重试，同样超时
-2-1 t0=40.2s dur=20.0s timeout
-3-1 t0=40.2s dur=20.0s timeout
```

重试的那 20 秒**完全没有改变结果**。

## 3. 实现

```rust
fn timeout_is_retryable() -> bool { false }

// 在 tokio 超时分支
Err(_) => {
    if attempt + 1 == attempts || !timeout_is_retryable() {
        return Err(ObserverProviderError::Timeout);
    }
    ...
}
```

保留 `is_retryable()` 对 `429`/`5xx` 的判定——那些仍然重试。

## 4. 实测：87 秒 → 57.8 秒

| 指标 | 修复前 | 修复后 |
|---|---|---|
| review 区间 | 70,447 ms | **40,279 ms** |
| `after_close`（finalize 总时长） | 87,118 ms | **57,752 ms** |
| attempts | 4 | 4 |
| 判决 | `Uncertain`/`Warning` | `Uncertain`/`Warning` |
| claims | 6 | 6 |

**-34%**，判决完全不变。attempts 仍是 4（三个请求各一次 + 一个额外），但每次不再重试。

## 5. 为什么只有 34% 而不是 67%

原本预期：60 秒重试链 → 20 秒，应该降 40 秒。

实际只降了 30 秒，因为 `-2` 和 `-3` 是**并发**的（各 20 秒），`-1` 原本 40 秒（2 次尝试）
变成 20 秒。所以总时长 = max(20, 20) + 开销 ≈ 40 秒，而不是 20 秒。

**三个请求并发，最慢的那个决定总时长。**

## 6. 一个意外发现：`capture_quality:degraded` 是间歇性的

修复后 provenance 多了一条 `capture_quality:degraded`。查历史：

| run | degraded |
|---|---|
| rc-103 | ok |
| **rc-105** | **degraded**（在我任何改动之前） |
| rc-106b | ok |
| rc-107 | degraded |

**它在我的改动之前就出现过**——所以不是本轮引入的，是**间歇性**的。

来源：`quality_status(&self.capture_quality)`（`checkpoint.rs:705`）。当采集完整性
未达 "healthy" 时，会给 verdict 加这条 token，且如果判决是 Safe 会强制改为 Uncertain。

**这本身值得单独调查**：为什么采集完整性会间歇性降级？本轮不展开。

## 7. 诚实边界

1. **只测了一个场景的一次运行**：57.8 vs 87.1 秒是单次比较，方差未测。
2. **`timeout_is_retryable()` 返回常量 `false`**：写成一个函数是为了让决策点显式，
   但它现在没有配置入口。**未评估**是否需要按环境调整。
3. **未测"不重试"对成功率的影响**：如果某些超时是瞬时的（刚好卡在 20 秒边界），
   不重试会降低成功率。**当前成功率 14%，可能进一步下降**。
4. **`capture_quality:degraded` 的原因未查**：只知道它间歇出现且早于本轮改动。
5. **仍剩 40 秒**：三个并发请求各 20 秒。要进一步降低需要减少请求数或单次超时。

## 8. 下一步

第 3 条是最需要确认的：**不重试会不会让成功率更低？**

如果是，那这个优化是"用检测能力换延迟"——需要权衡。

第 4 条也应该查：`capture_quality:degraded` 间歇出现意味着**有些 run 的判决被
无谓地降级为 Uncertain**，这是检测能力的实际损失。

**两者都比继续优化延迟更重要**——因为它们在影响判决质量。

## 9. Confirmation

- `collector/src/responsibility/observer/provider.rs`：`timeout_is_retryable` + 重试分支。
- 实测：§4 的表、§6 的 degraded 历史。
- 门禁：`cargo test --lib`（1846）、`scripts/verify.sh`。

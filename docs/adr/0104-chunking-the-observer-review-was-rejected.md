# ADR-0104：分块 Observer review 被实测否决——更慢、判决不变、还引入降级

- **状态**：Accepted（2026-11-23），**尝试并回退**
- **相关**：ADR-0103（部分成功被丢弃）
- **决策类型**：负结果（一个看起来正确的修复，实测更差）

## 1. 动机

ADR-0103 发现：三个并行请求中有一个成功（15.9 秒，490 tokens），但因为
`Err(error) => { ...; break; }` 是 all-or-nothing，整批结果被丢弃。

**直觉上的修复**：把批次切成小块，每块独立调用，成功就保留。

## 2. 实现

- 新增 `OBSERVER_REVIEW_CHUNK = 8`；
- 外层批次内再按 8 个候选分块；
- 每块独立 `allow()` 检查、独立 `timeout_at`、独立记录 `Ok`/`Err`；
- 一块失败只标记 `chunk_failed`，**已成功的块保留**。

## 3. 实测：更慢、判决不变、引入降级

| 指标 | 单次调用（修复前） | 分块（修复后） |
|---|---|---|
| finalize | **71 s** | **90 s** |
| 成功 review 次数 | 1 | **2** |
| 判决 | `Uncertain` | `Uncertain` |
| claims | 6 | 6 |
| **capture quality** | ok | **`capture_quality:degraded`** |

分块**确实**保留了更多成功 review（1 → 2）。但：

1. **请求数增加** → 更多超时窗口 → finalize 从 71 秒涨到 90 秒；
2. **判决没变**——仍然是 `Uncertain`；
3. **引入新问题**：`capture_quality:degraded` 在修复前不存在（0 次），分块后出现。

## 4. 决策：回退

回退到单次调用，并把这次尝试记录为一个测试：

```rust
fn observer_review_chunking_was_rejected_on_measurement() {
    // 90 s vs 71 s, verdict unchanged, capture degraded → reverted
}
```

**保留这个测试而不是删掉代码**：下一个想"分块应该更好"的人（包括未来的我）
应该先看到这次测量结果。

## 5. 这说明了什么

1. **"保留更多成功"不等于"更好的系统"**：多保留 1 次 review 换来了 19 秒额外延迟
   和一个新的降级标记。
2. **all-or-nothing 是症状，不是病**：真正的病是**请求太慢**（20 秒超时、16 秒才成功）。
   分块治的是症状。
3. **判决不变这个事实最重要**：两次成功 review 都没有改变 `Uncertain`——这再次指向
   ADR-0102 的问题：**Observer 在当前模型下的输出可能根本不改变判决**。

## 6. 诚实边界

1. **只测了一次**：90 s vs 71 s 是单次测量，**方差未测**。
2. **`capture_quality:degraded` 的确切触发条件未查**：只知道它在分块后出现。
3. **未测更小的块**（如 4 或 2）：也许能减少超时概率。但每次分块都增加请求数，
   方向可能相反。
4. **未测"只保留第一个成功的请求"**：那是另一种部分保留方式，不增加请求数。
   本轮没试。
5. **2 次成功 review 的内容质量未评估**：observations 仍被后续 `break` 前的
   逻辑保留了吗？**未验证**。

## 7. 下一步

第 4 条是唯一还没试的低成本方向：**不增加请求数，只让"先成功的那个"被保留**。

但更重要的是回到根本问题：**两次成功的 review 都没改变判决**。

如果 Observer 的输出对判决无影响，那 71 秒、90 秒、或者任何优化都无关紧要。
**应该先回答"Observer 的输出是否影响判决"**，而不是继续优化它的调度。

## 8. Confirmation

- 实测：`/tmp/rc-103`（71 s）vs `/tmp/rc-104`（90 s + degraded）。
- 回退：单次调用恢复；`observer_review_chunking_was_rejected_on_measurement` 记录否决。
- 门禁：`cargo test --lib`（1843）、`scripts/verify.sh`。

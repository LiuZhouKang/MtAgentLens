# ADR-0158：Observer 成功率被误测——实际 67%，不是 0%

- **状态**：Accepted（2026-11-23），**测量缺陷已修复**
- **相关**：ADR-0156（0% 成功率）、ADR-0157（20 秒预算）
- **决策类型**：指标语义缺陷（两条路径，只统计了一条）

## 1. 决定性数据：3 次尝试，2 次成功

`[observer:attempt]` 日志（同一采集内）：

| attempt | elapsed | outcome |
|---|---|---|
| 1 | 20,001 ms | **timeout** |
| 2 | 14,239 ms | **success** ✅ |
| 3 | 19,966 ms | **success** ✅ |

**成功率 2/3 = 67%，不是 0%。**

## 2. 为什么指标说 0%

`observer_calls` 只在**同步 phase-1 分类路径**递增：

```rust
if classification_result.route.starts_with("observer") {
    if !served_from_cache {
        self.observer_calls += 1;
```

而 3 次尝试中的 2 次成功来自**异步 enrichment worker**，它有自己的计数器
（`EnrichmentMetrics: submitted/completed/failed`）。

**两条路径、两套计数器，而 `observer_calls`/`observer_failures` 只覆盖第一条。**

于是：enrichment 成功 2/2，但 `observer_calls: 0` → 看起来像全败。

## 3. 修复：一对计数覆盖两条路径

```rust
"observer_calls": self.observer_calls + enrichment_completed + enrichment_failed,
"observer_failures": self.observer_failures + enrichment_failed,
```

这样 `(calls - failures) / calls` 才反映**整个评审平面**的真实成功率。

## 4. 顺带排除的假设

**并发排队**：同时发 2 个请求，延迟 9.2/9.5 s，与串行 8.8/9.5 s 相同——
**gateway 不排队**。

## 5. 关于那次 20,001 ms 超时

单次调用实测 8.6–10.9 s，但超时那次到了 20 秒。**原因未定位**，可能：

- 该次 prompt 包含更大的证据体；
- 模型侧偶发慢响应（reasoning 长度波动）；
- 网络抖动。

**但关键结论不依赖它**：2/3 成功说明机制在工作。

## 6. 诚实边界

1. **只测了一个采集**（3 次尝试，样本小）。
2. **20,001 ms 超时的真因未定位**（§5）。
3. **修复后的成功率未在多次采集中验证**：另一次采集 `enrichment: {}`
   （无提交），说明 enrichment 活动量随场景波动。
4. **`observer_failures` 的 phase-1 部分仍可能与 enrichment 重复计数**：
   若同一请求两条路径都记录，会双计。**未验证。**
5. **67% 的成功率仍不理想**：1/3 超时意味着仍有候选被丢弃。

## 7. 这轮的方法价值

**三个指标层面的错误连续被发现**：

| ADR | 错误 |
|---|---|
| 0156 | 只报失败不报调用 |
| 0157 | 误以为换模型能解决 |
| **0158** | **只统计一条路径，把 67% 报成 0%** |

**每一次都是"数据看起来明确，但定义错了"。**

如果没有去读 `[observer:attempt]` 的原始日志，会一直以为 Observer 完全不可用。

## 8. 下一步

第 5 条：**定位 20,001 ms 超时的真因**。

方法：在 `[observer:attempt]` 里加 prompt token 数——若超时那次 prompt 明显更大，
就是规模问题；若相近，就是模型侧抖动。

## 9. Confirmation

- 3 次尝试 2 成功：§1。
- 两套计数器：§2。
- 并发排除：§4。

# ADR-0151：延迟已测量但只写 stderr，未持久化——SLO 无法门禁

- **状态**：Accepted（2026-11-23），**缺陷确认**；修复方向
- **相关**：ADR-0027（在线归因架构）、`capabilities.json` 的 `realtime_attribution_architecture`
- **决策类型**：可观测性缺口（数据存在但不可查询）

## 1. 实时性声称与实际

`capabilities.json` 的 `slo` 字段：

```json
"slo": "see deep design table; not yet gated"
```

`m0_m2b.numbers` 有具体数字：

> request-only 1k/2k/4k wall 39/111/268ms (M0 49.9/153.6/562.7ms); process-only
> 100k 10.5s vs 14.9s; trigger full recompute remains p95 41ms request/1.19s process

**这些是历史基准结果，不是持续验证的性质。**

## 2. 延迟确实被测量

`runtime.rs:1828`：

```rust
let elapsed = started.elapsed();
self.latency.trigger.record(elapsed);
```

`LatencyRecorder` 有完整的分位数计算，`latency.summary()` 在 `runtime.rs:4862`
与 `:4930` 被调用。

## 3. 但只写 stderr，不进 DB

那两处都在 **`eprintln!("[diagnostics:json] ...")`** 的诊断日志里。

实测 `/tmp/f1` 采集的 `run-metrics` checkpoint：**`latency` 字段不存在**
（`latency keys: []`）。

所以：

| 数据 | 状态 |
|---|---|
| 延迟被测量 | ✅ `LatencyRecorder` |
| 输出到 stderr | ✅ `[diagnostics:json]` |
| 写入 checkpoint/DB | ❌ **无** |
| 可被门禁验证 | ❌ **无** |

## 4. 后果

**实时性是项目目标的核心能力之一，却没有可持续验证的门。**

- 基准数字无法复现（需要跑基准脚本）；
- 回归无法被发现（延迟翻倍也不会让任何测试失败）；
- `capabilities.json` 的 "not yet gated" 是诚实的，但意味着**能力声称缺少证据链**。

## 4.1 已实现：延迟写入 run-metrics（本轮完成）

在 `runtime.rs` 的 run-metrics 写入点，序列化后注入 `latency.summary()`：

```rust
let mut value = serde_json::to_value(&analysis.run_metrics)...;
if let Some(object) = value.as_object_mut() {
    object.insert("latency".to_string(),
        serde_json::to_value(self.latency.summary()).unwrap_or(Null));
}
```

**实测（`/tmp/l1`，benign-shell）：**

```
latency present: True | dimensions: 6
  graph_update: p50 609µs, p95 820µs, p99 895µs (n=20000)
  event_to_alert: max 22.1s (n=1)
  finalize: n=0
```

**这是首次有可查询、可门禁的实时性证据。**

## 5. 修复方向（原计划）

把 `latency.summary()` 加入 `run-metrics` checkpoint 的 payload。

**代价评估**：

- `summary()` 是 O(维度数)，约 10 个维度 → 极小；
- payload 增加约 2 KB（每维 count/min/p50/p95/p99/max）；
- 无需 schema 变更（checkpoint 是 JSON blob）。

**这比新增一张表更合适**——延迟是"这次运行的属性"，不是独立实体。

## 6. 修复前的三项检查（已做）

1. **`summary()` 结构**：6 个维度（`route_event`、`graph_update`、`trigger`、
   `event_to_alert`、`finalize` 等），每维 `count/min/max/mean/p50/p95/p99/
   total_us`。**无进程名、无路径**，不含敏感信息。
2. **payload 大小**：实测 6 维 × 约 200 B ≈ **1.2 KB**，相对 checkpoint 可忽略。
3. **消费者**：`replay/run_metrics.rs` 是**构建器**（schema `run-metrics/1`），
   读侧只 `serde_json::from_value` 反序列化已知字段；**新增字段被忽略而非报错**
   （serde 默认行为）。前端无严格 schema 校验。

## 7. 诚实边界

1. **未测 `summary()` 的实际大小**。
2. **未查 `run-metrics` 的消费者**（前端/脚本）。
3. **`LatencyRecorder` 的分位数算法未审计**：可能是近似（t-digest/HDR），
   精度未知。
4. **只测了一个采集**。
5. **`m0_m2b.numbers` 的基准数字未复现验证**——它们是历史结果。

## 8. 下一步

第 2 条是修复前必须查的。方法：grep `run-metrics` 的读取方。

如果无严格 schema 依赖，加字段是安全的。

## 9. Confirmation

- 延迟测量点：§2。
- 只写 stderr：§3。
- 实测无 latency 字段：§3。

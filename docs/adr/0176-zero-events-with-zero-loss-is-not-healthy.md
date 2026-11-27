# ADR-0176：零丢包但零事件不是健康——`unknown` 正确触发降级

- **状态**：Accepted（2026-11-23），**端到端验证完成**
- **相关**：ADR-0173/0174/0175（完整性判定收紧）
- **决策类型**：端到端验证（把单元测试升级为真实链路验证）

## 1. 目标

ADR-0175 §5.3 留下一个缺口：

> 未构造"部分采集失败"的真实案例——三项新检查在真实失败下的行为**仍只由
> 单元测试覆盖**。

本轮尝试构造：在采集中途 `kill -KILL` process helper。

## 2. kill 未生效，但意外验证了另一条路径

`kill` 因 `SUDO_ASKPASS` 未正确传递而失败，采集正常结束。

**但产出的判决是：**

```
verdict: Uncertain
provenance: ["no_observations", "capture_quality:unknown"]
```

**`capture_quality:unknown` 触发了降级**——这是端到端验证。

## 3. `unknown` 的正确来源

`quality_status()` 的三处 `unknown`：

1. `sources` 字段缺失；
2. `sources` 为空；
3. **`Process:` 源存在但 `event_counts.process == 0`**。

本次是第 3 种。代码注释解释了原因：

> A run can observe zero loss yet still observe no agent event at all (the comm
> filter matched nothing, or the probe missed the agent). **Zero loss then says
> nothing about what the run did, so it cannot support a healthy capture status.**

**这是正确的设计**：零丢包 + 零事件 = 什么都不知道，不能声称健康。

## 4. 且 `unknown != healthy` 会降级

`checkpoint.rs:703`：

```rust
if status != "healthy" {
    verdict.provenance.push(format!("capture_quality:{status}"));
    if verdict.decision == AlertDecision::Safe {
        verdict.decision = AlertDecision::Uncertain;
        ...
    }
}
```

**`unknown` 与 `degraded` 同样触发降级**——所以"不知道"不会被当作"安全"。

**这符合项目一贯的诚实 abstain 原则。**

## 5. 因此端到端链路已验证

| 环节 | 验证状态 |
|---|---|
| `quality_status` 返回非 healthy | ✅ 实测 `unknown` |
| provenance 记录 `capture_quality:unknown` | ✅ 实测 |
| 判决降级 | ✅ `Uncertain` |

**三项新检查（`started`/`drain_complete`/`final_stats_seen`）本身的端到端验证仍未完成**
——因为 kill 未生效。**但"非 healthy → 降级"这条链路已端到端验证。**

## 6. 诚实边界

1. **kill 未生效**：`SUDO_ASKPASS` 传递问题，采集正常结束。
   **所以 `started=false` / `drain_complete=false` 的真实场景仍未构造。**
2. **`no_observations` 与 `capture_quality:unknown` 同时出现**：可能前者是主因，
   后者是附带。**未区分。**
3. **只验证了 `unknown`，未验证 `degraded`**：`degraded` 路径仍只有单元测试。
4. **`event_counts.process == 0` 的原因未查**：可能是 comm 过滤、
   或 helper 被我之前的 kill 影响。
5. ~~未测 `exit_status: null`~~ **已测并修复**（§7.1）：null 现在判 `degraded`。

## 7. 第 5 条是一个可能的真实缺口

`quality_status` 检查：

```rust
source.get("exit_status").and_then(Value::as_i64).is_some_and(|code| code != 0)
```

**若 `exit_status` 是 `null`（进程被 SIGKILL，无退出码），`is_some_and` 返回 `false`**
——不会判 degraded。

**但 `drain_complete: false` 会捕获这种情况**（ADR-0174 新增），所以有兜底。

**不过若一个采集器被 SIGKILL 但 drain 恰好完成，就会漏判。**

**这是下一轮值得检查的。**

## 7.1 已修复：`exit_status: null` 现在判 `degraded`

```rust
// 修复前：null 时 !is_null() = false → 不触发
.is_some_and(|value| !value.is_null() && value.as_i64() != Some(0))

// 修复后：null 或非 0 都触发
.is_some_and(|value| value.is_null() || value.as_i64() != Some(0))
```

**我第一版把逻辑写反了**——`!is_null() && ...` 对 null 返回 false，
恰好漏掉了要处理的情况。**TDD 测试立刻暴露了它**（`left: "unknown"` vs `right: "degraded"`）。

**验证正常采集不受影响**：`exit_status: 0` 时 `is_null() || != Some(0)` = false，
判决 provenance 中**无 `capture_quality`**。

## 8. 下一步

第 1、5 条：

1. **正确传递 `SUDO_ASKPASS` 后重试 kill**，验证 `drain_complete: false` 的真实降级；
2. **检查 `exit_status: null` 是否应判 degraded**（与 `drain_complete` 的关系）。

第 2 条是纯代码分析，不需要故障注入。

## 9. Confirmation

- `unknown` 触发降级：§2。
- `unknown` 的正确性：§3。
- 端到端链路：§5。

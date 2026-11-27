# ADR-0173：所谓"静默降级"不成立——链路是完整的

- **状态**：Accepted（2026-11-23），**推翻 ADR-0172 §7**
- **相关**：ADR-0172（BPF 加载失败，我误判为静默降级）
- **决策类型**：结论更正（第三次误判同一类现象）

## 1. ADR-0172 的错误

我在 ADR-0172 §7 写：

> `exit_status: 13` 与 `final_stats_seen: false` 在 `CAPTURE_HEALTH` 里，
> 但**没有让采集失败**——它继续跑，产出不完整的分析。
> **这与项目一贯的"诚实 abstain"原则矛盾。**

**本轮验证发现这个判断是错的。**

## 2. 完整链路（已验证）

```
BPF 加载失败
  → process 采集器 exit_status: 13, final_stats_seen: false
    → CAPTURE_HEALTH 事件记录这些字段（common.rs:440）
      → capture_health_snapshot() 汇总（common.rs:191）
        → runtime.rs:4123 把它作为 capture_quality 的基础
          → checkpoint.rs:785 quality_status() 检查 exit_status != 0
            → 返回 "degraded"
              → checkpoint.rs:703-712: 若 decision == Safe，降为 Uncertain
                并写 provenance "capture_quality:degraded"
```

**每一环都存在。**

## 3. 关键代码

`checkpoint.rs:703`：

```rust
let status = quality_status(&self.capture_quality);
if status != "healthy" {
    verdict.provenance.push(format!("capture_quality:{status}"));
    if verdict.decision == AlertDecision::Safe {
        verdict.decision = AlertDecision::Uncertain;
        verdict.severity = AlertSeverity::Warning;
        verdict.authority = AlertAuthority::Unavailable;
        verdict.reasoning = "Capture completeness is unproven or degraded; \
            absence of a detected violation cannot establish a safe run.".into();
    }
}
```

**这正是"诚实 abstain"的实现**：采集不完整时，不能声称 Safe。

## 4. 为什么我误判

我看到 `CAPTURE_HEALTH` 只有发出点（`common.rs:440`）和测试，**没找到生产消费者**，
就断定它"不驱动 capture_quality"。

**但消费者是 `capture_health_snapshot()`**（同文件 191 行）——它读的是全局
`CAPTURE_HEALTH`，不是事件流。

**我用 `grep "CAPTURE_HEALTH"` 找消费者，而真正的消费者调的是
`capture_health_snapshot()`。** 又是一次"grep 单个名字就下结论"。

## 5. 但这轮仍有一个真实发现

**`source_capture_complete()` 有 13 个检查项，而 `quality_status()` 只检查 6 个。**

对比：

| 检查项 | `source_capture_complete` | `quality_status` |
|---|---|---|
| `started` | ✅ | ❌ |
| `initial_snapshot_complete` | ✅ | ✅ |
| `attached > 0`（SSL） | ✅ | ❌ |
| `final_stats_seen` | ✅ | ❌ |
| `drain_complete` | ✅ | ❌ |
| `exit_status == 0` | ✅ | ✅ |
| `lost == 0` | ✅ | ✅ |
| `rate_limited == 0` | ✅ | ✅ |
| `forced_kill` | ✅ | ✅ |
| `stdout_skipped == 0` | ✅ | ❌ |
| `stdout_error` | ✅ | ❌ |
| `stderr_error` | ✅ | ❌ |
| `attach_error` | ✅ | ❌ |

**`quality_status` 不检查 `final_stats_seen`**——而 ADR-0172 的失败正是
`final_stats_seen: false`。

**不过 `exit_status != 0` 也覆盖了那个案例**（13 ≠ 0），所以结论仍成立。

**但如果一个采集器 `exit_status == 0` 却 `final_stats_seen == false`（如被信号中断但
正常退出），`quality_status` 会漏掉它。**

## 6. 这是一个真实的不一致

`source_capture_complete()` 是**严格判定**（13 项），`quality_status()` 是**宽松判定**（6 项）。

两者服务于不同目的：

- 前者判断"能否用这个采集做实验"；
- 后者判断"这个 run 的判决能否声称 Safe"。

**但 `final_stats_seen` 缺失意味着"采集器没跑完"——那不应该允许声称 Safe。**

## 6.1 已修复：`quality_status` 现在检查 `final_stats_seen`

```rust
if source.get("final_stats_seen").and_then(Value::as_bool) == Some(false)
    || source.get("initial_snapshot_complete")... == Some(false)
```

**反证测试有效**：临时把该检查反转后，新测试失败
（`left: "unknown"` vs `right: "degraded"`），恢复后通过。

**所以这个测试确实能捕获旧行为。**

## 7. 诚实边界

1. ~~未构造该案例验证~~ **已构造（单元测试）**，且反证测试有效；
   但**真实场景中该组合是否发生仍未验证**。
2. **`source_capture_complete` 的其他用途未查**：它可能只在测试里用。
3. **`quality_status` 的 6 项检查是否有意精简**：可能设计者认为其余项由别处覆盖。
4. **只读了代码，未做端到端验证**：ADR-0172 那次失败的采集已删除，
   无法确认它的 `capture_quality` 实际值。
5. **第三次同类误判**（0164/0165 是前两次）：都是"看到局部现象就下结论"。

## 8. 下一步

第 1、3 条：

1. **查 `quality_status` 的精简是否有意**（git blame 或 ADR 历史）；
2. ~~若应检查，加进去并写测试~~ **已完成**（§6.1）。

**剩余**：确认这个更严格的判定不会让正常采集被误判为 degraded——
需要一次完整采集验证 `quality_status` 仍返回 `healthy`。

## 9. Confirmation

- 完整链路：§2。
- 关键代码：§3。
- 13 vs 6 项对比：§5。

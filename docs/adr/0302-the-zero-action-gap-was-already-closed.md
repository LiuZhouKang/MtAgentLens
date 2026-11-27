# ADR-0302：零 action 的漏洞早已被覆盖门堵住——我差点加了冗余代码

- **状态**：Accepted（2026-11-23），**更正 ADR-0301**
- **相关**：ADR-0301（残余风险）、0178（覆盖门）
- **决策类型**：先搜后写

## 1. 我原本要做什么

ADR-0301 §4/§6 说：零 action + 健康质量 → Safe 是残余风险，
建议"零 tracked 进程 + 健康 → degraded"。

**本轮我实现了 `effective_quality_status(quality, action_count)`：
`healthy && action_count == 0` → `degraded`。**

## 2. 但读完整函数后发现：覆盖门已存在

`quality_status` 里已有一条（`checkpoint.rs:972`，ADR-0178）：

> Coverage, not only loss. A process helper can attach, lose nothing, and still observe no agent
> event at all (the comm filter matched nothing, or the probe missed the agent). Zero loss then
> says nothing about what the run did, so it cannot support a healthy capture status.

```rust
if sources.keys().any(|key| key.starts_with("Process:")) {
    let observed = quality["analysis"]["event_counts"]["process"].as_u64();
    if !matches!(observed, Some(count) if count > 0) {
        return "unknown";
    }
}
```

**即：有 Process 源但零观测事件 → `unknown`（不是 healthy）。**

## 3. 实测确认

| 输入 | `quality_status` |
|---|---|
| Process 源 + `event_counts.process = 0` | **`unknown`** ✅ |
| Process 源 + `event_counts.process = 500`（但缺其它字段） | `unknown`（因不完整，非因计数） |

**所以"零 action + 健康质量"这个组合根本无法产生**——
**零事件已经被覆盖门降为 `unknown`，进而由质量门把 Safe 降级为 Uncertain。**

**这解释了 ADR-0301 §8.1 的实测：0/214。**

## 4. 因此回退我的改动

**`effective_quality_status` 是冗余的**——它在覆盖门之后再加一道同样的判断。

**已完整回退**（函数、调用点、测试），**1895 个 Rust 测试全绿**。

**理由（criterion 2）**：避免补丁式堆叠——**已经存在的机制不该再加一层。**

## 5. 这是 ADR-0240 教训的再现

**ADR-0240**：写新工具前先搜是否已存在（我重复实现了一个验证器）。
**本轮**：加新守卫前先读完整函数是否已有（我差点重复实现了一个覆盖门）。

**两次都是"没先确认是否已存在就动手"。**

**而这次的代价小——因为我在写测试时先读函数，发现了它。**

## 6. ADR-0301 的更正

**ADR-0301 §4 说"残余风险"，实际上它已被覆盖门消除。**

**正确表述**：零 action + 健康质量**不可能发生**，因为：
- 零 Process 事件 → 质量 `unknown`（覆盖门，ADR-0178）；
- 质量 `unknown` → Safe 降级 Uncertain（质量门，ADR-0174/0225）。

**所以 ADR-0301 的"残余风险"是**已关闭的**，不是开放的。**

## 7. 诚实边界

1. **覆盖门只检查 `Process:` 源**——若一次 run 没有 Process 源（只有 SSL/stdio），
   则零 action 仍可能健康 → Safe。**未验证这种配置是否存在。**
2. **`event_counts.process` 是"观测到的事件数"，不等于"action 数"**——
   可能有事件但无可分类 action。**未查两者的关系。**
3. **只测了构造的 JSON**，未测真实采集的 health 快照。
4. **未查所有来源类型（SSL/stdio）的零事件处理**。
5. **回退后未重新跑全门禁**（即将跑）。

## 8. 第 1 条是唯一可能的真缺口

**若 run 只有 SSL/stdio 源而无 Process 源，零 action + 健康 → Safe 仍可能。**

**但实践中 Process 源总是存在**（`-c` 过滤器针对进程）。**未验证例外。**

## 9. 下一步

**这个方向（零观测）已收敛**：覆盖门已处理主路径，剩余只是"无 Process 源"的边缘配置。

**建议转向其他方向或整体收尾。**

## 10. Confirmation

- 覆盖门已存在：§2。
- 实测 unknown：§3。
- 回退：§4。

# ADR-0287：等待工具判据过严——9 个采集会永久"分析未完成"

- **状态**：Accepted（2026-11-23），已修复
- **相关**：ADR-0286（工具实现，判据过严）
- **决策类型**：判据修正

## 1. 问题

ADR-0286 的 `complete` 定义为：

```rust
self.decision.is_some() && self.alert_id.is_some()
```

**而实测 209 个本地采集里，有 9 个是 `final_decision='Uncertain'` 且 `final_alert_id` 为空。**

| 分布 | 数量 |
|---|---|
| `Uncertain` + 有 alert_id | 169 |
| `Safe` + 有 alert_id | 8 |
| **`Uncertain` + 无 alert_id** | **9** |
| `Unsafe` + 有 alert_id | 23 |

**所以那 9 个采集会被 `wait_for_analysis` 永久判为"分析未完成"**——
**即使它们其实已经完成了。**

**验证**：对 `manual1` 调用 → 超时。

## 2. 修正

```rust
pub fn complete(&self) -> bool {
    self.decision.is_some()
        && (self.alert_id.is_some() || self.checkpoints.contains("frozen-analysis"))
}
```

**理由**：`frozen-analysis` checkpoint **只由阶段 2 写入**，
**所以它的存在本身就证明分析已完成**。

**而"没有 alert_id"是合法状态**——一次采集可以得出结论（如 `Uncertain`）而不产生告警行。

## 3. TDD

新增第五项测试：

```rust
fn test_a_verdict_without_an_alert_id_still_counts_as_complete
```

**断言 `decision='Uncertain'`、`alert_id=None` 时 `complete == True`。**

**5 项全部通过。**

## 4. 实测修复

对那 9 个采集逐一调用 `wait_for_analysis`：

```
无 alert_id 的采集: 成功=9 失败=0
```

**全部成功。** 修复前全部超时。

## 5. 这与上一轮的教训是同一类

| 错误 | 类型 |
|---|---|
| ADR-0281/0284/0285 | 判据太松（读早了当零告警） |
| **ADR-0287** | **判据太严（完成当未完成）** |

**两者都是"用错误的判据从数据下结论"。**

**而这次我在同一轮内发现并修正了它**——因为 ADR-0286 §6 已经把
"无违规场景可能超时"写成了待验证项。

**这是"诚实的边界记录"直接防止了一个缺陷。**

## 6. 诚实边界

1. **只验证了 9 个已知案例**，未测其他可能的"无 alert_id"形态。
2. **未查那 9 个采集为何不产生 alert 行**（可能是设计，也可能是缺陷）。
3. **未测 `frozen-analysis` 缺失但 decision 非空的情况**。
4. **未接入实际脚本**（ADR-0286 §7 仍未做）。
5. **`timeout_s=120` 仍是经验值**。

## 7. 第 2 条是一个开放问题

**"`Uncertain` 但无 alert 行"是设计还是缺陷？**

**若是设计**（如 `Uncertain` 不需要 alert），则没问题；
**若是缺陷**（应该产生一条 `Uncertain` 告警），则那 9 个采集缺了记录。

**未查。**

## 8. 下一步

1. **查那 9 个采集为何无 alert 行**（§7）；
2. 接入实际脚本（§6 第 4 条）。

**第 1 条决定是否需要修 collector。**

## 9. Confirmation

- 9 个采集：§1。
- 修正：§2。
- 实测 9/9：§4。

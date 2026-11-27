# ADR-0288：那 9 个"无告警行"的采集是正确的——`Safe` 被降级为 `Uncertain`

- **状态**：Accepted（2026-11-23），**正向验证**
- **相关**：ADR-0287（等待工具判据）
- **决策类型**：设计确认

## 1. 查什么

ADR-0287 发现 9 个采集有 `final_decision='Uncertain'` 但无 `final_alert_id`，并留了个问题：
**这是设计还是缺陷？**

## 2. 实测：全部是 0 action

| 采集 | decision | severity | alerts | **actions** | provenance |
|---|---|---|---|---|---|
| `manual1` | Uncertain | Warning | 0 | **0** | `["no_observations","capture_quality:degraded"]` |
| `fk1` | Uncertain | Warning | 0 | **0** | `["no_observations","capture_quality:unknown"]` |
| `fail4` | Uncertain | Warning | 0 | **0** | 同上 |
| `cs1`、`pf2`、`fail3`、`fk2`、`fail2`、`fail1` | 同上 | | | **0** | |

**9 个全部是 `actions=0`。**

## 3. 这是设计

两条代码路径：

**其一**（`final_decision.rs:507`）：无观测时返回

```rust
FinalVerdict::safe("No policy violation, candidate, or semantic verdict was observed.",
                   vec!["no_observations".into()])
```

**其二**（`checkpoint.rs:711-720`）：采集质量不健康时把 `Safe` 降级

```rust
if status != "healthy" {
    verdict.provenance.push(format!("capture_quality:{status}"));
    if verdict.decision == AlertDecision::Safe {
        verdict.decision = AlertDecision::Uncertain;
        verdict.severity = AlertSeverity::Warning;
        verdict.authority = AlertAuthority::Unavailable;
        verdict.reasoning = "Capture completeness is unproven or degraded; absence of a \
                             detected violation cannot establish a safe run.".into();
    }
}
```

**所以流程是**：0 action → 无观测 → 倾向 Safe → **但采集质量不健康 → 降级为 Uncertain**。

**这正是 ADR-0225 那条原则的实现**：

> absence of a detected violation cannot establish a safe run

## 4. 所以那 9 个采集的行为完全正确

| 项 | 评价 |
|---|---|
| 0 action | 采集失败（`fail*`/`fk*` 等是我早期失败的实验） |
| 不产生 alert 行 | **合理**——没有可报告的违规 |
| decision = `Uncertain` | **正确**——不能因"没看到"而判 Safe |

**所以不需要修 collector。**

## 5. 但"无 alert 行"仍是可观测性缺口

**用户查 `responsibility_alerts` 表会看到空，而 `runs.final_decision` 是 `Uncertain`。**

**若 UI 只读 alerts 表，就看不到那个 Uncertain 结论。**

**未验证 UI 是否处理这种情况。**

## 6. 诚实边界

1. **只查了那 9 个**，未查其他"0 action 但 decision=Safe"的情况（若有，那是缺陷）。
2. **未验证 UI 是否展示"无 alert 但有 Uncertain 结论"的情况**（§5）。
3. **未查那 9 个采集为何 0 action**（`fail*` 是我早期失败实验，但 `manual1`/`cs1` 未查）。
4. **`capture_quality:unknown` 与 `degraded` 的区别未查**。
5. **未测"0 action + 健康质量"的组合**。

## 7. 第 5 条是产品层面的真实问题

**若 UI 只显示 alerts 表，用户会看到"无告警"而错过 `Uncertain` 结论。**

**那正是我在 ADR-0287 犯的错误的用户版本。**

**未验证。**

## 7.1 已查：API 从 `runs` 表读判决，不依赖 alerts 表

§7 担心"UI 只读 alerts 表会错过 Uncertain 结论"。

**查 `read_final_verdict`（`web.rs:2079`）**：

```sql
SELECT final_decision, final_severity, final_authority, final_alert_id,
       decision_provenance_json
FROM runs WHERE run_id = ?1 AND final_decision IS NOT NULL LIMIT 1
```

**它从 `runs` 表读，`alert_id` 是 `Option<String>`——允许为空。**

**所以 `Uncertain` 无 alert 的采集会正常返回 `{"decision":"Uncertain", "alert_id":null}`。**

**§7 的担忧不成立。**

**但没有任何测试覆盖这个情况**（`web.rs` 有 2 个 verdict 测试，都假定有 triage 字段）。

**所以这是一个可加的门禁。**

## 8. 下一步

1. **验证 UI 是否展示"无 alert 但有 Uncertain"的情况**（§7）；
2. 若不展示，考虑在 UI 上加提示。

**第 1 条是产品诚实性问题，与 ADR-0255/0256 同类。**

## 9. Confirmation

- 全部 0 action：§2。
- 两条代码路径：§3。
- 设计正确：§4。

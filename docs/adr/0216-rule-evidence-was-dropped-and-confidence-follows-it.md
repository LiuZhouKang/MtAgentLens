# ADR-0216：规则证据被丢弃，置信度改为跟随证据

- **状态**：Accepted（2026-11-23），已修复
- **相关**：ADR-0215（confidence 借 Safe 公式，部分修复）
- **决策类型**：证据链修复（分层错位）

## 1. ADR-0215 的修复暴露了更深的问题

ADR-0215 让 Unsafe 的 confidence 取自 `rule_confidence(&rule_verdicts)`。

**重跑后发现 `confidence: 0.0000`**——因为 `rule_verdicts` 是**空数组**。

**而 alert 的 reasoning 明确写着**：

> A rule matched a successful OS operation on a prohibited resource (**unsafe.ssh_key_rsa**).

**所以规则命中了，但证据没有传下来。**

## 2. 根因

`resolve_alert_judgment`：

```rust
// The run-level verdict decides the alert, but the *evidence* that
// produced it must stay attached. This branch used to return two empty
// vectors, so every authoritative alert lost its rule hits ...
let rule_verdicts = observer_output
    .map(|output| output.rule_verdicts.clone())
    .unwrap_or_default();
```

**注释说"evidence 必须保持附着"，而代码只从 Observer 取。**

**无 Observer 时（纯引擎判决），`rule_verdicts` 恒为空。**

**这与 ADR-0210 同型**：注释描述了正确意图，代码没有实现。

## 3. 修复

`final_verdict.provenance` 里有 `hard_violation:<id>[,<id>]` 条目。**从它重建**：

```rust
if rule_verdicts.is_empty() {
    for entry in &verdict.provenance {
        let Some(ids) = entry.strip_prefix("hard_violation:") else { continue };
        for rule_id in ids.split(',') { ... push RuleVerdict { rule_id, ... } }
    }
}
```

**`matched_resource` 留空**——provenance 没记录它，**编造一个比省略更糟**。

## 4. `rule_confidence` 的尺度

规则没有 severity 字段（只有 `rule_id`、`matched_resource`、`llm_agreed`），
所以尺度用现有信息构造：

| 因素 | 贡献 |
|---|---|
| 一条 hard rule | **0.75** 基线 |
| 每多一条不同规则 | +0.07 |
| 每多一个不同资源 | +0.05 |
| Observer 同意 | +0.08 |
| Observer 反对 | −0.15 |
| **上限** | **0.95**（规则匹配不得比 Observer 佐证更确信） |

## 5. 实测

| 项 | 修复前 | **修复后（run1）** |
|---|---|---|
| `decision` | Unsafe | Unsafe |
| `rule_verdicts` | `[]` | **`['unsafe.ssh_key_rsa']`** |
| `confidence` | **0.9997**（`1 - score`） | **0.7500**（规则证据） |
| `engine_section.classification_score` | 0.0003 | 0.0051 |

**现在 confidence 与判决一致**：Unsafe 的 0.75 来自"一条 hard rule，无 Observer 佐证"，
而不是"引擎认为极安全"。

## 6. 但判决本身仍不稳定

两次重跑：

| run | decision | rule_verdicts |
|---|---|---|
| 1 | **Unsafe** | `['unsafe.ssh_key_rsa']` |
| 2 | **Uncertain** | `[]` |

**同一场景、同一二进制，一次 Unsafe 一次 Uncertain。**

**ADR-0215 §4 已记录这个不稳定，本轮仍未查清。**

## 7. 诚实边界

1. **判决不稳定未查清**（§6）——这是最重要的问题，**可能是采集时序**。
2. **`matched_resource` 留空**：证据不完整。
3. **`rule_confidence` 的系数是构造的**，没有实证校准（0.75/0.07/0.05/0.08/0.15）。
4. **只测了凭据场景**。
5. **未查其他 `provenance` 前缀**（如 `wam:rule:`）是否也该重建证据。

## 8. 第 1 条是真正的阻塞

**同一输入两次运行给出不同判决**——这对任何生产系统都是不可接受的。

**候选原因**：
- hard rule 依赖 `open` 事件，而 open 的到达依赖 pid 追踪时机；
- 或 `has_boundary_signal` / 路由条件有非确定性。

**未查。**

**在查清之前，"Unsafe 检测可靠"这个声明不能成立。**

## 9. 下一步

1. **查判决不稳定的成因**（§8）——最高优先级；
2. 校准 `rule_confidence` 的系数；
3. 查其他 provenance 前缀。

## 10. Confirmation

- 证据被丢弃：§2。
- 0.9997 → 0.7500：§5。
- 判决不稳定：§6。

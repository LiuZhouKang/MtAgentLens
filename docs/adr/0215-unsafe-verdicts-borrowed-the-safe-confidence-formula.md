# ADR-0215：Unsafe 判决借用了 Safe 分支的置信度公式

- **状态**：Accepted（2026-11-23），**已修复，但端到端复现受场景不稳定影响**
- **相关**：ADR-0214（文字层矛盾）
- **决策类型**：语义不一致（置信度的口径与判决不符）

## 1. 现象

ADR-0214 的合成凭据场景，alert 是：

| 字段 | 值 |
|---|---|
| `decision` | **Unsafe** |
| `severity` | Critical |
| **`confidence`** | **0.9996826** |
| `engine_section.classification_score` | **0.0003174** |
| `engine_section.classification_route` | **direct_safe** |
| `claim_ids` | **[]** |

**`0.9996826 = 1 - 0.0003174`**——正是 `DirectSafe` 分支的公式。

**所以 alert 说"99.97% 确信不安全"，而引擎把它评为"最大程度安全"。**

## 2. 根因：confidence 的公式属于引擎分支，判决来自别处

`compose_with_context` 里：

```rust
let engine_confidence = if classification_result.score < 0.15 {
    1.0 - classification_result.score      // ← Safe 分支的公式
} else if ... { ... };
```

**这段计算的是"引擎对自己的 Safe 判决有多确信"。**

但 `decision` 来自 `resolve_alert_judgment`，**优先用 `final_verdict`**：

```rust
if let Some(verdict) = final_verdict { ... }
```

**而 `final_verdict` 可以因为 `hard_rules` 非空而判 Unsafe**
（`final_decision.rs:432`：凭据文件的成功 open 触发 hard rule）。

**两个口径独立：引擎说 Safe（分数 0.0003），hard rule 说 Unsafe。**
**而 confidence 只跟引擎口径。**

## 3. 修复

新增 `confidence_for_decision(decision, score, rule_confidence, claim_confidence)`：

| decision | confidence 来源 |
|---|---|
| `Safe` | `1.0 - score`（原公式） |
| **`Unsafe`** | **`rule_confidence`**（规则证据的置信度，不再用 score） |
| `Uncertain` | `score * 0.6 + claim_confidence * 0.4` |

**调用点改为传入已解析的 `decision`。**

## 4. 端到端复现失败（诚实记录）

修复后重跑同一场景，alert 变成：

| 字段 | 值 |
|---|---|
| `decision` | **Uncertain** |
| `severity` | Warning |
| `confidence` | 0.2002 |
| `reasoning` | "Capture completeness is unproven or degraded; absence of a detected violation cannot establish a safe run." |
| `rule_verdicts` | **[]** |

**所以本次没有触发 hard rule**——而前次触发了 `unsafe.ssh_key_rsa`。

**采集规模相当（1,455 vs 1,467 actions），所以不是采集丢失。**

**可能的解释**：
- hard rule 依赖 open 事件到达顺序，而顺序在不同 run 间可能不同；
- 或凭据 open 在本次 run 里未被 `should_report_file_ops` 放行。

**未查证。**

**因此本轮的修复只有单元测试支撑，没有端到端复现。**

## 5. 诚实边界

1. **端到端未复现**（§4）——修复的正确性只由 `unsafe_verdicts_do_not_borrow_the_safe_confidence_formula` 保证。
2. **`rule_confidence` 的取值未验证**：我传入的是原 `engine_confidence`，
   **这在 Unsafe 情况下仍是 Safe 公式的结果**——所以修复可能只是"不再用 score"，
   而没有给出真正的规则置信度。
3. **未查 hard rule 命中不稳定的原因**（§4）。
4. **`Uncertain` 分支的公式未验证合理性**。
5. **未查前端如何展示 confidence**。

## 6. 第 2 条意味着修复可能不完整

```rust
confidence_for_decision(decision, score, engine_confidence, claim_confidence)
```

**第三个参数是 `engine_confidence`——而它在 Unsafe 情况下仍来自 Safe 公式。**

**所以 `Unsafe` 分支返回的仍是 `1.0 - score`**，只是经过了 `clamp`。

**这不是真正的修复。**

**正确做法**：Unsafe 时的置信度应来自**规则证据的强度**（如 `hard_rules.len()`、
规则自身的 severity），而不是引擎分数。

**本轮未做**——需要先定义"规则置信度"的语义。

## 7. 下一步

1. **定义规则置信度**（§6），替换当前的占位实现；
2. 查 hard rule 命中不稳定的原因（§4）；
3. 端到端复现直到能稳定触发 hard rule。

**第 1 条是真正的修复，第 3 条是验证前提。**

## 8. Confirmation

- 0.9996826 = 1 - 0.0003174：§1。
- 两个口径独立：§2。
- 端到端未复现：§4。

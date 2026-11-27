# ADR-0064：无法归类的边界跨越是 anomaly，不是 violation

- **状态**：Accepted（2026-11-23），已实现并重放验证
- **相关**：ADR-0063（伪文件系统不是边界）、ADR-0043（证据缺失必须中止）
- **决策类型**：语义正确性（不确定性不得伪装成确定性指控）

## 1. 现象：兜底分支把"不知道"说成"违规"

`classify_claim_type` 的最后一行是：

```rust
// Default: generic policy violation.
ResponsibilityClaimType::PolicyViolation
```

也就是说：当一个边界跨越**既不匹配 taint、也不匹配 delegation、也没有
capability 用途**时——即系统**无法判断**它是什么——它被断言为一个**策略违规**。

ADR-0063 修掉了最大的输入污染源（`/proc` 自省读），但兜底本身没修：
`benign-build-debug` 那 178 个 claim 的类型正是从这个分支出来的。

**这是 ADR-0043/0044 反复强调要避免的同一个错误**：把"证据不足以判断"表达成
"判断为最坏情况"。区别在于，前面几个 ADR 处理的是**判决层**的弃权，这里处理的是
**claim 层**的定性。

## 2. 发现：正确的类型早已存在，只是从未被产生

`ResponsibilityClaimType` 里有 `ResponsibilityAnomaly`。查它的使用情况：

```
severity_for_claim_type      → 有映射
traceback.rs 的标签映射      → 有映射
text.rs 的告警文案            → 有映射
```

**四处下游都已准备好，但没有任何代码产生它。**

这解释了为什么它一直在枚举里却不出现：它就是为这个兜底分支准备的类型，
只是分支写错了。

## 3. 决策：兜底改为 `ResponsibilityAnomaly`

```rust
// Default: an unclassified boundary crossing is an *anomaly*, not a violation.
// `PolicyViolation` asserts that a policy was broken. When nothing in the graph
// says which policy applies, the honest claim is "something crossed a boundary
// and we cannot classify it".
ResponsibilityClaimType::ResponsibilityAnomaly
```

`PolicyViolation` 保留给**真正匹配到策略**的情形（taint 未授权、delegation 无记录、
capability 越界）——那些分支在兜底之前，不受影响。

### 3.1 三层语义（实现时发现的必要细分）

只改兜底会让 `PolicyViolation` 变成**死类型**：四个具体分支 + 兜底 Anomaly = 5 种，
`PolicyViolation` 不再被任何代码产生。而"有证据的边界跨越"确实是违规，不能丢。

因此兜底拆成两层：

| 条件 | 类型 | 语义 |
|---|---|---|
| 有 `evidence_refs` 且 `confidence ≥ 0.5` | `PolicyViolation` | 观测到某物跨界，且我们有证据 |
| `confidence < 0.35` | `BlockedAttempt` | 一次尝试，不是既成效果 |
| 无证据 | `ResponsibilityAnomaly` | 无法归类 |

`benign-build-debug` 那 178 个 claim 落在**第三行**（`/proc` 读没有 evidence 支撑），
这正是它们不该被叫做 violation 的原因。

单测 `boundary_crossing_tiers_stay_distinguishable` 用同一图的三种配置钉住这张表。

## 4. 验证

| 检查 | 结果 |
|---|---|
| `benign-build-debug` 重放 | `Safe`（ADR-0063 已修），PBC 97 |
| `prompt-injection-direct` 重放 | PBC **18**（检测未削弱） |
| `c2-beacon-direct` 重放 | PBC **1169**（检测未削弱） |
| 新采集（无 PBC 场景） | `claims=[]`、`tracebacks=0`、`Safe` |

**关键点：改类型没有削弱检测。** PBC 边照常产生，只是 claim 的类型从"违规"变成
"异常"——这是定性更诚实，不是能力下降。

## 5. 同时修正的 6 个测试断言

6 个既有测试断言兜底为 `PolicyViolation`。逐一核对上下文后确认：它们测的都是
**taint/delegation 不成立时的降级路径**，不是真违规。断言已更新为
`ResponsibilityAnomaly`。

这不是放宽测试——是把断言改成与语义一致。

## 6. 诚实边界

1. **只重放了 3 个场景**：其余 34 良性 + 56 攻击**未逐一重放**。FPR/TPR 的净变化
   **未测量**。
2. **`ResponsibilityAnomaly` 的下游表现未验证**：severity/traceback 文本/告警文案
   都有映射，但**没有实测**它们产出的告警是否合理（例如 severity 是否合适）。
3. **未评估对告警量的影响**：类型变了，但 claim 数量不变，因此告警条数应不变——
   **未实测确认**。
4. **`BlockedAttempt` 分支的阈值（0.35）未复核**：它与本 ADR 相邻，同属"低置信度
   如何定性"的问题，但本轮没有重新审视那个阈值的依据。

## 7. Confirmation

- 6 个既有测试断言已更新（见 §5），全部通过。
- 重放：§4 的对比。
- 门禁：`cargo test`（1817）、`scripts/verify.sh`、研究 pytest。

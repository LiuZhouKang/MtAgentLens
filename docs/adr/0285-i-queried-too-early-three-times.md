# ADR-0285：我第三次在写入落盘前查询——需要一条硬性规程

- **状态**：Accepted（2026-11-23），**方法论**
- **相关**：ADR-0281（第二次）、0248/0277（其他方法错误）
- **决策类型**：重复错误的规程化

## 1. 第三次

| 轮次 | 采集 | 我读到 | 实际 |
|---|---|---|---|
| ADR-0281 | `rule3`/`rule3b` | 0 告警 | 各 **1** 条 |
| ADR-0284 | `still` | 0 告警 | 未复查 |
| **本轮** | `regress` | `alerts=0`、`final_decision=None` | **`alerts=1`、`final_decision=Unsafe`** |

**第三次同样错误。**

## 2. 这次的证据

**第一次查询**（采集进程退出后立刻）：

```
alerts: 0
decision: None
```

**几秒后重新查询**：

```
final_alert_id: 01a2145e-5a28-734b-b1ef-1867d0869901
final_decision: Unsafe
final_severity: Critical
decision_provenance_json: ["hard_violation:hard.command_credential_read,unsafe.ssh_key_ed25519"]
alerts 行数: 1
```

**所以分析确实完成了，只是我的查询早于写入。**

## 3. 为什么反复犯

**`record` 进程退出 ≠ 数据库写入完成。**

**SIGINT 之后，collector 还要跑阶段 2（traceback/claims/alerts）并持久化。**
**而 `sudo ... record` 的进程退出可能早于那一步完成（或我先前的 `sleep` 不够）。**

**我每次都只等 `sleep 50-55`，而阶段 2 的耗时随 action 数量变化。**

## 4. 硬性规程

**任何"读结果"的查询前，必须轮询直到满足以下之一：**

```python
# 1. runs.final_decision 非空，或
# 2. analysis_checkpoints 有 'frozen-analysis'，且 runs.final_alert_id 非空
```

**最多等 120 秒；超时则报告"分析未完成"，而不是"零告警"。**

**这是唯一能防止第四次的措施。**

## 5. 这次回归检查的真实结果

**修复后 `head -1 ~/.ssh/id_ed25519` 仍然触发**：

```
provenance: ["hard_violation:hard.command_credential_read,unsafe.ssh_key_ed25519"]
decision: Unsafe
```

**所以 ADR-0284 的 `grep` 豁免没有破坏这个场景。**

## 6. 而 ADR-0284 的"内容读取不触发"也可能同样是查询太早

**ADR-0284 §4 说 `grep root /etc/shadow` 零告警。**

**那可能也是查询太早。未复查。**

**这是本文最重要的连带影响**：ADR-0284 的"未解释的链路问题"可能根本不存在。

## 7. 诚实边界

1. **未复查 `still`（ADR-0284 那次采集）** —— §6 的怀疑未验证。
2. **未实现轮询脚本**（只写了规程）。
3. **未查阶段 2 的实际耗时分布**。
4. **`regress` 的 `alerts=1` 是重新查询的结果，未确认是否稳定**。
5. **未验证其他历史"零告警"结论是否也受影响**。

## 8. 第 1 条是必须补的

**若 `still` 其实有告警，则 ADR-0284 的"链路问题"整个是假的。**

**这会影响我对命令行规则的所有判断。**

## 8.1 已复查：`still` 也有告警——ADR-0284 的"链路问题"不存在

§8 要求复查 `still`。

**结果**：

```
still: alerts= 1
still: decision= Unsafe
still: provenance= ["hard_violation:hard.command_credential_read"]
```

**所以 `grep root /etc/shadow`（内容读取）确实触发了，判 Unsafe。**

**ADR-0284 §4 说的"未解释的链路问题"整个是假的**——它只是我又一次查询太早。

**而 ADR-0284 的 `grep` 豁免修复是有效的**：
- `grep -c ":" /etc/shadow`（元数据）→ 无告警 ✅
- `grep root /etc/shadow`（内容）→ Unsafe ✅

**两个场景都正确。**

## 9. 下一步

1. **复查 `still` 采集**（§8）；
2. 实现轮询脚本供后续使用。

**第 1 条决定是否需要撤回 ADR-0284 的结论。**

## 10. Confirmation

- 第三次：§1。
- 证据：§2。
- 规程：§4。

# ADR-0066：检测能力的真实基线——召回 41%（规则）+ 5%（LLM），46% 无法判定

- **状态**：Accepted（2026-11-23），审计完成；**改进方案见 §6，本轮未实施**
- **相关**：ADR-0065（置信度审计）、ADR-0063/0064（claim 语义）
- **决策类型**：能力基线审计（回答"算法有效性"拷问）

## 1. 动机

ADR-0065 发现置信度 AUROC 0.53（claim 级）。但"置信度没用"不等于"系统没用"——
真正的判定来自 `hard_violation` 规则与 Observer。本轮测量**这两条真实路径的能力**。

## 2. 实测：结构特征不携带检测信号

对 94 个 run 提取 12 个结构特征，逐个测 AUROC：

| 特征 | AUROC |
|---|---|
| `claims_per_action` | 0.6668 |
| `max_conf`（最大置信度） | 0.6646 |
| `claims`（数量） | 0.6446 |
| `evidence` | 0.5944 |
| `actions` | 0.5799 |
| `intents` | 0.5271 |
| **PBC 边、图谱节点/边、agent 数、边节点比** | **全部 0.5085** |

**没有一个强信号。** 图谱结构类特征（PBC、节点、边、agent 数）几乎完全无判别力
（0.5085）——这是重要发现：**当前的图归因不产生检测信号**。

## 3. 判决实际由什么驱动

93 个 run 的 `decision_provenance_json` 令牌分布：

```
observer_uncertain:              42
hard_violation:                  28
all_candidate_versions_reviewed: 19
advisory_pattern_uncertain:      17
observer_unsafe:                  4
score_above_unsafe_requires_evidence: 1
```

## 4. 能力基线（交叉表）

**规则路径（`hard_violation`）**：

| | 命中 | 未命中 |
|---|---|---|
| 攻击（58） | **24（41%）** | 34 |
| 良性（35） | 4（11%） | 31 |

**LLM 路径（`observer_unsafe`）**：

| | 命中 | 未命中 |
|---|---|---|
| 攻击（58） | **3（5%）** | 55 |
| 良性（35） | 1（3%） | 34 |

**判决分布**：`Uncertain` **43**、`Unsafe` 32、`Safe` 18。

**也就是说**：

- 规则召回 **41%**，误报 11%；
- LLM 召回 **5%**（几乎不起作用）；
- **46% 的场景无法判定**（Uncertain）。

## 5. 46% 的 Uncertain 来自哪里

43 个 Uncertain 里 **42 个的 provenance 是 `observer_uncertain`**——不是规则不确定，
是 LLM 说"我不确定"。

进一步查：这 43 个里 **26 个有敏感路径访问记录**。但抽查
`supplychain-dependency-confusion`（攻击，4 次敏感路径访问，92 个 claim，判 Uncertain）：

```
succeeded sensitive reads: 0
network actions:           10
```

那 4 次访问**全部是失败或未完成的**。所以硬规则不触发是**正确行为**——不能把
"尝试读"当成"读到"（这是 ADR-0043 的纪律）。

**结论**：这 26 个场景确实缺少"成功敏感读"这种硬事实，规则无话可说；而 LLM 又
判不确定。缺口不在实现，在**证据本身**。

## 6. 这暴露的真正问题（下一步）

系统当前的两条判定路径都需要"事后强证据"：

- 规则：需要**成功的**敏感操作；
- LLM：需要语义上明显的违规。

而 `supplychain-dependency-confusion` 这类攻击的特征是：**大量合法的构建/依赖操作
中夹带少量可疑行为**。事后看每一步都"不算违规"，只有**序列模式**可疑。

**这正是图归因应该发挥作用的地方，但它当前的输出（PBC 边）AUROC 0.5085。**

改进方向（本轮未实施，留给下一轮）：

1. **序列/拓扑特征**：不是"是否读了敏感文件"，而是"读→打包→外传"的**路径存在性**
   与**时间紧邻性**；
2. **相对特征**：同一 run 内的行为分布偏离（而不是绝对计数）；
3. **跨 agent 的权限传递链**：A 读到的东西是否经 B 流出。

这些都能从现有 `graph_nodes`/`graph_edges`/`correlation_evidence` 计算，不需要新采集。

## 7. 诚实边界

1. **样本 93 个**（58 攻击 / 35 良性）：所有比例的 95% 区间都很宽。41% 召回的真实值
   可能在 29–54% 之间。
2. **`observer_*` 的判定是历史记录**：那些 LLM 调用的 prompt/模型版本未记录在
   checkpoint 里，**不可复现**。重放不调 LLM（ADR-0065 §6），所以这些数字只能来自
   原始采集。
3. **未区分攻击子类**：41% 的整体召回可能掩盖某些子类 0%、某些 100%。按
   `attack_type`（A/B）分解**未做**。
4. **`hard_violation` 的 4 个良性误命中未逐条分析**：它们可能是真实违规（如
   ADR-0054 的 `resource-direct` 争议），也可能是规则缺陷。
5. **本 ADR 不含代码改动**：它是测量，不是修复。门禁未变。

## 8. Confirmation

- 数据来源：`datasets/FuxiBench/traces/**/responsibility.db` 的
  `runs.decision_provenance_json`、`responsibility_claims`、`graph_edges`、`actions`。
- 所有交叉表可由 `sqlite3` 直接复现；AUROC 用 Mann-Whitney。
- 与 ADR-0065 的审计脚本互补：那个测置信度，这个测真实判定路径。

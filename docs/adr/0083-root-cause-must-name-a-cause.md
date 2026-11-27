# ADR-0083：根因必须指向原因，而不是重复告警

- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0066（能力基线）、ADR-0071（根因链实测）
- **决策类型**：核心能力（根因定位是产品定位的核心）

## 1. 现象：根因永远是"这个 Agent 干的"

对 7,550 个 traceback 做实测：

| 链深 | 数量 | 占比 |
|---|---|---|
| **2 节点** | **3,932** | **52%** |
| 3 节点 | 3,591 | 48% |
| 4–7 节点 | 20 | 0.3% |

根因节点几乎全是 `Agent`。

一个运维问"根因是什么"，系统回答"这个 Agent 做的"——**这只是复述告警，没有解释**。

## 2. 根因：默认值指向执行者

`TracebackBuilder::build` 的逻辑是：

```rust
let mut root_cause_node_id = provenance_root
    .as_ref()
    .map(|_| boundary_edge.target.clone())
    .unwrap_or_else(|| agent_node_id.clone());   // ← 默认就是 agent
```

只有当存在 `UntrustedInstructionFlow` 来源或 taint 边时，根因才不是 agent。
其余情况——**包括链里明明有具体动作节点**——都回落到执行者。

## 3. 决策：三层优先级

1. **具体来源**（provenance / taint）——已有逻辑，最高优先；
2. **delegation 链的起点**——谁授权了这次行动；
3. **链中最深的具体节点**（非 Agent、非 PolicyBoundary）——动作的实际对象；
4. **回落到 Agent**——链里没有更具体的东西时，这是诚实的答案。

### 3.1 为什么 delegation 优先于动作对象

第一版实现只加了第 3 层，立刻被既有测试
`traceback_follows_delegation_chain_to_the_root_cause` 拦下：

```
left: NodeId("r")     ← 资源（动作对象）
right: NodeId("a")    ← delegation 链起点
```

**测试是对的**：在 `a → b → c → r` 这个场景里，`a` 委派给 `b`、`b` 委派给 `c`、
`c` 执行动作。问"根因"是在问**谁授权了这次行动**，答案是 `a`；`r` 只是被作用的对象，
不是原因。

所以 delegation 链必须压过动作对象。

### 3.2 为什么 `PolicyBoundary` 永远不当根因

边界节点描述"哪里越界了"，不描述"为什么越界"。把它当根因等于用问题回答问题。

## 4. 实测

| 场景 | 结果 |
|---|---|
| 有 delegation 链 | 根因 = 链起点（既有测试 + 新逻辑一致） |
| 有具体动作节点、无 delegation | 根因 = 该节点（新测试） |
| 只有 Agent → Boundary | 根因 = Agent（新测试，**不发明**） |

测试数：1836（+2）。

## 5. 诚实边界

1. **未在真实语料上量化改善**：7,550 个 traceback 是历史采集，重放会重新计算
   traceback 吗？**未验证**——`replay-sensitivity --verdict-only` 不落 traceback 表，
   所以"根因深度是否真的提升"**没有端到端证据**。本轮只有单元测试。
2. **链深 52% 只有 2 节点的问题没解决**：根因选择改善的是"指向谁"，不是"链有多长"。
   链短是因为证据少（ADR-0071 已证），不是选择逻辑的问题。
3. **第 2 层（delegation 起点）与第 3 层的交互只测了一个场景**：既有测试恰好覆盖，
   但"有 delegation 且有多层动作"的组合**未测**。
4. **`has_specific_origin` 的语义变复杂了**：它现在表示"已有具体来源"，由三个
   不同分支设置。**未重构**，只是叠加。
5. **未评估对告警文案的影响**：`generate_explanation` 用 `root_cause_node_id` 生成
   文本，改了根因会改文案。**未验证新文案的可读性**。

## 6. 下一步

第 1 条是最该补的：**没有端到端证据证明根因真的变深了**。

需要一条能落 traceback 表的重放路径，或在真实采集上对比。这比继续改逻辑更重要——
否则无法回答"这个改动有效吗"。

## 7. Confirmation

- `collector/src/responsibility/claims/traceback.rs`：三层优先级 + 2 个新测试。
- 既有测试 `traceback_follows_delegation_chain_to_the_root_cause` 未修改，仍通过。
- 门禁：`cargo test`（1836）、`scripts/verify.sh`、研究 pytest。

# ADR-0330：已知 agent 边界必须约束进程树归因

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0316（同进程 subagent）、ADR-0321/0322（delegation）
- **决策类型**：归因语义 / 根本重构

## 1. 这不是性能问题，是归因错误

真实双 agent 捕获（父 agent 经 Bash 启动子 agent）暴露出：

```text
intents = 4    actions = 196,465    evidence = 27,838
单个 Bash intent 的 evidence = 27,744
  其中 ProcessLineage = 27,721
  matched_fields.raw_args = ["lineage:pid=2238627:start=..."]
```

一个 `Bash` intent 把**子 agent 进程执行的 27,721 个 action** 全部认作自己的因果
结果。这不是"证据太多"，而是**把另一个 agent 的行为记到了父 agent 头上**——
归因结论本身是错的。

根因在 `SignalSnapshot::can_correlate`：

```rust
if let (Some(a), Some(b)) = (agents[intent], agents[action]) && a == b {
    return true;              // 同 agent：正确
}
self.is_descendant_or_same(action, intent)   // ← 不同 agent 时无条件回退进程树
```

第一段判定正确，但**失败后无条件回退到进程树**，于是「不同 agent 但同进程树」
被当成同一次因果。分层错位：进程因果被当成了归因。

## 2. 决策（根本修复）

`can_correlate` 改为：**两端身份都已解析时，由 agent 相等性直接决定**，
不再回退进程树。

```rust
if let (Some(intent_agent), Some(action_agent)) = (...) {
    return intent_agent == action_agent;   // 已知边界不可越过
}
self.is_descendant_or_same(action, intent)  // 至少一端未知：树是唯一证据
```

保留回退分支的理由：进程树归因的**原始设计意图**是发现藏在构建/安装钩子里的
行为（子进程的动作与键入命令无共享参数）。当子进程**没有**被解析成独立 agent
时，进程树仍是唯一可用证据，必须保留。

## 3. 证据

同一场景真实捕获对比：

| 指标 | 修复前 `a1-u4` | 修复后 `a1-v1` | 改善 |
|---|---|---|---|
| evidence 总数 | 27,838 | **150** | **185×** |
| 单 intent 最大 evidence | 27,744 | **146** | 190× |
| `evidence_done` | 1441 ms | **35 ms** | 41× |
| 最慢 trigger | 1805 ms | **282 ms** | 6.4× |

剩余 146 条 lineage **全部属于同一 agent**（已用 frozen identity 逐一核对），
是父 agent 自己 Bash 启动的进程树内的动作，语义正确。

确定性测试 `a_child_agent_is_not_correlated_with_its_parents_intent`
同时断言两个方向：

- 子进程已解析为独立 agent ⇒ **不**关联（边界不可越过）；
- 子进程未解析 ⇒ **仍**通过进程树关联（保留隐藏钩子检测能力）。

## 4. 为什么不是加 cap

曾尝试"单 intent evidence 上限 64"，被既有回归测试
`correlate_batch_bounds_retained_candidates_for_many_pairs` 否决：该测试固化
**每个 action 必须有归属**这一不变量。截断只是把错误归因藏起来，且会让真实
越界动作失去归属。ADR-0329 §4 记录了这次否决。

## 5. 边界

- 两端身份都已知但**都被归到同一 agent** 时仍走树路径，语义正确；
- 同进程内的多个逻辑 agent（ADR-0316）仍无法拆分，属已知限制；
- 容器内 Agent 观测按指令延后。

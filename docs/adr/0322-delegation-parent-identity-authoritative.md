# ADR-0322：delegation 的 from_agent 必须用权威身份重写

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0321（peek + 权威二次 drain）
- **决策类型**：归因正确性 / 语义一致性

## 1. 问题

ADR-0321 让权威阶段二次 drain 生效后，真实捕获（两 subagent）产出 2 条
`delegation_records`，但发现两个语义错误：

```text
from_agent_id = 01a218a3-d107-728d-adf2-3c77b9707d14   ← provisional UUID
第二条 from_agent_id == to_agent_id                    ← 自己委派给自己
```

根因：`ProcessOrigin.parent_agent_id` 是 **live（provisional）阶段**记录的。
权威 drain 只解析了 child 的 agent，`from_agent` 直接沿用了 origin 里的
provisional 值，因此：

1. 持久化的 `from_agent` 是 provisional UUID，与 `agent_identities` 对不上；
2. provisional 阶段父子同树，parent id 与权威 child id 偶然相等，
   产生 self-delegation 的假记录。

## 2. 决策

1. `DelegationTracker` 新增 `try_delegation_with_parent()` 与
   `drain_delegations_with_parent()`，允许调用方提供 **parent agent 解析器**；
2. `Runtime` 的 `drain_and_persist_delegations_with_parent()` 在权威阶段
   同时传入 child 与 parent 的权威映射；
3. live drain 保持旧行为（parent 解析器返回 `None` → 沿用 origin 值），
   不改变阶段 1 语义。

## 3. 证据

真实捕获（三 agent 配置，父 + 两个 subagent）：

```text
修复前：from_agent_id = 01a218a3-…（UUID），第二条 from == to
修复后：from_agent_id = agent-8bff232920371847
        to_agent_id   = agent-92a6bcd32d573333
        parent_pid=1858236 → child_pid=1858237
```

确定性测试：
`authoritative_drain_rewrites_the_provisional_parent_id`。

## 4. 边界

- 权威解析未覆盖的 parent pid 会回退到 origin 的 provisional 值（不丢证据）；
- 同一 agent 内的真实 spawn 仍被 self-delegation 规则正确拒绝；
- 容器内 Agent 观测按指令延后。

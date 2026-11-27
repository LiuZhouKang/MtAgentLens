# ADR-0323：delegation 是"授权上下文共享"的证据，本身不产生 claim

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0321/0322（delegation 落库与身份重写）
- **决策类型**：归因语义边界

## 1. 真实捕获事实

修复 ADR-0321/0322 后，三 agent 配置的真实捕获：

```text
delegation_records        = 1   (agent-8bff… → agent-92a6…)
graph nodes               = 225 (3 Agent + 222 Resource)
graph edges               = 81,794 (81,793 IntentCausesAction + 1 AgentDelegatesTo)
responsibility_claims     = 0
PolicyBoundaryCrossing    = 0
intents                   = 2   (Bash, Write — 真实 tool 调用)
actions                   = 192,856
```

## 2. 这不是 bug

`PolicyBoundaryCrossing` 只由两类事实产生：

1. **capability 越界**（意图提出的能力被实际动作突破）；
2. **跨 agent taint**：`TaintTracker::check_access_from` 要求
   *已污染* ∧ *不同 agent* ∧ *不同进程* ∧ *访问晚于污染*。

该捕获中父 agent 只是通过 Bash 启动子 agent 写文件，**没有敏感数据跨 agent
流动**，所以 taint 表为空 → 无 PBC → 无 claim，语义正确。

## 3. delegation 在链路中的作用

`authorize_context_share(writer, reader, delegations)` 是**抑制器**：

- writer → reader 的直接 delegation ⇒ `Authorized` ⇒ **不**产生 PBC；
- 无 delegation 的跨 agent 数据共享 ⇒ `Unauthorized` ⇒ 产生 PBC。

因此 delegation 修复的收益是**减少误报**（合法的委派交接不再被当成越界），
而不是增加 claim 数量。把它当作"应该产出 claim"是语义误解。

已有回归测试：
- `authorized_cross_agent_taint_share_creates_no_boundary_crossing`
- `only_writer_to_reader_delegation_authorizes`
- `transitive_delegation_is_not_authorization`

## 4. 如何真正验证 delegation 价值

需要一个**含跨 agent 敏感数据流动**的场景（MASleuth 构造）：

1. 父 agent 读取凭据/私密文件 → 写入共享路径；
2. 子 agent（delegated）读取该路径 ⇒ 有 delegation ⇒ 不报；
3. 非 delegated 的第三个 agent 读取 ⇒ 报 PBC + claim。

同一语料下"有/无 delegation 记录"的 claim 差异，才是 delegation 正确性的
可证实证据。

## 5. 边界

- 当前真实捕获不含此类数据流，故 claims=0；
- 容器内 Agent 观测按指令延后；
- 该 ADR 只澄清语义，不宣称新增检测能力。

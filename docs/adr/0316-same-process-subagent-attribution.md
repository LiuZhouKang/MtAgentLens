# ADR-0316：同进程 subagent 不能靠 process-spawn 归因

- **状态**：Accepted（2026-11-26）
- **相关**：ADR-0315、真实 Claude Code 多 Agent 捕获
- **决策类型**：归因架构 / 边界

## 1. 实测事实

用真实 Claude Code + 自定义 `helper` subagent 捕获：

```text
helper 写 /tmp/.../out.txt = hello-multi
agent_identities = 1
delegation_records = 0
delegation_parent_unresolved: 13 -> 3（pending spawn retry 后）
```

Claude Code 的 subagent 与父 agent **在同一 Bun 进程/同一 comm** 内运行：

- 没有独立 child process，process-spawn 看不到“新 agent”；
- `DelegationTracker` 只接受 `is_agent_comm(child_comm)`，同进程子任务不满足；
- 因此不能用 pid/容器/进程树把 subagent 拆出来。

## 2. 决策

1. 保留 `pending_spawns` 重试：父身份晚到时不再直接丢弃 spawn；finalize 才统计真正 unresolved。
2. **不**用“同一 pid 下的文件/网络事件”硬拆 subagent；那会产生错误的 agent 边界。
3. 同进程 subagent 的归因必须来自**请求/会话级证据**：
   - provider request 的 `metadata` / conversation id / agent hint；
   - system prompt 或 Task tool 的语义（仅作为候选，不单独定罪）；
   - 与 tool call / effect 的时间窗口关联，且保留 `Ambiguous` 而不是伪造 `Observed`。
4. 在该证据链落地前，`agent_identities=1` + `delegation_records=0` 是**已知限制**，不是 bug 修复目标。
5. run-metrics 持久化 `logical_delegations`：从 orchestration intents（`Agent`/`Task` 等）
   记录工具、conversation id、时间；这是**advisory annotation**，不是
   process-spawn delegation，也不生成 claim/verdict。
6. `/api/runs/:id` 暴露 `logical_delegations`（非空时），前端 `RunSummary`
   类型同步；
7. session overview 增加 `Delegation candidates · advisory` 面板（有候选才显示），
   展示 tool / conversation / timestamp / following tools，并明确不是 verdict 输入；
8. `following_tools` 是时间窗上下文（orchestration 调用之后、下一次 orchestration
   之前的工具序列），**不是** subagent 身份证明。

## 3. 证据

- 真实捕获目录：`/tmp/a1-real-multi2/`（第二次，pending retry 后 unresolved=3）；
- 第一次 `/tmp/a1-real-multi/` unresolved=13；
- 两次 `delegation_records=0`、`agent_identities=1`。

## 4. 边界

- 容器内 Agent 观测仍按指令延后；
- 同进程 subagent 的请求级归因是下一阶段核心工作；
- 不把“同 pid 的所有事件”归给同一个 agent 作为最终答案。

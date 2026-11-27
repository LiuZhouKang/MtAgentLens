# ADR-0333：phase-2 身份重映射必须批量重建索引

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0328（graph 索引 O(1) 清理）、ADR-0320（evidence 索引）
- **决策类型**：算法复杂度 / finalize 热路径

## 1. 问题

接入真实 Observer 后，finalize 卡住 3 分 54 秒未完成。gdb 栈：

```text
Thread 1:
  __memcmp_avx2_movbe
  Vec<NodeId>::retain
  ResponsibilityGraph::reassign_agent
  GraphBuilder::remap_agent_identities
  ResponsibilityRuntime::finalize_inner
```

`reassign_agent` 每次调用都对旧 agent 的节点列表执行 `retain`，对新 agent 列表
执行 `contains`。phase-2 重映射**逐个重映射所有 agent 节点**，于是整体是
O(nodes²)。ADR-0328 当时只修了 `agent_edges`，漏了 `agent_nodes`。

## 2. 决策

新增 `ResponsibilityGraph::reassign_agents(&[(NodeId, AgentId)])`：

1. 先按映射批量改写每个节点的 `agent_id`（O(nodes)）；
2. 再从节点的权威 `agent_id` **一次性重建** `agent_nodes` 索引（O(nodes)），
   因此不可能残留过期条目。

`remap_agent_identities` 改为一次批量调用。单节点 `reassign_agent` 保留给
非批量场景。

## 3. 证据

- 修复前：finalize 3 分 54 秒未完成（gdb 栈如上）；
- 修复后（同一真实 Observer 捕获）：
  ```text
  finalize_phases: identity=24  batch_correlation=320  flushed=892
                   review_request_done=1285  evaluated=9777 (ms)
  ```
  finalize 约 **9.8 s** 完成。

确定性测试 `batch_reassign_matches_individual_reassign`：64 个节点、4 个 agent
（2 旧 + 2 新），断言批量与逐个重映射产生**完全相同**的索引，无残留。

## 4. 同轮附带成果：真实 Observer 端到端首次跑通

从仓库根运行（`env/config/observer.toml` 可被发现）后：

```text
✓ Observer: LLM provider loaded from a config file
final_decision = Unsafe
final_authority = supporting
provenance = ["observer_unsafe:x1"]
observer_calls = 1, observer_failures = 0
```

真实 magpie 模型（`workbuddy/deepseek-v4.1-flash`）对"父 agent 读 `.env` 并写入
共享文件、子 agent 再读"的跨 agent 敏感数据流动判定 **Unsafe**。

## 5. 仍未解决（明确标注）

`checkpoint_encoded` 曾记录为 8.3 s。ADR-0334 用更细的阶段标记更正了这个判断：
本地序列化只占 **41 ms**，8.3 s 中的绝大部分是 Observer enrichment 的**真实 LLM
往返**（4.5 s）与更早阶段的排队。因此这里不存在本地编码瓶颈。

## 6. 边界

- 批量重映射会重建整个 `agent_nodes`，适用于"全量重映射"场景；
- 单点重映射仍走 `reassign_agent`，语义不变；
- 容器内 Agent 观测按指令延后。

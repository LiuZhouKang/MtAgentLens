# ADR-0045：身份与关联必须与传输协议解耦（不再依赖 TLS）

- **状态**：Accepted（2026-11-23），已实现并端到端验证
- **相关**：ADR-0017（证据保全/分层身份）、ADR-0019（通用 Agent 目录与读取时祖先解析）、ADR-0043（证据缺失须弃权）
- **决策类型**：架构级缺陷修复（身份/关联的传输耦合）
- **触发**：用户指出"貌似一定得有 TLS 我们的 MtAgentLens 才能正常工作"——这是一个真实且严重的架构缺陷，不是配置问题。

## 1. 现象与影响（实测）

在本地 magpie 网关（`http://127.0.0.1:3425`，**明文 HTTP**）下运行 60 个良性场景，
逐表统计（2026-11-23）：

| 表 | >0 的 DB 数 |
|---|---|
| `actions` / `intents` / `wam_assessments` / `cers_certificates` | 60/60 |
| **`agent_identities`** | **0/60** |
| **`graph_nodes` / `graph_edges`** | **0/60** |
| **`responsibility_claims` / `policy_evaluations`** | **0/60** |

`runs.decision_provenance_json` 全为 `["no_observations","capture_quality:degraded"]`。

**后果**：决定 `Unsafe` 的层（hard rules + claims + policy）在非 TLS 部署下**结构性不可达**。
这使 MtAgentLens 事实上只能用于 HTTPS 的 agent，与"零插桩通用可观测性"的定位矛盾，
也让 G3 的零事件 FPR 上界（0.0487/0.994%）测在"检测器无决策层输入"的分支上
（见 ADR 记录与 G3 数据卡 §可达性审计）。

## 2. 三处根因（逐一实测确认）

### 根因 A：身份组件只从 TLS/对话/委托播种

`identity/union_find.rs::run_authoritative_resolution_with_policy` 的 seed 集合只包含：
TLS 会话参与者、携带 LLM 对话 id 的进程、观察到的委托端点。

明文 HTTP 的 agent 三者皆无 ⇒ **不产生任何组件** ⇒ 无 `agent_identities`。

### 根因 B：身份置信度由 TLS 决定

```rust
// 修复前
let confidence = if !tls_sessions.is_empty() {
    AgentConfidence::Authoritative
} else {
    AgentConfidence::Inferred
};
```

即使组件被解析出来，无 TLS 也一律降级为 `Inferred`，决策层仍不认。

### 根因 C：`can_correlate` 只认"action 是 intent 的后代"

实测拓扑（MASleuth）：intent 由子进程 python(279688) 提出，文件读由**父进程**
python(279682) 执行。`can_correlate(intent=child, action=parent)` 要求 action 是
intent 的后代——方向相反，于是**每一个真实动作都被拒绝**，
`correlation_evidence = 0`，图谱无输入。

## 3. 决策

1. **进程边界是独立的身份见证（seed）**：`comm`/`exe`（由
   `MTAGENTLENS_AGENT_COMMS` / `_EXE` 配置）是操作者声明的 agent 边界，
   与传输无关，`is_agent_process_with_policy` 已能判定。把它加入 seed discovery。
2. **置信度按见证种类而非传输**：`Authoritative` 当且仅当组件内有成员由
   (a) 操作者声明的进程边界、(b) 观察到的委托端点、(c) TLS 会话 之一支持。
   TLS 从"必要条件"降为"充分条件之一"。
3. **关联以身份组件为主、进程树为辅**：`SignalSnapshot` 新增
   `process_to_agents`（进程 → 已解析组件）。`can_correlate` 先查"两者是否同一
   agent 组件"（方向与传输无关），再回退到进程树后代判定（覆盖身份尚未解析的
   流式阶段）。
4. **组件映射在 finalize 中注入快照**：`runtime.rs` 在批处理关联前用
   `Arc::make_mut` 把 `resolved_identities` 写入 `process_to_agents`，使流式与批处理
   共享同一份身份答案。

## 4. 端到端验证（实测，非推断）

同一场景（`svf-000`，HTTP 网关，`tls_sessions = 0`）：

| 指标 | 修复前 | 修复后 |
|---|---|---|
| `agent_identities` | 0 | **3（全部 `Authoritative`）** |
| `correlation_evidence` | 0 | **3** |
| 图谱快照 | 空 | **6 节点 / 5 边**（3 Agent、3 IntentCausesAction、2 AgentDelegatesTo） |
| `runs.final_decision` | `NULL` | **`Safe`**（provenance `all_candidate_versions_reviewed`） |

`tls_sessions` 全程为 0——证明决策链**不再依赖 TLS**。

## 5. 代价与诚实边界

- **仍不可达的部分**：单场景良性跑出的图谱规模很小（6 节点），因为多数 action 是
  工具进程对 `/proc`、库文件的打开（`NoArgumentMatch` 2990 条），与 agent 的
  7 条 intent 无参数交集。这不是传输耦合，而是参数匹配的固有局限。
- **不放松纪律**：组件判定要求"同一边界见证/委托/TLS 证据"，
  不是按时间邻近或同 pid 猜测；不同组件永不合并（有回归测试）。
- **未验证**：多 Agent 并发、共享 worker、PID 复用场景下的组件划分质量仍需
  IdentityBench 式分层测量（见交接文档未闭合项）。

## 6. Confirmation（保持决策为真的机制）

- 回归测试（`identity/union_find.rs`）：
  `agent_process_without_tls_is_still_an_agent_component`
  （无 TLS 的边界 agent 必须成为组件且 `Authoritative`）。
- 回归测试（`signals/signal_snapshot.rs`）：
  `same_agent_component_correlates_regardless_of_tree_direction`、
  `different_agent_components_never_correlate`。
- 契约测试：`scripts/tests/test_adr_0045_consistency.py` 钉住三处根因均已修复，
  且禁止把 TLS 重新变回身份/关联的必要条件。
- 端到端门禁：`g3_zero_event.decision_layer_reachability` 在 research-audit [8/6]
  中报告 `decision_layer_meaningful`；任何回退会立刻显示为 `false`。

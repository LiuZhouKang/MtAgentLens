# ADR-0041：候选扇出（K=2）生产化裁决——默认 K=1 维持，K=2 为受控实验开关

- **状态**：Accepted（2026-11-21）
- **相关**：ADR-0040（跨 Agent 竞争候选证据）、`docs/research/2026-11-21-g4-discriminability-report.md`
- **决策类型**：生产配置裁决（默认行为不变，新增受控开关）

## 1. 背景

ADR-0040 实现了每 action 保留 top-K 候选 intent 的证据扇出
（`MTL_CORRELATION_CANDIDATES_PER_ACTION`，默认 1 = 历史一对一行为；2..=8 可选），
以及 WAM claim 作用域 fact 去重。它让 CERS 首次在真实采集上面对竞争候选：
n=10 双 Agent 实验中 18/18 证书 `ABSTAIN_AMBIGUOUS`、requester 候选恒 2、
`random_baseline` 从 1.0 降到 0.5。

本 ADR 裁决：该开关应否成为生产默认？

## 2. 选项

- **选项 A（采纳）**：保持默认 K=1，但把 K=2 文档化为受控实验开关，
  由采集环境变量显式启用，且产出数据的证书头版声明实验配置。
- **选项 B（默认 K=2）**：把 K=2 设为生产默认，所有采集自动保留竞争候选。
- **选项 C（强制 K=1）**：移除 K=2 能力，只保留一对一生效。

## 3. 评估证据（实测）

**候选扇出的代价**（同一采集链路，K 仅改变开关注入）：

| 维度 | K=1（benign 300 DB，1024 证书） | K=2（双 Agent 9 有效样本，18 证书） |
|---|---|---|
| usage.nodes（证书图） | median 5 | 6（+1） |
| usage.candidates | 6 | 7（+1） |
| usage.assignments | 1 | 2（+1） |
| usage.elapsed_ms | p50 0 | 0（无可见增长） |
| correlation_evidence 行数 | 每 DB ~1 | 每 DB ~1（**不倍增**） |

关键发现：**候选扇出不倍增 evidence 持久化行数**——K=2 的竞争候选实现于 WAM
claim 作用域图内（同一 action 的多 claim 见证），而非复制 evidence 行。因此
存储/DB 写放大为 0，图规模仅 +1 节点 +1 候选。

**污染与回归风险**：K=2 可能让 benign 场景产生多余竞争候选。对照实测：
K=1 下 300 benign DB 全 Safe（1024 证书全部 ABSTAIN_UNSUPPORTED，0 误唯一）；
K=2 下 18 证书全部 ABSTAIN_AMBIGUOUS，**同样 0 误唯一**——两种开关下 CERS
都拒绝假唯一，competition 不引入误唯一。

## 4. 决策

**选项 A（Accepted）**：

1. 默认 K=1 维持不变；`MTL_CORRELATION_CANDIDATES_PER_ACTION` 缺省 1。
2. K=2..=8 是**受控实验开关**，仅由采集环境变量显式启用；
   其产出数据必须携带实验配置声明（证书/报告头版），不得冒充生产默认量测。
3. 生产遥测若需检测跨 Agent 竞争候选，走 ADR-0040 的 WAM claim 作用域事实，
   不经此开关（默认图仍记录多候选 claim，只是证书候选集按 K=1 截断）。

**理由**：候选扇出改变证书语义（UNIQUE → ABSTAIN_AMBIGUOUS），会影响下游
告警路由与用户解读；在协议 §7.2 的 CERS-vs-基线对照完成前，不应让默认行为
依赖一个未定性的语义变化。

## 5. Confirmation（守卫）

- `scripts/tests/test_g3_control_witness.py` / `test_g4_dual_agent_harness.py`
  钉住 K=2 实验工具链（19 passed）；
- `scripts/evaluation/g4_full_metrics.py --reference` 计算 FUAR/role-topk 时
  报告 `unique_declared` 与 `fuar`（无唯一声明 → None），使 K=2 的弃权语义
  可审计；
- **契约守卫**：新增测试断言 `correlation_candidates_per_action_from_env()`
  默认返回 1（见下文测试 `test_default_correlation_fan_out_is_one`），防止
  未来误改默认为 K>1 而不改文档。

## 6. 未决（诚实）

- K=2 在**大语料**（>10k actions）上的批量成本尚未测量（当前实验均为小场景）；
  理论分析：候选集截断为 O(actions × K)，K=8 上限内置；
- 协议 §7.2 的 CERS-vs-无类型最短路对照 NOT_RUN，K=2 的"增益"仅在自有开关
  对照（K=1 vs K=2）下成立，不宣称超越外部基线。
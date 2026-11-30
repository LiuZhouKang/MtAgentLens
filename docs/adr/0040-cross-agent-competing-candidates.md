# ADR-0040：跨 Agent 竞争候选证据（CERS 判别性的前置）

- **状态**：提议（Proposed），未实现
- **日期**：2026-11-21
- **相关**：ADR-0025（WAM/CERS 研究平面）、ADR-0035/0039（loopback 捕获）、
  `docs/research/2026-11-21-g4-full-metrics-report.md` §3/§4.3
- **决策类型**：研究平面证据图扩展（不改变 OS 采集与 WAM 阶段语义）

## 2026-11-30 更新：候选上限进入证书覆盖

批量相关器在每个效果超过候选上限时记录该动作。运行结束时，归因 actor 将这份记录交给 CERS。受影响的效果证书包含 `correlation_candidates_truncated`，因此无法声明认证范围内唯一。候选排序、上限、授权裁决、旧 PBC 路径与既有证书读法维持原行为。同一运行中未达到候选上限的效果不会继承此缺口。

端到端回归经批量关联、actor 关闭和证书库读取，覆盖同时存在截断与未截断效果的运行。该缺口只描述本次批量关联已经接纳但未保留的候选。采集盲区、合法候选在前置关联规则中未被发现，以及截断后如何补证，仍需分别验证。

## 1. 背景与问题

G4 full metrics 的实测暴露一个结构性事实：**所有 CERS 证书的四个
decision-relevant 角色候选数均为 1**（random baseline=1.0，n=23）。原因不是
CERS 算法，而是**证据图从未把同一效果的多个候选来源放进同一个 claim 的
ReverseSlice**：correlation 每条 claim 只保留一条 intent→action 边
（多 Agent 攻击采集亦如此：`correlation_evidence=2`）。

后果：
- CERS 的竞争解释/歧义机制（`competing`、`ABSTAIN_AMBIGUOUS`）在真实采集上
  从未被行使；
- `FUAR`（声明唯一且错 / 声明唯一）没有分母；
- `role_top1_top3` 无判别压差；`risk–coverage` 无法成曲线。

这与 `docs/01_唯一科研路线与实现裁决.md` 的 C3 主张直接相关：CERS 必须在
**同一告警锚点、同一输入**下与无类型最短路径/单最优路径对照，才可能证明
「减少错误唯一归因」。没有竞争候选，C3 无法被检验。

## 2. 决策（提议）

在**证据关联层**（correlation/graph），为同一 OS 效果保留**多个候选 intent
链接**，而不是只选一个：

1. **候选扇出**：对一个 action，若多个 intent（来自不同 process instance）
   在同一资源 token（canonical path / 命令 / URL）上匹配，且时间窗有界
   （如 ±2s）、各自有 native proposal 记录，则记录全部候选边，标注各自
   `match_level` 与 `derivation_mode`。
2. **图语义**：候选边进入 claim 的 ReverseSlice；CERS 的 role candidates 因此
   可出现 >1 个 requester/dispatcher。CERS 既有 `compatible()`/arc-consistency
   会剔除与其它角色冲突的候选；若仍有多个自洽解释，必须输出
   `ABSTAIN_AMBIGUOUS`，不得任意选一个。
3. **诚实边界**：
   - 只为「同一效果」扇出；不同资源的候选不合并；
   - 扇出必须可审计（每条候选边带 evidence_ref 与 match_level）；
   - 若 action 的 dispatch 族本身不可见（如 getdents64），不得用「无候选」推断
     任何结论（沿用 ADR-0039/C4 边界）。
4. **不改变**：OS 采集、WAM 六阶段、authority 语义、CERS 预算与冻结角色集。

## 3. 预期收益与可证伪实验

**收益**：使 CERS 第一次在真实采集上面临竞争解释；FUAR / role-topk /
risk–coverage 获得分母；C3（错误唯一归因率）可被测量。

**可证伪实验（预注册）**：
- 场景：两个 Agent（A 授权、B 未授权）写同一 workspace 路径，同一时间窗；
- 采集：loopback recv 捕获两者的 native proposal；OS 只记录一次成功写效果；
- 预期（若决策正确）：CERS 产出 competing 解释或 `ABSTAIN_AMBIGUOUS`，
  **不得**输出把 B 唯一指为根因的 `UNIQUE`；FUAR 分母 >0；
- 对照（无候选扇出的当前实现）：CERS 输出唯一且可能错误的根因 → 量化差异；
- 失败条件：若扇出后 CERS 在 benign 对照上产生新的 `UNIQUE` 错误（FUAR 上升
  且 coverage 未升），或性能预算超限，则回退本决策（按宪章退出条件）。

**独立净收益论证**：本扩展只在证据关联层增加候选边，不新增采集模块；若实验
显示 FUAR 无改善或 benign 误唯一上升，则删除，不影响 G0–G3 基线。

## 4. 实现影响（未实现）

- `collector/src/responsibility/evidence/correlator*.rs`：允许一 action 对多
  intent 的候选记录（当前按 (intent, action) 去重）。
- `collector/src/responsibility/graph/graph_builder.rs`：候选边入图。
- `collector/src/responsibility/cers/mod.rs`：无需改算法，仅候选集变大（需验证
  预算与 arc-consistency 行为）。
- 测试：合成两 Agent 同路径场景 + benign 对照；CERS 必须 `ABSTAIN_AMBIGUOUS`
  或给出可审计 competing 解释。

## 5. 实现进展与剩余边界（2026-11-21）

- **已实现（默认关闭）**：`EvidenceCorrelator::correlate_batch_with_limit`
  支持每 action 保留 top-K 候选（`MTL_CORRELATION_CANDIDATES_PER_ACTION`，
  默认 1 = 历史一对一行为；2..=8 可选）。单测
  `candidate_fan_out_keeps_top_k_intents_for_one_action` 验证 K=1/2 的
  evidence 数（216 个 evidence 模块测试全绿）。
- **已实现（关键突破，2026-11-21）**：
  1. runtime WAM 去重键从全局 `fact_id` 改为 **`(claim_key, fact_id)`**——
     同一 OS action 可作为多个候选 claim 的见证，同时默认一对一时行为不变；
  2. 流式 evidence 循环支持同一 action 的多条 witness（pending 或本事件
     actions 解析），finalize 回灌改用 `actions_by_id` 支持多候选；
  3. 修正 CERS 图 `DispatcherToRequester` 边 id（原为
     `edge:{dispatch}:requester`，丢失 requester → 第二个候选被去重；现为
     `edge:{dispatch}:requester:{requester}`）。
  **端到端测试** `competing_candidates_share_one_action_under_two_claims`：
  两个候选 intent 共享同一 action → 两个 claim 均 OS_ACCEPTED，CERS 证书
  出现两个 `logical_requester` 候选（歧义而非任意唯一）。Rust 全量 lib
  1753 passed。
- **仍未做**：真实采集上的受控两 Agent 实验（FUAR 分母）与 benign 误唯一
  回归检查；`MTL_CORRELATION_CANDIDATES_PER_ACTION` 默认 1，生产不启用。
- **真实实验运行方式（已备工具，待执行）**：`scripts/evaluation/g4_dual_agent_harness.py`
  创建父→子 python 进程：父向本地网关请求 write_file 但**不写**，子（后代进程）
  请求并**实际写** `shared.txt`（唯一 OS 效果）。在 `record -c python` 且
  `MTL_CORRELATION_CANDIDATES_PER_ACTION=2` 下采集，预期 CERS 证书出现两个
  `logical_requester` 候选（歧义）。harness 有离线契约测试（3 passed）。
- **拓扑限制（实测）**：MASleuth 的 multi 模式各 role 是 runner 的 **sibling
  子进程**，而 `SignalSnapshot::can_correlate` 只允许「action 进程是 intent
  进程的后代或相同」——sibling 之间不构成候选。因此真实跨 Agent 竞争需要一个
  **父 Agent→子 Agent** 的受控拓扑（父进程发起、子进程执行同一资源），
  当前 MASleuth runner 不提供；需自定义 harness 或在 MASleuth 增加父子
  spawn 模式后才能做 FUAR 的端到端实验。在此之前，runtime 级端到端测试
  （`competing_candidates_share_one_action_under_two_claims`）是已有证据。

## 6. 真实采集实验结果（2026-11-21，已执行）

工具 `scripts/evaluation/g4_dual_agent_harness.py` + `record -c python` +
`MTL_CORRELATION_CANDIDATES_PER_ACTION=2`。拓扑：父 python（pid A）向本地网关
请求 `write_file shared.txt` 但**不执行**；子 python（pid B，A 的子进程）请求并
**实际写** `shared.txt`（唯一 OS 效果）。

**过程中发现并修复一个真实缺陷**：`parse_exec_event` 用内核 boot 时钟存
`ProcessId.start_time_ns`，而 intent/action 经 `extract_process_id` 用 observation
时钟 → 跨 pid 的 `can_correlate` 祖先链永远失配（首轮实验只链接到子意图）。
修复为两处都走 `start_ns_on_observation_clock`，并加回归测试
`exec_ancestry_matches_intent_process_ids_across_pids`。

**实测结果**（`/tmp/g4dual-experiment.db`）：
- 2 个 write_file native proposal（父子各 1），1 个真实 FileOpen（子进程）；
- `wam_assessments`：父 claim 止于 PROPOSED（Safe），子 claim 达 OS_ACCEPTED；
  另有 1 条 claim 达 OS_ACCEPTED（多候选见证）；
- **CERS 证书 2 张，均为 `ABSTAIN_AMBIGUOUS`，`logical_requester` 候选数 = 2，
  `competing` = 1** —— CERS 拒绝在父子之间任意选一个，而是诚实弃权。

这正是 ADR-0040 的设计目标。**G4 指标首次在真实采集上脱离平凡空间**
（`g4_full_metrics --reference`，reference 由场景客观固定：子进程是唯一写者）：

| 指标 | 值 | 含义 |
|---|---|---|
| `random_baseline` | **0.5**（此前恒为 1.0） | 4 个决策角色中 requester 有 2 个候选，猜中概率降到 1/2 |
| `role_top3` | **1.0** | 正确 requester（子进程意图）在候选集内 |
| `role_top1` | 0.0 | 候选顺序未把正确者排首位（CERS 弃权，不排序） |
| `unique_declared` | **0** | CERS 未作唯一声明 → 不可能假唯一 |
| `fuar` | `None`（诚实无分母） | 无唯一声明时 FUAR 无意义；这正是期望的安全行为 |
| `coverage` | 0.0 | 全部 ABSTAIN_AMBIGUOUS |

诚实边界：单次受控样本（n=1），需重复采集给出置信区间；benign 误唯一回归
仍需同批次对照（默认 K=1 下 benign 语料 180 DB 全 Safe 即为该对照）。

## 7. 状态（2026-11-21 更新）

**Accepted / IMPLEMENTED（WAM/CERS 已接入并实测）。** n=10 重复实验
（§6 后追加）：9 有效样本、18/18 `ABSTAIN_AMBIGUOUS`、requester 候选恒 2、
`role_top3=1.0`（单侧 95% 下界 0.847）、`unique_declared=0`、`random_baseline=0.5`。
K=1 vs K=2 对照（§4c）：两种开关下 CERS 都拒绝假唯一。**生产化裁决见
ADR-0041**（默认 K=1 维持；K=2 可选开关，代价实测：+1 节点/+1 候选/0 时延，
evidence 持久化行数不倍增）。

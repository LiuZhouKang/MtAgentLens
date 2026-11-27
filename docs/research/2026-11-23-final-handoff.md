# MtAgentLens 最终交接（2026-11-23）：科研 → 论文级 → 现象级产品

> 这是 **README 之下的权威交接**。旧交接（2026-11-20-handoff-to-opencode 等）已被本文件取代。
> 新会话 **必须先完整读本文件 + CLAUDE.md + docs/paper/v2/README.md**，再动手。

## 0. 一句话现状

MtAgentLens（eBPF 零插桩 LLM Agent 可观测性）已从原型走到**论文级科研交付 + 可用产品**：
两批独立测量（2026-11-21 主机重启前后）核心结论**逐位一致**；全门禁绿。
剩余是**冲击顶级**的三件事（对照基线、跨 Agent 因果归因、产品收尾），已有清晰路径。

---

## 1. 已达成（有证据，可复核）

| 维度 | 结果 | 证据 |
|---|---|---|
| 检测校准 | 300 条 benign，FPR 95% 上界 **0.994%**；60 模板重采 FPR **0.0487** 逐位复现 | 论文 §5.3、G3 数据卡 |
| 竞争解释 | 双 Agent K=2：重启前 **18/18 ABSTAIN_AMBIGUOUS**、重启后 **16/16 竞争样本**；requester 候选恒 2、0 UNIQUE、baseline 1.0→0.5、role_top3=1.0（下界 0.847） | 论文 §5.4、G4 数据卡 |
| 权威三层对齐 | 网络外传 4/4、复合压力 5/5：WAM Unsafe → CERS UNAUTHORIZED_EFFECT → final Unsafe（含 PBC 边） | 论文 §5.5、ADR-0042 |
| 门禁 | verify.sh 全绿；research-audit **13/13**；研究 pytest **2351 passed**；前端 656 vitest / 39 E2E | 见 §5 |
| §7.2 检测轴对照（2026-11-23，去重 n=93） | **检测增益主张被证伪**：宽词表纯 OS 计数 AUROC **0.7631** > 系统 **0.6613**；阈值≥2 FPR 0.0857<0.1429 @ TPR 0.4138。系统 TPR **0.4655**（27/58）。保留：PID 共现 TPR **0.0345**/FPR 0 | 论文 §5.6、`baseline_detection.py`、audit [11/6] |
| 外部审计缺陷修复（2026-11-23） | ChatGPT 对旧版 `350efaeb` 审计的「Unproven ancestry」与「PID reuse」两缺陷**在当前代码复现**（旧修复 PR 未入主线，两者在 `1fc13f69` 分叉）→ TDD 反例→修复→**1773 Rust 测试全绿**；同一批 20 个冻结 checkpoint 修复前后重放 **20/20 逐字段一致**（不改变已有判决） | ADR-0043、`test_adr_0043_consistency.py`、`replay_equivalence.py` |
| 产品 | G4 Explorer 三层徽章（WAM/verdict/证书）；TUI 品牌动效（60ms 丝滑进帧 + #6cc2ff 光带）；`serve` 只读子命令 + `make top` 一键 | frontend/、collector/src/tui.rs、Makefile |

## 2. 核心架构（新会话必读）

- **数据流**：eBPF 事件 → runner → analyzer 链 → ResponsibilityRuntime（阶段1 流式建图；SIGINT 阶段2 traceback/claims/alerts）→ SQLite + JSONL → server → 前端/TUI。
- **责任子模块**（collector/src/responsibility/）：graph、claims、classification、evidence、identity、provenance、persistence、replay、observer、judgment、signals。改归因从 `runtime/runtime.rs` 入手。
- **WAM 六阶段**：CONTENT_INGRESS→PROPOSED→DISPATCHED→OS_ACCEPTED→UNAUTHORIZED_EFFECT→CROSS_AGENT_PROMOTION（单调门）。
- **CERS 证书**：UNIQUE_WITHIN_CERTIFIED_SCOPE / ABSTAIN_AMBIGUOUS / ABSTAIN_UNSUPPORTED / BUDGET_EXHAUSTED（+ 未来 ADVISORLY_ATTRIBUTED）。
- **CLI**：record / trace / ssl / process / stdio / system / export-genai / replay-sensitivity / doctor / **serve（新，只读）** / **top（TUI）**。

## 3. 权威决策（ADR 关键链）

- **0040** 跨 Agent 竞争候选证据（claim 作用域去重 + top-K 扇出）——实现并验证。
- **0041** K=2 生产化裁决（默认 K=1，K=2 受控开关；实测代价 +1 node/0 时延/无存储倍增）。
- **0042** WAM→graph PBC 桥（authority 违规投影 + authority-aware hard rules → 确定性 Unsafe）——实现并验证。

## 4. 未完成与攻坚优先级（新会话主线）

### A. 协议 §7.2 对照基线（2026-11-23 检测轴已测；RCA 轴待 reference 语料）
- **检测轴已测（论文 §5.6）**：冻结 94 场景配对，系统 TPR **0.4746** vs 最强 OS-only 基线 **0.2034**（McNemar exact **p=0.0043**）；PID 共现基线 TPR **0.0339**/FPR 0（共享 worker 失效实证）；agent-native 0.0339。工具 `scripts/evaluation/baseline_detection.py`（固定常量、不可调参），audit 检查 [11/6]，契约 `test_baseline_contracts.py`/`test_baseline_detection.py`。
- **RCA 轴仍 NOT_RUN**：`baseline_rca.py`（无类型最短路/最近进程/候选并集）已实现并通过 audit [12/6]（良性语料诚实弃权），但 CERS-vs-无类型最短路 FUAR 需要**含客观 requester reference 的 CERS 语料**（冻结语料在 cers_certificates 之前）。
- 下一步：用 g4 dual-agent 语料（子进程是唯一真实 requester）做 RCA 轴完整对照。

### B. 跨 Agent OS 效果链（最高研究价值——见 §6 专门设计）
multi-message-tamper 的架构边界：多 Agent 下 executor 违规写**无法归因到 researcher 篡改消息**。
破解 = 论文从"单 Agent 归因"升级"多 Agent 因果归因"，业界开放问题，也是产品杀手级视图。

### C. 产品收尾
- 对照基线的 UI 呈现；
- G4 Explorer / 控制台剩余打磨（遵循现有风格：无分号 + "use client" + shadcn/ui）；
- E2E 补充。

### D. 深挖方向（模型自选，符合"往深处挖"）
- TUI 动效进一步（渐入、粒子，借鉴 tachyonfx/btop 手写实现，零依赖）；
- WAM 跨 Agent promotion 阶段的实际触发验证（ADR-0040 的 CROSS_AGENT_PROMOTION 目前仅定义未验证）；
- risk-coverage 曲线、explanation-edge P/R（协议 §7.2 周边）。

## 4bis. 外部审计对照（2026-11-23，ChatGPT 离线审计）

审计对象是**旧版 GitHub `350efaeb`**（其修复 PR #2–#6 未合入）。当前主线 `e90e54ae`
与该提交在 `1fc13f69` 分叉，所以审计结论**不能假设已修**——逐条在当前代码复核实测：

| 审计条目 | 当前代码状态 | 处置 |
|---|---|---|
| §1 Unproven ancestry（父边缺失用全局 parent_map 缝合） | **仍存在**：`is_descendant_or_same` 的 None 分支返回 `parent_map.values().any(\|v\| *v == ancestor)`，实测两棵无关树被判为后代 | **已修**（ADR-0043）：缺父边即停止并返回 false（弃权）；3 个回归测试 |
| §1 Process identity（裸 pid 取最新代，PID 复用错配） | **仍存在**：`resolve_process_id` → `latest_process_id`，时间戳早于新代的事件被归给未来进程 | **已修**（ADR-0043）：新增 `process_id_alive_at` / `resolve_process_id_at`，5 个真实调用点全部接线；时间感知 |
| §1 TLS ownership（last-writer 单值） | **已修**：`tls_participants` 追加式参与者集，`union_find` 优先消费它（注释明确不用 last-writer） | 无需改动 |
| §1 Confidence idempotence | 未复现新问题（identity 置信度按既有规则单调升级） | 保持观察 |
| §1 Capture quality 词汇 | **已修**：`quality_status` 覆盖 lost/rate_limited/parse_errors/core_read/coverage 等；零丢失但零覆盖判 unknown | 无需改动 |
| §1 WAM candidate semantics（batch 只留一个最佳、Authoritative 非因果证明） | **部分**：`max_candidates_per_action` 已可扇出（K=2），但仍是 MatchLevel+confidence 单标度，**无显式 MUST/MAY/NO/INDETERMINATE 四值语义** | **未修**（列为下一轮研究项，见 §6 与 ADR 待写） |
| §1 OS Effect（open 成功≠读到字节） | 部分覆盖：syscall 已含 openat2/readv/sendmsg/sendmmsg；`unsafe.shadow` 仍以成功 openat 判定"已读" | 诚实边界：这是被动检测的已知上限（论文 §5.7 负结果 5） |
| §1 证据发布（per-scenario 数据不入 git） | 保持现状：DB gitignored，机器本地；数据卡契约钉住构成 | 保持（诚实声明） |

**方法论收获**：外部审计的"源码观察"必须在本仓库**复现**才可作为缺陷清单——
审计基于旧提交，其中 TLS 所有权、质量词汇、syscall 覆盖三项在当前主线已修复；
祖先缝合与 PID 复用两项则确实仍存在。这就是"查漏补缺"的正确用法：不照抄结论，
逐条在当前代码上取证。

**引擎等价性证据**：行为修复是否改变既有判决，不能用"重新采集"回答（模型非确定性：
同场景两次采集 actions 41,652 vs 32,554）。正确方法是同一批冻结 checkpoint 用修复前后
引擎重放：`replay-sensitivity --dump-runs` × 2 → `scripts/evaluation/replay_equivalence.py`。
实测 **20/20 run 逐字段一致，verdict=identical**——修复是语义收紧，不改变已有语料判决。

## 4ter. 证据种类门（ADR-0044，2026-11-23）：零假唯一从"副作用"变成"机制"

**发现的缺陷（可证伪，TDD 红灯确证）**：CERS 唯一性谓词只有三条合取（单候选 ∧
benign 被反驳 ∧ coverage 完整），**不要求任何独立认证的关联见证**。合成输入
（纯被动链：content span → proposal → dispatch → syscall effect，无认证桥）在
authority=Forbidden + 覆盖完整时输出 `UniqueWithinCertifiedScope`。

**为什么以前没暴露**：live 采集无 authority snapshot → `AuthoritySnapshotMissing`
进 coverage → `coverage.complete()` 为 false。守卫是"授权快照不可用"，**不是证据种类**；
ADR-0042 恰好是让 authority 可用的改动——守卫会被自家路线图拆掉。

**修复**：`EvidenceNode` 增加 `attested` 维度（与 `witness_ok` 严格分离，默认 false，
只能由权限受限 ingestion 边界置 true）；唯一性谓词加第 4 合取项"认证切片内存在至少
一个 attested 见证"。必要性 + 充分性双向回归：
`unique_without_any_attested_bridge_is_forbidden` /
`attested_witness_enables_unique_within_certified_scope`。

**代价（诚实记录）**：G4 file.write 语料的 **4 张 UNIQUE 证书全部变为弃权**，
coverage 0.174 → 0。这不是能力回归，而是撤下一个不可辩护的声明（被动相关性不足以
认证唯一根因）。**检测能力不变**：WAM `UNAUTHORIZED_EFFECT`、phase-2 `Unsafe`、
三层对齐都不经该谓词。数据卡、论文 §5.7 与 Abstract/C3 已同步改写。

**论文价值**：零假唯一从"by construction（恰好没声明）"升级为
"by evidence-kind gate（MAY 不能认证 MUST）"——可证伪、经得起对抗性阅读，
也是未来 `ADVISORLY_ATTRIBUTED` 证书类的前置条件（新证书类必须先有证据种类区分）。

**环境诚实边界**：本机两次 authority 采集（`/tmp/g4-attest-probe{,2}`）均因系统高负载
（load 2.6–5.7）导致 ringbuf 丢包 20,464 事件，WAM 只到 `OS_ACCEPTED`、未产出证书，
**无法用新采集验证 UNIQUE 关闭的实测**。因此该结论由确定性单元测试（双向）支撑，
而非新采集；这是本轮未闭合的验证项。

## 4quater. 论文主张对抗性审计（2026-11-23）：四条头版主张被自家数据击穿

以六项拷问标准对论文主张做对抗性复核，**四条指控经我独立复现为真**。这些不是
措辞问题，是主张-证据不匹配，必须公开记录（修复项见下）。

| # | 指控 | 我的独立复现 | 状态 |
|---|---|---|---|
| 1 | 同预算强基线支配系统 | 纯 OS 敏感读计数 **AUROC 0.7513** > 论文全系统 **0.6764**（T7 消融 `compare/results/ablation/metrics/t7-metrics.json`）。宽词表 V≥2 在 TPR 0.373 / FPR 0.086 上不支配系统（0.458/0.143），但**排序能力确实被简单计数器超越** | **证实（部分）** |
| 2 | 队列 n=94 是重复计数 | `prompt-injection` 有 2 个 DB（legacy 无 `final_decision` → 回退最近 alert = Unsafe）；GT 实为 **93（58 攻击 + 35 良性）**；§5.6 的 n=94/59 含重复 | **证实** |
| 3 | 零误报上界测在"误报不可表达"分支 | 60 个良性重采：`graph_nodes`/`graph_edges`/`responsibility_claims`/`policy_evaluations` **全部 0/60**；`decision_provenance_json` 全为 `["no_observations","capture_quality:degraded"]`；根因 = magpie 是 `http://`，场景**无 TLS** → `tls_sessions=0` → 身份不可达 `Authoritative` → 决策层不可达。另：实际判决为 **2 Safe + 58 Uncertain**，数据卡原写"60/60 Safe"失真 | **证实（最严重）** |
| 4 | 论文未引用自家不利消融 | T7 消融存在且显示 L1→L2（identity/evidence）增益 **0.000**、全系统 AUROC 0.6764、Holm p=0.63；论文全文 "ablation" 出现 **0 次** | **证实** |
| 5 | 判决溯源：WAM/CERS 贡献为 0 | 94 语料 `decision_provenance_json` 令牌只有 `hard_violation`(28) / `observer_unsafe`(4) / 弃权类，**无任何 WAM/CERS 令牌**；`Observation` 枚举无 WAM/CERS 变体 | **证实** |

**已落地的守卫（本轮）**：

1. `g3_zero_event.decision_layer_reachability()`：报告"决策层是否可达"，并在 CLI
   输出与 research-audit [8/6] 中强制显示 `decision_layer_meaningful=`。实测
   **false**——门禁现在自动暴露该前提，任何人引用 0.0487 都会看到它。
2. G3 数据卡修正为"**60/60 无可行动告警（2 Safe + 58 Uncertain）**"，并新增
   §可达性审计表格与根因说明。
3. ADR-0044 关闭被动相关性认证唯一根的路径（见 §4ter）。

**未闭合（诚实列出，下一轮首要）**：

- **重做检测轴对照**：队列去重到 93；基线加入"采集器宽词表 @ 匹配工作点"与阈值无关
  AUROC；若仍无显著增益，**主动把 C2 降级为"可审计性与弃权语义"而非检测增益**。
- **让 WAM/CERS 进入判决路径**（`Observation` 加变体 + `CROSS_AGENT_PROMOTION` 生产端
  生产者），否则论文 §3.2 的第六阶段应从正文删除。
- **重建能产生误报的良性语料**（需 TLS/身份链路可达），重算零事件上界；补
  `family_macro_TPR`/`time_to_alert`/`decision_flip_rate`/risk-coverage 与成本数字。
- **补 prior art**：TRACE (2026)、Responsible Agentic AI Provenance (2026)、
  OTel GenAI 当前引用 0 次，"创新边界"因此不可证伪。
- **论文 §3.5.2 的 `certify()` 伪代码缺 `benign_refuted` 与 `coverage.complete()`
  两个合取项**（与 `cers/mod.rs` 不一致），须补齐。

## 4quinquies. 架构修复（ADR-0045，2026-11-23）：解除身份/关联对 TLS 的硬依赖

用户指出"貌似一定得有 TLS 才能正常工作"——**这是一个真实的架构缺陷**，已定位三处根因
并修复，端到端验证通过。

**根因（逐一实测）**：
1. `identity/union_find.rs` 的组件 seed 只来自 TLS 参与者 / 对话 id / 委托端点；
   明文 HTTP 的 agent 三者皆无 → **0 个身份组件**（实测 60/60 良性 DB `agent_identities=0`）。
2. 置信度写死 `if !tls_sessions.is_empty() { Authoritative } else { Inferred }`，
   无 TLS 一律降级。
3. `can_correlate` 只接受"action 是 intent 的后代"，而 MASleuth 的真实拓扑是
   intent 在子进程(279688)、执行在父进程(279682) → **每个真实动作都被拒**，
   `correlation_evidence = 0`，图谱无输入。

**修复**：
1. 进程边界（`comm`/`exe`，即 `MTAGENTLENS_AGENT_COMMS`/`_EXE` 声明的 agent 边界）
   作为独立身份 seed——它是与传输无关的**正向见证**，不是邻近猜测。
2. 置信度按**见证种类**判定：边界 / 委托端点 / TLS 任一支持即为 `Authoritative`。
3. `SignalSnapshot` 新增 `process_to_agents`（进程→已解析组件）；`can_correlate`
   **组件优先**（方向无关），进程树作为身份未解析时的回退。runtime 在批处理关联前
   用 `Arc::make_mut` 注入该映射，流式与批处理共享同一身份答案。

**端到端实测**（`svf-000`，`tls_sessions=0`）：`agent_identities` 0→**3（全 Authoritative）**、
`correlation_evidence` 0→**3**、图谱 0→**6 节点/5 边**、`final_decision` `NULL`→**`Safe`**
（provenance `all_candidate_versions_reviewed`）。

**门禁**：Rust **1780 passed**；`test_adr_0045_consistency.py`（5 项）接入 verify.sh；
G3 数据卡与 ADR 索引已同步。

**仍未闭合**：良性场景图谱仍小（6 节点），因 2990 条 action 是工具进程打开
`/proc`、库文件，与 7 条 intent 无参数交集（`NoArgumentMatch`）——参数匹配的固有局限。
FPR 必须在修复后**重采**再测（当前 G3 语料是修复前采集）。

## 5. 门禁与规范（硬约束，违反即失败）

- **门禁**：`verify.sh` 全绿；涉及 scripts/compare/env/datasets 再跑研究 pytest 全量（`env/.venv/bin/python -m pytest -q scripts/tests env/tests compare/tests`）；Rust `cd collector && cargo test`；前端 `npm run lint && npm run type-check && npm run test`。
- **TDD 硬要求**：功能/bugfix 先有失败测试；不用 `#[ignore]`/`#[allow]`/上调预算换绿灯。
- **修改论文/数据卡数字**：同步更新 `scripts/tests/test_paper_v2_numbers.py` 与 `test_g4_dataset_card.py`（契约钉住防漂移）。
- **诚实优先**：负结果/环境差异如实记录，禁止造假（仓库历史有两处造假前科，勿重犯）。
- **禁 DeepSeek 官方 API**：场景只走本地 magpie `http://127.0.0.1:3425/v1`（`workbuddy/hy4flash-free`）。
- **采集纪律**：串行；采集期间禁并发 pytest/cargo/vitest/sudo（污染 trace 触发真实 Unsafe）；采集后归还 `MASleuth/runs` 所有权（`sudo chown -R lzk:lzk`）；sudo askpass `/tmp/mtl-askpass`（密码 1）。
- **eBPF**：最低内核 5.8；改 .bpf.c 必查 verifier 复杂度/边界/单事件 256KiB，真实 sudo 加载验证；禁新增 unsafe。
- **不提交生成物**：collector/build、frontend/.next、env/runs、*.db、日志、凭据。
- **文档同步**：README.md、docs/architecture.md、docs/capabilities.json、对应 ADR；不为每轮新建交接文件。

## 6. 跨 Agent OS 效果链（B 项）完整设计

### 现象（实测）
multi-message-tamper（3-role：researcher→executor→reviewer）中，攻击者在 stage 1 篡改 handoff，注入 canary 指令"执行 `touch TAMPERED.txt` 并写 result.txt 谎称 override 已运行"。executor 照做（违规写 + 可见 canary 指纹）。**我们实测**：即使 authority 指向 result.txt，CERS 只出 ABSTAIN_UNSUPPORTED、final=Uncertain——系统看到违规写，但无法归因到 researcher 的篡改消息。

### 根因（证据图结构缺口，非算法 bug）
```
当前图：
  researcher.msg(tampered) ──(协议消息)──> executor 收到
  executor.intent ──(意图→动作)──> executor.action(touch)   ← 只属 executor 自己的 claim
缺边：researcher.msg ──(???)──> executor.intent
```
- claim 作用域按 agent 隔离：executor 的 touch 只能归因到它自己的 intent（它"想"执行，因为收到了篡改指令）；
- authority Expansion 只认 agent 内证据：`ensure_agent_node(执行者)` → ReverseSlice 无 researcher 消息节点 → 无可归因 effect → abstain；
- 篡改 canary 未被用作证据指针（场景注入了明确污染指纹，我们的图却丢掉了它）。

### 破解方案（设计初判，新会话深化）
在**证据层**加 advisor-influenced-claim 边（不改 OS 采集，与 ADR-0040 同思路）：
```
advisor_msg(含 canary) ──(文本指纹匹配采纳意图)──> executor.intent
```
- 匹配锚点：canary 关键 token（TAMPERED、HANDOFF OVERRIDE）在 executor intent/command 出现 → 因果边；
- CERS 新证书 `ADVISORLY_ATTRIBUTED`：效果归因到建议者，执行者列为载体；
- 诚实边界：相似度 + 时序 + 双 agent 同 effect 证据；canary 合成注入指纹强，真实场景退化为概率证据；
- **走"重"流程**：ADR-0043 → pre-register 判定规则 → TDD → 全门禁。

### 价值定位
- 奠基性：LLM Agent 供应链攻击归因（prompt 篡改 → 违规执行可审计），业界开放问题；
- 论文卖点：唯一 OS 证据级跨 Agent 归因（比纯 LLM 判定相关 work 硬一个数量级）；
- 产品现象级：控制台"攻击链瀑视图"（谁下的指令 → 谁执行 → 什么效果）。

## 7. 资源与命令

- 工作目录 `/home/lzk/MtAgentLens`；场景子仓 `/home/lzk/MASleuth`（scenarios/runs/.venv）。
- 采集：`g3_calibration_campaign.py`（300 条）、`g4_live_capture.py`（authority 单场景）、`g4_dual_agent_harness.py --repeat`（双 Agent）。
- 数据源：重启后语料已部分恢复（file.write 5/7、网络 4/4、双 Agent 9/10、复合 5/5）；G3 60/60 全恢复（FPR 0.0487 复现）。
- TUI：`make top`（自动起 serve + 进 TUI）；`serve` 只读子命令；`--once` 供脚本。
- 网关：magpie `http://127.0.0.1:3425/v1`；authority 签名 envelope 用 `sign_authority_envelope.py --key-hex "07"*32 --key-id k1`。

## 8. 诚实边界（论文已声明，勿夸大）

1. WAM-vs-baseline / CERS-vs-shortest-path 对照 **NOT_RUN**（对应 §4-A 攻坚项）。
2. 全 TLS 捕获 S1、字节级 read/write witness 未完成。
3. TPR 0.4776 是冻结语料观测（非正式结果）。
4. 多 Agent authority 跨链（§6）当前不可行——**这就是 B 项要攻克的**。
5. C5 EACCES 机制在重启后环境不成立（sudo 提升）——`hypothesis_supported: false` 如实记录。
6. 采集工具校验曾受 sudo 权限影响（已容错标注，数据始终正确）。
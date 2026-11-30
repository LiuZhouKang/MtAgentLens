---
date: 2026-11-30
scope: MtAgentLens 系统架构、历史投稿、实验与一手文献审查
---

# MtAgentLens 科研创新与系统审查

**建议下一篇论文退出 PBC 主叙事，保留历史结果与兼容读路径。下一笔科研预算只验证一个问题：在共享执行器和部分可见的真实运行中，能否以少量可核验的见证，把原本无法区分的请求者归属变成可靠结论？** 这一问题已在现有科研路线中出现。升级在于把竞争解释、决定性绑定和成本变成有效的端到端契约及可推翻的实验。顶级论文潜力取决于和强基线比较后的净收益。 [现行科研路线](../01_唯一科研路线与实现裁决.md#L85)

审查基于 HEAD `b231b502` 及当时未提交的工作树，沿采集、规范化、身份、规则与归因、持久化/重放、查询和实验链走查。核对了历史投稿 PDF 和评审意见，并用现有评测重算冻结语料的历史检测对照。本轮为审查与裁决，源码、论文原稿和既有实验产物维持原状。

## 历史贡献与现行证据

| 主张 | 已获得的证据 | 裁决 |
|---|---|---|
| 历史 PBC | 《软件学报》修订材料的摘要与贡献段已经明确提出 PBC、责任图与六维评分。完整稿第 10 页 §3.3.2 有定义，第 20 页表 9 加 PBC/模式后 AUROC 从 0.677 到 0.673，Holm 校正 p=1.0。93 场景机器结果中，PBC 活动阈值 ≥10 检出 53/58，良性误报 24/35。修改说明第 5 页把攻击分母写为 29，引用宜回到冻结机器结果。现存编辑意见要求修改后复审。 | 引用旧稿，在新实验中保留为历史基线。从主贡献与核心指标撤下。外审意见与本地稿件支持确认投稿经历，最终录用状态仍需独立凭据。 [历史完整稿](../paper/最终提交/完整.pdf) · [修改说明](../paper/最终提交/修改说明.pdf) · [编辑来函](../paper/originals/审稿意见.txt#L46) · [机器结果](../../compare/results/pbc/metrics/pbc-metrics.json#L51) |
| WAM 检测增益 | 复算得到 95 份库、94 个去重场景、93 个有标签场景。历史系统检出 27/58、误报 5/35，宽词表 OS 计数在阈值 2 是 24/58、3/35。0.7631 来自计数排序，0.6613 来自二元告警，后者等于该工作点的平衡准确率。93 个有标签历史库无 WAM/CERS 表，所谓 Agent-native 基线读本系统的 `correlation_evidence`。 | 撤下历史检测优势主张。两个工作点召回不同，且无独立留出阈值验证。当前 WAM 边际作用仍待在新冻结输入上直接消融。 [基线实现](../../scripts/evaluation/baseline_detection.py#L541) · [二元 AUROC 定义](../../scripts/evaluation/baseline_detection.py#L605) · [v2 主稿 §5.6](../paper/v2/system-paper-v2.md#L451) |
| G3 检测校准 | 300 次采集来自 60 家族。0.994% 是以 300 次独立零事件计数计算的上界，以 60 家族计为 4.87%。数据卡记录后续抽查配置中 60/60 缺权威身份、责任图和策略结论，裁决输入记录为 `no_observations` 与覆盖降级。零行动告警口径亦包含弃权。ADR-0045 给了修复后的单场景通路证据。 | 摘要撤下可泛化的低 FPR 结论。修复后须用能抵达决策层的困难良性和正控制验证。历史 300 原库未在本机复算。 [G3 数据卡](../../datasets/G3Calibration/DATASET-CARD.md#L34) · [ADR-0045](../adr/0045-identity-transport-decoupling.md#L72) · [零事件汇总](../../scripts/evaluation/g3_zero_event.py#L106) |
| G4 归因 | 18 张证书来自 9 个有效竞争运行，复采有 16 张竞争证书。候选恒为 2 时 Top-3 表示真值在集合内。K=1 良性语料 vs K=2 竞争语料同时改变配置和输入。认证门加入后，旧 file.write 批次的 4 张唯一证书均转为弃权。 | 保留受控歧义下的机制证据。当前批次的错误唯一率条件分母为零。需要独立的、真实正确的唯一正例和同锚点对照。 [G4 数据卡](../../datasets/G4Certificates/DATASET-CARD.md#L9) · [K=1/K=2 对照](2026-11-21-g4-discriminability-report.md#L95) · [基线评估器](../../scripts/evaluation/baseline_rca.py#L424) |

现行稿、论文导航、数据卡和历史产物有不同实验状态及分母。已冻结批次应按「二进制、配置、输入剖面、分组单位、产物指纹、覆盖状态」登记，论文只引用对应记录。复算入口可直接使用 `python3 -B scripts/evaluation/baseline_detection.py --root datasets/FuxiBench`，默认输出至标准输出，SQLite 源码使用只读模式。旧论文的 RootAgent@1 与后来 T6 的 Root@1 来自不同批次及参考，不能解释为同一基准上的性能变化。 [论文导航](../paper/README.md#L3) · [当前证据索引](../evaluation/CURRENT-EVIDENCE.md#L9) · [T6 参考范围](../paper/claim-evidence-matrix.md#L25)

## 各层保留、重构和验收

| 层 | 可保留的能力 | 最高优先级的重构与边界 |
|---|---|---|
| 采集与身份 | eBPF 进程代际、文件和网络效果，受支持的 TLS/stdio 见证，来源健康和冻结回放。 | 对调查锚点记录进程代际、协议连接或工作项作用域、资源对象与版本、丢失和不可见区间。Agent 产品名只负责归类。已记录 Codex 会话和进程效果，`requests=0` 的采集不能验证其模型请求链。真实 Claude Code/Codex + magpie 的确认性试验须验证模型完成、工具效果和可配对协议见证分别达标。 [架构](../architecture.md#L96) · [Codex 捕获记录](../adr/0353-existing-capture-baseline.md#L327) |
| 授权与告警 | WAM 阶段、OS 成功效果、明确策略违规、按候选复核及最终聚合已接通。 | PBC 现在同时承载无证据引用的临时边和有授权见证的违规边，又被主张构建和裁决上下文消费。逐步将事实、执行关联、授权判定与分诊分开，令 WAM 的权威结果直接按类型进入裁决，消融时同时断开旧 PBC 桥。共享执行器下尤其要验证执行者身份与授权主体：目前 `ingest_wam_action` 从效果进程映射 `subject`，WAM 用该字段与策略匹配。两路同时命中时，actionable WAM 早返回会遮住后续硬规则 provenance，需要确定并测试裁决优先级。 [PBC 边](../../collector/src/responsibility/graph/graph_builder.rs#L173) · [责任主张入口](../../collector/src/responsibility/claims/claim_builder.rs#L153) · [授权主体接线](../../collector/src/responsibility/runtime/runtime.rs#L3322) · [WAM 授权](../../collector/src/responsibility/wam/mod.rs#L669) · [裁决](../../collector/src/responsibility/classification/final_decision.rs#L257) |
| 根因与证书 | CERS 有限切片、按角色候选、歧义及预算状态可作为起点。 | 默认 phase-2 每动作保留一个候选，配置上限 8。截断发生在 CERS 之前，切片中看到单一候选无法说明上游搜索已覆盖该域。当前唯一性判定的认证条件是切片内存在一个 `attested` 节点，尚需验证它能排除争议角色的其他赋值。角色的 `resolved` 又仅由本角色候选数为一置位。证书应显式带可核验的排他依据和作用域，开放候选、截断、晚到及预算默认收敛到未决。当前枚举限制的是产出的有效赋值条数，反向切片的时间检查未覆盖枚举本身。 [默认候选数](../../collector/src/responsibility/runtime/runtime.rs#L262) · [上游截断](../../collector/src/responsibility/evidence/correlator.rs#L846) · [唯一判定](../../collector/src/responsibility/cers/mod.rs#L1081) · [角色输出](../../collector/src/responsibility/cers/mod.rs#L1168) · [枚举](../../collector/src/responsibility/cers/mod.rs#L1272) |
| 实时与持久化 | 继续使用统一采集、SQLite、确定性 checkpoint、同一投影视图服务 Web/TUI。PID×时间索引和会话查表实质降低局部分摊开销。 | 8.36 s→202 ms 的约 41× 来自合成 19,988 会话刚好触发的 `root_agent` 扫描修复。`parent_of` 仍遍历同 PID 的历史候选；实时投影增量读文件，但 materialize 重算当前窗口；CERS 在 `close` 生成完整证书。MCP pending map 有上限，FIFO 辅助队列在响应/逐出后留下键，可随长运行增长，复用键还可能被旧队列项提前匹配。列入投产门槛，按业务负载测覆盖、峰值内存、收尾与端到端 p99。 [基准归属](../adr/0353-existing-capture-baseline.md#L259) · [进程索引](../../collector/src/telemetry/projection.rs#L94) · [投影 materialize](../../collector/src/telemetry/runtime.rs#L404) · [CERS close](../../collector/src/responsibility/kernel.rs#L435) · [MCP pending](../../collector/src/responsibility/runtime/runtime.rs#L4041) |
| 产品界面与数据边界 | 调查页已同时展示旧责任链和研究证书。采集的覆盖/健康、OTLP 互操作和脱敏有既有入口。 | 每个效果围绕同一锚点展示谁提议、谁派发、谁执行、已有授权与影响证据、尚存的候选及缺项。历史 traceback 和证书需要共用角色与证据语义，界面应把每个角色的候选状态和历史路径标成各自的证据等级。保持采集数据访问边界。CLI 构造函数会校验非回环鉴权，底层 listener 入口没有统一针对实际地址的自校验，目前是接口契约缺口。单机 Bearer、SQLite 和本地脱敏的现有证据不足以验收多租户部署。 [责任链界面](../../frontend/components/investigation/claim-list.tsx#L147) · [证书界面](../../frontend/components/investigation/research-plane.tsx#L327) · [绑定入口](../../collector/src/server/web.rs#L113) · [部署边界](../security/threat-model.md#L48) |

保留 PBC 产生的旧证据和可读性。新结论的基本单元用「某次操作及其执行结果」作锚点。对事实只追加，对归属与策略结论发布可追溯修订。先用现有 `AttributionActor`、checkpoint 与 CERS 所在的接缝做可对照的窄实现，公共契约通过后再收敛 legacy 桥接。保持一套采集与持久化入口，也避免在证据成熟前切换默认裁决。

## 下一笔预算的反证实验

1. **同像异因。** 复用仓库已有 G4/真实采集入口，首批在共享 MCP worker 上构造两次有相同合成文件效果的任务。只改变哪个逻辑请求实际派发，并用固定策略让两个请求者具有不同授权。验证所声明的被动输入剖面确实等价。独立 oracle 记录实际发起者、派发尝试、执行实例和效果，预测程序不读 oracle。正常成熟 harness 的第二条复现实验再覆盖异步重试及调用 ID 复用。
2. **同次执行的三种输入。** 分别只给被动观测、给与争议工作项直接绑定的独立见证、给同样可信但与该工作项无关的见证，另用丢失/预算控制校验回退。决定性见证的合法作用域须包含发起者、尝试及效果之间需要区分的绑定。基线共享同一输入及效果锚点，也获得同一额外见证。分别对照 PID/时间、资源标签传播、类型化单路径、简单约束求解及一条验证后直接按 ID 关联的强基线。
3. **先过机制门。** 观测等价时保留真实请求者在候选中并明确未决。加入有效见证后，授权与未授权两侧都须正确归属，并生成第三方可核验的排他理由。无关见证不应改变唯一性。缺失且无法恢复的历史见证必须暴露出来。出现错误唯一即记录失败并返查，不能用更多场景掩盖。此阶段只验证机制。
4. **达到性能与泛化才扩样。** 固定规则、假设范围、证据预算、主要指标及停止条件，按任务家族和运行时留出。计候选真值覆盖与集合大小、唯一覆盖、条件错误唯一率和每运行错误唯一率、证据字节/隐私、端到端 p95/p99 与峰值内存。始终弃权的条件错误率标为不可估计。固定风险比较唯一覆盖，固定覆盖比较错误归属和成本。通过后再测有限规模的实际调查任务用时。若绑定法覆盖相当而成本更低，采用简单法；若两条成熟路径均无法取得可区分见证，把成果限定为观测边界与负结果。 [现有实验协议与退出条件](../01_唯一科研路线与实现裁决.md#L129)

**经费顺序**：先用已有语料和受控本地配对验证两边的结果，再投入少量成熟 harness 的真实采集，最后才扩独立家族与规模。暂停 PBC 权重迭代、未验证运行时的大范围适配、Observer 多模型投票，以及靠新增术语扩写贡献。决定性见证查询已见于科研路线中的 DSDE，只有证明相对固定见证及成本对照的效用后才有独立投入理由。 [DSDE 与淘汰条件](../01_唯一科研路线与实现裁决.md#L141)

## 一手文献裁决

**建议退出以 PBC 计数与检测分数为首要贡献的论文叙事。** 仓库现有审稿回复把 PBC 定位为辅助证据，明确当前分层分析仍无法排除任务复杂度混杂。这一材料支持论文重心调整。PBC 边与其他运行证据仍可用于定义具体的调查问题。新主线也已有明确先例：局部观测下的兼容根因集合是模型诊断的标准对象，保持诊断的最小观测已有正式定义，跨谱系 Agent 语义溯源已由 AgentLoupe 实现。顶级系统路线仍是待验证假说，取决于能否在真实系统里以可接受的代价取得、验证并利用能排除竞争解释的证据。 [仓库审稿回复 R2.2](../paper/REVIEW-RESPONSE-EVIDENCE-2026-10-26.md#L35) · [Grastien 等 §3.1](https://arxiv.org/html/2309.16180#S3.SS1) · [Christopher §3.2.4](https://openresearch-repository.anu.edu.au/server/api/core/bitstreams/11a1dec6-a5e5-4d22-9af7-1e2fa6a5c06c/content) · [AgentLoupe §3.3](https://arxiv.org/html/2610.23233v1#S3.SS3)

### 八项最接近的公开工作

| 工作与证据 | 已经做到什么 | 对本项目主张的影响 |
|---|---|---|
| **Grastien、Haslum、Thiébaux，A More General Theory of Diagnosis from First Principles**（2023，作者全文） | §3.1 定义 1 在给定系统模型、局部观测谓词、行为到假设的映射后，返回全部与模型和观测兼容的诊断假设。§3.4 引理 1 表明完整候选集合的投影等于相同模型上的粗粒度诊断。 | 与「在兼容执行上投影角色或根因」逐项对应。区分点要落在黑盒、高并发 Agent 的可观测模型能如何构造和验证。 [定义 1](https://arxiv.org/html/2309.16180#S3.SS1) · [引理 1](https://arxiv.org/html/2309.16180#S3.SS4) |
| **Christopher，Critical Observations for Model-Based Diagnosis**（2019，ANU 作者论文全文，源自 CDC 2014 研究线） | §3.2.4 定义 35、36 给出保持原最小诊断的充分子观测，并把无严格充分子观测者称为 critical。定理的对象是已经记录的观测，最小性相对于抽象偏序。 | 若完整观测给出唯一诊断，用删减后的证据仍保留唯一诊断，和该定义同构。对在线系统，另有取证可达性、完整性与代价问题。 [博士论文 pp. 42–43](https://openresearch-repository.anu.edu.au/server/api/core/bitstreams/11a1dec6-a5e5-4d22-9af7-1e2fa6a5c06c/content) · [CDC 2014 官方条目](https://openresearch-repository.anu.edu.au/items/abd73728-761b-4dce-bed7-6f5fa254b1a8) |
| **AgentSight**（PACMI 2025，作者全文） | §3.3、§4.2 用 eBPF 捕获 TLS 明文和系统事件，按进程谱系、时间邻近和参数匹配关联意图与动作，随后用 Observer LLM 分析。§5 报告安全、重试循环与多 Agent 协调案例。 | 零应用插桩、多信号跨进程关联、从意图追到 OS 效果和 LLM 解读均有直接先例。其时间与参数匹配可作同信息的启发式基线。 [全文](https://arxiv.org/html/2508.02736v1#S3.SS3) · [ACM DOI](https://doi.org/10.1145/3766882.3767169) |
| **AgentLoupe**（PACMI 2026，作者全文） | §3.2–3.4 将 TLS 交互标记为 `chain_id`，通过进程、inode 和 socket 的 BPF map 传播，演示跨进程谱系、延迟和跨会话归因。§5 明列过传播和漏传播的误差率尚未量化。 | 仅跨谱系、跨会话、资源传递或持久标记均不足以区分。可比较单标签传播在资源竞争时的效果，以及有身份和版本约束的证据是否能排除其他解释。 [机制](https://arxiv.org/html/2610.23233v1#S3.SS3) · [未解决问题](https://arxiv.org/html/2610.23233v1#S5) |
| **CamFlow，Practical Whole-System Provenance Capture**（SoCC 2017，作者全文） | §3–5 使用 LSM、NetFilter 和内核对象状态版本构建溯源，支持跨主机、选择性采集及应用级补充。共享内存流采用保守近似，选择性采集会失去完整性保证。 | OS 溯源、资源版本、应用与系统图融合、按用途捕获均有成熟先例。需验证连接到具体 Agent 操作与授权版本后，哪些缺口会保留竞争解释。 [数据模型](https://arxiv.org/html/1711.05296#S3) · [采集范围](https://arxiv.org/html/1711.05296#S5) |
| **TraceWeaver**（SIGCOMM 2024，作者 PDF） | §4 依调用图、时序和 span 约束形成可行绑定候选，使用统计分数和批内约束选择近似最优映射。§6 评估 Top-K 命中与服务级置信分。 | 零应用改动的跨服务绑定及候选搜索已经成熟。可比较相同观测下的排序绑定，与逐角色保留竞争解释、给出独立可验证排他证据的效果。 [作者 PDF §4、§6](https://sachin.cs.illinois.edu/papers/traceweaver-ashok-sigcomm24.pdf) |
| **TraceElephant，Seeing the Whole Elephant**（2026，作者预印本） | §2、§4 定义决定性失败步骤，比较 220 条失败实例中的完整应用轨迹与去除输入和元数据的条件。动态方法先提出候选归因，再以局部重执行和反事实检查验证，最终报告 Agent 与步骤的点归因准确率。 | 「缺字段会造成 Agent RCA 歧义」和「额外信息或重放能改善归因」已有直接实验。可进一步验证外部 OS 副作用和同一历史执行的排他见证，并单独测候选集合覆盖与误唯一。 [任务定义](https://arxiv.org/html/2604.22708v1#S2) · [评估](https://arxiv.org/html/2604.22708v1#S4) |
| **JustDiag!**（2026，作者预印本） | §3 显式维护支持与反驳证据、竞争假设、缺失判别证据、下一项检查以及搁置或继续取证等状态。§4.5 图 4 展示如何在缺少可排除最近竞争解释的证据时搁置结案。作者将其图定义为可审查过程记录，评价采用数据中心事故的银标准参考和 LLM 裁判。 | 「竞争解释 + 不确定性 + 下一条判别证据」已有运行事故 RCA 先例。可能的区别是可独立验证、对声明范围内所有相容执行成立的证书。 [机制与终止语义](https://arxiv.org/html/2606.19407v1#S3) · [案例](https://arxiv.org/html/2606.19407v1#S4.SS5) |

### 同构与可能区分

令 `M` 为范围内允许的完整执行，`O(x)` 为采集器对执行 `x` 的观测，`r(x)` 为指定角色或根因。给定实际观测 `o`，候选是 `R(o) = {r(x) | x ∈ M 且 O(x) = o}`。这就是 Grastien 等定义 1 取 `o(x) ≡ [O(x) = o]`、`hypo(x) = r(x)` 的实例。任一决定性见证 `w` 必须与同一次执行相容，使加入 `w` 后的候选非空且在所声明的目标角色上只剩一个值。若基础观测与完整诊断均固定，已记录证据的最小子集与 Christopher 的 critical observation 对应，前提是采用相同的诊断算子或对目标角色的投影。还应区分「已取得且足以排除」与「可申请采集、结果尚未知」，后者对应下一项检查，可能需要多个结果才能排除。 [模型诊断 §3.1、§3.4](https://arxiv.org/html/2309.16180#S3.SS1) · [充分性与临界性](https://openresearch-repository.anu.edu.au/server/api/core/bitstreams/11a1dec6-a5e5-4d22-9af7-1e2fa6a5c06c/content) · [JustDiag §3.3](https://arxiv.org/html/2606.19407v1#S3.SS3)

**可证伪的系统假说。** 在共享 worker、异步重试或资源版本交接中，低成本事件流可能让不同逻辑请求者产生相同观测，即使 OS 执行者明确。在一类可识别的边界上，绑定到具体 work item、实际 dispatch 或消费版本的独立记录，可能以更小的采集代价排掉错误请求者。在模型或覆盖未知时应保留不确定性。仓库 v2 稿描述的「切片中存在至少一条 attested 见证」是输入来源约束。要把它升级为决定性见证，还须证明它对目标角色有效，并逐个排除或整体否证其他相容赋值。仓库现有受控竞争候选结果展示歧义下的弃权，稿件也报告见证门控令一批样本的唯一覆盖降为零。这两项证据支持保守行为，尚缺有真值的、同次执行上证据增量带来的正确唯一率。 [v2 稿算法](../paper/v2/system-paper-v2.md#L248) · [v2 稿见证门控与覆盖](../paper/v2/system-paper-v2.md#L510) · [受控竞争候选报告](2026-11-21-g4-discriminability-report.md#L49)

**顶级系统论文成立的条件。** 对同一次真实运行做证据遮蔽与恢复，另造基础观测相同而真值不同的运行对，报告移除见证后是否确实失去可识别性、恢复后能否排除所有竞争者，以及始终无法补证的比例。候选全集须对声明范围保守，预算剪枝、采集间隙或未建模通道须留下开放候选或弃权。用同信息的启发式、资源标签传播、简单约束求解作为对照，测真值覆盖、错误唯一率、唯一覆盖率、证据字节与延迟。在固定覆盖下比较错误唯一率，在固定风险下比较采集成本。若只提升候选排序、总以弃权避错，或收益全部来自全量轨迹，这条路线目前仍是既有诊断方法的 Agent 应用。 [数字与机制对照来源：TraceWeaver](https://sachin.cs.illinois.edu/papers/traceweaver-ashok-sigcomm24.pdf) · [AgentLoupe](https://arxiv.org/html/2610.23233v1#S5) · [TraceElephant](https://arxiv.org/html/2604.22708v1#S4)

本节核查了上述八项公开一手工作与指定仓库文档。与先行系统的端到端复现及对照属于后续实验。对仍可区分之处的判断限于已核查范围。

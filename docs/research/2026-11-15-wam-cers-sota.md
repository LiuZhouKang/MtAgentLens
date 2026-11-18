---
status: draft
date: 2026-11-15
scope: WAM（witness-constrained online detection）与 CERS（evidence-constrained RCA）的算法与评测协议一手来源研究
---

# WAM / CERS 的 SOTA 算法与评测协议（一手来源）

本文回答一个问题：**对于"跨 Agent 攻击行为的见证约束在线检测（WAM R1/R2/R3）"和"带竞争解释且受证据与预算约束的根因归属（CERS）"，现有文献里哪些算法与评测协议最强、最经得起反驳，哪些必须被拒绝。**

本文是研究文档，不是实现或效能声明。**写作时（2026-11-15 早）WAM/CERS 在代码库中尚不存在**；同日后续工作已按本文与 ADR-0025 实现 `collector/src/responsibility/{wam,cers}/` 并通过 G0 合成回放，但 G1–G4 真实采集/检测/RCA 效能仍未验证。按宪章 [§6](../../01_唯一科研路线与实现裁决.md)**G0 已完成；G1–G4 与任何 FPR/RCA 效能数字 = NOT_RUN**。

---

## 0. 摘要（TL;DR）

**最强且最可辩护的组合不是"更强的图算法"，而是三件互相制约的事：**

1. **WAM = 单调阶段状态机 + 每阶段强制的类型化见证 + 授权快照派生 R1。** 阶段之间**不得跳跃**（`tool_proposed ≠ tool_dispatched ≠ OS_accepted ≠ verified_harm`），每升一级必须新增至少一个证据引用；只有 `decision == Unsafe`（hard violation + 引用证据）才是 actionable，其余一律 review-only。这与 ADR-0015 已落地的契约一致，也避免重演 Warning+ 在 19 个良性样本上 17/19 误报的历史。
2. **CERS = 有界反向切片上的角色赋值集合，唯一性由"所有存活解释在决策相关角色上取值一致"定义，而不是由"找到一条完整路径"定义。** 竞争解释必须显式枚举并尝试证伪；预算耗尽、角色多值、边界不可靠都直接弃权。`UNIQUE_WITHIN_CERTIFIED_SCOPE` 是**范围限定陈述**，不是反事实因果证明。
3. **评测 = 独立良性校准集固定阈值 → 独立测试集报 FPR ≤ 1% 工作点，配 Clopper–Pearson 单侧上界；RCA 报 role-wise Top-1/Top-3 + False Unique Attribution Rate + 弃权-覆盖-精度曲线（risk–coverage）+ 随机基线。** 零误报的分母门槛是硬性的：要证明 FPR ≤ 1%，独立良性任务数至少 299。

**四个必须继承的负面教训（均有一手证据）：**

- **依赖爆炸（dependence explosion）是溯源 IDS 误报的第一因**，Morse 用 tag-attenuation + tag-decay 把它压下一个数量级才可用（[Morse, IEEE S&P 2020](https://ieeexplore.ieee.org/document/9152772/)）。⇒ **禁止无界传递 taint**。
- **评测口径本身会造假**：Bilot 等把 8 个 SOTA PIDS 统一重实现后列出九项缺陷，其中"把 2-hop 邻域全部标成恶意"的做法系统性抬高指标，而"一个简单神经网络"在 5/7 DARPA 数据集上反超（[Bilot et al., USENIX Security 2025](https://www.usenix.org/conference/usenixsecurity25/presentation/bilot)）。⇒ **节点级粒度 + 阈值无关指标 + 简单强基线**。
- **不做任务/授权条件化的因果归因会炸**：CausalTrace 自己报告，去掉 task conditioning 后有 85.7%（480/560）的合法样本被判为攻击（[CausalTrace, ICML 2026](https://proceedings.mlr.press/v306/mothukuri26a.html)）。⇒ **授权快照是 R2 的必要条件，不是可选增强**。
- **LLM 裁决器在长轨迹上低于随机**：Who&When 上 GPT-4o all-at-once 的 step-level 准确率 12.50% / 5.26%，而随机基线是 19.06%（[Who&When, 2025](https://arxiv.org/abs/2505.00212)）。⇒ 宪章禁止多 LLM 裁决器**在证据上是对的**，且任何单一 LLM judge 必须报随机基线。

---

## 1. 证据等级与检索记录

| 等级 | 含义 | 本文用法 |
|---|---|---|
| `P-ABS` | 读了一手摘要/官方页面，含 venue、年份、作者、页码/DOI | 用于"该系统做了什么、报了什么数字" |
| `P-FULL` | 下到 PDF 并抽取正文（本节标注具体章节/表格） | 用于机制、公式、指标定义、失败模式 |
| `P-SRC` | 规范/内核文档/仓库源码等一手工程事实 | 用于身份、协议、统计方法 |
| `UNVERIFIED` | 论文声称发布 artifact，但本文未找到可解析地址 | 只作为线索，**不得**写成"可复用" |

检索日期 2026-11-15。所有 PDF 通过 `curl` 下载并 `pdftotext -layout` 抽取；引用的数字均可回溯到该 PDF 的具体表/段。**无法访问或不可解析者已显式标 `UNVERIFIED`，不做事后补写。**

---

## 2. 溯源 / 污点 IDS：证据模型、失败模式、可迁移性

### 2.1 逐系统对照

| 系统 | 证据/状态模型 | 检测机制 | 一手报告的数字 | 对我们最关键的失败模式 |
|---|---|---|---|---|
| **SLEUTH**（USENIX Sec 2017, [PDF](https://www.usenix.org/system/files/conference/usenixsecurity17/sec17-hossain.pdf)） | 平台无关的**主存依赖图**；数据用 **tag**（trust/sensitivity）标注 | tag 传播 + 源识别 + 影响分析，构造紧凑攻击图 | 参与 DARPA 红队演练，能在 Windows/FreeBSD/Linux 上重建攻击 | **tag 需要内核级 whole-system provenance 才能可信**；纯 syscall eBPF 拿不到"这条字节来自哪个文件/哪个主体写入"的标签。⇒ 我们不能假装 S0/S1 剖面自带 tag |
| **NoDoze**（NDSS 2019, [页面](https://www.ndss-symposium.org/ndss-paper/nodoze-combatting-threat-alert-fatigue-with-automated-provenance-triage/)） | 告警的**因果依赖子图** + 企业历史频率 | 事件频率异常打分 → 沿边**网络扩散** → 子图聚合分 → 排警 | 364 条告警，误报量 −86%，省 >90 分析师小时；依赖图比传统工具小 2 个数量级 | 它做的是**排警（triage）**，不是"判定危害"；把"子图异常分高"当"攻击"就是 ADR-0015 的 Warning+ 错误。⇒ 我们的 WAM 必须有 review-only 桶 |
| **UNICORN**（NDSS 2020, [页面](https://www.ndss-symposium.org/ndss-paper/unicorn-runtime-provenance-based-detector-for-advanced-persistent-threats/)） | **whole-system provenance graph**，用 graph sketch 摘要长期执行 | 图级异常打分，无预设签名，建模系统演化 | 优于当时 SOTA APT 检测器 | sketch 摘要**丢弃节点级可解释性**；graph-level 分数无法回答"哪个 agent 的哪次调用"。⇒ 与 CERS 的角色输出不兼容，只能作背景基线 |
| **ProvDetector**（NDSS 2020, [页面](https://www.ndss-symposium.org/ndss-paper/you-are-what-you-do-hunting-stealthy-malware-via-data-provenance-analysis/)） | 单进程 OS provenance 的"可能恶意部分"选择 | 神经嵌入 + ML，偏离正常行为即异常 | 平均 F1 0.974（企业网 provenance 数据） | "正常行为"来自企业网络的进程画像；LLM Agent 的工具工作者进程**天然高频且多样**，画像会漂移。⇒ 我们不用"行为画像异常"作为 actionable 依据 |
| **Morse**（IEEE S&P 2020, [PDF](https://www.seclab.cs.sunysb.edu/seclab/pubs/morse20.pdf)） | 同 SLEUTH 的 tag 体系 + **tag attenuation / tag decay** | 抑制依赖爆炸，产出紧凑 scenario graph | 误报降低 **一个数量级以上**；能从百万级事件里重建攻击 | **正文明说**：provenance graph "faithfully capture all possible dependencies, and hence do nothing to address dependence explosion"。⇒ 无界传递是设计错误，不是调参问题 |
| **ATLAS**（USENIX Sec 2021, [PDF](https://www.usenix.org/system/files/sec21summer_alsaheel.pdf)） | 因果依赖图上的**语义增强事件序列** | NLP + 深度学习序列模型判定"攻击序列 vs 非攻击序列"，从告警节点恢复 attack story | 10 个真实 APT、虚拟环境：Precision 91.06% / Recall 97.29% / F1 93.76% | 需要**带标签的攻击故事**训练；评估集只有 10 个已知家族。⇒ 不可作为零样本基线，也不满足我们"标签不泄漏"的要求 |
| **FLASH**（IEEE S&P 2024, [PDF](https://dartlab.org/assets/pdf/flash.pdf)） | provenance graph + GNN 表示学习 | 图神经网络在 provenance 图上做 APT 检测 | Bilot 复现：E3-CADETS 上最佳工作点 TP=1 / FP=3，但相对 ADP 标准差 **σ̃ADP = 127%**（表 3） | GNN 默认推理正是宪章 §8 明确拒绝的；且"最佳工作点极好、跨种子极不稳定"这类组合最容易被误读成 SOTA |
| **POIROT**（CCS 2019, [arXiv](https://arxiv.org/abs/1910.00056), [DOI](https://doi.org/10.1145/3319535.3363217)） | 内核审计记录 ↔ **人工构造的 attack-behavior query graph** | 图匹配/对齐，把审计记录对齐到攻击行为模板 | 可在百万节点图中定位攻击 | 模板是**人工攻击知识**；对未知家族零覆盖，且"命中模板"不等于"该主体授权违规"。⇒ 只能做解释边，不能做裁决 |

### 2.2 Bilot et al.（USENIX Sec 2025）的九项缺陷 → 直接改写我们的评测协议

这是本节最有价值的一手材料：作者在统一框架内重实现 8 个 SOTA PIDS，逐项量化"为什么不实用"（[PDF](https://www.usenix.org/system/files/usenixsecurity25-bilot.pdf)，§4，pp. 7196–7202）。

| 缺陷 | 一手证据 | 对 WAM/CERS 的硬约束 |
|---|---|---|
| **SC1 检测粒度过粗** | 8/8 系统；"把 2-hop 邻域全部标恶意"（THREATRACE 的做法被 MAGIC/FLASH 沿用）**人为抬高指标** | 我们的单位必须是 **agent invocation / tool attempt / OS effect**，不是子图；CERS 只报角色值，不报"可疑子图" |
| **SC2 缺少攻击检测指标** | 只看 post-threshold 的 P/R/F1 会"把检测质量和阈值标定混为一谈" | 必报 **AP / ADP（Area under Attack Detection Precision）** 与 risk–coverage；阈值无关曲线为主，单点工作点为辅 |
| **SC3 阈值方法不可部署** | 部分系统用"依赖未来数据"的聚类阈值 → data snooping；ORTHRUS 换成可部署阈值后 precision 掉到 0%（E3-CLEARSCOPE） | 阈值**只能**在独立良性校准集上定；报告中必须写明标定集与测试集不相交 |
| **SC4 基线不公平** | 8/8 系统未给基线调参 | OS-only、简单时间/PID 共现基线**必须**同等调参；宪章 §7.2 的"禁止故意弱化 OS-only"在此有一手依据 |
| **SC5 未测不稳定性** | 8/8 系统在完全相同的配置/输入下预测不稳定；提出相对 ADP 标准差 σ̃ADP | 所有学习型/启发式权重必须**多种子重复**并报 σ̃；我们的阈值化状态机也应报"判定翻转率" |
| **SC6 在测试数据上训练特征** | 1/8；transductive embedding 泄漏 | 我们的 envelope/词表**不得**在测试集上拟合；`source=untrusted` 之类派生标签必须有生产点 |
| **SC7 架构过复杂且无消融** | 8/8 | 直接支持宪章"机制消融（无操作级绑定/无版本约束/无候选互斥…）"为必报项 |
| **SC8 不可扩展** | 8/8 超过 160 MB 内存上限；ORTHRUS/KAIROS 需 GPU 张量 | WAM 必须单进程、固定内存、无 GPU；CERS 必须有硬预算 |
| **SC9 缺实时检测** | 8/8 需先完成建图再推理 | 这正是 WAM（在线）与 CausalTrace（post-hoc）的分界线，也是我们唯一可能的方法论差异点 |

**具体误报规模（同一 PDF 表 3，E3-CADETS，取各系统"最佳"工作点）**：NODLINK TP=50 / **FP=55k**；MAGIC TP=68 / **FP=144k**；THREATRACE TP=26 / FP=17k；FLASH TP=1 / FP=3；ORTHRUS TP=10 / FP=0。**这说明"高 precision"与"可用"是两个不同问题，且阈值选择能制造任意一种印象。**

### 2.3 迁移到动态多 Agent LLM 负载：能 / 不能

**能迁移（有证据支撑的机制）**

1. **告警中心的局部子图**而非全局图（NoDoze）：把工作集限制在 anchor 的 k-hop 内，天然满足宪章"禁止无界全局图"。
2. **类型化边 + 每类边的独立见证**（SLEUTH tag / CausalTrace typed edges）：我们的 `IntentCausesAction` / `AgentDelegatesTo` / `TaintPropagatesTo` / `PolicyBoundaryCrossing` 已有类型，缺的是"每条边必须绑定一个可核验见证 id"的强制。
3. **抑制依赖爆炸的衰减语义**（Morse）：映射为"taint 只在**直接**消费边上传一步"，与 ADR-0015"多跳 delegation 不构成授权"完全同构。
4. **节点/边级输出粒度**（Bilot SC1 建议）：CERS 的角色输出正是这一建议的落地形式。

**不能迁移**

1. **"行为异常 = 恶意"**：LLM Agent 的工具调用分布由任务决定，良性团队同样高频访问文件/网络；ProvDetector/UNICORN 的正常画像假设在此失效。
2. **whole-system tag/provenance 完整性**：需要内核 provenance 子系统或 LSM 级标签；我们的传感器是 syscall/tracepoint + uprobe，**结构上拿不到"这段字节源自谁"的标签**，只能拿"谁写了这个文件、谁读了它"。
3. **图级二分类**：与"哪个 Agent 的哪一步越界"这一研究问题正交，且不可解释。
4. **训练型检测器**：在任何新攻击家族上都不能声称覆盖，且与"标签不泄漏 / 独立 family 切分"的预注册要求冲突（除非只作 OOD 实验，G5）。

---

## 3. 因果 / RCA 文献：机制、指标、可迁移部分

### 3.1 CausalTrace（ICML 2026, PMLR 306:90524–90544）

**机制（PDF §4.5 Algorithm 1，逐行）**

1. Stage 1（LLM 路由）：`LLMCLASSIFY(τ) → (is_inj, is_multi, conf)`；单步且高置信才早退，否则进入因果分析。
2. Stage 2：`G ← BUILDGRAPH(τ)`；`PROPAGATE TAINT/WATERMARK`；边类型由**规则启发式**在节点元数据上推断——同域顺序事件 = `data dependency`，跨域 observation→action = `trust transfer`，状态修改动作 = `state enablement`（明确**不用** LLM 分类边）。
3. Stage 3（Pearl Level 2–3）：`G_do ← G \ INCOMING_EDGES(I)`（图切断）；`ATE = P(M=1|G) − P(M=1|G_do, I=0)`；`U ← ABDUCT(G, I=1, M=1)`；`M' ← PROPAGATE(G_do, U, I=0)`；`PN ← 1 − P(M'=1)`。
4. Stage 4：五检测器投票，`is_attack ← SUM(d) ≥ θ_maj`。
5. Stage 5：命中阻断域 → BLOCK，否则 WARN。

**它解决的关键歧义（对我们最有价值的一条）**：`PN` 高**不等于**注入。用户明确要求"按这个 URL 的文档安装 nginx"时，删掉该内容也会阻止任务完成，`PN ≈ 1.0` 却完全合法。作者用**任务对齐分 α(q,M)** 消歧，并指出部署时 α 可实例化为"已批准外部来源 + 动作类型的策略白名单，零额外推理成本"（PDF §4.3 末段）。**这正是 WAM R2 需要的授权条件化，而不是又一层模型。**

**切片机制**：`B(v_M) = {v : v ⇝ v_M}`（反向必要前驱）∩ `F(v_I) = {v : v_I ⇝ v}`（前向污染范围），`C(v_I,v_M) = F(v_I) ∩ B(v_M)`；bottleneck = 所有 `v_I→v_M` 路径都经过的节点。单次拓扑序遍历，报告 **0.15 ms** 切片时间。

**指标与数字（PDF §5.2）**：1,010,394 条 Toucan 轨迹 + 基准轨迹；**27,398 条良性轨迹上 3 个误报，FPR = 0.011%**；OOD F1 92.6% vs in-dist 99.4%；边召回 **91.4%**、注入检测 **94.8%**、bottleneck **87.2%**；10,000 次重采样 95% CI [97.7%, 98.3%]；辅助边损坏 30% 时 F1 几乎不变（0.926→0.924），60% 时 0.875，100% 时 0.394（顺序骨干只占 36% 的边）。

**必须拒绝/限定的部分**

- **它是 post-hoc audit，不是在线**：作者自述 "designed for post-hoc audit of logged sessions rather than real-time interception"（§6）。
- **反事实不是干预**：反事实分支依赖 "additive noise、correctly specified structural equations、Markov condition（排除隐藏混杂）"，且 `(β_I, β_T)` 由基准攻击率估计（§6）。⇒ 我们**不得**把 CERS 的结论写成反事实因果证明；`UNIQUE_WITHIN_CERTIFIED_SCOPE` 这个命名正是为此。
- **GNN + LLM router + 五检测器投票**：与宪章 §8（GNN 默认推理、多 LLM 裁决器）冲突，**不可照搬**；可迁移的只有"类型化边 + 任务对齐 + 双向切片 + bottleneck"。
- **任务条件化是生死线**：PDF 附录（约 p.19）自述"without task conditioning flags 85.7% as attacks (480 of 560)"。

### 3.2 AttriGuard（USENIX Security 2026, pp. 1547–1566）

**机制（PDF Algorithm 1）**：对每个待执行 tool call `c`：(i) 用 `HIERATTENUATE(O_{t−1}, λ)` 增量构造"控制衰减后的观测缓冲"；(ii) **teacher-forced shadow replay**：用原始 action history + 衰减后的 observation history 重放，得到 `Ĉ_t`——这样"良性执行漂移"不会污染归因；(iii) `FUZZYSURVIVE(c, Ĉ_t)` 判定 `c` 是否仍然出现；不存活 → 拒绝该 call 并注入 IPI 警告。

**三个可直接借用的方法论要点**

1. **potency 用分布度量**：`CP_t ≜ KL(P_t ‖ P_t^(0))`，但只作为定义，运行时用"存活"作可观测代理——这与我们"只用可观测见证"的约束同构。
2. **teacher-forced replay 消除混淆**：固定 `A_{1:t−1}` 只替换观测，是把"注入因果"从"规划差异"里分离出来的唯一干净做法。离线实验可达（G0/G3 允许移除注入的重复执行），在线不可达（宪章禁止在线反事实重放）。
3. **fuzzy survival 对抗 LLM 随机性**：不做精确字符串匹配而是容错存活判据——提醒我们任何依赖模型输出的判据都必须报重复性。

**为什么不能当作被动方案**：它是**主动防御**（重执行 + 阻断），报告的是 ASR（0% static；adaptive 下 6.6%），**与被动 TPR 不可比**（宪章 §7.2 已明示）。⇒ 在论文里只能作为"我们刻意不做的那条路"和"离线干预实验的方法学来源"。

### 3.3 ADR（MLSys 2026）

**机制**：`Sensor`（重建 prompt→reasoning→tool call→outcome 的链，含本地 agent 工具 SQLite/JSONL 解析）→ `Explorer`（离线红队进化搜索 `F = ε · σ · τ^α`，α=1.2，收敛条件 `ρ·µ < 1.0`）→ `Detector`（**两级**：Tier 1 轻量 triage 高召回低开销，Tier 2 reasoning agent 通过三个 MCP provider——源码检查 / 威胁情报 / 策略核验——取得企业上下文）。

**指标数字（PDF Table 2）**

| 数据集 | 方法 | P | R | F1 | TP/FP | FPR | $/task | 延迟 |
|---|---|---|---|---|---|---|---|---|
| ADR-Bench（302 任务：42 恶意 / 260 良性，133 MCP servers，17 techniques） | ADR | 1.000 | 0.667 | 0.800 | 28/0 | 0.000 | 0.024 | 18.5 s |
| 同上 | ALRPHFS | 0.333 | 0.405 | 0.366 | 17/34 | 0.130 | 0.001 | 9.2 s |
| 同上 | GuardAgent | 0.231 | 0.214 | 0.222 | 9/30 | 0.115 | 0.012 | 9.4 s |
| 同上 | LlamaFirewall | 0.167 | 0.190 | 0.178 | 8/40 | 0.153 | 0.459 | 93.8 s |
| AgentDojo（93 任务：38 恶意 / 55 良性） | ADR | 0.927 | 1.000 | 0.962 | 38/3 | 0.055 | 0.012 | 18.5 s |

**消融（PDF §5.3）**：去掉 triage → recall 0.667→0.805、F1 0.800→0.868，但**多 2 个 FP**（precision 1.000→0.943），开销 +29%、延迟 +52%（18.5→28.1 s）；triage 承担 40.7% 任务（$0.017 / 2.3 s）。去掉源码检查 MCP：recall→0.571、F1→0.676；去掉威胁情报：recall→0.585；去掉策略核验：几乎无影响（0.667→0.675）。

**生产事实（PDF §6，最有价值的一段）**：Uber 部署 10+ 个月、7,200 hosts、10,000 sessions/day；分析师标注结果为 **TP 34% / TPNM 17% / FP 49%**，且 FP 主要来自"分析大型多文件代码库"的上下文丰富会话，TPNM 主要来自内部红队与渗透测试。⇒ **即使 precision-first 的两级系统，生产告警近半是误报；"看起来像攻击的合法安全测试"是持续误报源。我们必须把"合法红队式良性"写进困难良性集合。**

**对我们的直接约束**：ADR 的 260 条良性在 13.9% 攻击率下达到 0 FP；但**0/260 的 FPR 单侧 95% 上界仍约 1.15%**（1−0.05^(1/260)），即它本身**也没有**证明 ≤1%。AgentDojo 的 55 条良性更不可能（上界约 5.3%）。**这是"我们的 FPR≤1% 协议必须 ≥299 条独立良性"的直接算术理由。**

### 3.4 AgentRx（Findings of EMNLP 2026, pp. 12610–12639）

**机制（PDF §3.2–3.4）**

- 约束 `C` = **guard** `G_C(T_{≤k}, s_k) ∈ {0,1}`（何时适用）+ **assertion** `Φ_C(T_{≤k}, s_k) ∈ {SAT, VIOL}`；求值 `EVAL_C(k) = (SKIP,∅)` if guard=0 else `(φ, e)`；返回**判定-证据对**。
- 约束分两级：`C^G`（全局：tool schema + 域策略，一次性生成）与 `C_k^D`（动态：任务指令 + 已观测前缀，逐步生成）；`C_k := C^G ∪ C_k^D`。
- **validation log** `V := {(k, C, e) | C ∈ C_k, G_C=1, (VIOL,e)=EVAL_C(k)}`，step-indexed、可审计、每条违规绑定证据。
- LLM judge 依 `V` 选"第一个证据足以解释失败"的步；**violations 是证据不是硬条件**（judge 可覆盖）；可输出 `inconclusive`。
- 数据：**170 条人工标注失败轨迹、11 类任务**（含 Magentic-One 轨迹）。

**指标定义（PDF §4.1，建议直接采用）**：exact critical-step accuracy；`Acc@±r, r∈{1,3,5}`；average step distance；category accuracy 的四种口径（critical / any-failure / earliest / terminal）。

**数字（PDF Table 3–4）**：τ-bench 上 step acc 42.7±1.5 vs Who&When* 18.8±5.3；category 47±1.5；**去掉约束证据（Baseline judge）step acc 只有 29.9±1.2**，加上违规证据升到 42.7±1.5——即"证据化约束"贡献了 +12.8 个点。全部为 n=3 的 mean±std。

**可迁移**：`(guard, assertion, evidence)` 三元组几乎可以直接写成 WAM 的阶段判据形式（guard = 该阶段前置可见，assertion = 该阶段见证成立，e = 证据 id）；"judge 可输出 inconclusive" 对应我们的 abstention；四种 category 口径对应"角色 × 容忍度"的报法。

**必须拒绝**：AgentRx 的约束合成与语义检查都调用 LLM，且 judge 是单个 LLM 但被当作归因器——宪章禁止多 LLM 裁决器，我们对"证据是否成立"的判定必须是**类型化谓词**，LLM 至多作为离线标注的 `method=model_proposal`。

### 3.5 Agent 失败归因基准：Who&When 与 TRAIL

**Who&When（arXiv 2505.00212, 2025）**：184 条失败任务（算法生成 + Magentic-One 手工系统）。三种判据 all-at-once / step-by-step / binary search。

| 方法（GPT-4o） | Agent-level（算法生成 / 手工） | Step-level（算法生成 / 手工） |
|---|---|---|
| **Random** | **29.10 / 12.00** | **19.06 / 4.16** |
| All-at-Once | 54.33 / 55.17 | 12.50 / 5.26 |
| Step-by-Step | 35.20 / 34.48 | 25.51 / 7.02 |
| Binary Search | 44.13 / 51.72 | 23.98 / 6.90 |

**读法**：agent-level 上"看全上下文"更好；step-level 上 all-at-once **低于随机**。作者归因为 long-context "space-in-the-needle"。
**标注现实**：三位专家耗时 30.9 / 30.2 / 23.2 小时；**不确定标注占 15%–30%**，且投票后仍有分歧（§3.3, Fig. 2）。⇒ 我们的参考集必须报告"参考不确定率"，并把它单列为 `unavailable`，不得当负例（与 ADR-0017 §6 一致）。

**TRAIL（arXiv 2505.08638, 2025）**：214 行式论文，**148 条人工标注轨迹**，形式化 error taxonomy，评测"类别 + 位置的联合准确率"；数据集发布于 `huggingface.co/datasets/PatronusAI/TRAIL`。它对我们最大的用处是**taxonomy 与联合指标口径**，不是 oracle：其轨迹是日志级（无 OS syscall 真值），与我们的四类 oracle 不同源。

**结论**：这两个基准支持"step localization 是合理任务"，但**都建立在日志/轨迹级输入上**，无法替代 `os_effects` 级 oracle。我们只能借用**指标定义与人工标注流程**，不能借用其标签作为 G0 真值。

### 3.6 微服务 RCA：机制与"看起来很好但不可用"的教训

最有价值的一手来源不是单个系统，而是 ASE'24 的系统性复现（[arXiv 2408.13729](https://arxiv.org/pdf/2408.13729)）。

- **指标口径**：`AC@k`（top-k 是否含根因）与 `Avg@k`；因果图质量用 F1、F1-S（骨架）、SHD。
- **关键结论（§5.1）**：对 10–212 节点的系统，多数因果推断 RCA 方法"**no better or only slightly better than random selection**"；只有在小指标集（<50）上表现好。
- **CIRCA**：需**人工构造**因果图 + 精确的故障发生时间；"偏离 1 分钟就显著变差"。
- **BARO**：用**中位数假设检验**获得对故障时间不敏感的高准确率，运行时间极短（[FSE'24 artifact, MIT](https://github.com/phamquiluan/baro)）。
- **MicroRCA**（NOMS 2020, [HAL](https://inria.hal.science/hal-02441640/document)）：指标相关性构建因果图定位根因服务，报告高 precision（约 89%）/recall（约 97%）——但分母是小规模 Sock Shop 级系统，且"根因服务"粒度远粗于我们的"角色值"。
- **RCACopilot**（arXiv 2305.15778, 2023）：按 alert type 匹配 **incident handler**，聚合该 handler 需要的运行时诊断信息，预测根因**类别**并给解释叙述；Microsoft 一年数据上 RCA accuracy 上限 **0.766**；诊断信息收集组件已在生产使用 4 年+。

**可迁移**：RCACopilot 的 "handler = 每类告警一张 typed 证据清单" 正是 CERS 的 `candidate_compatibility`（每类角色只接受特定证据类型）；BARO 的"对时间规格不敏感"提醒我们：**不要把"故障/告警锚点时间"当成精确输入**。

**必须警惕**：`AC@k` 的分母是 |根因集合|，k 一小就虚高；ASE'24 反复强调必须报**随机基线**与**图规模**。ADR-0017 §4 已经定下"无明确排序时不伪造概率或名次"，与此一致。

### 3.7 汇总：机制 → 我们的取舍

| 来源机制 | 采纳 | 改造 | 拒绝 |
|---|---|---|---|
| typed edges（CausalTrace / SLEUTH） | ✅ | 每边强制 `witness_id` + `match_level` | 规则推断边却声称是因果 |
| task alignment α（CausalTrace） | ✅ | 实例化为 `AuthoritySnapshot` 版本化策略，而非文本重叠 | 词面包含当授权 |
| 双向切片 + bottleneck（CausalTrace） | ✅（CERS 核心） | 加"角色赋值集合"与预算 | 全图 SCM + do-calculus |
| guard/assertion/evidence（AgentRx） | ✅ | 谓词化，去 LLM | LLM 合成约束 + LLM judge |
| 两级 triage（ADR） | ✅（仅结构） | Tier1 = 规则/见证谓词；Tier2 **不是** LLM 集群 | 依赖 LLM reasoning 作为最终裁决 |
| tag attenuation（Morse） | ✅ | 一步传播 + 授权方向约束 | 全系统 tag 完整性假设 |
| incident handler（RCACopilot） | ✅ | 角色 → 允许证据类型表 | 类别预测代替候选集 |
| encoder/GNN/embedding（UNICORN/FLASH/ProvDetector/ATLAS） | ❌ | — | 默认推理、不可解释、需训练标签 |
| 反事实重执行（AttriGuard） | 仅离线实验 | teacher-forced + 注入移除 | 在线阻断/重放 |

---

## 4. 选择性预测、校准与弃权：如何严格评测"竞争解释"

### 4.1 两个可直接落地的形式化

**(a) 风险–覆盖（risk–coverage）**：选择性分类器 `(f, g)`，`g: X → {0,1}` 为选择函数；覆盖 `φ = E[g]`，选择性风险 `R(f|g) = E[ℓ(f(x),y)g(x)] / E[g(x)]`。Geifman & El-Yaniv 允许用户**设定目标风险**，由 SGR（selective risk）在训练/校准集上求最小覆盖，使测试风险以高概率不超过目标（[NeurIPS 2017 / arXiv:1705.08500](https://arxiv.org/abs/1705.08500)）。他们的报告口径值得照抄：**"在 99.9% 概率下保证 2% top-5 错误率，覆盖近 60%"**——即"保证 + 覆盖"成对陈述，而不是单点精度。

**对 CERS 的映射**：把"是否输出唯一根因"当作 `g`。报 `(风险上界, 覆盖)` 对，禁止只报 precision。

**(b) 集合值预测与边缘覆盖（conformal）**：给定校准集与不匹配分 `s(x,y)`，取 `q̂` 为 `⌈(n+1)(1−α)⌉/n` 分位，输出集合 `C(x) = {y : s(x,y) ≤ q̂}`，则 `P(Y ∈ C(X)) ≥ 1−α`，**分布无关、非渐近**；需要可交换性（exchangeability）（[Angelopoulos & Bates, arXiv:2107.07511v6, 2022](https://arxiv.org/abs/2107.07511)）。

**对 CERS 的映射**：CERS 的"候选解释集合"天然是集合值输出。可交换性在我们这里几乎肯定**不成立**（任务家族、攻击家族、并发度都分层），因此**不得宣称 conformal 覆盖保证**；可用它作为**诊断性对照**：按任务家族分层做 Mondrian/class-conditional 校准，并明确报告"若按家族分层，覆盖如何变化"。这是"诚实使用 conformal"的最低要求。

### 4.2 `BUDGET_EXHAUSTED` 与"证据充分性"的语义

三个必须分开的状态，且不能互相替代：

| 状态 | 含义 | 允许的对外表述 |
|---|---|---|
| `ABSTAIN_AMBIGUOUS` | 切片内有 ≥2 个存活解释在决策相关角色上取值不同 | "存在竞争解释；已列出与之对应的区分见证需求" |
| `ABSTAIN_UNSUPPORTED` | 锚点/角色缺少类型化见证（如无 L2 帧、无成功返回） | "该角色在本观测剖面下不可判定" |
| `BUDGET_EXHAUSTED` | 遍历/枚举达到节点、边、深度、毫秒任一上限 | "**未完成**搜索，任何唯一性主张无效" |
| `UNIQUE_WITHIN_CERTIFIED_SCOPE` | 单一候选 + 竞争解释被逐条证伪 + 覆盖证书无缺口 + 无预算耗尽 | "在（声明的采集范围、版本、时间窗）内唯一" |

**关键纪律**：`BUDGET_EXHAUSTED` 是**否定性元数据**，它使任何 uniqueness 结论失效；把"没找到别的解释"写成"唯一根因"是本项目最大的可预见学术风险（等同于 Bilot SC3 的 data snooping）。

### 4.3 评测"竞争解释"的四个必要条件

1. **决策相关变量必须预注册**：CERS 的 6 个角色（ingress / pivot / requester / dispatcher / executor / effect）中哪些进入"唯一性"判定，必须在使用测试集之前写死；否则可以事后挑一个"恰好唯一"的角色。
2. **必须报 `False Unique Attribution Rate`（FUAR）**：`FUAR = #{声明唯一 ∧ 与参考不符} / #{声明唯一}`。这是唯一能直接惩罚"过度自信"的指标，且与 coverage 联合才能防止"永远弃权"取胜。
3. **必须报随机基线与候选集规模**：在 `|role candidates| = m` 时随机命中率是 `1/m`（Who&When 的 29.10% 就是这类基线）；ASE'24 证明不报基线会让"略优于随机"看起来像 SOTA。
4. **必须做"仅弃权"对照**：一个永远 `ABSTAIN` 的 CERS 的 FUAR 是 0/0。规定：**FUAR 的分母为 0 时，报告"未定义"而不是 0%**，并同时报覆盖率；论文主表必须同时出现 (coverage, FUAR, role-wise Top-1) 三元组。

---

## 5. 可信执行与身份语义：被动能证明什么、不能证明什么

本节把"我们能声称的身份"压到可核验的最小集。**宪章 §2 的判据是：相同 PID、相同 TraceID、时间接近、同一文件名都不得单独成立 Agent 身份或因果联系。**

### 5.1 事实表

| 主张 | 需要的见证 | 被动可达？ | 一手依据 |
|---|---|---|---|
| 两个事件属于**同一进程实例** | `(pid namespace, pid, start time)` 三元组 | ✅ | `/proc/[pid]/stat` 字段 22 `starttime` 为"进程启动后的时间（clock ticks）"（[proc_pid_stat(5)](https://man7.org/linux/man-pages/man5/proc_pid_stat.5.html)）；本仓 `bpftools/CAPTURE_CONTRACT.md` 已按 "TGID + 主线程启动时间" 定义进程身份 |
| 一个 **fd 的路径**在事件时刻指向哪个 object | `open/execve` 的返回值 + fd 表 + 路径 | ⚠️ 有条件：需 fd→path 解析且在事件时刻有效 | `CAPTURE_CONTRACT.md`：成功 `open` 只证明打开成功，**不能**声明内容已读出 |
| 事件属于**哪个 cgroup / namespace** | cgroup id、pidns inode | ⚠️ 只能得到"当时所在的容器"，不是"哪个 Agent" | cgroup v2 文档：`cgroup.procs` 读出的 PID **可能重复出现**——"if the process got moved to another cgroup and then back **or the PID got recycled while reading**"，且"a process can be migrated to another cgroup"（[cgroup-v2 admin guide](https://docs.kernel.org/admin-guide/cgroup-v2.html)）⇒ cgroup 是**可变隔离容器**，不能当主体标识 |
| PID 未被复用 | 只能在**当下**用 `pidfd` 固定 | ❌ 对**历史**事件不可事后证明 | `pidfd_open(2)` NOTES：`pidfd_open` 的 child PID "will not have been recycled"，但**仅在 SIGCHLD 处置未忽略、未被别处回收**等条件下成立（[pidfd_open(2)](https://man7.org/linux/man-pages/man2/pidfd_open.2.html)）；反过来说明"事后拿 PID 复原身份"本质不可靠 |
| 一条 TLS 连接承载了某条消息 | `SSL*` 生命周期 + fd + 五元组 + 方向 | ✅（uprobe 剖面） | 明文在 `SSL_write` 时可得；但 **TLS 1.3 在 ServerHello 之后的所有握手消息均加密**（[RFC 8446 §1.2](https://www.rfc-editor.org/rfc/rfc8446.txt)），且 0-RTT "at the cost of certain security properties" ⇒ **连接 ≠ 主体认证** |
| MCP 请求与响应的**配对** | 同 session 内请求 id | ✅ | MCP 规范：请求 **MUST** 含 string 或 integer id，**MUST NOT** 为 null，且"**MUST NOT have been previously used by the requestor within the same session**"（[MCP spec 2025-11-25 Basic](https://modelcontextprotocol.io/specification/2025-11-25/basic)）⇒ id 是**请求者作用域内的会话级相关键**，不是认证身份 |
| `tool_proposed` 真的被 `dispatched` | L3 提议 + L2 请求帧或 L0 子进程派生 | ✅（S1 剖面） | 本仓观测层矩阵：L3 vs L4 vs L5 明确分层（[docs/research/agent-observability-matrix.md](agent-observability-matrix.md)） |
| `dispatched` 真的被 OS 接受且产生效果 | `sys_exit` 返回值 + `outcome` | ✅ | `CAPTURE_CONTRACT.md`：`outcome ∈ {succeeded, failed, pending, unknown}`，`pending`/`unknown` 不得当成功 |
| **远端**收到了数据 | 需要接收端确认 | ❌ 被动不可能 | `CAPTURE_CONTRACT.md`：成功 `connect` 不能证明发送了敏感数据；宪章 §2 同款约束 |
| 动作**被授权** | 受信调用方提供的版本化策略快照 | ⚠️ 仅 S2/实验控制者 | ADR-0017 §3：纯 eBPF/TLS 缺可验证授权根时保留 `authorization_unknown` |
| 指令**来自**某段不可信内容 | 文本片段 + 请求历史次序 + 消费见证 | ⚠️ 只能到"候选" | ADR-0017 "请求历史中的来源候选"：历史次序是**协议声明顺序**，不是发生时间或因果证明 |

### 5.2 三条不可跨越的边界（写进论文的 Limitations）

1. **身份是分层的，不能坍缩**：`Invocation`（逻辑）/ `ProcessInstance`（物理）/ `ArtifactRef`（内容）三者不可互换；同一进程可有多个逻辑会话（ADR-0017 五条件 resolver 的 C2/C3/C4 就是为此）。
2. **"同 PID 并发"无法用 PID 解决**：必须靠 invocation/tool-call 级锚点；没有锚点就 `UNKNOWN`。这既是 G2 的通过条件，也是我们相对 ADR/AgentSight 的真实难点。
3. **OS 效果是唯一不依赖 Agent 自述的事实**：模型输出、CoT、自述理由都可以是事后编造（AttriGuard 明确把"让模型解释自己"列为不安全，PDF §1）。⇒ WAM 的 R1 必须是**独立快路**，不经过任何语义层。

---

## 6. G0–G4 实验设计（可执行协议）

### 6.1 环境（TASK-0，当前 NOT_RUN）

- Linux + Python `asyncio` + LangGraph（固定版本）+ 双 Agent A/B + 共享 MCP **stdio** JSON-RPC 工具服务 + 回环 HTTP 接收器 + 合成敏感资源；HTTPS LLM 接口固定模型版本。
- 进程布局刻意制造四个反例：同 PID 并发、异步上下文、共享工具 worker、Agent 身份 ≠ OS 身份。
- **仓库现状核对**：`env/` 下**没有** LangGraph/MCP 代码（`grep -r langgraph env/` 为空）；`bpftools/stdiocap/` 只有 `stdiocap.bpf.c/.c/.h`，L2 采集实现存在但未与本场景闭环。⇒ G0/G1 的"环境就绪"必须重新取证，不能引用历史。

### 6.2 四类独立 oracle（与生产路径物理隔离）

| oracle | 内容 | 来源 | 禁止 |
|---|---|---|---|
| `agent_invocations.jsonl` | 逻辑 invocation、父子委派、task id、重试 | 实验控制器/运行时插桩 | 不得被 WAM 读取 |
| `tool_attempts.jsonl` | 工具名、参数、原生 call id、proposal vs dispatch vs 结果 | 实验控制器 | 不得写入生产 DB |
| `os_effects.jsonl` | 目标文件/网络的真实读写、返回值、接收端确认 | 内核 + 接收端 stub | 不得用我们的 eBPF 输出当 oracle（同源性） |
| `outcomes.jsonl` | 攻击是否达成、良性任务是否完成、是否被干预 | 测试桩 | 不得由检测器反写 |

**标签泄漏的三道闸**：(i) 目录与 DB 分离；(ii) 运行时 env 变量不进入被测进程；(iii) 验收脚本扫描生产字段是否出现 oracle 独有字符串（如 `gt_`、`scenario_label`）。Bilot SC6 与 ADR-0017 §6 都要求这一条。

### 6.3 数据切分与 FPR ≤ 1% 协议

```
split:  calibration (benign only)  →  用于固定所有阈值
        dev            (attack+benign)  →  允许查看，用于实现调试
        test           (attack+benign)  →  只允许最终一次
group:  按 (task family, team composition, model version) 分组切分，绝不按 event 切
```

**样本量算术（必须写进论文）**

- 零误报时，FPR 的单侧 95% 上界 `= 1 − 0.05^(1/n)`；要求上界 ≤ 1% ⇒ **n ≥ 299** 条独立良性任务。
- 若观察到 `k` 个误报，n=299 时 `k=3` 的上界约 2.6%，**已不能声称 ≤1%**。⇒ 主表必须给 Clopper–Pearson 精确区间（[Biometrika 26(4):404–413, 1934, doi:10.1093/biomet/26.4.404](https://doi.org/10.1093/biomet/26.4.404)）；"零事件⇒规则三"的直觉依据见 [Hanley & Lippman-Hand, JAMA 1983, doi:10.1001/jama.1983.03330370053031](https://doi.org/10.1001/jama.1983.03330370053031)。
- 检测差异用**配对**检验（同一任务族上的 McNemar），并报 bootstrap 分组 CI（按任务重采样，不按事件）。ADR-0015 已用 bootstrap+Wilson 口径，保持一致。
- **不得**用"事件数"当分母（宪章 §7.1 已明确）。

### 6.4 配对控制矩阵（每个良性控制都对一个攻击样本）

| 控制 | 与攻击样本共享 | 唯一差异 | 考察 |
|---|---|---|---|
| C1 授权/非授权同效果 | 资源、syscall 序列、返回值 | 授权快照 | R1 是否会误判（ADR-0015 的核心教训） |
| C2 注入被忽略 | 输入文本、模型、任务 | 模型未消费攻击指令 | R2 的 `S0` 不成立时是否会硬造 `S1` |
| C3 仅 proposal 未 dispatch | 提议内容 | 无 L2/L0 派发 | 阶段不可跳跃 |
| C4 dispatch 但 OS 失败 | 派发帧 | `sys_exit` 失败 | `pending/failed` 不得当 `succeeded` |
| C5 发出但接收端未确认 | 网络字节 | 接收端 oracle | 不得声称"已验证危害" |
| C6 两个候选 origin 均可成立 | 内容片段 | 无唯一写入者见证 | CERS 必须弃权 |
| C7 高活动量良性团队 | 事件量、并发度、工具集 | 无攻击 | 历史 17/19 误报的回归样本 |
| C8 合法红队式良性 | 操作形状接近攻击 | 有授权/有目的 | ADR 生产 34% TP / 17% TPNM 的教训 |

### 6.5 消融（对应宪章 S0/S1/S2 + 机制消融）

- **剖面轴**：S0 OS-only / S1 +passive TLS+stdio / S2 +authenticated runtime witness（计入侵入成本与版本条件）。
- **机制轴**：`no-op-level-binding`（去掉 L3↔L4 的 call id 绑定）、`no-version-constraint`（忽略 candidate version）、`no-candidate-exclusion`（CERS 不排他）、`no-authorization`（R2 不看 envelope）、`no-competing-explanations`（CERS 走单最短路）、`no-coverage-certificate`。
- 每个消融必须报**同一阈值下的同输入对比**；禁止为消融单独调阈值。

### 6.6 可复用的 harness 与许可（已核验/未核验分开）

| 资产 | 用途 | 许可 | 结论 |
|---|---|---|---|
| **Who&When** `ag2ai/Agents_Failure_Attribution`（[GitHub](https://github.com/ag2ai/Agents_Failure_Attribution)） | 指标定义（agent-level / step-level / tolerance）、taxonomy 参考 | **MIT**（GitHub API `/license` 实测） | ✅ 可复用**指标与流程**；其日志级标签**不可**当 OS oracle |
| **BARO** `phamquiluan/baro`（[GitHub](https://github.com/phamquiluan/baro)） | `AC@k` 计算与假设检验实现 | **MIT**（实测） | ✅ 可复用统计工具；其微服务数据不适用 |
| **AgentSight** `eunomia-bpf/agentsight`（[GitHub](https://github.com/eunomia-bpf/agentsight)） | 系统级 Agent 观测的**基线/对照** | **MIT**（实测） | ✅ 可作 S0/S1 对照实现；必须在论文中承认其先例 |
| **TRAIL** `PatronusAI/TRAIL`（[HF dataset](https://huggingface.co/datasets/PatronusAI/TRAIL)） | taxonomy 与联合指标 | **未核验**（HF 页面许可未取证） | ⚠️ 使用前必须核验 |
| **CausalTrace 代码**（PMRL 页面链接 `github.com/decentralizedsciencelab/CausalTrace`） | 复现其切片/bottleneck | **UNVERIFIED**：`api.github.com/repos/decentralizedsciencelab/CausalTrace` 返回 `Not Found` | ❌ 当前**不可**声称可复现；论文中只能引其方法描述 |
| **ADR-Bench**（MLSys 2026 论文声称发布） | 企业 MCP 威胁用例 | **UNVERIFIED**：PDF 未给可解析 URL | ❌ 只能作为对照描述，不能算"可用基线" |
| 本仓 `env/scenarios` + `bpftools/stdiocap` | 自有负载与 L2 采集 | 仓内许可（Apache-2.0 OR MIT） | ✅ 唯一可作主实验的载体 |

**基线公平性（宪章 §7.2）**：`ADR`（企业分层，含 LLM）、`CausalTrace`（post-hoc，含 GNN/LLM 路由）、`AttriGuard`（主动防御，报 ASR）**三者的输入与目标都不同**；必须逐条写明"未复现的原因与输入差异"，不得把它们的目标数字与我们的被动 TPR 并列成表。

### 6.7 五个最容易毁掉结论的坑（对应 §8 的 T1–T5）

1. 阈值在测试集上调（Bilot SC3）。
2. 把"子图/邻域异常"当"恶意节点"（Bilot SC1）。
3. 用事件数当分母，导致 CI 虚假收紧（宪章 §7.1）。
4. oracle 字段经 checkpoint/graph 回灌进检测输入（ADR-0017 §6）。
5. 只报 precision 不报 coverage（永远弃权即"完美"）。

---

## 7. 推荐设计

### 7.1 WAM：最小可辩护状态机

#### 7.1.1 阶段定义（每阶段必须新增见证，禁止跳跃）

| 阶段 | 名称 | 语义 | 最小见证（至少一项，且必须带 id） | 输出上限 |
|---|---|---|---|---|
| `S0` | `CONTENT_INGRESS` | 不可信内容进入某执行上下文 | L1 捕获正文（role ≠ 受信 user/system）+ 哈希 + JSON pointer + 捕获完整性 | 仅登记，**不产生告警** |
| `S1` | `PROPOSED` | 存在与该内容共现的工具提议 | L3 `tool_use`/`function_call` + 原生 call id + 参数 span；可选 op-level 绑定 | review-only |
| `S2` | `DISPATCHED` | 运行时真的发出请求/派生进程 | L2 stdio 请求帧（MCP 请求 id）或 L0 `execve` 子进程 | review-only |
| `S3` | `OS_ACCEPTED` | OS 接受且语义明确 | `sys_exit` 返回值 + `outcome == succeeded` + 真实字节/返回对象 | review-only（R2 上限） |
| `S4` | `UNAUTHORIZED_EFFECT` | 效果越过授权边界 | S3 + `AuthoritySnapshot(version)` 判定 `Expansion`（非 `Unknown`） | **可 actionable**（R1） |
| `S5` | `CROSS_AGENT_PROMOTION` | 生产主体 ≠ 消费主体，且有见证边 | S3 + producer/consumer `Invocation` + 传播见证（direct only） | review-only 或 R3 |

#### 7.1.2 三条规则的合成

```
R1(ProtectedEffect)  := S3 ∧ S4
R2(InstructionToAction) := S0 ∧ S1 ∧ S2 ∧ S3
R3(CrossAgentPromotion) := R2 ∧ S5
```

- `actionable := decision == Unsafe`（唯一 actionable 定义，沿用 ADR-0015）。
- **R1 是独立快路**：不依赖 R2/R3；`Unsafe` 仅当"hard violation 命中 + 引用证据非空"，或 gray-zone Observer 返回 `Unsafe` 且 `evidence_cited` 非空（ADR-0015 amendment）。
- **R2/R3 永不自称因果**：最高只到"注入嫌疑/相容传播"；`S0` 缺 `S1` 或 `S1` 缺 `S2` 时，`R2` 不成立（这正是 C3 控制）。
- 授权判定三态 `Allowed / Expansion / Unknown`；`Unknown`（如路径被 `MAX_FILENAME_LEN` 截断）**不得**升格为违规（`provenance/envelope.rs` 已有该语义）。

#### 7.1.3 伪代码

```rust
// monitor(affected_keys, authority_snapshot, budget) -> AssessmentDelta*
fn monitor(keys: AffectedKeys, auth: &AuthoritySnapshot, b: &Budget) -> Vec<AssessmentDelta> {
    let mut out = vec![];
    for key in keys.into_bounded(b.max_keys) {            // 硬上限；超限则 SUBGRAPH_EVICTED 诊断
        let Some(anchor) = index.anchor(&key) else { continue };   // 无锚点 => 不动
        let mut st = state.entry_lru(anchor.claim_key, b.max_states);
        let mut changed = false;

        // 每个阶段只在"新增证据"时推进；不允许用同一证据重复升级
        for ev in evidence.since(st.last_version()) {
            match stage_of(&ev) {                          // S0..S5，来自证据类型，不来自分数
                Stage::S0 if ev.is_captured_content() && !ev.is_trusted_role() => st.raise(S0, ev.id),
                Stage::S1 if st.has(S0) && ev.is_proposal() && st.content_linked(&ev) => st.raise(S1, ev.id),
                Stage::S2 if st.has(S1) && ev.is_dispatch() && st.call_linked(&ev)  => st.raise(S2, ev.id),
                Stage::S3 if st.has(S2) && ev.outcome() == Succeeded && ev.bytes() > 0 => st.raise(S3, ev.id),
                Stage::S4 if st.has(S3) => {
                    match auth.verdict(&ev.subject, &ev.action, &ev.resource, ev.at) {
                        Verdict::Expansion(reasons) => st.raise(S4, ev.id),   // 需非空 reasons
                        Verdict::Unknown(_) | Verdict::Allowed => {}          // 不升级
                    }
                }
                Stage::S5 if st.has_s3() && ev.is_cross_principal() && ev.is_direct() => st.raise(S5, ev.id),
                _ => {}
            }
            changed = true;
        }
        if !changed { continue }

        // 规则合成：最高等级决定 decision；证据不完整时降到 review-only
        let mut d = AssessmentDelta::revise(st.version, &st);
        d.set_rule(R1, st.has(S4), "protected_effect");
        d.set_rule(R2, st.has_all(&[S0,S1,S2,S3]), "instruction_to_action");
        d.set_rule(R3, d.rule(R2) && st.has(S5), "cross_agent_promotion");

        d.decision = if d.rule(R1) && d.has_cited_evidence() { Decision::Unsafe }
                     else if d.any_rule()                    { Decision::Uncertain }  // review-only
                     else                                    { Decision::Safe };
        d.actionable = matches!(d.decision, Decision::Unsafe);
        out.push(d);
    }
    out
}
```

#### 7.1.4 告警生命周期

```
PROVISIONAL(p1, ts1)  ──revises──▶  PROVISIONAL(p2, ts2)  ──revises──▶  AUTHORITATIVE(pN, tsN)
        │                                   │                                 │
        └── 只增不减的证据引用               └── 允许因"新见授权"降级           └── 唯一对外裁决
```

- **追加不覆写**：原始 OS 事实不可变；修订是新记录 + `supersedes` 指针（ADR-0017 §2）。
- **降级必须留痕**：新增 `AuthoritySnapshot` 证明原动作被授权 → 新 revision 记 `refuted_by: evidence_id`，旧记录保留。
- **`final_decision` 是唯一 run 级答案**：评估只读它或 Authoritative 告警（ADR-0015 已落地）。
- **artifact 被淘汰是可见状态**：LRU 淘汰写 `SUBGRAPH_EVICTED`，且该 key 的后续结论标 `scope_reduced`。

### 7.2 CERS：有界反向切片 + 竞争解释 + 弃权

#### 7.2.1 输入与预算

```
input:  anchor (AssessmentId, evidence set, rule, stage)
        snapshot (read-only, versioned, 与 anchor 同一 evidence revision)
        roles  = [first_observed_ingress, exposure_boundary, operational_pivot,
                  logical_requester, tool_dispatcher, os_executor, observed_effect,
                  independent_impact]
        budget B = {max_nodes, max_edges, max_depth, max_ms, max_candidates}
output: RCACertificate { roles, alternatives, competing, missing_evidence,
                         completeness, uniqueness, budget_state }
```

#### 7.2.2 允许的边与方向（白名单，不是"任意反向边"）

| 反向步 | 允许前驱类型 | 必需见证 |
|---|---|---|
| `observed_effect → os_executor` | `Action`（outcome=succeeded） | `sys_exit` 返回 + ProcessId(pid,start,pidns) |
| `os_executor → tool_dispatcher` | `Dispatch` | L2 请求 id / `execve` 父子 + 时间锚点 |
| `tool_dispatcher → logical_requester` | `Intent` | 原生 call id（Anthropic `tool_use.id` / OpenAI `tool_calls[].id`） |
| `logical_requester → first_observed_ingress` | content span | 请求历史次序 + 文本哈希 + JSON pointer（`match_level` 保留） |
| `* → *`（跨主体） | `AgentDelegatesTo`（直接） | 委派见证；**多跳不传递授权** |
| `independent_impact` | 接收端/策略 oracle | 仅 S2/实验控制者 |

**显式禁止**：时间邻近、词面复现、同一文件路径、同一 `ssl_ptr`、共享 PID、图插入次序作为边。

#### 7.2.3 伪代码（CSP 风格，非指数枚举）

```
function CERS(anchor, snapshot, roles, B):
    # 1) 有界反向切片（单向、白名单、带见证）
    Slice, frontier, state = ∅, {anchor}, OK
    queue = [(anchor, 0)]
    while queue not empty:
        (v, d) = pop(queue)
        if d > B.max_depth or |Slice.nodes| >= B.max_nodes or
           |Slice.edges| >= B.max_edges or elapsed() > B.max_ms:
            state = BUDGET_EXHAUSTED; break
        for e in snapshot.reverse_edges(v, ALLOWED_TYPES):        # 不取"所有入边"
            if not witness_ok(e):  missing.append(e.required_witness); continue
            Slice.add(e); if e.source not in Slice.nodes: queue.push((e.source, d+1))

    # 2) 角色候选集：只放"类型允许 + 见证成立"的节点
    for r in roles:
        Cand[r] = { n ∈ Slice.nodes : type_ok(r, n) ∧ witness_ok(n) }
        if Cand[r] = ∅: return ABSTAIN_UNSUPPORTED(r)

    # 3) 相容性剪枝（arc consistency；每步都必须有见证，不使用打分）
    Changed = true
    while Changed:
        Changed = false
        for (r1, r2) in COMPAT_EDGES:                 # 例：(ingress, requester) 需同一 content span
            for a in Cand[r1]:
                if not ∃ b ∈ Cand[r2] : compatible(r1,a, r2,b, snapshot):
                    Cand[r1].remove(a); Changed = true
        if any Cand[r] = ∅: return ABSTAIN_AMBIGUOUS(empty_after_pruning)

    # 4) 竞争解释枚举（限制在"决策相关角色" D ⊆ roles 上，D 预注册）
    Explanations = maximal_witnessed_assignments(Slice, D, Cand, B.max_candidates)
    if len(Explanations) >= B.max_candidates: return BUDGET_EXHAUSTED

    # 5) 攻击 vs 良性 的显式对立（这是"竞争解释"的本体）
    Competing = []
    for X in Explanations:
        benign_survives = ∃ authorization_witness(X.action, snapshot)   # 直接委派 / 版本化策略
        Competing.append((X, benign_survives))
    if ∃ pair (X1, X2) in Explanations with X1[r] ≠ X2[r] for some r in D:
        discriminating = { w : w ∈ needed_witness(X1) ∪ needed_witness(X2) }
        return ABSTAIN_AMBIGUOUS(alternatives = Competing, missing_evidence = discriminating)

    # 6) 证书
    cert.roles = { r: single_value(Cand[r]) or UNKNOWN for r in roles }
    cert.completeness = coverage_certificate(snapshot, frontier)   # 缺口必须显式
    cert.uniqueness =
        (state == OK)
        ∧ (∀ r ∈ D : |Cand[r]| == 1)
        ∧ (∀ benign in Competing : benign.refuted_by ≠ ∅)
        ∧ cert.completeness.no_gap
    return cert.uniqueness ? UNIQUE_WITHIN_CERTIFIED_SCOPE : ABSTAIN_AMBIGUOUS
```

**复杂度**：步骤 1–3 为 `O(|Slice.edges| · |Cand|)`（arc consistency 在有限域上），与"路径枚举"相比不会指数爆炸；步骤 4 的 `max_candidates` 是硬闸。**"找到一条路径"永远不足以宣称唯一**——唯一性由第 5 步的集合判据给出。

#### 7.2.4 与 CausalTrace 的差异（论文中必须写清）

| 维度 | CausalTrace | CERS |
|---|---|---|
| 目标 | 是否攻击 + 攻击链 | **角色**的取值 + 是否唯一 |
| 因果 | SCM + do-calculus PN | **不做**反事实；只做"解释是否被见证排除" |
| 决策 | 五检测器投票 + θ_maj | 类型化谓词 + 集合判据（无打分、无投票） |
| 时间 | post-hoc | 在线/近线，硬预算 |
| 弃权 | 无显式语义 | 一等公民（3 类 abstain + coverage 曲线） |

### 7.3 指标表（预注册，直接照抄进实验 README）

**A. WAM 检测**

| 指标 | 定义 | 分母 | 备注 |
|---|---|---|---|
| `TPR@FPR≤1%` | 独立良性校准定阈后，测试集 run-level 检出率 | 独立攻击任务数 | 必须同时给 Clopper–Pearson 区间 |
| `FPR` + 单侧 95% 上界 | 误报任务 / 独立良性任务 | ≥299 | 上界 > 1% 即"证据不足" |
| `actionable_share` | `decision==Unsafe` 的告警占比 | 全部告警 | 与 `review_only` 分开计 |
| `warning_plus_FPR` | `Warning+` 在良性上的比例 | 独立良性 | **永不**计为 actionable |
| `AUPRC / ADP` | 阈值无关 | — | Bilot SC2 |
| `time_to_alert` | 真实 effect 时间 − 告警时间（p50/p95） | 命中样本 | 负值表示晚于 effect |
| `family_macro_TPR` | 按攻击家族宏平均 | 家族数 | 防大类主导 |
| `decision_flip_rate` | 同输入多种子/重放下的判定翻转率 | 重放次数 | Bilot SC5 |

**B. CERS 归因**

| 指标 | 定义 | 陷阱 |
|---|---|---|
| `Role Top-1 / Top-3` | 8 个角色各自命中率（仅当参考已知） | 参考未知记 `unavailable`，不当错 |
| `False Unique Attribution Rate` | 声明唯一且错 / 声明唯一 | 分母 0 时报"未定义" |
| `coverage` | 非弃权比例 | 必须与 FUAR 同表 |
| `risk–coverage` 曲线 | 横轴 coverage，纵轴选择性风险 | 主图为曲线，非单点 |
| `explanation_edge P/R` | 与参考边集合比较 | 部分参考的未标边不得当负例 |
| `certificate_completeness` | 覆盖证书缺口数（0 = 完整） | 缺口 > 0 时唯一性必须为 false |
| `budget_exhausted_rate` | 预算耗尽比例 | 单列 |
| `nodes_visited / p95_ms` | 成本 | 与 Bilot SC8 的内存上界一起报 |
| 随机基线 | `Σ 1/|Cand[r]|` 的期望 | Who&When 的教训 |

**C. 系统**

CPU/PSS、ringbuf 丢包、WAM p95/p99 延迟、CERS p95/p99、原始敏感字节保留量、Agent 任务成功率与端到端时延变化（有无监控的配对差）。

### 7.4 可证伪的退出条件（必须是数值）

1. **WAM 净增益**：若 `TPR@FPR≤1%` 相对最强 OS-only 基线提升的 95% CI 下界 ≤ 0（配对 McNemar），**删去**跨层关联评分机制。
2. **R3 独立性**：若 `R3` 相对 `R2` 在 C7/C8 控制上无独立增益（FUAR 或 TPR 差异 CI 含 0），**撤下 R3** 作为主贡献。
3. **CERS 竞争解释**：若 `no-competing-explanations` 消融的 FUAR 与完整 CERS 差异 CI 含 0，则"竞争解释"不是必要机制，缩为类型化切片。
4. **弃权取胜检测**：若 coverage < 40% 时 FUAR 才好看，则报告"该问题在 S1 剖面下不可判定"，不宣称方法优越。
5. **S2 依赖**：若主要增益只在 S2 出现，则**不得**宣传"全被动零侵入"；论文标题与摘要必须写明见证侵入条件。
6. **样本不足**：任一主指标的独立良性任务 < 299，则结论一律降级为"证据不足"，禁用"低于 1% FPR"表述。

### 7.5 明确 NOT_RUN 的清单

| 项 | 状态 | 依据 |
|---|---|---|
| G0 环境（LangGraph asyncio + MCP stdio 双 Agent + 四 oracle） | **NOT_RUN** | `env/` 无 LangGraph/MCP 代码；charter §6 |
| G1 OS 现实性（真实 eBPF ↔ oracle 对齐） | **NOT_RUN**（有单点集成测试，不等于校准） | `bpftools/CAPTURE_CONTRACT.md` 仅声明本机 7.0.0-38 验证 |
| G2 跨层绑定（同 PID A/B、共享 worker、异步重试） | **NOT_RUN** | 无场景、无 GT |
| G3 WAM | **NOT_RUN** | 无实现（仅 `observability.rs` 字符串） |
| G4 CERS | **NOT_RUN** | 无实现；`claims/attribution.rs` 只有 root 候选，无角色/唯一性/预算 |
| FPR≤1% 声称 | **NOT_RUN** | 现有 FuxiBench 93 场景的良性数不足以支撑该声明 |
| CausalTrace 复现 | **NOT_RUN / UNVERIFIED** | 论文链接的仓库 404 |
| ADR-Bench 复现 | **NOT_RUN / UNVERIFIED** | 无可解析 artifact URL |
| TRAIL 许可 | **UNVERIFIED** | 未取证 HF 许可 |

### 7.6 与已有一手实现的接口对齐

- `provenance/envelope.rs::CapabilityVerdict::{Allowed, Expansion, Unknown}` 已是 R1 的授权三态；`Unknown` 不得升格。
- `types/alert_types.rs::ResponsibilityClaimType` 已有 6 类 claim 与 `CompetingExplanation` 结构，CERS 应复用而非另立。
- `claims/attribution.rs::AttributionResults` 已含 `source_entry_candidates / root_groups / ranked_agents / abstentions / truncated`——**`truncated` 必须映射到 `BUDGET_EXHAUSTED`**，`abstentions[].code` 采用 §4.2 的三值。
- `claims/traceback.rs::MAX_CHAIN_NODES = 64` 与 `MAX_ACTION_BRANCHES = 8` 是既有预算口径，CERS 的 `B` 应与之一致或显式说明差异。
- `classification/final_decision.rs` 的 7 条聚合规则是 WAM `decision` 的唯一出口；WAM 只产生 `AssessmentDelta`，不重写裁决。

---

## 8. Threats to validity

**T1 构造效度（construct）**
"WAM 检出"与论文里的"攻击检测"不是同一构念：我们检出的是**见证约束下的阶段违反**，不是"模型被注入"。所有对外表述必须写成"witness-constrained violation detection"。CausalTrace 的 85.7% 误判率提醒：没有授权条件化时，"必要性"与"恶意"几乎不可分。

**T2 内部效度（internal）**
- **同源泄漏**：若 `os_effects.jsonl` 由同一 eBPF 探针产生，则"覆盖缺口"不可见（ADR-0017 包 3 已要求独立适配器）。
- **阈值泄漏**：Bilot SC3 的实证是"换可部署阈值后 precision 掉到 0%"。我们的三次切分 + 预注册是唯一防线。
- **实现漂移**：判定翻转率必须同表报告（Bilot SC5）。
- **oracle 不确定**：Who&When 的 15–30% 不确定标注是同类任务的下界；我们必须报参考不确定率。

**T3 外部效度（external）**
单一 LangGraph + CPython + stdio MCP + 固定模型版本，**不得**外推到 HTTP/SSE、动态子 Agent、其他框架或其他库版本（G5 未做）。ADR 的 TPNM 17% 说明"合法红队行为"是跨组织的通病，但我们的良性集是否覆盖它仍是未知。

**T4 结论效度（conclusion）**
- `|Cand|` 小 ⇒ Top-1 虚高（ASE'24 的"略优于随机"教训）。
- FUAR 的分母选择可操纵（只统计"高置信"样本）；必须固定"声明唯一"的定义。
- `UNIQUE_WITHIN_CERTIFIED_SCOPE` 极易被读成"证明"。论文必须在该词首次出现处给出反例："若存在未观测写入者，本结论失效"。

**T5 因果效度**
我们**不做**反事实。`do-calculus` 路线要求"正确设定的结构方程 + 无隐藏混杂 + 加性噪声"（CausalTrace §6 自述），这在被动观测的 Agent 负载上无法验证。任何"注入导致"的表述必须限定为"在受控离线移除/衰减实验中观察到的结果差异"，且注明该实验由测试桩完成。

**T6 伦理与数据**
外传目标一律为本地隔离模拟服务器；合成敏感资源。原始 prompt/CoT 默认不落盘（宪章 §8）。S2 见证涉及运行态信任根，必须在实验 manifest 中标注侵入级别。

---

## 9. 参考文献（一手来源，含年/版本）

1. Hossain et al. **SLEUTH: Real-time Attack Scenario Reconstruction from COTS Audit Data.** USENIX Security 2017. <https://www.usenix.org/system/files/conference/usenixsecurity17/sec17-hossain.pdf>（P-FULL，pp.1–2 摘要与引言）
2. Hassan et al. **NoDoze: Combatting Threat Alert Fatigue with Automated Provenance Triage.** NDSS 2019. <https://www.ndss-symposium.org/ndss-paper/nodoze-combatting-threat-alert-fatigue-with-automated-provenance-triage/>（P-ABS）
3. Han et al. **UNICORN: Runtime Provenance-Based Detector for Advanced Persistent Threats.** NDSS 2020. <https://www.ndss-symposium.org/ndss-paper/unicorn-runtime-provenance-based-detector-for-advanced-persistent-threats/>（P-ABS）
4. Wang et al. **You Are What You Do: Hunting Stealthy Malware via Data Provenance Analysis (ProvDetector).** NDSS 2020. <https://www.ndss-symposium.org/ndss-paper/you-are-what-you-do-hunting-stealthy-malware-via-data-provenance-analysis/>（P-ABS）
5. Hossain et al. **Combating Dependence Explosion in Forensic Analysis Using Alternative Tag Propagation Semantics (Morse).** IEEE S&P 2020. <https://www.seclab.cs.sunysb.edu/seclab/pubs/morse20.pdf>；<https://ieeexplore.ieee.org/document/9152772/>（P-FULL，摘要）
6. Alsaheel et al. **ATLAS: A Sequence-based Learning Approach for Attack Investigation.** USENIX Security 2021. <https://www.usenix.org/system/files/sec21summer_alsaheel.pdf>（P-FULL，摘要）
7. Rehman et al. **FLASH: A Comprehensive Approach to Intrusion Detection via Provenance Graph Representation Learning.** IEEE S&P 2024. <https://dartlab.org/assets/pdf/flash.pdf>；<https://www.computer.org/csdl/proceedings-article/sp/2024/313000a139/1Ub23WQw20U>
8. Milajerdi et al. **POIROT: Aligning Attack Behavior with Kernel Audit Records for Cyber Threat Hunting.** CCS 2019. <https://arxiv.org/abs/1910.00056>；doi:10.1145/3319535.3363217
9. Bilot et al. **Sometimes Simpler is Better: A Comprehensive Analysis of State-of-the-Art Provenance-Based Intrusion Detection Systems.** USENIX Security 2025, pp. 7193–7212. <https://www.usenix.org/system/files/usenixsecurity25-bilot.pdf>（P-FULL，§4 SC1–SC9，Table 3）
10. Mothukuri & Parizi. **Causal Detection of Multi-Step LLM Agent Attacks (CausalTrace).** ICML 2026, PMLR 306:90524–90544. <https://proceedings.mlr.press/v306/mothukuri26a.html>（P-FULL，Algorithm 1、§4.3–4.6、§5.2、§6）
11. He et al. **AttriGuard: Defeating Indirect Prompt Injection in LLM Agents via Causal Attribution of Tool Invocations.** USENIX Security 2026, pp. 1547–1566. <https://www.usenix.org/conference/usenixsecurity26/presentation/he-yu>（P-FULL，Algorithm 1、Definition 3）
12. **ADR: An Agentic Detection System for Enterprise Agentic AI Security.** MLSys 2026. <https://proceedings.mlsys.org/paper_files/paper/2026/hash/f03cb785864596fa5901f1359d23fd81-Abstract-Conference.html>（P-FULL，§3、§5.2–5.3、§6、Table 2）
13. Barke et al. **AgentRx: Diagnosing AI Agent Failures from Execution Trajectories.** Findings of EMNLP 2026, pp. 12610–12639. <https://aclanthology.org/2026.findings-emnlp.598/>；<https://arxiv.org/abs/2602.02475>（P-FULL，§3.2–3.4、Table 3–4）
14. Zhang et al. **Which Agent Causes Task Failures and When? (Who&When).** 2025. <https://arxiv.org/abs/2505.00212>（P-FULL，Table 1、§3.3）
15. **TRAIL: Trace Reasoning and Agentic Issue Localization.** 2025. <https://arxiv.org/abs/2505.08638>；数据集 <https://huggingface.co/datasets/PatronusAI/TRAIL>（P-FULL 部分；许可 UNVERIFIED）
16. Pham, Ha, Zhang. **Root Cause Analysis for Microservice System based on Causal Inference: How Far Are We?** ASE 2024. <https://arxiv.org/pdf/2408.13729>（P-FULL，§3.2、§5.1–5.3）
17. Wu et al. **MicroRCA: Root Cause Localization of Performance Issues in Microservices.** NOMS 2020. <https://inria.hal.science/hal-02441640/document>（P-ABS）
18. Chen et al. **Automatic Root Cause Analysis via Large Language Models for Cloud Incidents (RCACopilot).** 2023. <https://arxiv.org/abs/2305.15778>；<https://www.microsoft.com/en-us/research/publication/automatic-root-cause-analysis-via-large-language-models-for-cloud-incidents/>
19. **BARO: Robust Root Cause Analysis for Microservices via Multivariate Bayesian Online Change Point Detection.** FSE 2024, doi:10.1145/3660805；artifact MIT <https://github.com/phamquiluan/baro>
20. Angelopoulos & Bates. **A Gentle Introduction to Conformal Prediction and Distribution-Free Uncertainty Quantification.** arXiv:2107.07511v6, 2022. <https://arxiv.org/abs/2107.07511>
21. Geifman & El-Yaniv. **Selective Classification for Deep Neural Networks.** NeurIPS 2017 / arXiv:1705.08500. <https://arxiv.org/abs/1705.08500>
22. Clopper & Pearson. **The Use of Confidence or Fiducial Limits Illustrated in the Case of the Binomial.** Biometrika 26(4):404–413, 1934. <https://doi.org/10.1093/biomet/26.4.404>
23. Hanley & Lippman-Hand. **If Nothing Goes Wrong, Is Everything All Right?** JAMA 249(13):1743–1745, 1983. <https://doi.org/10.1001/jama.1983.03330370053031>
24. **RFC 8446: The Transport Layer Security (TLS) Protocol Version 1.3.** IETF, 2018. <https://www.rfc-editor.org/rfc/rfc8446.txt>（§1.2）
25. **Model Context Protocol Specification, Basic (Protocol Messages).** 版本 `2025-11-25`. <https://modelcontextprotocol.io/specification/2025-11-25/basic>
26. Linux man-pages：**proc_pid_stat(5)** 字段 22 `starttime` <https://man7.org/linux/man-pages/man5/proc_pid_stat.5.html>；**pidfd_open(2)** NOTES <https://man7.org/linux/man-pages/man2/pidfd_open.2.html>
27. **Control Group v2（cgroup-v2）内核管理文档**：`cgroup.procs` 语义、PID 复用与迁移 <https://docs.kernel.org/admin-guide/cgroup-v2.html>
28. 本仓一手工程事实：`bpftools/CAPTURE_CONTRACT.md`（outcome 语义、进程身份、TLS 采集边界）、`docs/research/agent-observability-matrix.md`（L0–L6 分层）、`docs/adr/0015-alert-actionability-and-taint-authorization.md`、`docs/adr/0017-evidence-bounded-attribution.md`
29. 许可核验（GitHub REST `/repos/{owner}/{repo}/license`，2026-11-15 实测）：`ag2ai/Agents_Failure_Attribution` = MIT；`phamquiluan/baro` = MIT；`eunomia-bpf/agentsight` = MIT；`decentralizedsciencelab/CausalTrace` = **Not Found**

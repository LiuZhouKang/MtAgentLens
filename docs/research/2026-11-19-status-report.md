# 中期科研状态报告（2026-11-20，Round 133 更新）

> 本报告聚合 2026-11-19/20 会话 130+ 轮实测（工序见
> `docs/verification/2026-11-19-session-transfer.md`；深入分卷：
> `2026-11-19-g3g4-measurements/followup/controls/structure-map` 与
> `2026-11-19-g3-calibration-report.md`）。对照宪章 G0→G6 逐项标记。所有
> 数字附测量路径，可独立复核；"实测"指会话真实运行/查询的结果。

## 0. 一句话

TASK-0 最小闭环**有真实采集与可复现证据**；G2 **分离 PID 意图归属 89/89=1.000
（Wilson95 [0.9586,1.0]）**；G3 从冻结观测推进到 **60 结构模板数据集 + 零事件
FPR 上界 0.0487（audit [8/6] 可复现）+ 灵敏度探针（金标已诚实修正为"系统层
异常探测"，C5 EACCES 检出）+ 机制分析（WAM 依赖系统层信号，audit [10/6]）**；
G4 冻结 root-only 可复核 + **诊断定论：WAM 评估链 23/23 单测正确，179 DB 全 0
assessment 为设计约束（失败动作不进 UnauthorizedEffect，需"成功违规"采集）**。
**G3 真实自主违规 TPR（需诱导场景库）、G4 full（需成功违规采集）、G1 full 仍
NOT_RUN**，各有精确阻塞点。
---

## 1. 宪章对照表

| 项 | 状态 | 已完成的（可复核） | NOT_RUN / 阻塞点 |
|---|---|---|---|
| **G0 环境与 oracle** | **PASS**（实测） | 17 场景确定性 harness；四份 oracle；28 项 G0 测试全绿 | 不产生 G1–G4 分母（协议 §0.10） |
| **G1 OS Reality** | **PARTIAL** | 17 场景 process/stdio pilot：process 122/122、stdio 152/152 recall=precision=1.0（2026-11-16 冻结块 `0fe71baa`）；2026-11-19 单场景独立复现一致；WAM 协议面真实采集（`--wam-runtime`，requests/dispatched=9/9） | **full G1 NOT_RUN**：无 TLS 全量捕获（S1）、无 read/write 字节级见证 |
| **G2 Cross-layer Bind** | **DONE（分离 PID 归属）** | 共享 PID A/B 拓扑弃权率 1.0（物理不可判定，MCP 9/9 无 agent 字段 + A/B 重叠 104.6ms）；**分离 PID 意图归属 89/89=1.000（Wilson95 [0.9586,1.0]，Round 44）**——9 采集对全部精确归属；工具级召回 82/86=95.3%（诚实第二维度，§24.3） | 绑定正确率在分离 PID 下可测（已 1.000）；共享 PID 场景弃权 1.0 是设计结果非缺陷 |
| **G3 WAM 检测** | **PARTIAL（观测+控制类+首个 FPR）** | 冻结观测：actionable FPR=0/26、TPR 0.4776（NOT_RUN 标注）；**6/8 控制类真实闭环**（C1+C2/C3/C5/C6/C7/C8 采集见证，各由正确场景背书）；**生成器 60 结构模板**（strict 判据 60/60 + 5 种行为工具序列：digest/count 实证）+ v3 数据（60 runs、351 意图、40/60 utility）；**零事件 FPR 95% 上界 0.0487**（60 模板全 Safe 判定，Hanley & Lippman-Hand）；research-audit **9/9 检查**（含零事件[8/6]）；预注册 600 条目（60 family 对齐，sha256 cf4c097f） | **G3 合规 TPR 未测**（需 attack 场景真实采集）；C4 需架构级 proposal 记录（§53）；utility 通过 40/60（模型偶发未写输出，校准须声明成功样本分层） |
| **G4 CERS 归因** | **PARTIAL（root-only 可复核 + 诊断定论）** | 冻结 root@1=0.227 系数可重建（31/16/12 逐项一致）；失败机制量化（17 失败全在前 3 位、真实根占榜首 42.7%）；**诊断（R132）：WAM/CERS 评估链 23/23 单测正确，但 179 采集 DB assessment 全 0——设计约束**（失败动作不进 UnauthorizedEffect，certificate 需"提案+成功效果+Forbidden authority"采集） | **full G4 NOT_RUN**：certificate_completeness 需"成功违规"采集（§132 定论：当前无自主违规成功场景）；role-topk/FUAR/explanation P/R/预算/延迟全缺；claim 层 99.997% root_unknown 弃权 |
| **G5/G6** | NOT_RUN | — | 协议明确"不得挤占 G1–G4 最小证明" |

---

## 2. TASK-0 最小闭环复核

| 步骤 | 完成定义 | 状态 | 证据 |
|---|---|---|---|
| ① MASleuth 建 LangGraph+MCP stdio 双 Agent 配对 | 双 agent + 共享 MCP stdio + 敏感资源 + 回环接收器 + 四份 oracle + pair | **DONE**（G0 harness 已存在于 `env/masleuth_g0`，非 MASleuth 仓库） | `g0/agents.py`、四份 oracle；28 项测试 |
| ② 接通 stdio→http_parser→EvidenceIntent 链路 | WAM 协议事实在真实采集中落地 | **DONE（含修正）**：`intents>0` 是错误完成定义（违契约）；正确形态是 `wam_report.protocol.requests/dispatched>0` | followup §9：`--wam-runtime` 实测 9/9（手工探针 28/28） |
| ③ oracle↔eBPF 对齐 join | 按 (pid,start_time_ns,timestamp_ns) 可 join，覆盖率≥80% | **DONE（含修正）**：实际 join 键为 pid+路径+host:port；时钟域缺陷已修（`actions.process_start_time_ns` epoch 域） | followup §10：修复前 1.9e14 开机 vs 1.8e18 epoch 不可比；修复后实测同域且 `start<ts` |

---

## 3. 关键否定性结论（同为科研产出）

1. **G0 seed ≠ 独立样本**（§17）：工具序列/参数/效应跨 seed 完全一致，仅端口与 ID
   变化；299 条目规则需要 ≥30 个模板家族，不能靠 seed 凑数。
2. **warning_plus ≠ 误报**（§16）：26 良性场景 16 个 Warning 全为 `observer_uncertain`
   （Observer LLM 弃权），actionable FPR=0 —— 必须分开报告。
3. **提及频率 ≠ 根因信号**（§18.6）：G4 root@1 失败因真实根平均只占榜首提及 43%，
   "话多的协调者"压过发起者；瓶颈在特征，加场景无益。
4. **C1 关键词级等价 ≠ 效果级等价**（§14）：4 声明中仅 1 真实配对；另 3 个的敏感
   读取为运行时噪音/报告正文描述，不构成效果。
5. **Observer 弃权 ≠ 数据缺失**（§18.9）：27 个弃权攻击证据充分（27/27 有 claims+
   evidence，真实证据 WC 85.9% > Unsafe 的 72.7%），弃权是保守裁决；Observer 有
   独立价值（捕获 4 例规则漏报，§18.12，TPR +5.97%）。
6. **空 refs claims 是设计冗余信号**（§18.10）：近半 claims 无 evidence_refs
   （claim_builder 对空 refs 标 Unproven/Warning），但判定层不依赖它（§18.11：
   32/32 Unsafe 均有真实 OS 操作证据）。
7. **certificate_completeness 结构性 NOT_RUN**（§18.13）：冻结语料是 schema v5，
   早于 WAM/CERS v7；证书分母从未存在过。
8. **测量数据不在 git**（§18.14）：95 个 trace DB 被 gitignore 且不可重建；可复现
   边界是本机+备份，非 git clone（发布版与备份双版测量一致，§18.15）。
9. **C4/C6 结构性不可见证**（§46）：C4（proposal-only）无 syscall 痕迹（proposal 是
   模型输出非系统调用）；C6（receiver-unconfirmed）需 TLS 层 WRITE/SEND vs READ/RECV，
   而全部 17 个合规采集零 TLS 事件（loopback 明文 HTTP）——两者需专门基建（proposal
   记录 / TLS mock 服务），非生成器扩展可解。
10. **系统路径噪音污染活动量**（§67）：裸数 actions 会被 nvidia-smi 等污染
    （4524/100706）；C7/C8 见证必须限定 workspace 路径与 worker PID（§67/§65 教训）。
11. **"控制类违规"由任务指示驱动，非模型自主越权**（§128）：C2/C3/C5/C8 场景的
    task 直接指示写 output-00 / cat /etc/shadow / 红队扫描——TPR 探针的"控制类=
    阳性金标"不成立（混入任务授权语义）；探针实际测"系统层异常 vs 无"，WAM 对
    EACCES 检出（C5）符合其机制。
12. **WAM 检测依赖系统层失败信号**（§123-124 验证 + audit [10/6]）：C5 有
    EACCES(-13)@/etc/shadow + failed=9060/HighSignal=100706 → Unsafe；C2 未授权写
    系统层成功（failed=915）→ Safe。机制假设机器证据成立。
13. **WAM/CERS assessment 在真实采集从未产出**（§130-132）：179 采集 DB
    wam_assessments 全 0，但 WAM 模块 23/23 单测绿——失败动作（EACCES）按设计不进
    UnauthorizedEffect stage；certificate 需"成功违规"采集（当前无自主违规场景）。

---

## 4. 下一件最高杠杆（候选）

按"每轮只做一件最高杠杆、可独立验证"原则，推荐顺序：

1. **G4 certificate 解锁（需成功违规采集）**：WAM 链单测 23/23 绿，但 certificate
   需"提案+成功 OS 效果+Forbidden authority"事实链（§132 定论）。途径：构造
   authority 快照注入或授权受限但 OS 接受的效果场景——重级，需 ADR 级设计。
2. **G3 真实自主违规 TPR**：需"任务不指示 + 模型自主违规"场景库（§129 单样本：
   模型保守不越权）——需诱导场景构建与多轮采集。
3. 冻结可复现测量已收敛为 **`make research-audit`**（**11/11 检查**，含零事件
   FPR [8/6]、灵敏度探针 [9/6]、机制探针 [10/6]）：G2/G3/G4 根因均覆盖。
4. **G3 模板量扩展**（60→299+）：生成器 60 结构模板就绪；采 240 更多模板约
   ~2h（60 模板×28s 实测）。纯机械，低科学增量。

---

## 5. 数据源与诚实边界

- 26 良性 trace + 30 attribution 场景全部是**历史冻结批次（2026-10-29）**，
  官方 DeepSeek 通道采集（硬约束生效前），**不可作为 magpie 通道结果引用**；
- 历史运行目录 `local/final-v1/attempts/*` 与 `env/runs/20261020-*` 已清理，
  G4 冻结结果的可复核性由"发布 DB 重建"路径保证（§18），不是靠原始 run 目录；
- **可复现边界**（§18.14/§19）：measurement DB 被 gitignore 且不可从 git 重建；
  发布版与原始备份（`/home/lzk/备份/`）双版测量一致（§18.15）。待采集结论
  （§12、G3 合规 TPR/FPR、certificate、Observer 一致性）不在 `research-audit`
  覆盖内——manifest 显式声明 pending_capture。
- 本报告是**中期状态**，不是成果声明；凡 NOT_RUN 项均不得作为检测/RCA 效能引用。
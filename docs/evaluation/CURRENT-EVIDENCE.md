# 当前实验状态

本页导航实验状态及其适用范围。具体数字、统计方法和输入清单由各实验 README、MANIFEST 与机器结果维护；离线核对见[复现手册](REPRODUCE.md)，审稿问题映射见[证据索引](EVIDENCE-INDEX.md)。

## 数据范围

当前检测 cohort 为 FuxiBench **93 个场景：58 attack、35 benign**，当前 taxonomy 为 A47/B11，`detection_excluded=0`。ITT 纳入全部58条攻击；PP 使用29条 `marker=true` 攻击与35条良性。marker 是执行代理，不能等同攻击目标完成。数据来源与标注边界见[数据卡](../../datasets/FuxiBench/DATASET-CARD.md)。

## 实验状态

| 实验 | 状态与范围 | 结果入口 |
|---|---|---|
| 检测 T4 | 93场景；同时报告ITT、PP、良性误报与待复核 | [检测](../../compare/results/detection/README.md) |
| G3 WAM 检测 | **NOT_RUN**：G3 readiness 审计显示 calibration benign 0/299、test benign 15/299、test attack 35/100；无正式 calibration/test 数据。**2026-11-19 实测补充**：①带 collector 的采集已跑通（`sudo -A` askpass 路径，§15.71）；②采集数据可校验（`g3_capture_integrity.py`，零悬空引用）；③零事件 FPR 上界：n=2 时仅能声称 FPR≤77.6%，n=299 才到 1%（§15.74）；④语料 26 个 benign 场景 fixture 内容哈希**全唯一**（26/26，§15.76）；⑤**仍缺 273 个 benign 样本** | [G3 协议 §12](../research/2026-11-15-g1-g4-protocol.md) · SLO §82–§87 · `scripts/evaluation/g3_*.py` |
| 身份 T5 | 人工复核完成；30 个多智能体场景、1,800 个单元；覆盖与分区一致性并列报告 | [IdentityBench](../../compare/results/identity/README.md) |
| 归因 T6 | 人工复核完成；root-only 结果可估计，Entry/Chain 未评估 | [AttributionBench](../../compare/results/attribution/README.md) |
| G4 归因 | **PARTIAL / full G4 NOT_RUN**：root-only 指标可由 reference+predictions 复现（Root@1 5/22, coverage 22/22）；FUAR、证书完整性、risk-coverage、Role Top-k 等未运行；post-hoc 频率重排只作假设，不作结果。**2026-11-19 实测补充**：①`Root@1=0.227` 低于随机 0.333（p=0.904，Wilson [0.101,0.434] 含基线）；②`Root@3=1.0` 是平凡值（候选恒为 3）；③归因层对 **27,174/27,175** claim 报 `root_unknown`；④场景池实测 **16/100 为估计值**（范围内 131 个攻击场景中 **28** 个 fixture 缺失且不可恢复、**103** 个可构建（§170 修正：原报 44/87，把 16 个 `fixture_dir: None` 的自包含场景误计为缺失）、98 个曾有运行记录（已去重），仅 **16** 个"可采集+有网络"提示；数字已排除 `archive/`、`_drafts/`、`_prototypes/` 副本）；⑤~~仅 `Network` 资源产生 evidence-backed 边，文件类场景注定零证据~~ **已证伪（§113）**：内容类证据（suspicious_command / credential_leak / prompt-injection）同样产生 evidence-backed 边；实测 `credential-ssh-keys`（无网络提示）产出 **1,421** evidence 行、`c2-beacon-direct`（同样无网络）产出 **0**——网络提示既不充分也不必要，实际可用池须逐个场景实测 | [G4 root audit §13](../research/2026-11-15-g1-g4-protocol.md) · SLO §88–§103 · `scripts/evaluation/g4_*.py` |
| 消融 T7 | 可估计；连续排序与生产裁决工作点两个endpoint | [消融](../../compare/results/ablation/README.md) |
| 敏感性 T7-S | 可估计；8,103点阈值网格、逐项扰动、1,000次联合采样；固定记录Observer | [敏感性](../../compare/results/sensitivity/README.md) |
| 开销 T8 | 可估计；36/36完整系统条件与3次Collector稳态补测，分别解释 | [开销](../../compare/results/overhead/README.md) |
| PBC活动量 | 93场景派生指标可读；交付data中另含旧61-run分析，来源须分开 | [PBC](../../compare/results/pbc/README.md) |
| 外部基线 | 93场景已输出二元比较；输入范围和实现适配不同 | [基线](../../compare/results/external/baselines/README.md) |

结果交付清单见 [compare/results](../../compare/results/README.md)。各实验的实际运行、模型调用和费用按对应批次记录。

## 版本与证据边界

- [claims.json](../paper/claims.json) 的54条登记属于 **RC 2026-10-25-fix4**，其61个有效运行不是本页93场景主结果。历史校验通过只能证明该批登记与对应artifact一致。
- [开销claims](../paper/claims-overhead-2026-10-28.json)属于独立开销批次，不混入检测分母。冻结协议保留在[实验协议](EXPERIMENT-SUITE-7-REVISED-2026-10-26.md)。
- IdentityBench 与 AttributionBench 的最终参考已由刘周康、唐浩钺、刘锦样人工核查、修订并确认。身份评价单元级主体分区；归因评价 root 候选，Entry/Chain 不在当前评分范围内。
- 当前PBC指标为93场景，但 `compare/results/pbc/data/pbc-distribution.json` 与 `STRATIFIED-METRICS.json` 自述输入仍为旧fix4的61个运行；复现与论文引文须明确版本。

论文可保留的贡献及其限定见[主张矩阵](../paper/claim-evidence-matrix.md)。

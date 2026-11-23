# 论文工作区

## v2 系统论文（当前，基于真实实证）

- **[系统论文主稿 v2](v2/system-paper-v2.md)**：eBPF-grounded attack detection
  and evidence-constrained RCA；300 条 calibration（FPR 0.994%）+ 双 Agent 竞争
  候选实验（18/18 ABSTAIN_AMBIGUOUS）+ 否定性结论。**Status line 诚实声明**：
  WAM-vs-baseline 与 CERS-vs-shortest-path（协议 §7.2）NOT_RUN，不宣称超越外部
  基线。
- **[复现附录 v2](v2/reproduction-appendix.md)**：每个数字的命令、来源报告与
  数据完整性边界（DB gitignored，跨机需重采）。
- **[Related Work 深度对照](v2/related-work-analysis.md)**：六个先驱 + 历史
  ADR-0015 的逐项对照（C1–C3 轴、16 处 NOT_RUN 诚实标注）。

## 历史投稿工作区（2026-10，保留原始语境）

本目录保留论文原件、修订工作稿和主张依据。当前实验状态见[实验入口](../evaluation/CURRENT-EVIDENCE.md)；论文中的每个主张先对照[主张矩阵](claim-evidence-matrix.md)，逐条审稿依据见[回复证据](REVIEW-RESPONSE-EVIDENCE-2026-10-26.md)。

## 原件与工作稿

- [原始材料](originals/README.md)：原始DOC/PDF、审稿TXT/XLSX和相关图像，保留原文。
- [审稿意见原文](originals/审稿意见.txt)与[作者规划对照](originals/审稿意见.md)：原始意见与规划分开理解。
- [正文替换工作稿](revision-package.md)：包含待编辑段落，使用时与最终结果核对。
- [修订要点](修改说明-草稿.md)：组织本轮方法、实验与图表修改，不表示已经合入最终 Word。

## 主张、方法与数字

| 材料 | 用途 |
|---|---|
| [主张矩阵](claim-evidence-matrix.md) | 系统贡献、实验证据与可写范围 |
| [回复证据](REVIEW-RESPONSE-EVIDENCE-2026-10-26.md) | 原始审稿问题对应的当前结果与尚缺证据 |
| [判定流程](decision-procedure.md) | 分数、候选证据与最终裁决语义 |
| [身份与根因实验说明](身份解析与根因溯源实验总说明.md) | 身份评价、根因指标与方法范围 |
| [根因指标定义](根因指标定义.md) | Root/Entry/Chain计分定义；不代表已有准确率 |
| [同级方法矩阵](能力矩阵-同级方法.md) | 输入层级、实际实现与可复现性比较 |
| [claims.json](claims.json) | 历史fix4的54条机器登记，非当前93场景结果 |
| [开销claims](claims-overhead-2026-10-28.json) | 独立开销批次的机器登记 |

正式结果在 [compare/results](../../compare/results/README.md) 中维护；图表、MANIFEST、机器指标和原始数据按实验查找，避免在工作稿中维护另一套数字。

比赛与演示材料分别见[比赛](../materials/competition/)和[演示](../materials/demo/)，SAFI原研究稿见[SAFI](../materials/safi/)。它们保留各自历史语境，不充当当前测量记录。

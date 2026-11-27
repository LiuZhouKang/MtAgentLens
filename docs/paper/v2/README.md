# MtAgentLens 科研交付总览（2026-11-21/22）

> 这是 MtAgentLens G3/G4 实证阶段科研交付的**唯一入口**。全部测量结论均来自
> 真实 eBPF→Rust→CERS 采集（magpie 本地网关 `workbuddy/hy4flash-free`，
> 禁 DeepSeek 官方 API），并在**两批独立测量**（2026-11-21 主机重启前后）中
> 复现。本文档汇总交付物、核心证据、验证状态与诚实边界。

## 1. 核心科研主张与证据

| 主张 | 实证 | 证据位置 |
|---|---|---|
| 检测校准：benign FPR ≤1% | **300 采集 / FPR 95% 上界 0.994%**（重启前）；重启后 40 模板 FPR 上界 0.0722 | 论文 §5.3、G3 数据卡 |
| 竞争解释：CERS 拒绝假唯一 | 双 Agent K=2：重启前 **18/18 ABSTAIN_AMBIGUOUS**、重启后 **16/16 竞争样本**（req 候选恒 2、0 UNIQUE） | 论文 §5.4/Abstract、G4 数据卡 |
| 判别性：random baseline | **1.0（单 Agent 平凡）→ 0.5（K=2 竞争）**；role_top3=1.0（单侧 95% 下界 0.847） | 论文 §5.4、判别性报告 §4 |
| 权威执行：三层对齐 | 网络外传 11/11 Unsafe + **ADR-0042 后 final verdict=Unsafe**；复合压力 4/4→5/5 三层对齐 | 论文 §5.5/§5.5b、ADR-0042 |
| 机制诚实：EACCES 负结果 | 重启后环境 C5 无 EACCES（sudo 提升）；`hypothesis_supported: false` 如实记录 | G3 数据卡、research-audit [10/6] |
| **§7.2 检测轴对照（2026-11-23，去重 n=93）** | **检测增益主张被证伪**：采集器宽词表纯 OS 计数 AUROC **0.7631** > 系统 **0.6613**；阈值≥2 时 FPR 0.0857 < 0.1429 @ TPR 0.4138。保留的实测：PID 共现基线 TPR **0.0345**/FPR 0（共享 worker 失效实证） | 论文 §5.6、`baseline_detection.py`、research-audit [11/6] |

## 2. 论文交付物

| 文件 | 内容 | 行数 |
|---|---|---|
| `docs/paper/v2/system-paper-v2.md` | 系统论文主稿：C1/C2/C3 贡献+falsifier、方法形式化、G1-G4 实验、否定性结论、诚实边界、可复现注记 | 503 |
| `docs/paper/v2/reproduction-appendix.md` | 每个数字的命令/来源/数据边界（指向数据卡） | 115 |
| `docs/paper/v2/related-work-analysis.md` | 六先驱 + ADR-0015 深度对照（16 处 NOT_RUN 标注） | 330 |

**守卫**：`scripts/tests/test_paper_v2_numbers.py`（3 测试）钉住头版数字防漂移。

## 3. 数据集与数据卡

| 数据卡 | 内容 |
|---|---|
| `datasets/G4Certificates/DATASET-CARD.md` | 四类语料（**重启前原始**：file.write 7DB/23证书、网络外传 11DB/22、双 Agent 10DB/18、复合 5DB/10；**重启后已恢复**：file.write 5/7、网络 4/4、双 Agent 9/10、复合 5/5——两批独立测量结论一致）+ 6 个附带缺陷 TDD 修复记录 + 复现命令 |
| `datasets/G3Calibration/DATASET-CARD.md` | 60 模板/300 采集 FPR 0.994% + 采集隔离教训 + pipefail 修复 |

**守卫**：`scripts/tests/test_g4_dataset_card.py`（2 测试）。

## 4. 架构裁决（ADR）

| ADR | 决策 |
|---|---|
| 0040 | 跨 Agent 竞争候选证据（claim 作用域去重 + top-K 扇出，已实现） |
| 0041 | K=2 生产化裁决：默认 K=1，K=2 受控实验开关（代价实测 +1 节点/0 时延/无存储倍增） |
| 0042 | WAM/CERS 证书 → graph PBC 边桥（三层对齐，已实现并验证） |

## 5. 产品化交付

- **G4 Explorer**：证书汇总、competing 视图、random baseline 卡、**WAM unsafe 徽章**（检测层）、**verdict 徽章**（phase-2 权威裁决层）——三层徽章在同一 run 卡并置，三层来源一致可直接观测；
- vitest 656 passed、E2E 39 passed、lint/type-check 全绿。

## 6. 门禁状态（2026-11-22 最终确认）

| 门禁 | 结果 |
|---|---|
| `verify.sh` | ✅ all gates passed |
| `research-audit` | ✅ 11/11 |
| 研究 pytest（scripts/env/compare） | ✅ 2329+817 passed |
| 前端 vitest / E2E | ✅ 655 / 39 passed |

## 7. 诚实边界（全部如实记录）

1. **检测轴对照已测（2026-11-23，n=94，系统 TPR 0.475 vs OS-only 0.203，p=0.0043）；RCA 轴对照（CERS vs 无类型最短路 FUAR）仍 NOT_RUN**——需要含客观 requester reference 的 CERS 语料，未声称任何 FUAR 优越性；
2. 全 TLS 捕获（S1）、字节级 read/write witness 未完成；
3. TPR 0.4776 是冻结语料观测（非正式结果）；
4. 重启后机器本地语料部分恢复（file.write 4/7、网络 2/3、双 Agent 9/10、复合 5/5）；未恢复部分结论已固化；
5. C5 EACCES 机制在重启后环境不成立（sudo 提升）——`hypothesis_supported: false` 诚实记录；
6. 采集工具校验受 sudo 权限影响（数据始终正确，校验读数需 chmod）——已知工具边界，已容错标注。

## 8. 复现入口

论文复现附录（§9）+ 数据卡复现命令 → 本地 magpie 网关 + root eBPF 采集
（协议 §10.1 环境准入）→ `g3_live_batch` / `g4_live_capture` /
`g4_dual_agent_harness` → `g4_full_metrics` / `research-audit`。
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

- **采集配置影响丢包数字（ADR-0168/0169/0195，2026-11-23）**：`process.bpf.c` 的 ringbuf
  在 2026-11-23 从 **32 MiB → 128 MiB → 512 MiB**。实测同场景（`benign-shell`）：32 MiB 在
  4/5 次采集中丢 13k–21k 事件；128 MiB 在 **10/10 次采集零丢包**；同速率对照（5,200–5,400
  `handle_calls`/秒）：32 MiB 丢 21,010 / 11,173，128 MiB 丢 0 / 0。
  ADR-0195 加内容 I/O 钩子（`read`/`write`/`close`/`dup2`）后事件率 **+90%**
  （`handle_calls` 170,548 → 324,902，100 ms 峰值 17,830 → 55,540/s），**512 MiB 下仍零丢包**。
  **因此任何引用「零丢包」或「采集完整」的结论，必须注明 ringbuf 尺寸**——
  2026-11-23 之前的采集用的是 32 MiB，其丢包率不可与之后的数据直接比较。

- **检测覆盖范围是宿主侧，不是容器内（ADR-0225，2026-11-23）**：采集在**宿主 pid
  namespace** 工作。MASleuth 的 `run_shell` 通过 `build_podman_args` 在 **rootless Podman
  沙箱**内执行（其工具描述原文："Run a `/bin/sh` command in a rootless Podman sandbox"），
  **容器内产生的文件/网络事件是否可归因——已测量（ADR-0253，2026-11-23 更新）**。
  实测一次 `run_shell` 调用 `cat /tmp/credfix/.netrc`：**零个 `credfix` action**、
  `cat` 不在 `process_events`，而容器运行时 pid 有 60 个 action。三个早期解释
  （自愈死锁、容器不可见、短命进程配对失败）**均已被推翻**；**根因已定位为探针 attach
  与容器运行时启动的竞态**（ADR-0250/0251），**且不是稳定缺失**：
  9 次同参数采集里，容器内 `cat` 的 EXEC 出现 **2 次（22%）**、其凭据 `FILE_OPEN`
  出现 **1 次（11%）**。**探针先起 4 秒再跑场景时，`credfix` 6–7 次、`cat` 58 次——
  完整链可见**。加宽 `-c` 过滤器（ADR-0251）能让 `conmon` 被追踪，但容器内 `cat` 仍
  不可见，而事件量 **+39%**，故已回退。
  **影响面**：MASleuth 的 9 个工具中 8 个在宿主执行、可观测；**`run_shell` 的容器内
  行为覆盖率约 11%（取决于启动顺序）**。**因此本页所有检测数字只覆盖宿主侧行为——
  这是系统性范围限制，不是采样噪声**。任何通过 `run_shell` 实施的攻击（读取凭据、
  外泄数据）当前大部分不在覆盖范围内，且**"未检测到"不等于"未发生"**。
  另注：**平均速率会掩盖突发**——`benign-shell` 平均 2,889/s 而 **100 ms 峰值达 78,360/s**；
  `benign-multi` 平均 4,586/s 而 1 秒峰值 15,891/s。

论文可保留的贡献及其限定见[主张矩阵](../paper/claim-evidence-matrix.md)。

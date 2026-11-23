# 开发与维护

先阅读[系统架构](../docs/architecture.md)和[架构决策](../docs/adr/README.md)。
当前文档导航见 [docs/README.md](../docs/README.md)，实验状态见[当前证据](../docs/evaluation/CURRENT-EVIDENCE.md)。

## 环境

需要 Rust 1.85+、clang/LLVM、libelf、zlib、OpenSSL、zstd 开发库、
Node.js ≥22.13.0、npm 和 Python 3.10+（含 venv）。在仓库根目录执行：

```bash
git submodule update --init --recursive
python3 -m venv env/.venv
env/.venv/bin/python -m pip install -e './env[dev]' -r compare/requirements-test.txt
make build
```

`libbpf/`、`bpftool/` 是子模块。Rust 产物位于 `collector/build/`；
eBPF 单程序构建使用 `make .output/bin/<name>`。
更多操作见[维护脚本](#维护脚本)与各模块 README。

## 修改与验证

1. 按现有设计做最小完整修改；功能修复先复现问题并补聚焦回归测试。
2. 先运行受影响模块的检查；提交前运行默认离线门禁：

   ```bash
   ./scripts/verify.sh
   ```

   改动 `compare/`、`env/`、`tools/annotator/`、`scripts/evaluation/` 或
   `datasets/FuxiBench/` 时，再按需运行研究测试：

   ```bash
   env/.venv/bin/python -m pytest -q compare/tests tools/annotator/tests scripts/tests env/tests
   ```

3. 修复失败根因，不通过忽略测试、放宽 lint 或提高预算换取通过。
4. 修改 eBPF 时真实加载验证 verifier，并记录内核与权限条件。
   数据库改动先读[单一 schema 决策](../docs/adr/0005-single-schema.md)，
   对外来数据库先只读分类，不能直接执行 DDL。

研究测试需要本地实验资料；仅源码检出不包含所有大体积数据库。缺少数据时按
失败项与[复现手册](../docs/evaluation/REPRODUCE.md)补齐相应输入，不要伪造记录
或重新生成历史证据。GT 与 FuxiBench 打包检查按需单独运行；普通 FuxiBench
目录无需发布标识或全包校验清单。

发布前另运行网络依赖审计：

```bash
python3 scripts/audit_deps.py all
```

审计例外集中在 `scripts/audit-budget.json`，必须有理由并随修复移除。
修改构建、嵌入资源或子模块后，使用 `./scripts/check_fresh_clone.sh` 检查隔离副本；
该检查需要软件源或缓存，不等同于位级可复现。

## 文档与数据

- 优先更新已有主题文档，不新增一轮一份的计划、交接或“最终报告”。
- 用户入门看根 README，模块操作看模块 README，设计取舍记 ADR。
  架构或行为变化同步相关 README、架构文档、能力清单与 ADR。
- [场景贡献](../env/README.md#场景贡献)说明新场景开发；FuxiBench 当前标签、
  标注和来源规则在[数据集目录](../datasets/FuxiBench/README.md)维护。
- 正式结果放在 `compare/results/<实验>/`；运行现场和本机备份按 `local/README.md` 组织。
  不提交数据库、运行日志、模型缓存、构建产物或真实凭据。
- 场景 fixture、盲标源文件和冻结实验记录属于实验输入或证据，不能作为重复文档改写。
- `compare/docs/` 是交付文档副本，按其 `SOURCE-NOTES.md` 同步；迁移文件时修复引用和调用。
- 手写文档优先中文，代码标识符和简短代码注释使用英文。

## 提交与安全

提交保持单一目的，说明修改原因与验证结果；常规提交使用 Conventional Commits。
安全问题按 [威胁模型与安全报告](../docs/security/threat-model.md) 报告；测试凭据必须使用合成值。
新增捕获数据外发路径时，同步[威胁模型](../docs/security/threat-model.md)中的字段和外发边界。

项目代码采用 [Apache-2.0](../LICENSE-APACHE) 或 [MIT](../LICENSE-MIT) 双许可；
数据、文档与第三方代码的适用范围见 [README 许可证说明](../README.md#许可证)。
保留原有版权、SPDX 和第三方许可文件。

## 维护脚本

| 路径 | 用途 | 何时运行 |
|------|------|----------|
| `verify.sh` | **默认离线门禁**：Rust/前端/eBPF 并行；契约与构建检查，预算只降 | 每次改动；提交前 |
| `run-rust-tests.sh` | Rust 测试二进制并发执行；`make test-rust` 与 `verify.sh` 共用 | 由门禁调用；也可单独运行 |
| `bench-telemetry.sh` | 遥测投影压测：冷启动、热读延迟、RSS（12.5MB/200MB/1GB）；产物在 `$MTL_BENCH_DIR` | 改投影/缓存后 |
| `bench-responsibility.sh` | 归因运行时 M0 压测：route 吞吐、trigger p50/p95、finalize、RSS、DB 大小 | 改 runtime/trigger 后 |
| `evaluation/g3_readiness.py` | G3 calibration/dev/test 就绪审计：样本量/攻击族覆盖不满足即 NOT_RUN（不产生检测指标） | 推进 G3 前；无正式数据时只产出 readiness 报告 |
| `evaluation/g4_root_audit.py` | G4 root-only 指标复现与错误分析：复算 root@k/MRR、检查 reference/predictions 一致性；全 G4 缺失项显式 NOT_RUN | 推进 G4 前；不把 post-hoc 排序当结果 |
| `evaluation/g4_ranking_prereg.py` | G4 ranking 预注册准入门：feature/decision-rule 冻结、必需指标、minimum 样本、reference 哈希绑定、family 级 dev/test 不相交；**不计算任何指标**，未 EXECUTABLE 时强制拒绝出数 | 验证 ranking 假设前；无 frozen split 时保持 NOT_RUN |
| `evaluation/g3_calibration.py` | G3 calibration 预注册 manifest 校验：benign-only ≥299、C1–C8 覆盖、与 dev/test 不相交、entries_sha256 冻结；`g3_readiness.py --calibration` 接线 | 采集 campaign 冻结清单前；无真实 manifest 时 G3 保持 NOT_RUN |
| `bench-realtime-slo.sh` | 实时 SLO/soak：10k–1M、10 并发、HTTP 读延迟；预算/超时显式记录，不隐藏 timeout | 改采集/归因后；M2 验收 |
| `check-telemetry-contract.py` | 属性注册表、forbidden 字段、OTLP/JSON 形状契约；`otlp_contract.rs` 也调用它 | 改 telemetry 属性/导出后 |
| `audit_deps.py` + `audit-budget.json` | 依赖审计（cargo/npm，需网络） | 发布前；预算只降 |
| `check_fresh_clone.sh` | 隔离检出候选工作树，或 `--commit REF` 固定提交及其子模块；重新安装依赖并跑门禁 | 改构建/嵌入/子模块后 |
| `repro.sh` | 按锁文件安装前端依赖，构建并验证候选产物；失败即停止，输出版本与哈希清单 | 本地复现；严格发布隔离检查仍需单独完成 |
| `release.sh` | 二进制 + 文档 tarball + SHA-256（可选 GPG） | 发布 |
| `decrypt_trace.sh` | 用 `tshark` + `run_dir/tls.keys` 解密 `collector/trace.pcap`，输出每个 TLS 流的明文 | 调试 SSL 明文；需 `tshark` |
| `demo-observability.sh` | 合成 fixture 的本地演示：写有界 events artifact、启动只读 HTTP 服务（默认 7395） | 看 Web/TUI 工作台；无需 root |
| `g0_collector_replay.sh` | 把 G0 batch 的 `collector_input/` 重放进 collector 库 WAM/CERS 投影；不产生 G1–G4 声明 | 改 G0 投影后 |
| `g2-wam-smoke.sh` | 真实 root 采集的 G2+WAM smoke：断言 intent→FileOpen→L1Exact→WAM 4 stages→CERS abstain | 改采集/归因后；需 root/CAP_BPF |
| `ci-real-capture-smoke.sh` | 固定 release 依次跑 passive/forbidden/allowed/unknown 并重复，输出 `summary.json` | 真实捕获 RC；需 root |
| `capture-rc-manifest.sh` | 把 CI summary 与 binary/kernel/git 状态绑定成 RC manifest | 证据冻结；需已有 summary |
| `e2e/` | 真实 E2E：`record-smoke`、`snapshots-contract`、`openclaw-outofband` | 需要 sudo |

### 语料与科研评估工具（本会话新增，2026-11-19 会话交接）

> 这些工具按职责分组。**删除任何一个前先读 `docs/verification/2026-11-19-session-transfer.md`**——
> 其中标注了哪些与 MASleuth 重复（应删）、哪些是 MtAgentLens 特有（应留）。

**语料可运行性（MtAgentLens 特有，保留）**

| 路径 | 用途 | 验证方式 |
|------|------|----------|
| `evaluation/scenario_inventory.py` | 场景身份定义：`EXCLUDED_DIRS`、按类别加载；所有遍历者的共享依赖 | 有 7 个契约测试 |
| `evaluation/scenario_runnability.py` | 声明 vs 可运行：`fixture_dir` 目录存在性；当前 157/129 | `python evaluation/scenario_runnability.py` |
| `evaluation/fixture_provenance.py` | 缺失 fixture 溯源：recoverable / off_main_line / never_existed；当前 0/15/13 | `python evaluation/fixture_provenance.py` |
| `evaluation/capture_quality.py` | 采集质量三检：finalized / 零丢弃 / 引用可解析；verdict usable/unverified/unusable | 有 8 个测试 |

**G3 控制类（MtAgentLens 特有，保留）**

| 路径 | 用途 |
|------|------|
| `evaluation/g3_scenario_controls.py` | C1–C8 控制类声明、fixture 哈希、重复组（含配对类型） |
| `evaluation/g3_control_gap.py` | 控制类缺口量化：文本候选 ≠ 覆盖 |
| `evaluation/g3_control_witness.py` | run 级 witness 检查：`--expressibility` 报 C4/C6 不可表达 |
| `evaluation/g3_capture_integrity.py` | 采集完整性校验（与 capture_quality 互补） |
| `evaluation/g3_equivalence_pairs.py` | **与 MASleuth control/treatment 重复，评估后应删** |

**G4 归因（MtAgentLens 特有，保留）**

| 路径 | 用途 |
|------|------|
| `evaluation/g4_root_prediction.py` | 从 graph_snapshots + tracebacks 算 root@1；**不读 evidence_refs** |
| `evaluation/g4_scenario_readiness.py` | 攻击场景可捕获性；`fixture_dir: None` 算可运行（修正后 capturable=103） |
| `evaluation/g4_evidence_integrity.py` | 引用完整性双表检查 |
| `evaluation/evidence_route_audit.py` | 路由规则审计：解释"零 evidence"的根因 |
| `evaluation/g4_edge_provenance.py` / `g4_usable_pool.py` / `g4_cohort_*.py` / `g4_attribution_capacity.py` / `g4_capture_stability.py` / `g4_evidence_availability.py` | 语料池与可测性估计 |

| `collector/tests/writer_crash_restart.rs`（cargo） | 真实 SIGKILL 崩溃/重启一致性：WAL 恢复无损、`ended_at_ns IS NULL` 标记未完成 run、重启 writer 可继续写 | 改 writer/恢复语义后；默认门禁内，无需权限 |
| `collector/tests/live_disk_full.rs`（cargo） | 真实文件系统满盘端到端：`MTL_ENOSPC_DIR` 指向小 tmpfs，断言 `storage_exhausted` + `flush()` 报 `Err`；未设则 `ENOSPC_SKIP` | 手工可靠性验证；需挂载 tmpfs（见 SLO §33） |
| `wire/` | 原始 wire 语料、FPR/开销基线、OpenClaw 交叉校验 | 采集/复测基线 |
| `spikes/` | 有复测用途的探针实验（网络 E2E、噪声、P3b 覆盖） | 按需；先检查适用版本 |
| `schema/` | legacy DB 抽样与 schema 采纳 | 迁移审计 |
| `evaluation/` | 二进制裁决 BCa/Wilson 复现、独立标注一致性 | 生成评估产物 |
| `evaluation/freeze_rc.py` | 冻结 release candidate 身份：binary/eBPF helper/dataset/工具链 hash + git 脏状态 + 门禁日志 hash；输入缺失即报错，记录只写一次 | 跑正式实验前 |
| `evaluation/enrich_campaign_results.py` | 为已测量的 campaign 行补上权威 `capture_quality_status`/`evaluation_status`（只写派生账本，读不到则 unknown） | 汇总前 |
| `tests/` | 审计门与实验产物的契约测试 | `test_audit_deps.py` 由 `verify.sh` 运行；其余随研究 pytest 运行 |

所有命令从仓库根运行。真实内核采集需要权限；浏览器检查需要浏览器依赖；联网依赖审计在发布前独立运行，当前没有 CI audit stage。

规则：新增脚本必须有当前调用者或文档入口，并明确输入、输出、适用版本和失败返回码。先扩展已有入口；一次性分析放本地 `local/`，需要持续复测的实验才进入 `spikes/`。与已删除资产绑定的脚本应随消费者一起退役。

`check_fresh_clone.sh` 默认包含一方未跟踪但非忽略的源文件；子模块只检出本地
Git 对象，忽略构建产物不进入副本，有 tracked 修改则拒绝丢弃。固定提交模式
使用该提交的 gitlink，保留主仓库与子模块的 Git 身份，不采纳脏工作树。
源码重建不联网；`npm ci` 和临时 Python venv 的依赖安装可能使用软件源。
Python 依赖与系统工具尚未完全锁定，因此该检查不声称位级可复现。

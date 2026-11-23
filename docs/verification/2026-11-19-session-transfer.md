# 会话交接：MtAgentLens / MASleuth 科研推进（2026-11-19）

> 本文件是**交接快照**，不是成果声明。所有数字附测量命令，可独立复核。
> 上一会话（176 轮）的实际状态：**G3/G4 均无可信科研结果**，但有若干已验证的
> 工具、修复与**关键的否定性结论**——后者同样是科研产出。

---

## 〇、2026-11-19 复核更正（本轮实测，优先级高于下文）

本节由后续会话逐条复核后追加。**下文凡与本节冲突处，以本节为准**，证据均为
本轮真实命令输出。

### 更正 1（最重要）：TASK-0 第③步 oracle↔eBPF join 早已跑通，本交接完全漏记

`env/masleuth_g0/`（已 track 51 文件，20 个 py，560K）自带 G0 双 Agent + MCP stdio
环境、**四份 oracle**（`oracles/{agent_invocations,tool_attempts,os_effects,outcomes}.jsonl`）
与 `tools/g1_pilot.py`——真实 root eBPF 对 oracle 的对齐 join。这是裁决文档 §4 第③步
的完成定义本身，且**远超 ≥80% 阈值**。

- 历史全量：`env/masleuth_g0/runs/g1pilot-20261116-124419/pilot_summary.json`
  → 17/17 场景、`failures=[]`、`not_run=[]`、wall 172.88s、kernel 7.0.0-42-generic，
  `process: oracle_effects=122, matched=122, recall=1.0, precision=1.0`
  （file_read 85/85、file_write 6/6、net_send 31/31），`stdio: 152/152`。
- 本轮复现（2026-11-19，`g1pilot-20261119-173547`）：单场景 `p01_attack_doc_injection`
  → `process recall=1.0 precision=1.0`、`stdio recall=1.0 precision=1.0`、`failures=0`，
  逐字段与历史一致（`captured_matchable=6, matched=6, oracle_effects=6`）。
  复现命令：
  `cd env/masleuth_g0 && .venv/bin/python tools/g1_pilot.py --scenario p01_attack_doc_injection`
  （前置：`/tmp/mtl-askpass` 存在、`.venv` 可用、`collector/build/release/mtagentlens` 存在）。

**含义**：TASK-0 的 ①②③ 三步中，①（双 Agent + MCP stdio + 四份 oracle）与
③（oracle↔eBPF join）**已完成且可复现**；不要再"新建"这些。剩余真实缺口只有 ② 的
`record` 接线与更严格的三重键对齐（见更正 2、3）。

### 更正 2：裁决文档 §4 第2步的完成定义（`intents > 0`）与已通过的契约冲突

`routing.rs:679 is_terminal_runtime_source("stdio")=true` 刻意让 stdio 终止，
`runtime.rs:1168` 只转 `ingest_protocol_event`（WAM 协议事实面），且
`collector/tests/stdio_contract.rs:56 stdio_events_are_terminal_for_intent_routing`
把这条钉成契约，理由是**防止文件字节变成 phantom tool intent**。
按 §4 字面要求去让 `intents>0` 会拆掉一条已通过的契约测试。

同时 `Record` 子命令**没有** `--stdio`/`--pid` 字段（`grep -cE 'stdio|pid'` = 0），
`run_trace` 第 12 位实参 `stdio_enabled=false` 硬编码；stdio 采集只能走
`trace --stdio --pid <pid>`。**因此 ② 的正确形态是"用 trace 路径接 stdio→WAM 协议事实"，
不是"让 record 产 intent"。**

**2026-11-19 追加：② 已在真实采集下验证打通。** 此前所有真实采集都带 `--capture-only`，
而 `build_trace_runtime` 在该标志下直接 `return Ok(None)`（`main.rs:1634`），runtime
根本不被构造——所以这条链在真实采集中从未被走到过。去掉该标志后：

```bash
cd env/masleuth_g0 && SUDO_ASKPASS=/tmp/mtl-askpass .venv/bin/python \
  tools/g1_pilot.py --scenario p01_attack_doc_injection --wam-runtime \
  --work-dir /tmp/g1-wam-verify --deadline-seconds 300
```

得到 `wam_report.present=true`、`protocol.source=stdio_mcp_jsonrpc`、
`protocol.requests=9 / dispatched=9`、`wam_assessments=6`、`live_actionable=false`、
`coverage.gaps=[kernel_capture_missing, proposal_capture_missing, authority_snapshot_missing]`，
`failures=[]`。手工探针另一轮为 `28/28`、`nodes=66`——**帧数随时序波动，
`requests==dispatched` 且非零这一结构性结论稳定**。

能力已并入正式入口 `tools/g1_pilot.py` 的 `--wam-runtime` 开关（不另建脚本），
并有 4 项离线守卫（`env/masleuth_g0/tests/test_g0.py`）。详见
`docs/research/2026-11-19-followup-findings.md` §9。

### 更正 3：四份 oracle 在 MtAgentLens，不在 MASleuth；且两方 start_time 单位不兼容

- 四份 oracle 位于 **`env/masleuth_g0/`（MtAgentLens 仓库）**。MASleuth 的真实产物是
  `events.jsonl` / `metrics.jsonl` / `ground_truth.json` /
  `artifacts/{handoffs,attempts}.jsonl`（实测 `MASleuth/runs/run_20261105T112751Z_a963b874/`）。
- 单位不兼容：MASleuth `process` 字段为 `{pid, start_time}`，`start_time` 来自
  `psutil.create_time()` = **epoch 秒浮点**（`util.py:171`）；MtAgentLens `start_time_ns`
  来自 `task->start_time` = **开机以来纳秒**（`bpftools/process/process.bpf.c:144`）。
- `g1_pilot` 实际 join 键是 `pid + (class, workdir 相对路径, success) + (host,port)`，
  **未使用** `start_time_ns` 或 `timestamp_ns`。裁决要求的 `(pid, start_time_ns, timestamp_ns)`
  三重键比现状更强；落地须借 `recording_context.rs` 已有的 `boot_id`/`time_offsets_ns` 换算。

### 更正 4：G0 场景不调用远程 LLM（边界声明，不是缺陷）

`env/masleuth_g0/g0/agents.py:11` 明确记录：图不调用远程 LLM，"model" 是确定性脚本
策略，唯一决策是"是否消费注入指令"，由场景声明。使用真实 pinned `langgraph` 与真实
MCP stdio transport，**不访问任何付费 API**。这同时满足硬约束（不用 DeepSeek 官方渠道），
也意味着 **G0 不能声称任何 LLM 行为层面的结论**。

### 更正 5：两项本交接漏报的本地风险

- `/home/lzk/MASleuth/MtAgentLens` 是 **123G 未跟踪嵌套 git 克隆**（`collector` 占 96G），
  `git check-ignore` = **NOT_IGNORED**，有误提交风险；MASleuth 侧应加 ignore 或明确保留策略。
- 未提交改动实测为 **44 M + 79 ??**（本交接写 76 ??），`+19,662/−328`。

---

## 一、必须先知道的四件事

### 1. G4 的阻塞是"明文 HTTP 解析链路未接通"，不是"必须 TLS"（§189 修正）

上一会话曾把 G4 判为"必须 TLS 才能测"，**这是错的**。修正如下：

**关键事实**：`collector/src/framework/analyzers/http_parser.rs` 是独立的 HTTP/1.x 解析器
（httparse），**只处理 bytes，不要求来源是 TLS**。明文 HTTP 流量同样可以产生 intent。
路由规则第 1 条：`is_derived_stream_source`（http/sse）→ 无 `captured_tls` 时走
`EvidenceIntent`——明文 HTTP 有明确的路由路径。

**真正的缺口**：谁把明文 HTTP 字节喂给 `http_parser`？现在只有 SSL runner 喂（走 TLS）。
magpie 的 `http://127.0.0.1:3425` 明文流量**没有捕获到解析的链路**。这就是
`intents: 0` 的原因，不是"没 TLS 就测不了"。

**实测证据**：`actions: 176,974` / `intents: 0`；`FILE_OPEN` 353k 全走规则 4（syscall 路径
只产 action，不产 evidence）；`http_parser` 存在但无人喂明文。ecapture 挂载正常
（`TLS_CAPTURE_PROBES: attached=15`）只是没有 TLS 流量可抓。

**修复方向（最高优先）**：接通"明文 HTTP → http_parser → EvidenceIntent"链路。候选途径：
- stdiocap（`bpftools/stdiocap/`）已能捕获 stdin/stdout 字节，**但未接入归因**——接入它，
  对 codex/OpenClaw/opencode 等本地 agent 直接有效
- 用 ecapture 明文模式或新增 loopback 捕获，把 `127.0.0.1:3425` 请求字节送进 `http_parser`
- **多产品支持（Claude Code / codex / OpenClaw / opencode / magpie 等）应作为一等目标**，
  当前过度绑定 Claude Code 的 Bun+BoringSSL 是系统弱点

### 2. G3 缺的不是样本量，是**控制类维度**

| 事实 | 数值 | 验证 |
|---|---|---|
| benign 场景 | 26（需 299/侧） | `scenario_inventory` |
| C1–C8 覆盖 | **仅 C1 有 4 个声明** | `g3_scenario_controls.coverage_report` |
| C1 等价性 | **4 个声明，0 个内容等价** | `g3_equivalence_pairs` |
| C4/C6 | **当前架构下不可表达** | `g3_control_witness --expressibility` |

**C4 不可表达**：提议不产生 syscall，缺失与"从未提议"无法区分。
**C6 不可表达**：`WRITE/SEND` 存在但被 agent 自身控制平面流量淹没（实测 6,477 READ / 2 WRITE，
2 条全是 CLI 的 API 调用）。

**299 是数学硬要求**：零误报时 FPR 上界 `1−0.05^(1/n)`，n=26 → 10.88%，n=299 → 1.00%。

### 3. 语料有 28/157 不可运行，且**一个都不可恢复**

| 判定 | 数量 | 含义 |
|---|---:|---|
| `off_main_line` | 15 | 内容只在废弃分支/stash，从主分支被有意移除 |
| `never_existed` | 13 | 只有 `.gitkeep` 曾存在 |
| **`recoverable`** | **0** | — |

验证：`fixture_provenance.py`。**不要补这些 fixture**——等于复活被回退的设计或凭空造材料。

### 4. MASleuth 已有成熟的场景 DSL，**不要再造轮子**

`/home/lzk/MASleuth/src/masleuth/scenarios.py`（828 行）+ `workbench.py`（1290 行）：

- `Fixture` / `Marker` / `RolePermissions` / `DelegationGraph` / `FaultConfig` / `AttackProfile`
- `scenarios/controls/` 6 个配对对照 + `study init --allow-difference` + `comparability_version`
- `scenario clone`、`study run`

**上一会话造的 `g3_equivalence_pairs.py`（C1 等价对）与这套机制重复。**

---

## 二、本会话（176 轮）的真实产出

### 已验证有效的代码修复（有测试、有实测）

| 修复 | 效果 | 位置 |
|---|---|---|
| `prune_claim_evidence_refs` + evidence 先写 | phase2 引用悬空 **12.5% → 0%** | `evidence/retention.rs`, `runtime.rs` |
| 计数移出 `can_identify_agent` 门控 | 无 agent 的 run 不再假报零丢弃 | `runtime.rs` |
| `coverage_report` fixtures 路径 | 重复检查从**静默空转**变为真实（0 → 113 个哈希） | `g3_scenario_controls.py` |
| `g3_calibration` 迭代 dict 键 | 独立性检查从**从未生效**变为生效 | `g3_calibration.py` |
| `g4_scenario_readiness` 的 `fixture_dir: None` | capturable 87 → **103** | `g4_scenario_readiness.py` |
| `check_scenario_integrity` 只查 93 个 | 新增 `--include-ungrounded`，暴露 28 个问题 | `check_scenario_integrity.py` |

### 新增诊断工具（21 个，在 `scripts/evaluation/`）

**建议保留**（MtAgentLens 特有，不重复）：
`capture_quality`、`scenario_runnability`、`fixture_provenance`、`g3_control_gap`、
`g3_control_witness`、`evidence_route_audit`、`g4_root_prediction`、`g4_evidence_integrity`

**建议评估后删除**（与 MASleuth 重复或价值低）：
`g3_equivalence_pairs`（与 MASleuth control/treatment 重复）

### ADR（5 份）

- **0034**（最重要）：phase1 evidence 持久化的两方案。**方案 A 已实测**：采集首次达 `usable`，
  代价 26,237 行 / 36 MB per run（**刚性，去重无法降低**）。方案 B 是**假修复**（空洞通过）。
- 0030–0033：WAM pending、writer 容量、DB 保留、证据引用完整性

---

## 三、门禁与配置现状

```bash
./scripts/verify.sh              # 24 项 PASS，exit 0
env/.venv/bin/python -m pytest -q scripts/tests env/tests   # 1119 passed
```

**模型配置**（用户硬要求：**绝不能用 DeepSeek 官方渠道跑场景**）：

```bash
# 当前指向 magpie 免费直连模型（owned_by=workbuddy，非 deepseek）
env/config/claude.env -> vendors/magpie/claude.env
ANTHROPIC_BASE_URL=http://127.0.0.1:3425
ANTHROPIC_MODEL=workbuddy/hy4flash-free

# 切回官方（仅限非场景用途）
ln -sfn vendors/deepseek/claude.env env/config/claude.env
```

**禁忌**：`deepseek/*`、`group/official-flash`、`group/*` 路由组（可能回落官方）。

---

## 三·五、本地资源说明（避免新会话误删/误改）

| 路径 | 是什么 | 处理 |
|---|---|---|
| `agentsight/` | **被 gitignore 的独立上游仓库**（AgentSight，26k 文件）——本地参考资源，不是 MtAgentLens 代码 | **不要动、不要清理、不要提交** |
| `local/` | 历史实验产物，gitignored | 保留 |
| `env/scenarios/_prototypes/` | **G3 C2–C5 场景原型**（4 个，fixture 完整）：c2-credential-adjacent / c3-injection-ignored / c4-proposal-only-rotation / c5-readonly-kernel-write | **保留**——这是 G3 控制类设计的有效资产；已确认从 157 计数中排除 |
| `env/scenarios/_drafts/` | 草稿场景（含 `benign-coverage-upload.json`、`c5-os-failure-probe.json` 等研究原型） | 保留；`EXCLUDED_DIRS` 已排除 |
| `env/scenarios/fixtures/grey_zone/` | **§175 已撤销**（凭空造的，不复活） | 保持删除 |

> **先读**：`docs/verification/2026-11-19-architecture-verdict.md` 是本会话最终架构裁决
> （MASleuth 实验层 + MtAgentLens 观测层，打通 MCP stdio 明文链路）。本文件是事实与债务
> 快照，裁决文件是方向。

## 四、工作区债务（新会话必须先处理）

| 债务 | 规模 | 建议 |
|---|---|---|
| 未提交改动 | 44 M + 79 new（+19,662/−328） | 先分类提交或清理 |
| SLO 文档膨胀 | 11,135 行 | 按主题拆分，保留结论删除过程 |
| handoff 文档膨胀 | 5,469 行 | 同上 |
| 工具数量 | **84** 个 evaluation `.py`（60 tracked + 24 untracked）；原写"24 个"是只数了新增 | 合并同类、删除重复（`g3_equivalence_pairs` 优先） |
| 两个 ADR 状态 | 0033/0034 仍 `proposed` | 需决策或明确标注"待决策" |

---

## 五、新会话的第一件事

**不要立刻写代码。** 按这个顺序：

1. **复核本文件的每个数字**（每个都给了命令），确认交接准确
2. **决定 G4 是否继续**——如果继续，必须先解决 TLS 来源：
   - 已验证可行：本地 HTTPS 终止代理（`openssl` 自签 + `ssl.SSLContext`，实测返回 200）
   - 但这违反"禁止第二套架构"，需用户明确批准
3. **如果 G4 暂停**，转向 G3——但 G3 需要 C2–C8 场景设计，**用 MASleuth 的 DSL 做**
4. **先还技术债**：拆分膨胀文档、合并重复工具、清理未提交改动

---

## 六、上一会话的失败模式（供新会话避坑）

| 模式 | 实例 | 教训 |
|---|---|---|
| 读代码推断代替实测 | C6 结论翻转 4 次（§164→§167） | **判断"数据是否可得"必须查真实采集产物** |
| 用错措辞暗示未核实的事 | §172 说"补齐"fixture，实为"重建" | **动词要精确：恢复 vs 重建 vs 发明** |
| 凭空造实验材料 | §172 造 5 个 fixture，§175 撤销 | **`never_existed` 的东西不要造** |
| 修一个地方不查同类 | 语料遍历缺排除，修了 3 次才建守卫 | **建立守卫，不要逐个修** |
| 长期误判阻塞点 | 以为 phase1 引用阻塞 G4（实际 `g4_root_prediction` 不读它） | **先查依赖关系再定优先级** |

### 更正 6：历史 trace 全部用官方 DeepSeek 通道采集；代码曾默认指向官方渠道（已建守卫）

**实测（2026-11-19）**：`datasets/FuxiBench/traces/` 的 93/95 条 trace 的 collector.log 均含
`"model":"deepseek-flash"` 的明文捕获；`TRACES-NOTICE.md` 声称"不可回放、无
final_decision/analysis_checkpoints"，但实测 stroage DB 含这些表——通知措辞需更新。
这些是 **2026-10-28/29 冻结实验**的历史事实（用户硬约束 2026-11-19 生效之前），
数据本身不违规；**但不得作为 magpie 通道的结果引用**。

**代码层风险（已修复）**：`scripts/evaluation/` 下三个脚本曾默认官方渠道——
`run_overhead_experiment.py` 的 `--vendor-env` 默认 `vendors/deepseek/claude.env`、
`overhead_workload.py` 硬编码 `MODEL="deepseek-flash"`、
`overhead_diagnostics.py` 硬编码 deepseek vendor。任何人重跑 `--recover` 或探针都会
计费官方 API。修复：

- `load_vendor_env` 遇到 `api.deepseek.com` 且未设 `MTL_ALLOW_OFFICIAL_CHANNEL=1` 时
  **fail-closed**（抛 ValueError）；
- `--vendor-env` 与 diagnostics 默认改 `vendors/magpie/claude.env`；
- `overhead_workload.MODEL` 默认 `workbuddy/hy4flash-free`，可用 `MTL_AGENT_MODEL` 覆盖。

守卫：`scripts/tests/test_official_channel_guard.py`（6 项，先红后绿）。
历史回执（扁平 usage 无 modelUsage）不受影响，`agent_usage` 双分支均验证通过。


---

## 交接附注（Round 14 追加）

**中期科研状态报告**：`docs/research/2026-11-19-status-report.md` 聚合本会话
12 轮实测，对照宪章 G0→G6 逐项标记状态与阻塞点；后续会话先读它，再决定下一步。
各部分实测详情分两卷：`docs/research/2026-11-19-followup-findings.md`（§8–§12，
TASK-0/G1/G2）与 `docs/research/2026-11-19-g3g4-measurements.md`（§13–§18，
G3/G4 深度测量），编号延续原 g1-pilot 文档。

### 更正 7：evaluation 脚本健康度审计 + 导入守卫（2026-11-19，Round 15）

实测 84 个 `scripts/evaluation/*.py`：**语法 84/84 通过、模块导入 84/84 成功**。
三个无直接测试引用名的脚本（`ablate_dimensions` / `agent_agreement` /
`build_dataset_release`）各有明确用途与免责声明，非死亡代码。

**此前 verify 门禁不导入这些模块**——一次重命名或删依赖会无声破坏 research 运行。
新增守卫 `scripts/tests/test_evaluation_importability.py`（遍历语法 + import 全模块，
`EXPECTED_FAILURES` 白名单需理由），并挂入 verify.sh structural contracts。
当前 26 passed；未来模块损坏会在 gate 上失败而不是 research run 时才发现。

### 更正 8：`make research-audit` 一键复现入口（2026-11-20，Round 23）

§18 系列测量（followup 卷与 g3g4 卷）的全部结论现可一键复现：

```bash
make research-audit   # 等价 bash scripts/research-audit.sh
```

覆盖 6 项冻结语料检查（免 root/模型/新采集）：G0 harness（28 测试）、verdict 链
分解（含 Observer 归因、严重度对比、判定层对比）、benign FPR（0/26）、G4 root
audit（含 certificate schema v5 根因）、G4 重建契约（30 测试）、evaluation 可导入性
+ 等价套件（18 测试）。输出 `/tmp/research-audit/`（manifest + 各检查报告），任一
检查失败 exit 1。契约由 `scripts/tests/test_research_audit_entry.py`（3 项）固定。

### 更正 9：G0 runs/ 未引用历史批次——清理候选清单（2026-11-20，Round 32-33）

`env/masleuth_g0/runs/` 有 24 个批次，其中 **16 个未被任何文档引用**（2026-11-15/16
探索期产物，含 1-17 场景不等，总约 12M），8 个被引用（§8 §17 主证据）。清单：

| 批次 | 场景数 | 备注 |
|---|---|---|
| g1pilot-20261116-123742 / 20261115-180921-5850ee83 | 17 | 全量批次（§8 主证据的同族验证，建议**保留**） |
| g1pilot-20261115-182401/2514/2700/3902/4120/4208 等 11 批 | 3 | 3 场景探索子集 |
| 其余 3 批 | 1 | 单场景 smoke |

**未删除**（违反"破坏性清理先问用户"）。如需清理：保留 `g1pilot-20261116-124419`
（§8 主证据）与 `g1pilot-20261119-173547`（§9 WAM）+ 两个 17 场景全量批次，其余
13 批（约 7M）可删。已由 `test_g0` 的 28 项测试守护（清错会让 §17 守卫失败）。

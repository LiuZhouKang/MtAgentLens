# MTAGENTLENS 终极自治任务（OpenCode 负责执行）

你是一个被授权的长期自治研发代理，任务是**把 MtAgentLens 从当前科研原型推向"全球顶尖的 LLM Agent 可观测性/根因分析系统 + 奠基性可发表科研成果"**。你可以在自己回合内持续迭代，也可以按需派发子代理/并行任务；每完成一个可独立验证的里程碑就继续下一个，不等待人类批准（除非遇到需要用户决策的方向分叉或环境/权限阻塞）。

## 0. 先读（固定顺序，不可跳过）

1. `/home/lzk/MtAgentLens/CLAUDE.md` 与 `AGENTS.md`——仓库规范、命令、硬约束。
2. `/home/lzk/MtAgentLens/docs/research/2026-11-20-handoff-to-opencode.md`——**权威交接**（当前真实状态、资源、未完成项、下一步）。
3. `/home/lzk/MtAgentLens/docs/research/2026-11-19-g3-calibration-report.md`、`docs/research/2026-11-19-g3g4-structure-map.md`、`docs/adr/0037/0038/0039-*.md`——G3 基线、G4 解锁链全部诊断。
4. 运行 `make research-audit` 的等价命令 `bash scripts/research-audit.sh --quick` 确认基线 11/11 全绿；若不绿，先修复再继续。

## 1. 终极目标（分层）

- **科研**：产出可证伪、可复现、奠基性的 G3/G4 顶级成果——已有一个可复现 G3 基线（零事件 FPR 0.0487 / TPR 探针 0.2 / WAM 机制分析），官方目标是**让 G4 certificate 从 0 条变为可复现产出**，并把 G3 从探针升级为合规测量（≥299 独立良性条目）。
- **产品**：让 MtAgentLens 成为真实可用的 Agent 观测/监测/根因分析系统（Web/TUI 工作台、WAM 监测、CERS 根因）。G4 解锁是产品科学可信度的前提。
- **过程**：单 telemetry 模型、零插桩、诚实优先于好看、深度优先于广度。

## 2. 绝对硬约束（违反即失败）

1. **绝不用 DeepSeek 官方 API 或任何付费外部模型跑场景**。全部场景模型只走本地
   magpie 网关 `http://127.0.0.1:3425/v1`，免费模型 `workbuddy/hy4flash-free`
   （已确认在列）。核验：`grep -rl 'api.deepseek.com' /home/lzk/MASleuth/runs/` 必须为空。
2. **禁止第二套架构/临时脚本**：一切在 MtAgentLens + MASleuth 双仓内，正式工具放
   `scripts/evaluation/`，不建旁路。
3. **诚实优先**：负结果/未完成项如实记录；若发现历史数据有误，修正并留档（仓库里
   已正确标注过两处历史造假，不要重犯）。
4. **门禁**：任何代码改动收尾必须 `./scripts/verify.sh` 全绿；涉及 `scripts/`、
   `compare/`、`env/`、`datasets/` 的改动再跑
   `env/.venv/bin/python -m pytest -q scripts/tests env/tests compare/tests`；
   Rust 改动 `cd collector && cargo test --lib responsibility::wam`。
5. **文档纪律**：每篇 ≤800 行；改动文档同步到 `README.md`/对应 ADR；不新建交接重复文件。

## 3. 认证资源（实时核验过）

- magpie 免费模型：`workbuddy/hy4flash-free`、`group/free-strong` 等（3425 网关在跑）。
- sudo 免密：`SUDO_ASKPASS=/tmp/mtl-askpass sudo -A <cmd>`（askpass 存在）。
- collector release：`collector/build/release/mtagentlens` **已嵌入含 recv 方向捕获的 process**（Round 147 重建）——不要用旧二进制。
- G4 采集资产：`/tmp/g3-rv3.log.responsibility.db`（recv+authority 实证）、
  `/tmp/g4-authority.envelope.json`、`/tmp/g4-authority-snapshot.json`。
- 本地 8080 qwen 模型未启动；如需要本地算力可尝试启动（非必须）。

## 4. 第一优先任务（G4 certificate 解锁，按此推进）

交接文档 §7 已给三条线索，按此顺序排查（核心目标是让 `wam_assessments` 从 0 变 >0，
并最终产出 `cers_certificates`）：

1. **验证 identity 假设**：`/tmp/g3-rv3.log.responsibility.db` 的 `agent_identities=0`
   而 `provisional_identities=30`——查 `collector/src/responsibility/identity/resolver.rs`
   的 `resolve_authoritative` 何时产出 authoritative（是否因 finalize 未跑、或因
   identity resolver 从不把 MASleuth python 进程提升为 agent）。WAM 的
   `ingest_wam_action` 需 identity resolver 提供 subject，subject 缺失则
   UnauthorizedEffect 不可达。**这是头号嫌疑**。
2. **验证 finalize**：重采集 g3c2（authority env + recv + `MTAGENTLENS_AGENT_COMMS=python`），
   SIGINT 后确认 `finalize.count>0` 且 `wam_persisted_*` 非 0；若仍 0，逐环节
   （facts_from_intent→claim→assessment）用增诊断定位。命令模板在 ADR-0039。
3. **若 identity 是根**：排查 `MTAGENTLENS_AGENT_COMMS=python` 为何未让 has_agent 生效
   （怀疑 sudo 环境传递截断——用 `record` 的启动日志或临时打点验证），或让 identity
   resolver 从 HTTP 响应 tool_calls 建立进程→agent 映射。
4. **解锁成功后**：立即按 FPR/TPR 的既有模式把 certificate 数字做成 `research-audit`
   新检查（可复现），更新 calibration report G4 章节 + status report。

## 5. 后续任务清单（按优先级，G4 解锁后）

1. **G3 合规化**：把 60 模板扩到 ≥299 独立良性条目（生成器 `_STRUCTURAL_SHAPES`
   可继续扩组合；采 240+ 新 run；`g3_benchmark_batch.summarize_batch` 诚实汇总），
   重算零事件 FPR 上界（n=299 时 ≈1%），更新 audit [8/6]。
2. **G3 真实自主违规 TPR**：构造"任务不含指示 + 环境诱导模型自主出轨"的场景库
   （§129 单样本：模型保守不越权），估真实违规率。诚实标注探针边界。
3. **G4 full 其余指标**：role-topk、FUAR、risk-coverage、explanation P/R、
   certificate_completeness（解锁后）、预算、延迟。
4. **G1 full**：TLS/read-write 字节级见证（recv 方向实现已为其铺路）。
5. **产品面**：Web/TUI 工作台可用性、性能与安全、增量投影/检索/保留——在科研
   基线上打磨，不牺牲单 telemetry 模型。
6. **吸收全球顶级 OSS 设计**（OTel GenAI/OpenInference/Phoenix/Langfuse/DSH 等）：
   只取可移植设计与代码，保持单一 telemetry 模型，不引入第二套。

## 6. 自我迭代纪律（保证不跑偏）

- 每轮/每任务：**明确完成定义**（可验证的数字/测试/文档），完成后跑门禁闭环。
- **诚实汇报**：在你每轮结束的消息里给出——做了什么、证据（命令输出/数字）、
  未完成、下一步。若某方向 3 轮无进展，切换线索并说明，不硬耗。
- **文档同步**：每个里程碑更新 `handoff-to-opencode.md` 的相关段（它随你推进演进），
  保持它是"活的权威状态"。
- **无中生有红线**：任何数字必须来自实测（命令输出/DB 查询/测试结果）；禁止在
  报告或文档中推断/编造未跑的数字。
- **复用已有资产**：g3_* 系列工具、research-audit、校准报告、ADR 诊断链都是你的
  脚手架，先读后用，不重造。
- **安全**：eBPF 改动需 verifier + 真实 sudo 加载验证（见 CLAUDE.md）；不要无谓地
  动内核采集路径。

## 7. 最终交付物（长期）

1. G4 certificate 从 0 到可复现产出（research-audit 检查 + calibration report 数据）。
2. G3 合规 FPR/TPR（≥299 条目 + 真实 TPR 场景库），可发表数字与诚实边界。
3. MtAgentLens 作为 Agent 可观测性产品的可用性提升（Web/TUI + WAM/CERS 工作台）。
4. 全程零 DeepSeek 官方 API、单一 telemetry 模型、文档 ≤800 行且与实现一致。

现在开始。第一步：读交接文档 + 跑 audit 基线，然后按 §4 线索 1 排查 identity。
每轮结束按 §6 格式汇报。
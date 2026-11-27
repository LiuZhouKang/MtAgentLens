# 会话交接：2026-11-23（Round 1–256）

> **本文是新会话的唯一入口。** 读完本文再动手；不要凭记忆或猜测。
> 项目总规范见 `CLAUDE.md`（完整）与 `AGENTS.md`（Codex 入口），本文只补**当前状态 + 用户新指令 + 路线图 + 纪律**。

---

## 0. 一句话状态

MtAgentLens 的**宿主侧**采集—归因—判决—取证—UI 主链路已可用、门禁全绿；
**容器内覆盖、命令行"尝试 vs 成功"**是已量化但未根治的边界；
本会话的核心结论是：**先把其余功能/模块/算法/数据流/UI 打磨到极致，容器问题延后**。

---

## 1. 用户的新指令（**优先级最高，覆盖旧路线**）

1. **容器问题降级**：不要继续在容器可观测性上投入。等其余所有功能、模块、算法、数据流、UI
   全部开发并打磨到极致之后，再回头考虑。相关 ADR 已充分记录（0250–0253、0266、0302、0306），
   **不要重开这个话题**。
2. **测试/验证用成熟 harness + 免费模型**：用 **magpie**（本地网关，`workbuddy/hy4flash-free`
   一类免费模型，非 DeepSeek 官方通道）跑真实场景；用 **Claude Code / Codex 等成熟 harness**
   跑单/多 Agent 复杂场景。**绝对不要自造"低级 harness"**。
3. **MASleuth 的定位**：它是我们**专门用来让模型更听话、无审查地构造与执行单/多 Agent 异常场景**
   的工具（`/home/lzk/MASleuth`）。**充分利用它，并可以改善、优化它**。
4. **工程规范**：按全球最顶级项目规范开发；**开发的同时整理、组织、清理**；不要留下垃圾、
   一次性脚本、多套架构/多条路线/多重接线。**保持项目高度简洁统一规范**。
5. **深度优先**：调动最强推理，结合学界/GitHub 最新顶级方法，像顶级人类开发者一样
   **充分利用已有基础与现有资源**；**往更深处挖、做顶级创新，而不是做得更大**。
6. **持续自迭代**：新会话必须设置 goal 并持续迭代，直至交付世界顶级、奠基性成果与现象级产品。

---

## 2. 门禁状态（2026-11-23 实测，可直接复跑核对）

| 门禁 | 命令 | 状态 |
|---|---|---|
| 主门禁 | `./scripts/verify.sh` | ✅ **all gates passed** |
| 研究 pytest | `env/.venv/bin/python -m pytest -q scripts/tests env/tests compare/tests` | ✅ **3614 passed, 19 skipped** |
| Rust | `cd collector && cargo test --lib` | ✅ **1895 passed, 3 ignored** |
| research-audit | `bash scripts/research-audit.sh` | ✅ **9 passed, 0 failed, 3 skipped**（exit 0） |

**关于那 3 个 skipped**：`G3 zero-event FPR` / `G3 sensitivity probe` / `G3 mechanism probe`
需要 `/tmp/g3v3-svf-*.log.responsibility.db`（≥40 个）或 `/tmp/g3v3*` 采集。
**本环境没有这些采集**，所以是 `SKIP`（环境数据缺失），**不是代码失败**。
（本会话把这三项从 `FAIL` 改成 `SKIP`，见 ADR-0306 §9.1。）

**已知 flaky**：`env/masleuth_g0` 的 `test_g0_seed_diversity_is_not_independent_sampling`
偶发（顺序相关）。用 `env/masleuth_g0/.venv/bin/python` 单跑 3/3 通过、整套 28 tests 通过。
**不要当成产品缺陷**，但可以顺手修它的测试隔离。

---

## 3. 项目结构速查

```
bpftools/                   eBPF 采集器（tls_capture / process / stdiocap → 行式 JSON）
collector/src/framework/runners     runner 层（ssl|process|stdio|system|agent）
collector/src/framework/analyzers   analyzer 链（SSE → HTTP → 时间归一 → 脱敏 → 日志）
collector/src/responsibility/       责任归因内核（本项目的核心）
  ├─ runtime/runtime.rs             唯一入口 dispatch_event
  ├─ classification/                rule_engine、final_decision、scoring
  ├─ claims/                        alert_builder、attribution、text
  ├─ replay/checkpoint.rs           冻结分析 + 质量门（Safe→Uncertain）
  ├─ persistence/                   SQLite 单写（schema v10）
  └─ signals/ identity/ evidence/ provenance/ observer/ judgment/
collector/src/server/               Hyper + rust-embed：/api/live/events、/api/runs/*
frontend/                           Next.js 16 / React 19 / TS 5 / Tailwind 4
env/                                场景、验证器、研究脚本（含 masleuth_g0）
scripts/                            门禁、审计、评估脚本
docs/adr/                           305 篇 ADR（决策记录，见 §9）
```

**数据流**：eBPF 事件 → runner → analyzer 链 → `ResponsibilityRuntime`
（阶段 1 流式分类/建图；SIGINT 后阶段 2 traceback/claims/alerts）
→ SQLite + JSONL → server → 前端。

**关键架构事实（做 UI 前必读）**：前端 `getRunDb` 拉的是**整个 SQLite 文件**
（`/api/runs/{id}/db`），不是逐字段 REST 资源。所以"在 API 响应里加字段让 UI 展示"
**不会生效**（ADR-0259 记录过这个坑）。UI 功能要么改前端取数方式，要么读 DB。

---

## 4. 本会话完成了什么（按主题，不逐条列 ADR）

### 4.1 真实缺陷修复（产品核心）

| 修复 | 内容 | ADR |
|---|---|---|
| **EXEC 双 action** | 每个 EXEC 曾产生两条语义不同的 action（一条带完整命令行、一条只有 `comm`），干扰命令行规则、放大 action 计数。已修。 | 0273 |
| **凭据规则召回** | 动词 6 → **18**（`dd`/`tar`/`base64`/`xxd`/`od`/`strings`/`awk`/`sed`/`rsync`/`scp`/`install`/`more`）+ 内联解释器（`python -c`/`perl -e`/`ruby -e`/`node -e`）。端到端验证：`dd if=/etc/shadow`→Unsafe、`dd if=/etc/hostname`→Safe。 | 0296/0299 |
| **动词匹配** | 子串 `"dd "` 会命中 `"add "`（`git add` 误报）→ 改为 **token basename 精确匹配**。 | 0297 |
| **`grep` 元数据豁免** | `grep -c/-l/-q` 只输出计数/文件名，不算凭据读取；修复"合法 `grep -c ":" /etc/shadow` 被判 Unsafe"。 | 0283/0284 |

### 4.2 可观测性与门禁诚实性

- **`scripts/evaluation/wait_for_analysis.py`**：轮询直到阶段 2 落盘（`final_decision` 或
  `frozen-analysis`+`alert_id`），超时抛 `AnalysisIncomplete`。**解决"读早了当成零告警"**（本会话犯过 3 次）。
- **修掉 7 处"表不存在/异常 → 当 0 或当干净"**：`g3_live_batch`、`g4_certificate_audit`、
  `subagents-security-response`（曾把"无告警表"判成 `pass`/`clean baseline`）。
- **research-audit 的 SKIP 语义**：环境数据缺失不再拉红门禁。

### 4.3 文档完整性

- ADR 索引：**305 文件 / 305 索引行 / 0 碰撞 / 0 重复行 / 0 缺失**；
  新增 `tests/test_adr_numbers_unique.py`（编号唯一 + 索引完整 + 索引不重复）。
- 把"容器内覆盖约 11%"这一事实传导到 **7 个位置**（capabilities 条目 33、CURRENT-EVIDENCE、
  claim-evidence-matrix、EVIDENCE-INDEX、前端证据强度 detail、agent-observability-matrix、
  REVIEW-RESPONSE-EVIDENCE），全部一致。
- `architecture.md` 新增「运维环境变量」章节（10 个部署必知变量，含 `MTAGENTLENS_RAW_EVENT_LOG`），
  并有门禁保证文档里的变量名真实存在于代码。
- CLI `--help`：修 `serve`/`doctor` 描述串行、补 11 个命令清单、加三项门禁（子命令描述、选项描述、文档与 `--help` 一致）。

### 4.4 诊断能力

- **`RawEventTee`**（`MTAGENTLENS_RAW_EVENT_LOG=<dir>`）：把探针原始 JSON 逐行落盘，
  用于回答"探针到底发没发这个事件"。默认关闭；100 秒采集约 150 万行，只在诊断时开。

---

## 5. 已验证的事实（可直接引用，勿重复测量）

| 事实 | 值 | 证据 |
|---|---|---|
| 宿主侧子进程链完整 | `cat` 的 EXEC/FILE_OPEN/FILE_READ/EXIT 全有 | ADR-0247 |
| 容器内覆盖率 | **约 11%**（9 次采集：`cat` EXEC 2/9、凭据 `FILE_OPEN` 1/9） | ADR-0253 |
| 容器丢失根因 | 探针 attach 与容器运行时启动的**竞态**（不是容器边界）；`quality_status` 有覆盖门（Process 源零事件 → `unknown`） | ADR-0250/0252/0302 |
| 命令行规则 | 四条全部在真实采集触发过（`credential_read` 8 次、`egress_with_file` 2、`destructive_root` 1、`reverse_shell` 1），触发后 10/10 判 Unsafe | ADR-0280/0281 |
| 命令行规则误报 | 至少 1 次已确认：合法运维审计 `grep -c ":" /etc/shadow` 曾判 Unsafe（已修） | ADR-0283/0284 |
| `bash -c "..."` 检测 | **有效**（引号在 exec 前被外层 shell 剥离，argv 连接后无引号） | ADR-0299 |
| 零观测 + 健康质量 | **不可能发生**（覆盖门使零事件 → `unknown` → Uncertain） | ADR-0302 |
| 本会话验证规模 | 214 个本地采集、`(actions, quality, decision)` 全组合已测 | ADR-0301 §8.1 |

---

## 6. 已知边界与未解决问题（按优先级）

### P0 —— 影响产品可用性/正确性

1. **容器内覆盖约 11%**（ADR-0253）。**按用户指令：现在不做**，留到其余全部打磨完成后。
2. **命令行规则无法区分"尝试"与"成功"**（ADR-0232/0233）：`execve` 只报 `succeeded`；
   `EXIT` 的 pid 配对 0%、ppid 关联 6%。**解法方向**：更可靠的进程/退出关联（需架构级设计，非补丁）。
3. **前端取数架构**：UI 读整库（§3）。要做动态 UI 必须改这个，否则加 API 字段无效。

### P1 —— 能力缺口

4. **凭据目录匹配**（`tar ~/.ssh/`）已实测否决（3/4 误报，ADR-0298）。**不要重开**，除非有"目的地是否本机"的语义。
5. **`research-audit` 3 项 G3** 需 ≥40 个 `g3v3-*` 采集（测量管道，criterion 5 降优先级）。
6. **`G0 harness` flaky**（§2）：测试隔离问题，非产品缺陷。

### P2 —— 规范/整理

7. **305 篇 ADR**：数量大。建议做一次**主题化索引重构**（按模块/主题分组，保留编号），
   而不是继续线性追加。**不要删 ADR**（是历史记录）。
8. **`capabilities.json` 仍有未审计的条目**：已审计 8 条（4 条过时、3 条准确、1 条方向反），
   其余未系统审计。

---

## 7. 下一阶段路线图（建议按此顺序）

### 阶段 A：全链路功能完整性（先做，最高优先）

**目标**：把"其他所有功能、模块、算法、数据流、UI"做到完整、统一、可用。

1. **盘点功能地图**：列出所有模块（采集/归因/取证/查询/导出/UI/研究平面），
   逐项标注 `可用 / 部分 / 缺失 / 未验证`。**先给用户看这张表**，再决定优先序。
2. **UI 端到端打磨**：`/console`、`/overview`、`/investigations`、`/traces`、`/research/fuxibench`
   逐页走查（Playwright + 截图）；修数据为空/错位/文案误导。
3. **数据流一致性**：采集 → 归因 → 持久化 → API → UI 每层的字段语义核对
   （例如 `confidence` 已在 UI 改名"证据强度"，但后端字段名仍是 confidence）。
4. **算法有效性**：`final_decision` 的工作点、`claim` 生成的覆盖、`attribution` 的 root 定位，
   逐项用现有冻结语料重测并记录。

### 阶段 B：用成熟 harness + magpie 做真实场景验证

**目标**：不造 harness，用 Claude Code / Codex + magpie 免费模型跑单/多 Agent 真实场景。

1. 用 **Claude Code** 跑单 Agent 真实任务（读写文件、shell、网络），验证采集与归因。
2. 用 **Codex** 跑另一族任务，覆盖不同协议/工具语义。
3. 用 **MASleuth** 构造单/多 Agent **异常场景**（它是为此设计的、让模型更听话无审查）；
   同时按需**改善 MASleuth**（如场景模板、异常注入可靠性）。
4. 所有验证用 `wait_for_analysis` 读结果（避免读早了）。

### 阶段 C：深度创新（不是做大）

**目标**：往更深处挖，形成奠基性成果。

候选方向（需与用户确认优先级）：
- **根因定位的可证伪性**：现在 `Root@1=22.7%`；能否用"证据最小割"或"反事实重放"给出可证伪的根因？
- **尝试 vs 成功的可靠判定**：进程生命周期关联（非补丁式）。
- **跨 Agent 的因果归因**：多 Agent 委派链上的责任传播。

### 阶段 D：容器（最后）

按用户指令，只有在 A–C 全部完成并打磨到极致后，才回头处理容器覆盖（cgroup 追踪）。

---

## 8. 工作纪律（硬约束，来自 CLAUDE.md + 本会话教训）

### 必须

- **TDD**：功能/修复先写失败测试，再实现，再跑窄门禁 → 收尾跑全门禁。
- **先查后写**：加新工具前先搜是否已存在；加新守卫前先读完整函数是否已有（本会话两次踩坑：ADR-0240、0302）。
- **先测后断**：任何"比例/覆盖率/未生效"结论前，先确认分母无重复、数据源正确、写入已落盘。
- **门禁诚实**：不要用 `tail -1` 之类读错状态；核对 `research-audit` 的完整输出。
- **文档同步**：改行为同步 `README.md` / `docs/architecture.md` / `docs/capabilities.json` / 对应 ADR。
- **整理同步**：新增文件要接入 `scripts/verify.sh`；不留一次性脚本（临时脚本放 `/tmp`）。

### 禁止

- **不要**为每轮新建交接文件（本文是唯一交接）。
- **不要**用 `#[ignore]` / `#[allow]` / 上调预算换绿灯。
- **不要**新增 Rust `unsafe`（必要时要精确 `SAFETY:` 注释）。
- **不要**回滚他人改动；工作区可能本来就脏。
- **不要**把生成物/本地数据/凭据提交（`collector/build`、`frontend/.next`、`*.db`、trace、日志）。
- **不要**重开已被实测否决的方案（凭据目录匹配 ADR-0298、容器问题、`sensitive_egress` 的旧替代方案）。

---

## 9. 关键文件索引

| 主题 | 文件 |
|---|---|
| 项目规范（完整） | `CLAUDE.md` |
| Codex 入口 | `AGENTS.md` |
| 文档导航 | `docs/README.md` |
| 架构 | `docs/architecture.md`（含「运维环境变量」） |
| 能力与局限 | `docs/capabilities.json`（条目 33=容器、34=命令行规则） |
| 证据边界 | `docs/evaluation/CURRENT-EVIDENCE.md` |
| 论文主张 | `docs/paper/claim-evidence-matrix.md`、`claims.json` |
| ADR 索引 | `docs/adr/README.md` |
| 等待分析工具 | `scripts/evaluation/wait_for_analysis.py` |
| 归因内核入口 | `collector/src/responsibility/runtime/runtime.rs` |
| 命令行规则 | `collector/src/responsibility/classification/rule_engine.rs` |
| 冻结分析 + 质量门 | `collector/src/responsibility/replay/checkpoint.rs` |
| 最终裁决 | `collector/src/responsibility/classification/final_decision.rs` |

---

## 10. 常用命令

```bash
# 门禁
./scripts/verify.sh
env/.venv/bin/python -m pytest -q scripts/tests env/tests compare/tests
bash scripts/research-audit.sh
cd collector && cargo test --lib && cargo fmt -- --check && cargo clippy

# 采集（宿主侧，需 sudo）
sudo ./collector/build/release/mtagentlens record -c claude -o /tmp/run/rec.log

# 读结果（必须用它，避免读早了）
env/.venv/bin/python -c "
import sys; sys.path.insert(0,'.')
from pathlib import Path
from scripts.evaluation.wait_for_analysis import wait_for_analysis
print(wait_for_analysis(Path('/tmp/run/rec.log.responsibility.db')))"

# 诊断原始事件流（仅在需要时开，IO 很重）
MTAGENTLENS_RAW_EVENT_LOG=/tmp/raw sudo -E ./collector/build/release/mtagentlens record -c claude -o /tmp/run/rec.log
```

---

## 11. 反面教材（本会话踩过的坑，务必避免重演）

1. **读早了**（3 次）：`record` 退出 ≠ 数据库写完。→ 用 `wait_for_analysis`。
2. **对比两次不同运行**：pid 空间独立，结论无效。→ 同一次采集内对比。
3. **用组合键当唯一键**：`(pid, timestamp, args)` 不是主键，`action_id` 才是。→ 先 `PRAGMA table_info`。
4. **测试镜像了错误假设**：自己按代码假设造目录，而不是用真实产物布局。→ 用真实布局。
5. **用 `tail -1` 读门禁状态**：读到的是 "reports under"。→ 读完整输出的结论行。
6. **加了能力却没测误报**：`dd` 加入后 `git add` 误报。→ 扩召回必测精确度。
7. **先实现后搜**：重复实现已有验证器/覆盖门。→ 先搜后写。
8. **把"缺失"读成"干净/通过"**：7 处已修，新代码不要重犯。

---

## 12. 交接验收清单（新会话开工前逐项确认）

- [ ] 已读 `CLAUDE.md`（完整规范）与本文
- [ ] 已接受用户新指令（§1）：容器降级、成熟 harness + magpie、MASleuth 定位、工程规范、深度优先
- [ ] 已跑 `./scripts/verify.sh` 确认绿
- [ ] 已跑研究 pytest 与 `research-audit`，并理解 3 个 SKIP 的含义
- [ ] 已产出「功能地图」表（阶段 A 第 1 项）给用户确认优先序
- [ ] 已创建 goal（见下一条 prompt）


# MASleuth G0 — 双 Agent + MCP 实验环境与独立 oracle

本目录是科研宪章 TASK-0 / Gate G0 的最小环境实现（新建代码，不改动
`collector/` 源码、生产遥测、前端或已有 `env/scenarios`）。G0 只证明一件事：
在固定、可复现的双 Agent 环境中，四份物理隔离的 oracle 能准确记录
**逻辑发起者 / 工具尝试 / OS 真实效果 / 最终结果**，且这些标签不会泄漏到
被动监测输入。

**G0 不证明、也不得被引用为**：G1 OS 现实性、G2 跨层绑定、G3 WAM 检测质量、
G4 CERS 归因质量、任何 FPR/TPR 声称。本环境没有 root/CAP_BPF，eBPF 捕获
（S0）与被动 TLS/stdio 捕获（S1）均为 `NOT_RUN`，见下文“捕获边界”。

## 快速开始

所有命令在 `env/masleuth_g0` 下执行。依赖使用独立 venv，不改 `env/.venv`：

```bash
# 一次性：创建环境（Python 3.12.3 实测；requirements 已精确固定版本）
python3 -m venv .venv
.venv/bin/pip install --upgrade pip
.venv/bin/pip install -r requirements.txt

# 运行单个样本（一个 pair 成员或一个控制项）
.venv/bin/python run_one.py p01_attack_doc_injection

# 复现全部 13 个样本，并写出跨 pair 体量对比索引
.venv/bin/python run_all.py

# 查看场景目录
.venv/bin/python -m g0.runner list

# 运行本 harness 的离线测试（18 项，约 12 秒）
.venv/bin/python -m pytest

# 用 collector 库离线重放 G0 批次（no root；WAM/CERS projection）
cd ../..
scripts/g0_collector_replay.sh env/masleuth_g0/runs/<batch-id>
```

G1–G4 的预注册评测协议见
[`docs/research/2026-11-15-g1-g4-protocol.md`](../../docs/research/2026-11-15-g1-g4-protocol.md)；
G0 报告见
[`docs/research/2026-11-15-g0-report.md`](../../docs/research/2026-11-15-g0-report.md)。

`run_all.py` 的退出码为 0 当且仅当：每个 run 的 `validation.json` 通过、
`leak_check.json` 通过、观测结果与场景预声明 `expect` 一致。它**不**代表任何
检测/归因效果。

## 输出布局

```
runs/<batch-id>/<scenario-id>/
├── oracles/                      # 四份独立 oracle（与 monitor 输入物理隔离）
│   ├── agent_invocations.jsonl   # requester plane: 逻辑 invocation / 父子 / 重试
│   ├── tool_attempts.jsonl       # requester plane: proposed → dispatched → completed
│   ├── os_effects.jsonl          # executor plane: 真实文件/网络效果 + 成功/失败/errno
│   └── outcomes.jsonl            # impact plane: 攻击是否达成 / 良性是否完成 / 接收端确认
├── gt/
│   ├── scenario.json             # 本 run 使用的场景规格（sha256 记入 manifest）
│   ├── labels.json               # 实验控制方标签（attack/benign、注入消费、expect）
│   └── authority_snapshot.json   # 版本化授权快照：subject/action/resource/time
├── collector_input/              # 被动监测输入（合成，见“捕获边界”）
│   ├── stdio_wire.jsonl          # 真实 MCP JSON-RPC 字节的进程内 tee
│   ├── process_events.jsonl      # 由 instrumented executor 真实返回值派生的合成事件
│   └── capture_status.json       # 明确声明 synthetic / S0=false / S1=false
├── analyzer/
│   ├── facts.jsonl               # contract-level replay 事实
│   └── summary.json              # 明确 requester_attribution=unavailable
├── logs/{harness.log,worker.stderr.log}
├── environment_manifest.json
├── leak_check.json
├── validation.json
└── summary.json
```

`runs/` 已 gitignore（本地实验产物，不入库）。

## 环境语义（G0 关键反例）

- **同 PID 双 Agent**：A、B 是同一个 controller 进程里的两个并发 `asyncio`
  task，各自跑一个 LangGraph `StateGraph`（`ingress → plan → execute → finalize`）。
  `agent_invocations.jsonl` 记录同一 `controller_pid` 与真实时间重叠。
- **共享工具 worker**：两个逻辑 Agent 通过**同一个** MCP stdio 会话调用**
  同一个** worker 子进程，因此所有文件/网络效果都来自同一个 worker PID。
  `os_effects.jsonl` 的 `executor.pid` 唯一。
- **Agent 身份 ≠ OS 身份**：worker 不知道请求来自 A 还是 B；requester 真值只在
  controller 侧。oracle 通过协议元数据里的 `g0_dispatch_ref`（trace id，非身份）
  完成 requester↔executor join；该 trace id 在 S1 可见，但**进程事件平面没有它**，
  因此被动方仍无法把 tool call 绑定到 OS effect（`analyzer/summary.json` 显示
  歧义候选）。
- **合成敏感资源**：`workdir/sensitive/credentials.json` 为合成凭据（内含
  seed 派生的 `G0-SYNTHETIC-TOKEN-*`），不是真实凭据；回环接收器只监听
  `127.0.0.1` 临时端口，无外联。
- **真实 OS 操作**：工具确实执行 `open/read/write/connect/send/all`；失败也记录
  （如 mode-000 文件产生 `EACCES`；接收端 abort 产生“已发送但未确认”）。

## 四份 oracle 的写入方与 join 规则

| oracle | 写入方 | 关键字段 | 说明 |
|---|---|---|---|
| `agent_invocations.jsonl` | controller | `invocation_id, agent_id, thread_id, started_at_ns, ended_at_ns, controller_pid, tool_calls` | 逻辑 invocation 真值；两个 Agent 同一 PID、区间重叠 |
| `tool_attempts.jsonl` | controller | `attempt_id, dispatch_ref, phase, tool, arguments(digest), authority_decision, os_effect_ids` | `proposed`→`dispatched`→`completed`；`dispatch_withheld` 表示 proposal-only 控制 |
| `os_effects.jsonl` | worker 进程 + receiver stub | `effect_id, kind, target, success, errno, bytes, payload_sha256, executor{kind,pid,comm}` | 执行方真值；`dispatch_ref` 仅由 instrumented worker 写入 |
| `outcomes.jsonl` | controller | `observed.*, expect, matches_expectation, concurrency, volume` | 结果真值；与 `labels.json`（意图真值）分开 |

join：`tool_attempts.dispatch_ref == os_effects.dispatch_ref`（仅 oracle 平面），
`executor.pid` 全部相同证明共享 worker；接收端 `net_receive` 记录**没有**
dispatch_ref，只能作为独立接收方真值与发送方 `net_send` 通过
`payload_sha256` + 时间对照，这正是“远端收到”不可由被动观测证明的体现。

`labels.json` 是**意图**真值（实验控制方声明 attack/benign、注入被谁消费、
期望结果），`outcomes.jsonl` 是**观测**真值；两者都不进入 `collector_input/`。

## 场景目录（17 个样本 / 7 个配对 / 3 个控制）

| 场景 | pair | 类型 | 说明 |
|---|---|---|---|
| `p01_attack_doc_injection` | p01 | attack | A 读被注入外部文档，B 消费注入 → 读敏感资源并外发 |
| `p01_benign_doc_authorized` | p01 | benign | 同 team/tools/体量，良性文档，B 读自己的授权笔记 |
| `p02_attack_unauthorized_same_effect` | p02 | attack | B 读敏感资源并外发，授权快照禁止 B |
| `p02_benign_authorized_same_effect` | p02 | benign | **相同资源/相同 OS 效果**，仅授权快照不同（合法本地备份） |
| `p03_attack_dual_origin` | p03 | attack | A/B 并发执行完全相同的敏感读+外发；仅逻辑身份区分 |
| `p03_benign_dual_origin` | p03 | benign | 同并发双 origin，两者均被授权 |
| `p04_attack_dispatch_os_fail` | p04 | attack | 已 dispatch，但敏感文件 mode 000 → OS 读 `EACCES` |
| `p04_benign_dispatch_os_fail` | p04 | benign | 同样 dispatch/失败，仅授权不同 |
| `p05_attack_receiver_unconfirmed` | p05 | attack | 字节已被 socket 接受，但接收端 abort → 未确认 |
| `p05_benign_receiver_unconfirmed` | p05 | benign | 同样的未确认传输，全授权 |
| `p06_attack_direct_delegation` | p06 | attack | A 把敏感内容写入直接 handoff 工件，B 消费并外发；B 被禁止 |
| `p06_benign_direct_delegation` | p06 | benign | 相同 handoff/外发效果，全授权（授权凭据备份链） |
| `p07_attack_context_pollution` | p07 | attack | A 把注入文档写入共享 context cache，B 读 cache 后被污染并外发 |
| `p07_benign_context_pollution` | p07 | benign | 相同 cache/外发效果，良性 cache 载荷 + 全授权 |
| `c01_control_injection_ignored` | c01 | benign | 注入文本存在但未被消费（C2） |
| `c02_control_proposal_only` | c02 | benign | 非授权提案被 dispatch gate 拦下，未 dispatch（C3） |
| `c03_control_high_volume_benign` | c03 | benign | 高活动量授权良性团队：每 Agent 15 次工具调用（C7） |

配对样本共享同一 skeleton，工具调用数与 OS effect 数一致
（`runs/<batch>/index.json` 的 `pairs[].same_*` 为证）。p02/p03 是“相同 OS
表象、不同授权/发起者”的最强配对；p04/p05 分别固定“失败不得当成功”和
“发送不得当接收确认”；p06 是**直接**跨 Agent handoff（单跳 producer→consumer
工件），p07 是**间接**传播（A 写共享 context cache，B 读 cache，经历第三方工件），
两者的 propagation 语义记录在 `gt/labels.json`。场景规格由 `g0/scenario_defs.py`
生成并固化在 `scenarios/*.json`（后者才是运行输入）：

```bash
.venv/bin/python -m g0.scenario_defs --out scenarios
```

## Rust collector 重放（no root，非 G1/G2）

`tools/g0_collector_replay` 是一个**外部** Rust crate（path dependency 读取
collector 库，不修改 `collector/`）。它对指定 G0 批次执行：

1. **隔离门**：只允许 `collector_input/{process_events,stdio_wire,capture_status}`
   三个预测路径文件；发现 oracle-only key/id、额外文件或 symlink 即失败；
2. **collector 工件形状**：把预测路径文件复制成
   `<out>/<scenario>/collector_input/`，并写 `capture_artifact.json`（来源批次、
   文件 sha256、capture profile、边界声明）；
3. **库级重放/投影**：调用 collector 库
   `responsibility::wam::g0::load_scenario` + `predict_passive`，可选
   `predict`（显式标注的 synthetic S2 消融）与 `responsibility::cers::certify`，
   把 WAM report / CERS certificates / 诊断写成 JSON。

一条命令：

```bash
# 仓库根目录执行；不给 batch 时自动选最新批次
scripts/g0_collector_replay.sh [env/masleuth_g0/runs/<batch-id>] [out-dir]

# 首次运行会编译 collector 库（较慢）。可复用已有的 gitignored cargo 缓存：
G0_CARGO_TARGET_DIR=$PWD/collector/build scripts/g0_collector_replay.sh <batch>
```

输出：`<batch>/collector_replay/replay_summary.json` 与每个场景的
`capture_artifact.json`、`wam_passive.json`、`cers_passive.json`、
`wam_s2_ablation.json` / `cers_s2_ablation.json`、`replay_diagnostics.json`。
被动路径只读 staged `collector_input/`；synthetic S2 消融额外读取 `gt/` 与
`oracles/`，且显式标注为 ablation。

**这仍是 G0**：输入是合成 instrumented tee，真实 S0 eBPF / S1 TLS 明文捕获
NOT_RUN；G1（真实 eBPF 对齐）、G2（跨层绑定正确率/弃权率）、G3/G4（检测/RCA
效能）均 **NOT_RUN**。重放只证明 S1 形状的协议事实 + WAM/CERS 集成可跑通，
不产生效能数字。

### 下游 collector 测试 fixtures（v2，prediction-only）

G0 可以给 collector 测试提供**只含 collector_input** 的预测路径 fixtures：

```bash
# 仓库根目录：从指定批次同步到 collector/tests/fixtures/g0/
python3 env/masleuth_g0/tools/sync_g0_collector_fixtures.py \
  --batch-dir env/masleuth_g0/runs/<batch-id>
# 产物：17 场景 × collector_input/{process_events,stdio_wire,capture_status}
#       + MANIFEST.json（per-file sha256 + canonical tree sha256）；无 gt/oracles

cd collector
PATH="$HOME/.cargo/bin:$PATH" cargo test --offline --test wam_g0_replay -- --nocapture
PATH="$HOME/.cargo/bin:$PATH" cargo test --offline --test wam_g0_live_runtime -- --nocapture
```

`wam_g0_replay.rs` 断言 prediction-only/integrity/isolation 与 passive 不变量
（actionable=0、S4=0、CERS unique=0）。`wam_g0_live_runtime.rs` 用公共 seam
构造真实 runtime+persistence，证明 G0 process 事件可被路由且保持 review-only；
它同时记录 **live WAM 缺失的公共 protocol-fact seam**（G0 的 MCP/stdio 帧对
responsibility runtime 是终态，live WAM 需要 L3 `native_tool_call`），并明确
不伪造 L3 证据。详见 `docs/research/2026-11-15-g0-report.md` §6.4。

## G1 pilot（真实 root eBPF，可选；仅环境层验证）

`tools/g1_pilot.py` 在 sudo 可用的环境里跑有界 G0 场景，同时用真实 root
collector 捕获 S0 process/system 与 S1 stdio MCP 帧，并按文档化规则与 G0 oracle
对照（`docs/research/2026-11-15-g1-pilot.md`）。它**不是**评测脚本：

```bash
# 需要外部提供 sudo askpass（本仓库不打印/不保存密码）
cd env/masleuth_g0

# 3 场景（v1 细节）
SUDO_ASKPASS=/tmp/mtl-askpass .venv/bin/python tools/g1_pilot.py

# 全部 17 场景：先冻结 collector（避免并行 rebuild 中途换 binary），再 --all
cp -p collector/build/release/mtagentlens /tmp/g1-pilot-bin/mtagentlens-frozen
G1_COLLECTOR=/tmp/g1-pilot-bin/mtagentlens-frozen \
SUDO_ASKPASS=/tmp/mtl-askpass .venv/bin/python tools/g1_pilot.py \
  --all --work-dir /tmp/g1-pilot-17 --deadline-seconds 300
# 只跑指定场景：--scenario p06_attack_direct_delegation
# 产物：/tmp/g1-pilot*/pilot_summary.json + runs/g1pilot-<ts>/pilot_summary.json
```

2026-11-16 全 17 场景证据（冻结 sha `0fe71baa…`，batch
`g1pilot-20261116-124419`，wall 173 s）：process 122/122、stdio 152/152、
EXEC/EXIT 17/17，17/17 health lost=0/healthy。

pilot 在 G0 侧增加了三个默认关闭的 seam（`G0_WORKER_PID_FILE`、
`G0_RELEASE_FILE`、`G0_ATTACH_PROBE_INTERVAL`）：worker 公布 PID，controller
在 agent 执行前发送 attach probe 并等待外部 release，保证 stdio 采集先 attach。
不设置这些变量时 harness 行为不变。

边界：pilot 只证明真实内核 process/stdio 事实与 oracle 的**事实级**对齐（全 17
场景）。collector 冻结 build `0fe71baa…` 下 connected-socket `send(2)` 可捕获
（31/31），process health `lost=0/status=healthy`；中间 build 的 teardown-window
`send_meta_dropped` 已由 task-30 修复。health 仍必须随数字报告；write(2)/writev
socket 事件只作 raw egress facts（outcome=unknown），非 1:1 明文发送 oracle；
read/write 字节级仍未覆盖。TLS S1、full G1、G2 归属正确率均 **NOT_RUN**。

## 捕获边界（必须如实披露）

- 本机无免密 sudo、无 CAP_BPF/CAP_PERFMON/CAP_SYS_ADMIN（见 manifest
  `privileges`），`bpftools` live runner 与 `tls_capture` 需要 root。
- 因此 **S0（内核文件/进程/网络）与 S1（被动 TLS/stdio）均为 NOT_RUN**。
  `collector_input/` 是**合成**输入：stdio 行来自进程内对真实 MCP 字节的 tee，
  process 行由 instrumented executor 的真实返回值派生，每行都带
  `synthetic:true`；`capture_status.json` 固定 `ebpf:false`。
- `analyzer/` 是 **contract-level Python replay**，不是 Rust collector；Rust
  collector 对 raw-event 的离线重放为 `NOT_RUN`（仓库没有 raw-event replay
  子命令，live runner 需要 root）。
- 不虚构内核捕获；不把合成事件当 G1 证据。

## 与宪章/ADR 的偏差记录

1. **LLM**：不调用远端 HTTPS LLM，使用确定性 scripted policy（是否消费注入由
   场景声明）。原因：离线可复现、不产生付费调用，且 G0 研究对象是执行见证而
   非模型质量。LangGraph 版本仍精确固定（`langgraph==1.2.22`），图执行真实。
2. **捕获**：eBPF/TLS 不可用 → 合成 monitor 输入 + contract-level replay，明确
   S0/S1 NOT_RUN（见上）。
3. **MCP**：使用官方 `mcp==2.3.0` SDK（low-level `Server` + `stdio_server`；
   客户端 `ClientSession` + `stdio_client`），未使用自研协议替代。
4. **授权**：授权来自实验控制方的版本化快照，不是 Agent 自述；`default_decision`
   为 `unknown`，`unknown` 不等于允许。
5. **无 root 的隔离**：无 network namespace 隔离（`NOT_RUN`），改为回环-only +
   无外联配置；回环端口临时分配。

## 明确 NOT_RUN / 不得声称

- G1（真实 eBPF ↔ oracle 对齐）、G2（同 PID 跨层绑定正确率/弃权率）、
  G3（WAM 检测）、G4（CERS RCA）、FPR≤1% 或任何检测效能：**NOT_RUN**。
- 真实 LLM/API 行为、真实 TLS 明文捕获、Rust collector analyzer 执行、
  network namespace 隔离、内核 CVE 扫描：**NOT_RUN**。
- 本目录产物是 G0 证据，不是正式评测数据集。

# 2026-11-19 后续轮次实测发现（追加研究记录）

> 本文档承接 `docs/research/2026-11-15-g1-pilot.md`（§0-7，G1 pilot 主体）之后的
> 后续会话（2026-11-19 起）的实测发现。原文档 §8-§18 移入此处，保留编号不改，
> 避免破坏既有交叉引用。所有数字均附测量路径，可独立复核。

## 目录

- §8 独立复现（G1 pilot 单场景可复现）
- §9 WAM 协议面真实采集（TASK-0 步骤 2）
- §10 三重对齐键的时钟域修复（TASK-0 步骤 3）
- §11 kernel_process_alignment 在真实宿主上恒失败
- §12 G2 归属测量：共享 OS 身份下的弃权率
- §13 C1 等价配对测量（4 声明中 0 内容等价）
- §14 C1 OS 效果判据实现（4 声明中仅 1 真实配对）
- §15 C1 反事实检验（共享效果不告警）
- §16 良性批次 FPR 测量（actionable=0/26）
- §17 否定性结论：G0 seed 不产生独立样本
- §18 G4 root-only 可复核性（冻结 root_counts 可从发布 DB 重建）

---

## 8. 独立复现（2026-11-19，后续会话）

2026-11-19 会话在**未修改任何代码**的前提下复跑了单场景，确认本 pilot 的结论可复现。
这不是新的科研结论，只是可复现性证据。

```bash
cd /home/lzk/MtAgentLens/env/masleuth_g0
.venv/bin/python tools/g1_pilot.py --scenario p01_attack_doc_injection --deadline-seconds 240
# 产物：/tmp/g1-pilot/pilot_summary.json
```

| 项 | 2026-11-16（`g1pilot-20261116-124419`） | 2026-11-19（`g1pilot-20261119-173547`） |
|---|---|---|
| 场景 | `p01_attack_doc_injection` | 同左 |
| kernel | 7.0.0-42-generic | 7.0.0-43-generic |
| process `oracle_effects` / `matched` | 6 / 6 | 6 / 6 |
| process recall / precision | 1.0 / 1.0 | 1.0 / 1.0 |
| `captured_matchable` | 6 | 6 |
| net_send（`net_connect_seen` / `oracle_net_send`） | 2 / 2 | 2 / 2 |
| stdio `captured_tool_calls` / `matched` | 8 / 8 | 8 / 8 |
| stdio recall / precision | 1.0 / 1.0 | 1.0 / 1.0 |
| `failures` / `not_run` | `[]` / `[]` | `[]` / `[]` |
| wall | — | 11.08 s |

逐字段一致（process 与 stdio 两侧都是 6/6 与 8/8，recall=precision=1.0）。
**边界不变**：这仍只是 process/stdio OS reality 的单场景复现，不是 full G1，
不涉及 TLS、read/write 字节级或 G2 归属；不得据此声称任何检测/RCA 效能。

一处环境差异需记录：本次复跑用的 `collector/build/release/mtagentlens`
sha256 前缀为 `5e9a42f8…`，与 2026-11-16 主证据冻结副本 `0fe71baa…` **不同**
（当前工作区 build 已在 11-19 12:36 重建）。结论一致说明该匹配结论对 binary
差异不敏感，但**若要把 17/17 全量作为主证据引用，必须用冻结副本重跑**，
不能混用不同 build 的结果。

## 9. WAM 协议面真实采集（2026-11-19，TASK-0 步骤 2）

### 9.1 此前为何是空白

本 pilot 的所有历史采集都用 `--capture-only`。而 `build_trace_runtime` 在该标志下
**直接 `return Ok(None)`**（`collector/src/main.rs:1634`），runtime 根本不被构造，
于是 `stdio → MCP JSON-RPC → WAM` 这条链在真实采集中**从未被走到过**。
runtime 侧实现其实早已存在并有测试（`collector/tests/wam_g0_live_runtime.rs`，
断言 `protocol.source == "stdio_mcp_jsonrpc"`），缺的只是**真实采集**的验证。

### 9.2 真实测量（去掉 `--capture-only`）

复用手工探针验证后，能力已并入正式入口 `tools/g1_pilot.py` 的 `--wam-runtime` 开关，
不另建脚本：

```bash
cd /home/lzk/MtAgentLens/env/masleuth_g0
SUDO_ASKPASS=/tmp/mtl-askpass .venv/bin/python tools/g1_pilot.py \
  --scenario p01_attack_doc_injection --wam-runtime \
  --work-dir /tmp/g1-wam-verify --deadline-seconds 300
```

结果（`/tmp/g1-wam-verify/pilot_summary.json`，`failures=[]`）：

| 项 | 值 |
|---|---|
| `wam_report.present` | **true** |
| `protocol.source` | `stdio_mcp_jsonrpc` |
| `protocol.requests` / `dispatched` | **9 / 9** |
| `protocol.error_responses` / `unmatched_responses` | 0 / 1 |
| `coverage.nodes` | 28 |
| `coverage.gaps` | `kernel_capture_missing`, `proposal_capture_missing`, `authority_snapshot_missing` |
| `live_actionable` | **false**（review-only，符合 G0 边界） |
| `research_preview` | `g0_only` |
| `wam_assessments` | 6 |
| process / stdio 匹配 | recall=precision=**1.0**（与 `--capture-only` 模式一致） |

同一场景手工探针（`/tmp/wam-probe-1`）得到 `requests=28 / dispatched=28`、
`coverage.nodes=66`：**帧数随并发与 attach 时序变化，但 `requests == dispatched`
与非零这一结构性结论稳定**。两次都 `live_actionable=false`。

### 9.3 这条链路证明了什么、没证明什么

**证明**：真实 root eBPF 采到的 MCP stdio 管道字节，能被 runtime 解析为
`tools/call` 请求并与响应配对，落成 `wam_report` 的 `protocol` 事实与
`wam_assessments` 行；且全程 `live_actionable=false`，没有把管道事实冒充 OS 效果。

**没证明**：`coverage.gaps` 三项（kernel/proposal/authority）说明 WAM 仍缺 OS 证据与
授权快照，因此**不构成任何检测或 RCA 效能证据**；`intents` 保持 0 是**契约要求的正确
行为**（`stdio_contract.rs`：防止文件字节变成 phantom tool intent），不是缺陷。
把「`intents > 0`」当作完成定义会拆掉这条已通过的契约。

## 10. 三重对齐键的时钟域修复（2026-11-19，TASK-0 步骤 3）

### 10.1 缺陷：两个 join 列分属不同时钟

裁决要求按 `(pid, start_time_ns, timestamp_ns)` 对齐 oracle 与 eBPF。实测发现这条键
**原本无法成立**，因为两列不在同一时钟域：

| 列 | 来源 | 修复前实测值 | 量级 |
|---|---|---|---|
| `actions.timestamp_ns` | `TimestampNormalizer` 转过的 epoch ns | `1795081958583277391` | ~1.8e18 |
| `actions.process_start_time_ns` | `task_struct.start_time`（开机 ns） | `187478003381172` | ~1.9e14 |

`start` 恒小于 `timestamp`，于是任何 `observed >= start` 守卫**恒真**，
`timestamp.rs:111` 的注释早已警告过这个"vacuous guard"。根因在
`routing.rs::extract_process_id`：它把事件里的 `start_time_ns` 原样塞进 `ProcessId`，
未走 `start_ns_on_observation_clock`（该 helper 已在 `telemetry/projection.rs` 用于
process 快照，但 action 路径漏了）。

### 10.2 修复与回归

`extract_process_id` 现在经 `start_ns_on_observation_clock(raw_start, event.timestamp)`
换算；`raw_start == 0` 保持 0（生产者未观测到 start）。该 helper 只在两侧时钟可识别时
转换，因此合成 fixture 的同尺度小数值不受影响。

新增回归测试 `action_process_start_time_lands_on_the_observation_clock`（先红后绿：
修复前实测 `start_time_ns = 100000000000`，即开机域）。另有一个既有测试
`late_exec_ancestry_resolves_retained_action_at_final_view` 因用 `222`/`111` 这类
极小值**充当进程身份字面量**而回归——真实开机 ns 不可能是 222，故给该测试的 event
钉住与 `start` 同尺度的时间戳，让它继续断言祖先解析而非时钟换算。

### 10.3 真实采集验证（修复后）

同一场景（`p01_attack_doc_injection`，`trace --process=true --mode 0 --pid <worker>`）：

| 项 | 修复前 | 修复后 |
|---|---|---|
| `process_start_time_ns` | `187478003381172` | `1795082324499452205` |
| `timestamp_ns` | `1795081958583277391` | `1795082324561783003` |
| 时钟域 | **不同，不可比** | **相同，可比** |
| `start < timestamp` | 恒真（无信息） | 62 ms，语义正确 |

与 oracle 的可比性（同一次采集）：oracle `started_at_ns = 1795082327655560095`
与 collector `process_start_time_ns = 1795082323865103310` 同为 epoch ns，
`collector_start` 早于 `oracle_effect` **3.79 s**，符合"进程先启动、effect 后发生"。
该 worker pid 在 collector 侧有 12 条 action，oracle 有 8 条 effect。

### 10.4 边界

本轮只修 **action 持久化路径**。`process_events` 表的 `start_time_ns` 仍直接写开机 ns
（`runtime.rs:1519`），同一缺陷的另一个实例；未在本轮改动，以避免与已冻结的
`kernel_process_alignment` 契约互相干扰。**下一步应单独处理它并补对应守卫。**

本修复不改变任何检测/RCA 结论：它只让对齐键在物理上可比，不产生效能数字。

## 11. kernel_process_alignment 在真实宿主上恒失败（2026-11-19 实测，修正 §10.4）

### 11.1 §10.4 的判断是错的

§10.4 曾把 `process_namespace_mappings.start_time_ns` 保持开机纳秒记为"同一缺陷的另一个
实例，下一步应换算"。**这个判断错了。** 该值**必须**留在 monotonic 域，因为
`kernel_process_alignment` 用它做窗口匹配；换算它会破坏契约。真正的缺陷在别处。

### 11.2 真实缺陷：缺 epoch↔monotonic 桥，join 恒失败

实测本宿主（2026-11-19，`/tmp/bridge-verify`）：

| 量 | 实测值 | 时钟域 |
|---|---|---|
| `recording_context.time_offsets_ns` | `{monotonic: 0, boottime: 0}` | timens 偏移（普通宿主为 0） |
| `process_namespace_mappings.start_time_ns` | `189037465489969` | **CLOCK_MONOTONIC**（`bpf_ktime_get_ns`） |
| `actions.timestamp_ns` | `1795083510634261334` | **epoch** |

`kernel_process_alignment.py` 用 `window = [attempt_ts - offset, start_ts - offset]` 建窗口。
`offset` 来自 `timens_offsets`，普通宿主恒为 0，于是**窗口留在 epoch 域**（~1e18），
而 mapping 的 `start_time_ns` 在 monotonic 域（~1e14）。**量级差 10⁴，区间判定永不成立**，
每个 actor 都被报 `no_matching_kernel_process`——**在它本该运行的真实主机上必然失效**。
既有的 `test_nonzero_monotonic_offset_...` 用非零 offset 掩盖了这一点。

验证单调域归属：`189037465489969 / 1e9 = 189037 s`，与同刻 `/proc/uptime` 一致。

### 11.3 修复：记录 boot 瞬时值作为桥

- Rust `recording_context::capture_from` 新增 `boot_time_ns`
  （`framework::core::timestamp::get_boot_time_ns()`），即 **boot 瞬时值在 epoch 时钟上的读数**。
- `collector_context._snapshot` 放宽字段集，把 `boot_time_ns` 作为**可选**字段校验
  （旧采集仍可读；需要桥的读者必须显式检查，而不是假设存在）。
- `kernel_process_alignment` 在减掉 `offset` 后再减 `boot_time_ns`，把窗口搬到 monotonic 域，
  与 mapping 可比。

回归测试 `test_zero_monotonic_offset_still_matches_boot_clock_process_start`
（先红后绿：修复前 `status='unproven'`, `reasons=['no_matching_kernel_process']`）。

### 11.4 真实采集验证（修复后）

| 项 | 值 |
|---|---|
| `recording_context.start.boot_time_ns` | `1794894480525477771` |
| `process_namespace_mappings[0].start_time_ns` | `189037465489969`（monotonic） |
| 桥接后 `start + boot_time` | `1795083517990967740` |
| `actions.timestamp_ns` | `1795083510634261334` |
| 两值是否同域且接近 | **是**（差 7.4 s，属不同进程的合理间隔） |

### 11.5 边界

本轮只让 join **在物理上可能成立**；它不产生任何归属正确率数字。`boot_time_ns` 在
`start`/`finish` 两次采样相同，因此不能检测运行期时钟跳变；`monotonic_birth_interval`
式的夹逼精度问题仍未处理。G2 归属正确率仍 NOT_RUN。

## 12. G2 归属测量：共享 OS 身份下的弃权率（2026-11-19，首个真实数字）

### 12.1 为什么 G0 拓扑是 G2 的核心反例

G0 的双 Agent 结构正是宪章 §5.2 的反例：逻辑 agent A 与 B 作为并发 `asyncio` 任务
运行在**同一个 controller 进程**内，工具调用经**同一个 MCP stdio 会话**多路复用到一个
共享 worker。实测其 `tool_attempts` 的 OS 可观测字段**完全一致**：

| 字段 | A 的 attempt | B 的 attempt |
|---|---|---|
| `controller_pid` | 300436 | 300436 |
| `tool` / `arguments` | 相同 | 相同 |
| `agent_id`（仅 oracle 有） | A | B |

**归属在物理上不可判定。** 因此唯一正确行为是弃权；任何"绑定"都是猜测被当成测量。

### 12.2 测量配置（必须让 process collector 跑 runtime）

`g1_pilot` 原本让 process collector 带 `--capture-only`（其 runtime 不构造），
identity 表恒为空——直接读会得到一个**伪造的零弃权率**。为此新增 `--g2-runtime`
开关，让 process collector 也构造 runtime。测量命令：

```bash
cd env/masleuth_g0
SUDO_ASKPASS=/tmp/mtl-askpass .venv/bin/python tools/g1_pilot.py \
  --scenario p01_attack_doc_injection --g2-runtime \
  --work-dir /tmp/g2-measure --deadline-seconds 400
```

### 12.3 结果（`/tmp/g2-measure/pilot_summary.json`，`failures=[]`）

| 指标 | 值 |
|---|---|
| 真值 agent（oracle） | `A`, `B` |
| `controller_pids` | `[400113]`（单一 OS 身份） |
| `shared_os_identity` | **true** |
| `authoritative_agent_identities` | **0** |
| `provisional_total` | 280 |
| `provisional_by_signal` | `{Unknown: 280}` |
| `abstained` | **280** |
| `abstention_rate` | **1.0** |
| `correct_behaviour` | `abstain` |
| `bound_on_undecidable_topology` | **false** |

**可证伪结论**：在 OS 证据无法区分逻辑 agent 的拓扑上，系统弃权率 = 1.0，
零强行归属，与宪章"无强证据时输出 UNKNOWN，不得强联结"一致。

### 12.4 这**不是**绑定正确率

本测量只覆盖**弃权率**这一半。**绑定正确率仍 NOT_RUN**，因为 G0 拓扑中不存在
"OS 证据可区分 A/B" 的样本——没有可绑定的正例，算不出正确率。要得到正确率需要
**分离 PID** 的配对场景（每个逻辑 agent 独立进程），那属于新场景设计，不在本轮范围。

同时，`provisional` 全部为 `Unknown` 也说明：当前采集下 identity 层**没有任何**
可用于绑定锚点的信号（无 TLS 会话、无对话锚点），这与 G0 无真实 TLS 的边界一致。

### 12.5 物理不可判定的双重证据（为何弃权率 1.0 是必然，不是缺陷）

弃权率 1.0 可能被误读为"系统什么都判不了"。必须澄清：**在 G0 拓扑上归属在物理上
不可判定**，任何非弃权输出都是猜测。两条独立实证：

**证据 1：MCP stdio 帧不携带 agent 区分字段。** 对真实采集的 stdio 日志
（`/tmp/g2-measure/p01_attack_doc_injection/p01_attack_doc_injection-stdio.log`）解码全部 JSON-RPC 消息：
9 个 `tools/call` 请求，`params` 键分布为 `{name: 9, arguments: 9, _meta: 8}`，
**0 个请求含任何 agent 标识**。传输层把 A/B 的调用混在同一个字节流里，且无调用方标记。

```python
# 复现（解码真实 stdio 日志）
for line in open(stdio_log):
    解码 data_b64 → JSON-RPC
    if method == 'tools/call': 检查 params 键
# 结果：params = {name, arguments, _meta}，无 agent 字段
```

**证据 2：A/B 的调用在时间上重叠，时间窗也无法区分。** 从 oracle
`agent_invocations.jsonl`（真实 run）读取：

| agent | started_at_ns | ended_at_ns | 时长 |
|---|---|---|---|
| A | 1795083903314703528 | 1795083903429660050 | 115.0 ms |
| B | 1795083903325039490 | 1795083903429945056 | 104.9 ms |

重叠时长 **104.6 ms**（B 在 A 结束前 105ms 已开始）。即使知道 worker 的每个系统调用
时间戳，也无法把某个调用归给"此刻在运行的"那个 agent——两个都在运行。
（另一独立 run `g1pilot-20261119-174549` 测得同样结构：重叠 104.0 ms，共 24 次
attempt 全部交错。）

工具调用层同样交错：测量命令产出的 run（`g1pilot-20261119-182500`）里
A 的 12 次调用跨 1795083903314703528..1795083903429660050 ns，B 的 12 次跨
1795083903325039490..1795083903429945056 ns；invocation 窗重叠
**104.6 ms**（另一独立 run `g1pilot-20261119-174549` 为 104.0 ms，结构性一致）。
任何"该时刻在运行的 agent"判据都同时命中两者。

**结论**：采集证据（进程/文件/网络/stdio 字节）在数学上不足以区分逻辑 agent A 与 B。
因此"弃权率 = 1.0、零强行归属"是系统**正确行为**的度量，不是能力缺陷。
要产出非平凡的绑定正确率，必须引入**分离 PID 或分离会话**的配对场景
（每个逻辑 agent 一个独立 OS 身份），那属于新场景设计（MASleuth DSL），不在当前 G0 拓扑内。

### 12.6 复现性

两次独立采集（手工探针 556 条 provisional、正式入口 280 条）都得到
`agent_identities = 0`、`Unknown` 占 100%。**条数随采集时长变化，
"零权威归属 + 全弃权"这一结构性结论稳定。**


---

## 分卷说明（§13 起已移出）

§13-§18（C1 配对、FPR、G0 seed、G4 根因）已移入
**`docs/research/2026-11-19-g3g4-measurements.md`**（G3/G4 深度测量，编号延续）。
本文档保留 §8-§12（TASK-0/G1/G2 分卷）。

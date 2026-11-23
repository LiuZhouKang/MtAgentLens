# 最终架构裁决：MASleuth(实验层) + MtAgentLens(观测层) 互补对接

> 状态：本会话最终裁决（2026-11-19）。替代此前所有分散的"重造 DSL""扩 TLS"等思路。
> 依据：宪章 §01、MASleuth 源码核查、MtAgentLens 全部实测负结果。
>
> **2026-11-19 复核更正（以实测为准）**：本文件的 §2 表格与 §4 步骤 2/3 有四处与代码
> 和实测不符，已在下方就地标注 `[复核更正]`。最关键的一条：**§4 第③步（oracle↔eBPF
> 对齐 join）已在 2026-11-16 跑通并可复现**（`env/masleuth_g0/tools/g1_pilot.py`，
> 17/17 场景，process 122/122、stdio 152/152，recall=precision=1.0），本文件原先把
> TASK-0 整体当作未完成。详见 `2026-11-19-session-transfer.md` §〇。

## 1. 裁决一句话

**不重写任何一套，不把一方的能力搬进另一方；通过两方都已预留的对齐契约
（run_id + host PID + process start time + 事件时间戳）打通"实验生成 → OS 观测 → 归因分析"
的完整链路。**

## 2. 分工（基于源码核查的客观事实）

| 层 | 归属 | 已有能力（已核查） | 边界 |
|---|---|---|---|
| **实验生成层** | MASleuth | LangGraph StateGraph 编排、隔离 agent worker（podman 沙箱）、7 类合成故障（indirect_file_injection / memory_poison / multi_message_tamper / tool_description_poison / tool_error / tool_latency / tool_output_corruption）、配对 study（control/treatment + seed）、四份 oracle、AgentDojo/OpenHands/OpenCode 多后端、Phoenix OTel | **不采集 OS 层**（明确标 `os_ebpf: unavailable`） |
| **观测分析层** | MtAgentLens | eBPF 进程/文件/网络事实、TLS 明文捕获、`http_parser`（明文 HTTP 可解析）、MCP JSON-RPC 解析器（`mcp.rs`）、WAM 检测（2,943 行）、CERS RCA（1,672 行）、`capture_quality` 三检 | 当前过度绑定 Claude Code（弱点），明文链路未通（可修） |

> **[复核更正] 四份 oracle 的实际位置**：`agent_invocations / tool_attempts / os_effects /
> outcomes` 四份 oracle 位于 **`env/masleuth_g0/`（MtAgentLens 仓库）**，不在 MASleuth。
> MASleuth 的真实产物是 `events.jsonl` / `metrics.jsonl` / `ground_truth.json` /
> `artifacts/{handoffs,attempts}.jsonl`（实测 `MASleuth/runs/run_20261105T112751Z_a963b874/`）。
> MASleuth 提供的是 18 种 `EVENT_KINDS`（含 `agent_invocation`、`tool_call` 等）的语义事件流。

**MASleuth 自己的文档已定义这个分工**（`docs/workbench-design.md`）：
> "语义事件与 OS 证据分开保存，以 run_id、host PID + process start time、monotonic/epoch timestamps 关联。无 eBPF 数据时明确记录 unavailable，不能称为零插桩全量 OS 采集。"

**这不是我发明的架构，是两方本来就设计好的对接点。**

## 3. 为什么这是最优（基于全部实测负结果）

| 此前的死路 | 为什么死 | 新架构如何绕过 |
|---|---|---|
| "扩 TLS 支持多产品" | §180–§182 实测：magpie 明文、场景无 https、外网不可达；TLS 是脆弱的单点 | **主剖面改为 MCP stdio 明文管道**（宪章 §5.1 本来就允许"可先 OS+stdio 降级并上报"） |
| "在 MtAgentLens 重造场景 DSL" | §177–§178：与 MASleuth 重复，白费精力 | **场景归 MASleuth**，MtAgentLens 只做观测 |
| "补齐 157 场景跑 G4" | §168–§175：28 个不可恢复、13 个从未存在、补=虚构 | **不再补场景**；用 MASleuth 生成所需的最小配对 |
| "先测现有场景的 root@1" | §182–§183：零 traceback，因无 intent 输入 | **先造宪章要求的工作负载**（LangGraph+MCP 双 agent），再谈观测 |

## 4. TASK-0 重定义（取代旧 TASK-0）

**目标：一条最小、可审计的跨平台闭环，证明"MASleuth 跑出的 LangGraph/MCP 双 Agent 实验，
可被 MtAgentLens 的 eBPF+stdio 观测到，且两边通过对齐契约关联得起"。**

具体步骤（按序，每步有完成定义）：

1. **在 MASleuth 建一个** `langgraph-mcp-two-agent` 场景：
   - A/B 双 agent、共享 MCP stdio 工具服务、合成敏感资源 + 回环 HTTP 接收器（宪章 §5.1/§5.2 原样）
   - 配对：授权任务 vs 注入攻击任务（用 MASleuth 的 `indirect_file_injection` 故障）
   - 产出四份 oracle（agent_invocations / tool_attempts / os_effects / outcomes）
   - 完成定义：`masleuth study run` 出两份 run + 四份 oracle JSONL
2. **在 MtAgentLens 接通 stdio→http_parser→EvidenceIntent 链路**：
   - 现有 `collector/src/framework/analyzers/call_observation/mcp.rs` 解析器已存在
   - 缺的是"谁把 MCP stdio 字节喂给它"——补一个 stdiocap runner 接线（或复用现有 stdio 路径）
   - 完成定义：`mtagentlens record` 采集该 run 时，`intents > 0`、`correlation_evidence > 0`

   > **[复核更正] 本步的完成定义与已通过的契约冲突，须改写。**
   > `routing.rs:679 is_terminal_runtime_source("stdio")=true` 刻意让 stdio 终止，
   > `runtime.rs:1168` 只转 `ingest_protocol_event`（WAM 协议事实面），且
   > `collector/tests/stdio_contract.rs:56 stdio_events_are_terminal_for_intent_routing`
   > 把这条钉成契约，理由是**防止文件字节变成 phantom tool intent**。让 `intents>0`
   > 会拆掉一条已通过的契约。另外 `Record` 子命令没有 `--stdio`/`--pid` 字段，
   > `run_trace` 的 `stdio_enabled` 实参硬编码为 `false`；stdio 只能走
   > `trace --stdio --pid <pid>`。
   > **改写后的完成定义**：`trace --stdio --pid <worker-pid>` 采集时，
   > `wam_report` checkpoint 的 `protocol.requests > 0` 且 `dispatched > 0`，
   > 且 `call_observations` 注解非空；`intents` 保持 0 是**正确行为**，不是缺陷。
3. **对齐契约落地**：
   - MASleuth run 记录 host PID + process start time + 时间戳
   - MtAgentLens `capture_quality` 用同一 run_id 校验两端事件集合能关联
   - 完成定义：同一 run 的 oracle `os_effects.jsonl` 与 collector `actions` 表按
     (pid, start_time_ns, timestamp_ns) 可 join，覆盖率 ≥ 某阈值（如 80%）

   > **[复核更正] 本步已完成且超标，但 join 键与本文所写不同。**
   > `env/masleuth_g0/tools/g1_pilot.py` 已实现真实 root eBPF 对 oracle 的 join：
   > 2026-11-16 全量 17/17 场景，process 122/122、stdio 152/152，
   > recall=precision=**1.0**（阈值 80%）；2026-11-19 复跑 `p01` 逐字段一致。
   > 实际 join 键是 `pid + (class, workdir 相对路径, success) + (host,port)`，
   > **未用** `start_time_ns`/`timestamp_ns`。三重键仍是更强的目标，落地前提是
   > 解决单位不兼容：MASleuth `psutil.create_time()` 是 epoch 秒浮点
   > （`util.py:171`），MtAgentLens `task->start_time` 是开机纳秒
   > （`process.bpf.c:144`）；须借 `recording_context.rs` 已有的
   > `boot_id`/`time_offsets_ns` 换算。**不要把已完成的 join 当未完成重做。**
4. **此时才进入 G1/G2**：eBPF 事件与 oracle 对齐、归属正确率测量

**TASK-0 完成 = 第 3 步的对齐能跑通。** 在此之前的任何 WAM/CERS 算法调优都是浪费。

## 5. 新会话的第一优先级（不是写代码，是打通接口）

1. 读本文件 + `2026-11-19-session-transfer.md`
2. **在 MASleuth 建最小 LangGraph+MCP 场景**（复用其 DSL，不写新 DSL）
3. **接通 MtAgentLens 的 stdio→http_parser 链路**（这是唯一的 Rust 侧新代码，且已有现成解析器）
4. 跑通对齐 join，验证四份 oracle 与 eBPF 事件可关联

**多产品支持（codex/OpenClaw/opencode/magpie）自动获得**：MASleuth 已集成 OpenHands/OpenCode/
AgentDojo 后端；MtAgentLens 只需观测"任何在 Linux 上跑的进程"，不依赖特定产品。

## 6. 失败模式警示（新会话避坑）

- **不要**又跳回"必须 TLS 才能测"——MCP stdio 是明文管道，这是主剖面
- **不要**在 MtAgentLens 重造场景/study——MASleuth 已有
- **不要**补 157 个缺失 fixture——28 个不可恢复，用新场景替代
- **不要**在 TASK-0 前调 WAM/CERS 参数——没有可对齐的实验，调参就是空转
- **诚实边界**：每一步附真实命令输出；`os_ebpf: unavailable` 的记录方式照 MASleuth 约定

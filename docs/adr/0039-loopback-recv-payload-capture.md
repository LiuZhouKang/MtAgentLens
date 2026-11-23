---
status: proposed
date: 2026-11-20
---

# 0039 — Loopback HTTP 响应方向 payload 捕获（recv hook）

## Context

G4 certificate 完整诊断链（ADR-0038 §130-144）的**最末阻塞**是：loopback 明文
HTTP 只捕获了**请求方向**（`sock_sendmsg` kprobe），**响应方向（recv）无
payload hook**。实测（§144）：

- g3-s2 捕获：POST 请求 4 个、HTTP 响应 0 个；
- `chatcmpl-tool-*`（tool call id）只在请求体（OpenAI 消息历史回显）；模型
  **新的 tool_calls 在响应**的 `choices[].message.tool_calls`——响应未捕获 →
  提取器无输入；
- intent 全 TextFallback → `native_tool_call=None` → WAM 无 Proposal fact →
  无 claim → 无 assessment/certificate。

ADR-0035 §41 设计意图就是"读/写负载捕获（syscall 层 read/write/recvmsg/sendmsg
on AF_INET）"，§136 记录"**未决**：负载捕获的 eBPF 具体探针（recvmsg/sendmsg
vs sock_sendmsg）"——实现只覆盖了 send。本次是实现该未决项，不新增架构。

实证边界（来自 §143-144 诊断）：MASleuth 的 tool call id 存在于 events.jsonl；
捕获请求体含 id；**缺口精确在 eBPF recv 方向的 payload 拷贝**。userspace
消费已就绪（routing 的 `dispatch_event` 对任何 NETWORK_PAYLOAD 带 body 的事件
都做提取，方向无关——§144 测试证实；payload JSON 契约是字节级）。

## Options

1. **对称 recv hook**（本 ADR 主选）：新增 `sock_recvmsg` kprobe 解析 socket
   peer（复用 `send_meta` 的 peer 解析），sys_enter 暂存用户 recv buffer 指针，
   sys_exit 判定 loopback 后 emit payload——与 send 完全对称，userspace 零改动。
2. **在 HTTP 层捕获响应**：由 tls_capture/stdiocap 代理响应的明文——双路径
   重复且 loopback payload 的 send 侧已用 process 捕获，不一致。
3. **MASleuth 侧注入响应**：oracle 把响应 tool_calls 写文件供 out-of-band
   读取——破坏采集独立性（观测层读实验层产物，非零插桩）。

## Decision

采用选项 1：**对称 recv hook**。设计要点：

- **eBPF 侧**（`process.bpf.c`）：
  - 新增 `recv_meta_map`（tid → peer/family）与 `probe_sock_recvmsg` kprobe
    （解析 `skc_family` + peer，复用 `meta_peer_from_sk`/`sockaddr` 逻辑）；
  - `sys_enter` 对 `recv/recvfrom/recvmsg` 暂存用户 buffer 指针 + 期望长度；
  - `sys_exit` recv 分支：判定 loopback 后 `emit_loopback_payload`（复用现有
    函数——它是方向无关的）；
  - `payload_event` 增加方向标记：`bool recv_dir`（或复用高位位），userspace
    用它区分请求/响应（HTTP parser 重组需要方向上下文）。
- **userspace**：`process.h` 布局兼容（新增字段在 buf 前，保持 header
  字节一致）；routing 层 HTTP 重组依据方向标记正确配对请求/响应；
- **测试**：
  - eBPF 单测（`test_payload_json.c` 扩展）钉住 recv 方向字段；
  - 集成：真实采集（MASleuth 场景 + `--authority` env + recv 捕获）→ 响应
    tool_calls → Intent.native_tool_call 非空 → WAM assessment/certificate
    产出（G4 解锁验证）；
  - 回归：v3 60 模板零误报（FPR 0.0487 audit [8/6]）不受影响。
- **安全**：eBPF 变更按安全敏感流程（verifier 复杂度、内核版本、真实 sudo
  加载验证；§CLAUDE.md 硬约束）。

## Outcome

- **G4 certificate 解锁**：响应 tool_calls → native_tool_call → WAM proposal →
  claim → assessment/certificate 全链打通（authority [R140]、id [R143] 已就绪）；
- **G1 惠及**：read/write 字节级见证（ADR-0035 原始目标）补齐；
- **G3 惠及**：响应侧意图提取完整化（当前 TextFallback 降级消除）；
- 校准报告 G4 章节补受控 certificate 数据。

## ADR 待办

- 获批后：按上述"对称 recv hook"实现（eBPF + userspace 方向标记 + 测试）；
  TDD：先写"recv payload 事件带方向字段"的失败测试；真实采集验证 G4
  certification 产出；v3 60 模板零误报复跑；更新校准报告与 AUDIT 检查。
## 实现差异确认（Round 146，2026-11-20）

**recv 方向无任何现有骨架**（`process.bpf.c` 无 `trace_recv*`/`__NR_recv*`
分支——grep 空），需从零添加（非对称扩展）。但复用点明确：

| 环节 | send 现状 | recv 实现 |
|---|---|---|
| sys_enter | `stage_socket_send` 暂存 buf 指针 | `stage_socket_recv`（对称，暂存用户 buffer 指针 + 期望长度） |
| peer 解析 | `probe_sock_sendmsg` kprobe → send_meta_map | `probe_sock_recvmsg` kprobe → recv_meta_map（复用 peer/loopback 判定） |
| emit | sys_exit 判 loopback → `emit_loopback_payload` | **同一函数天然适配**（exit 时读用户 buffer） |
| 方向标记 | 无（send 隐含） | payload_event 加 `bool recv_dir`（buf 前，保持 header 字节一致） |

**关键时序差异**：send 的 buffer enter 时已含数据；recv 的 buffer enter 时为空、
**exit 成功后填充**——`emit_loopback_payload` 在 sys_exit 读 user_buf，时序天然
适配 recv（exit 时数据已就位）。实现无需改 emit 函数本身。

**范围定性**：eBPF 侧从零新增 recv 系列（3-4 个 syscall 分支 + 1 个 kprobe +
1 个 map + exit 分支）；userspace 仅方向标记。安全敏感（新增 kprobe + 读用户
buffer），需 verifier + 真实 sudo 加载验证。

## 实现完成 + 实证（Round 147，2026-11-20）

**eBPF 实现**（全部编译 + 单测通过）：
- `recv_meta_map` + `probe_sock_recvmsg` kprobe（peer 解析，`security_socket_recvmsg`/`sock_recvmsg` 双符号 attach）；
- `stage_socket_recv` + `trace_recv/recvfrom/recvmsg`（sys_enter 暂存 buffer）；
- sys_exit recv 分支（recv_meta 判定 loopback → emit，读 `[0, ret)`）；
- `NET_OP_RECV` 枚举 + `DROP_RECV_META_MISSING` + `payload_event.recv_dir` + JSON 输出；
- 修复：sendmsg_first_iov 前向声明、userspace fprintf 转义、make 目标定位；
- 测试：`test_payload_json`/`test_process_capture`/`test_process_header`(49)/`test_process_network` 全绿。

**真实采集实证**（g3c2 + authority env，rebuild collector 后）：

| 指标 | 修复前 | **修复后** |
|---|---|---|
| NETWORK_PAYLOAD 事件 | 仅请求 | **12（请求 8 + 响应 4）** |
| recv_dir=true 响应 | 0 | **4** |
| intent native_tool_call 非空 | 0/5 | **4/9** |
| intent authority=HttpResponseToolUse | 0 | **4**（其余 5 TextFallback） |

**关键突破**：响应方向 tool_calls 成功进入 Intent（`{"format":"OpenAi","id":"chatcmpl-tool-..."}`）——G4 解锁链的"响应捕获→native_tool_call"环节**已打通**（§144 的最末阻塞消除）。

**下一阻塞（独立问题）**：correlation_evidence=0——`IntentNotPrimaryEligible` +
`NoArgumentMatch`（intent 未 primary eligible / 参数不匹配）。WAM 的
dispatch/effect fact 需 intent-action 关联；这是意图提取与 correlator 的参数
匹配质量问题，与 recv 捕获无关，是 G4 链的下一独立工作项。

## correlation 诊断进展（Round 148，2026-11-20）

**现状**（实证）：4 个 HttpResponseToolUse intent（primary_eligible=1、
args=Path.Content）与同 pid/start_time 的 FileOpen action 存在，但
correlation_evidence=0，non_link 诊断全为 `NoArgumentMatch`。

**排查过的环节**（均已排除或确认非根因）：
1. `compare_paths` L4 basename 匹配正确（测试 `test_path_l4_basename` 绿，
   config.yaml 跨目录命中 L4=0.50）；
2. 时间差 1ms（无时间惩罚）、同进程（start_time 一致，树距离 0）；
3. 置信阈值：L4 base 0.50 > L4_MIN_CONFIDENCE 0.40（阈值不是拒绝点）；
4. 质量门：L4 需 confidence≥0.50（边界值，疑点但未定论）。

**待查**（下轮起点）：try_correlate 的 `can_correlate`（parent_map 链）与
correlator 运行时统计（linked_evidence/候选数——本采集日志缺 diagnostics
段，需重采集带 diagnostics 验证）。这是**独立于 recv 捕获**的 G4 链下一
工作项，涉及 correlator 的进程关联与参数匹配（非 ADR-0039 范围，可能需
独立 ADR）。

### correlation 复现测试（Round 149，2026-11-20）

**新测试** `relative_intent_path_links_to_absolute_action_path`（correlator.rs）：
同一进程、write_file intent（Path="output-00.txt" 相对）vs FileOpen action
（Path="/abs/.../output-00.txt" 绝对）、时间差 1ms——**L4 basename 关联成功**。

**结论**：
- **参数匹配正确**（相对/绝对路径 L4 可关联，通过）；
- correlation 失败在**运行时外围条件**：候选时序（action 是否在 intent 的
  索引时间窗内入 buffer）或 `can_correlate` 的 parent_map 完整性；
- correlator 全量 24/24 测试通过（含新复现测试）。

**待查**（下轮）：运行时候选时序——action 到达时 intent 是否还在相关窗口
（`min_seq`/buffer 生命周期）。需观测 correlator 运行时的 linked_evidence
与候选计数（重采集带 diagnostics）。

### correlation=0 根因定论（Round 151，2026-11-20）

**源码证据（routing.rs:606-615）**：

```rust
let has_agent = snapshot.has_agent_ancestry(process_id)
    || crate::responsibility::identity::union_find::is_agent_comm(&event.comm);
...
if has_agent { ...evidence_correlator.on_action(...)... }
else { /* raw action kept; streaming correlation skipped — no agent subject */ }
```

**定论**：streaming correlation 的 `on_action` 被 `has_agent` 门控——我们的
MASleuth 采集（python + magpie）的 action 进程**无 agent ancestry 且 comm
非白名单**（`agent_identities=0`、provisional 0.25 置信与此吻合），故
**streaming correlation 从未运行**。这解释了全部现象：
- correlation_evidence=0（on_action 从未进 try_correlate）；
- non_link 诊断（NoArgumentMatch）来自 on_intent 方向的反向检索失败
  （intent 先到时 action 未入相关缓冲或同样受 identity gate 影响）；
- 参数/时序/buffer 均正常（§148-150 已排除）。

**G4 解锁链下一工作项（精确）**：让 MASleuth 场景的 action 进程满足
`has_agent`——途径：
1. `is_agent_comm` 白名单加入 MASleuth 的 comm（如 `python` worker 的
   特定二进制名/命令行特征），或
2. `has_agent_ancestry` 由 identity resolver 从 HTTP 响应（tool_calls →
   agent 关联）建立进程→agent 映射后满足。

这决定 WAM 的 action→intent 关联是否发生——是 certificate 前的最后一环
（独立于 recv 捕获，属 identity 侧工作）。

## G4 解锁完成（DSH 会话，2026-11-20）

ADR-0039 的 correlation 诊断（has_agent 门控、重复 TextFallback 意图）在
DSH 会话完成后续修复并实证 G4 全链：

**recv 方向之后的六处修复**（每处带失败测试）：
1. `captured_text` 识别 loopback `data` 字段（send 方向 S0 ingress；recv
   方向模型响应不作为 ingress）；
2. routing `determine_authority_source` 用 `net_op.recv_dir` 判定裸 JSON
   方向——消除 request-history 被误标 TextFallback 的重复意图；
3. `content_tokens` 放宽：短文件名 token（≥8 字符含 `/` 或 `.`）可链接；
4. `action_action` 区分读写（FileOpen+写标志→`file.write`）；
5. `action_bytes` 诚实字节语义 + `object_witness`（openat fd 是对象句柄
   见证，非字节数）；
6. finalize 批量 evidence 回灌 WAM（close 前关联 batch-only 的
   intent/action），+ transport profile 识别 loopback payload。

**实证**：`wam_assessments=3`、`cers_certificates=3`（1× UNIQUE_WITHIN_
CERTIFIED_SCOPE + 2× ABSTAIN_UNSUPPORTED）、transport=true、gaps 空；
`python3 scripts/evaluation/g4_live_capture.py --run-dir <dir>` 两次独立
采集数字一致（可复现）。详见 handoff §3.3 与 ADR-0038 完成记录。

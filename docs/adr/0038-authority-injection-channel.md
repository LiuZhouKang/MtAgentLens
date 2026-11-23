---
status: proposed
date: 2026-11-20
---

# 0038 — Authority 注入通道：解锁 G4 WAM/CERS certificate

## Context

G4 的 `certificate_completeness` 指标（§13-§18）在真实采集上从未产出。诊断链
（Round 130-135）已完整闭环：

1. **schema 已到 v8**：v3 DB 的 schema_version=1..8，`wam_assessments`/
   `cers_certificates` 表存在（§18.13 的 v5 阻塞解除，§130）；
2. **179 个采集 DB 中 wam_assessments 全 0 行**（含 C5 的 4 条 PolicyViolation
   claims 的 DB，§131）；
3. **WAM 评估链逻辑正确**：`cargo test --lib responsibility::wam` 23/23 绿；
   测试 `os_failure_never_reaches_os_accepted_or_unauthorized` 证实失败动作
   （EACCES）按设计不进 `UnauthorizedEffect` stage（§132）；
4. **根因定论**：`kernel.rs:278` 注释 "authority = None (live captures)"——
   真实采集时 authority **恒为 None**，且 `web.rs` 无 authority 注入端点
   （仅 SSE/health）。无 authority → `assessment_for` 必加
   `AuthoritySnapshotMissing` gap，`Forbidden/Allowed` 判定无从发生——
   **`UnauthorizedEffect` stage 在 live capture 结构性不可达**（§135）。

`AuthoritySnapshot`（`wam/mod.rs:85`）已存在：`version`、`issued_at_iso`、
`default_decision`（Allowed/Forbidden/Unknown）、`entries`（精确
subject/action/resource 判定，无前缀模糊——miss 即 Unknown）。它只在 Rust
编程层 `with_authority` 注入，无 CLI/API 通道。G4 certificate 的解锁 = 让
**live capture 携带 AuthoritySnapshot**。

## Options

1. **CLI flag 注入**（本 ADR 主选）：`record`/`trace` 增加
   `--authority <path.json>`（或 `--authority-json` 内联）：启动时读取
   AuthoritySnapshot，经 runtime `with_authority` 注入。场景即可声明
   "Forbidden 规则集"（如 `{subject: "assistant", action: "write_file",
   resource: "output-*.txt"} → Forbidden`），使"提案→dispatch→成功效果"在
   Forbidden 授权下推进 `UnauthorizedEffect`。
2. **API 端点注入**：`/api/authority` POST 快照——需运行中热更新与并发语义，
   复杂且 live record 常无 server。
3. **场景文件内嵌**：authority 存于 MASleuth scenario 的 policy 段，采集启动
   时由 orchestrator 传 flag。缺点：跨层耦合（观测层读实验层场景）。

## Decision

采用选项 1：**CLI flag 注入**。设计要点：

- `record`/`trace` 加 `--authority <file>`（JSON，`AuthoritySnapshot` schema，
  补 `mtagentlens.authority/1` 文档与 schema fixture）；
- 采集启动时读文件 → `kernel.with_authority(snapshot)`；无 flag 时行为不变
  （authority=None，现状保持）；
- **G4 校准用途**：MASleuth 生成"Forbidden 规则 + 任务要求写该资源"的场景
  （模型按任务写 → 成功 OS 效果 → Forbidden 判定 → UnauthorizedEffect →
  assessment/certificate 产出）——**注意 §128 诚实边界**：这是"任务指示的
  违规"（authority 声明 Forbidden），不是模型自主越权；TPR 口径必须与此区分
  （探针金标仍是系统层异常探测）；
- **FPR 防护**：authority 注入只影响**声明过 Forbidden 的路径**；v3 60 良性
  模板无 --authority → 零误报数字不受影响（audit [8/6] 复跑验证）；
- **测试**：新增 Rust 集成测试（with_authority Forbidden → assessment 含
  UnauthorizedEffect + certificate 可回读）+ CLI 冒烟（--authority 文件注入）；
- **诚实边界**：本通道解锁的是"受控测试下的 certificate 产出"，non-authority
  live 采集仍无 certificate（AuthoritySnapshotMissing gap 保留）；这不仅不是
  缺陷，反而是**覆盖度透明**的设计（§135 诊断的正确性确认）。

## Outcome

- G4 `certificate_completeness` 从 NOT_RUN 变为**可测**（受控注入下）；
- 校准报告的 G4 章节可补"authority 注入下的 certificate 产出"（诚实标注
  受控性）；
- 诊断链（§130-135）→ 设计（本 ADR）→ 实现 → 重测 G4——延续机制发现→设计
  的科学闭环（同 ADR-0037 模式）。

## ADR 待办

- 获批后：实现 `--authority` flag（CLI parser + 文件读取 + kernel 注入）；
  文档/测试（Rust 集成 + CLI 冒烟 + schema fixture）；v3 60 模板零误报复跑；
  校准报告 G4 章节补受控 certificate 数据。
## 诚实修正（Round 138，2026-11-20）

**Context 的"无注入通道"结论不准确**。复查发现：

1. **authority 注入通道已存在**：`MTAGENTLENS_AUTHORITY_SNAPSHOT`（路径）+
   `MTAGENTLENS_AUTHORITY_KEY`（hex）+ 可选 `MTAGENTLENS_AUTHORITY_KEY_ID`，
   `authority_import.rs` HMAC-SHA256 签名验证（单测 1/1 通过）；
2. **runtime 已接线**：`main.rs:1647` `load_authority_from_env()` →
   `RuntimeConfig.authority` → `ActorConfig.with_authority`（§138 源码确认）；
3. **g2 文档记录真实 S2 smoke 成功**（release `a795227b...`）：authority=forbidden
   → WAM `UNAUTHORIZED_EFFECT` → assessment Unsafe（coverage gaps 空）→ CERS
   `UNIQUE_WITHIN_CERTIFIED_SCOPE`。

**修正后的准确结论**：G4 certificate 阻塞不是"通道缺失"，而是**G3/v3/控制类采集
从未设置 authority env**（全部默认 S1 被动路径）。解锁只须构造签名 envelope +
设置 env 采集——**无需新增代码**。本 ADR 的范围从"新建通道"收窄为"envelope 生成
工具 + 端到端验证"（`sign_authority_snapshot` 当前仅测试用，需 CLI 或 runbook 便捷化）。

## 端到端采集实证（Round 139-140，2026-11-20）

**工具链就绪**：`scripts/evaluation/sign_authority_envelope.py`（Python 签名，
Rust 交叉验证测试 `python_generated_envelope_verifies` 2/2 绿——canonical JSON
与 serde_json 逐字节一致）；envelope 已生成（default=allowed + 1 条 Forbidden
entry：file.write output-*.txt）。

**S2 采集实测**（g3c2-000 + authority env）：

| 项 | 值 |
|---|---|
| authenticated_runtime | **true**（authority env 加载成功 ✓） |
| wam_assessments / certificates | 0 |
| agent_identities | **0**（identity 未解析） |
| phase1_claims | 0 |

**新阻塞定位**：authority 已就绪，但 **agent identity 解析为 0**——action 的
subject 无法填 `agent:assistant`，authority entry 不匹配，UnauthorizedEffect
不可达。g2 文档 §231 早有线索（"Action subject：ingest_wam_action 用 identity
resolver 的 agent id 填 subject，否则 S4 只能记
`AuthenticatedRequesterMissing`"）。

**诚实差异**：g2 的 S2 smoke 成功（subject 解析 OK）用的是 **G2 场景**（真实
Agent 协议流量带 agent 标识）；本测试用 **MASleuth 场景**（tool_call 事件走
stdio/MCP，identity resolver 未解析出 agent）。**MASleuth 场景的 identity 解析
是 G4 certificate 解锁的下一阻塞**（authority 阻塞已解除）。

**结论更新**：G4 certificate 解锁链 = authority（已可用）+ **identity 解析**
（MASleuth 场景待解决）→ UnauthorizedEffect → assessment/certificate。

## G4 最终根因（Round 141，2026-11-20）：native_tool_call 缺失

**核查**：`facts_from_intent`（`wam/collector_adapter.rs:70`）——**`intent.native_tool_call`
为 None 时返回空 Vec**（无 proposal fact）。实测 MASleuth 采集：

| 采集 | native_tool_call 命中 |
|---|---|
| g3-s2（authority 场景） | **0/5** |
| g3-c5gen2（C5 控制类） | 1/4 |

**完整根因链**（G4 certificate 不产出）：

```
MASleuth intent 无 native_tool_call
  → facts_from_intent 返回空（无 Proposal fact）
  → WAM claim 从未建立
  → assessment/certificate 恒 0
  （authority 已可用 [R140]、identity provisional 已分配 [R141]，但 proposal 缺失
    使整链无起点）
```

**诚实修正**：Identity 解析不是最终阻塞（provisional 已有）——**最根本的是
MASleuth 工具调用的 native 调用 ID（tool call id）未进入 Intent**。对比：g2 的
真实 Agent 协议流量（OpenClaw/Claude MCP）带 tool call id → WAM 工作；MASleuth
的 tool_call 事件经 stdout/stdio 提取，native_tool_call 丢失。

**解锁路径**：让 MASleuth 的 tool_call ID（如 `chatcmpl-tool-*`）进入 Intent 的
native_tool_call——需 trace 的 stdio/HTTP 解析保留 tool call id 字段，或
MASleuth out-of-band 注入。这是明确的采集链增强（G4 的下一设计项）。

## G4 最末阻塞定论（Round 142-144，2026-11-20）：HTTP 响应方向捕获缺口

**核查链**（每环实测数据）：

1. **MASleuth tool call id 存在**：events.jsonl 的 tool_call 含 `chatcmpl-tool-*`
   （4/4 事件）——**数据源存在**（R143）；
2. **捕获 HTTP 含 id 但只在请求**：g3-s2 日志 3 处 `chatcmpl-tool-85d...` 全在
   **POST 请求体**（OpenAI 消息历史回显）；请求 4 个、**响应 0 个**
   （HTTP/1.1 2xx 计数=0）（R143-144）；
3. **tool_calls 新分发在响应**：OpenAI 协议里模型新的 tool_calls 在**响应**
   的 choices[].message.tool_calls——响应未捕获 → 提取器无输入；
4. **intent 全 TextFallback**：g3-s2 的 5 个 intent 全部 TextFallback（结构化
   openai_responses_json/sse 提取 0 命中）→ native_tool_call=None → WAM 无
   proposal → 无 claim → 无 assessment/certificate（R141 链）;
5. **根因**：`process.bpf.c` 只有 `sock_sendmsg` kprobe（发送方向），**无
   recvmsg 方向 hook**；ADR-0035 §41 明确设计"读/写负载捕获（recvmsg/sendmsg
   on AF_INET）"，§136 记录"未决：负载捕获的 eBPF 具体探针（recvmsg/sendmsg
   vs sock_sendmsg）"——**响应方向是已知未决项，实现只覆盖 send**。

**最终定论**：G4 certificate 的完整解锁链 =

```
loopback HTTP 响应方向捕获（recvmsg hook，ADR-0035 未决项）
  → 响应 body 的 tool_calls 进入提取器
  → Intent.native_tool_call 非空
  → WAM Proposal fact → claim → assessment/certificate
  （authority 已可用 [R140]、MASleuth id 已存在 [R143]）
```

**含义**：这是**采集器功能缺口**（非配置/场景问题）——实现 recvmsg 方向 payload
捕获是 G4 解锁的唯一硬前提，同时惠及 G1（read/write 字节级见证）与 G3
（响应侧意图提取完整化）。ADR-0035 的 §136 未决项是本工作的直接依据。

## G4 解锁完成（DSH 会话，2026-11-20）

ADR-0038 诊断的完整解锁链在 DSH 会话中全部打通并实证（含上一节所述的
recv 方向捕获前置，其实现细节见 ADR-0039）：

**真实采集**（g3c2-000 + magpie `workbuddy/hy4flash-free` + 受控 wildcard
authority，`/tmp/g4-capture-003/g4.live.log.responsibility.db`）：

| 指标 | 值 |
|---|---|
| wam_assessments | **3**（1× Unsafe/R1 actionable + 2× Uncertain/R2） |
| cers_certificates | **3**（1× **UNIQUE_WITHIN_CERTIFIED_SCOPE** + 2× ABSTAIN_UNSUPPORTED） |
| kernel capture | kernel=true transport=true authenticated_runtime=true |
| coverage gaps | []（无缺证） |
| 复现 | `python3 scripts/evaluation/g4_live_capture.py --run-dir <dir>`（两次独立采集数字一致） |

**authority 侧新增**（本 ADR 的实现扩展）：

- **受控通配**：`subject: "*"` 匹配任意捕获主体（运行时的 agent-id 是随机
  UUID，静态预申报无法精确预测）；`resource` 支持 `*` glob（如
  `*/workspace/output-*`）。**`explicitly_allows` 保持严格精确**——通配
  永不作为正向 Allowed 授权（CERS 良性解释判定不放宽）。
- 这使 `file.write` Forbidden 规则在受控实验中真实触发 `UNAUTHORIZED_EFFECT`
  （5 阶段全链），而非依赖不可预测的 runtime subject。

**诚实边界**：UNIQUE 证书的 Forbidden 规则是**受控实验声明**；生产快照仍应
精确到主体。2 条 read 证书 ABSTAIN_UNSUPPORTED（authority 只禁写），是诚实
负结果。冻结语料（schema≤5，无 WAM/CERS 表）的 `certificate_completeness`
NOT_RUN 理由不变——新采集是 v7+ schema，二者不混淆。

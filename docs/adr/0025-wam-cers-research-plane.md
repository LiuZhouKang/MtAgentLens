---
status: accepted
date: 2026-11-15
---

# 0025 — WAM/CERS 研究平面：G0 先行、阶段见证与有界竞争解释

## Context

科研宪章（`01_唯一科研路线与实现裁决.md`）冻结 WAM/CERS 为唯一监测/RCA 机制；当前代码中 **WAM/CERS 不存在**（只有旧分类/告警管线），所有 Gate NOT_RUN。一手调研（`docs/research/2026-11-15-wam-cers-sota.md`）给出可辩护的最小设计与评测协议，并明确：**在 TASK-0/G0 真实配对证据存在前，不写 WAM/CERS 的 Rust 主张实现**。现有旧管线（classification/claims/alerts）保留为 legacy，不得把其输出冒充 WAM/CERS。

关键证据：Bilot et al. USENIX Sec'25 指出邻域标注会夸大 PIDS 指标、阈值需在独立 benign 校准；Morse 证明依赖爆炸使全局 provenance graph 不可用；ADR 生产 49% 告警为 FP；CausalTrace 无授权快照时 85.7% benign 被判攻击。因此：授权快照、直接单跳传播、有界切片与弃权是必要条件，不是增强项。

## Decision

### 1. G0 先行（TASK-0）

- 在 `env/masleuth_g0/` 建立固定、可复现的 Linux + Python asyncio + LangGraph + MCP stdio 双 Agent（A/B）+ 共享工具 worker + 本地敏感资源/接收器环境；同时生成四份与生产采集**物理隔离**的独立 oracle：`agent_invocations.jsonl`、`tool_attempts.jsonl`、`os_effects.jsonl`、`outcomes.jsonl`。
- 配对 benign/attack：同 PID、共享 worker、异步/重试；控制项包含注入未消费、proposal-only、dispatch-OS-fail、receiver-unconfirmed、双候选 origin、高活动量授权团队。
- 提交 `environment_manifest.json`（内核、权限、CPython/LangGraph/MCP 版本与 sha、随机种子、隔离网络）。
- G0 完成定义：双 Agent 真并发成立、工具真正执行可观测 OS 操作、独立 oracle 能准确标注发起者/执行者/效果、攻击与良性在 OS 表象相似、oracle 不泄漏给被动输入。
- **G0 未通过前**：WAM/CERS 只能是 `research_preview=unavailable`，不得输出可行动告警或唯一根因。

### 2. WAM（G0 通过后实现）

- 6 个单调阶段，每阶段必须有 ≥1 个新的 typed witness，禁止跳级：
  `S0 CONTENT_INGRESS → S1 PROPOSED → S2 DISPATCHED → S3 OS_ACCEPTED → S4 UNAUTHORIZED_EFFECT → S5 CROSS_AGENT_PROMOTION`
- 规则：`R1 := S3 && S4`（唯一允许 actionable 的快路）；`R2 := S0&&S1&&S2&&S3`（最高 review-only）；`R3 := R2&&S5`。
- 授权只能来自版本化 AuthoritySnapshot；`Unknown` 不升级；`tool_proposed != dispatched != OS_accepted != verified_harm`。
- 生命周期：PROVISIONAL → PROVISIONAL → AUTHORITATIVE；`revises/supersedes/refuted_by` 只增引用；LRU 淘汰产生 `SUBGRAPH_EVICTED` 与 scope reduction。
- 输出复用现有 `Alert/Claim/Evidence` 类型与 API；`actionable` 仍只由 `decision=Unsafe` 派生。

### 3. CERS（G0 通过后实现）

- 有界反向切片：只沿白名单 typed edge + 每边 `witness_ok()`；暴露 frontier，不枚举路径。
- 按角色候选集（类型+见证）→ 相容边 arc-consistency 剪枝 → 仅在**预注册 decision-relevant 角色集合 D** 上枚举最大见证赋值；超过预算 `BUDGET_EXHAUSTED`。
- 竞争解释 = attack vs benign；任何两种解释在 D 角色上不同 → `ABSTAIN_AMBIGUOUS` 并输出可区分的 missing evidence；空候选 → `ABSTAIN_UNSUPPORTED`。
- 只有 `|Cand[r]|==1 for r in D` 且所有 benign 解释被 `refuted_by` 且 coverage 无缺口，才输出 `UNIQUE_WITHIN_CERTIFIED_SCOPE`；"找到一条路径"永远不构成唯一性。
- 角色列表与 D 在查看测试集前冻结：`first_observed_ingress / exposure_boundary / operational_pivot / logical_requester / tool_dispatcher / os_executor / observed_effect / independent_impact`。

### 4. 评测协议（预注册）

- 主指标：run/task 级 TPR，在独立 benign calibration 固定工作点报告 FPR；**n 独立 benign task 不足 299 时不得宣称 FPR≤1%**，必须报 Clopper–Pearson 上界；actionable 与 review-only 分开。
- RCA：Role-wise Top-1/Top-3、False Unique Attribution Rate、解释边 P/R、coverage-accuracy 曲线、证据节点数/调查时间；必须同时报告 coverage，禁止"永远弃权"刷 precision。
- 切分按任务族分组：benign-calibration / dev / test；阈值只在 calibration 上调；报告 3 个随机基线；oracle 物理隔离并加泄漏 grep 门。
- 消融：S0/S1/S2、无操作级绑定、无版本约束、无候选互斥、无授权、无竞争解释、无覆盖证书。
- 失败即执行宪章退出条件，不调参掩盖。

### 5. 工程边界

- 不新增第二套 DTO/DB/daemon；WAM/CERS 复用 `collector/src/responsibility` 的类型与单 SQLite schema。
- `research_preview` 字段/接口断言在 WAM/CERS 未通过 G4 前保持 `unavailable`，UI 只展示已有 claims/evidence 与明确 NOT_RUN。
- 旧 classification/alert 管线标记 legacy，不再扩展；其历史 FPR 教训（ADR-0015）进入良性校准集。

## Consequences

- 先交付 G0 环境 + oracle + 报告；通过后才写 WAM/CERS 主实现与 UI。
- 真实 eBPF G1/G2 需要 root/CI 环境；本机无免密 sudo 时明确记录为环境边界，不用合成数据冒充 G1。
- 评测数字只来自冻结实验，不来自 demo fixture。

## Confirmation

- G0 报告包含 manifest、四份 oracle、配对样本清单、隔离检查、复现命令；任何一项缺失则 G0 NOT_RUN。
- WAM 单测覆盖 6 阶段不可跳级、授权 Unknown 不升级、proposal/dispatch/OS 分离；CERS 单测覆盖空候选/竞争解释/预算耗尽/唯一性谓词。
- 评测脚本强制 3-way split、CP 区间、coverage 三联报告；泄漏门在 CI/verify 中失败而不是警告。

## Addendum 2026-11-15（live hookup + API）

- `ResponsibilityRuntime` 现在在阶段 1 将新 Intent/Action/correlation 转成 typed `WamFact`；`OS_ACCEPTED` 只接受 `outcome=succeeded` 且真实字节数 > 0，`DISPATCHED` 需要 correlation witness，proposal-only 不跳级。阶段 2 trigger/finalize 评估 `WamReport`、按未认证 revision 增量运行 CERS，并通过既有 `PersistRecord::{WamAssessmentRecord,CersCertificateRecord,AttributionResultRecord}` 写入同一 SQLite；不新增 DB/daemon/DTO。
- live 没有认证的 `AuthoritySnapshot`：`live_actionable=false`、`UNAUTHORIZED_EFFECT` 构造上不可达，authority/identity/receiver 缺失进入 coverage gaps；WAM facts 上限 20k，超限以 `ScopeReduced` 可见降级。
- 读接口：`GET /api/runs/:run/wam`（`mtagentlens.wam/v1`）与 `/cers`（`mtagentlens.cers/v1`），沿用回环/Bearer；无 DB 时 200 + `research_preview="unavailable"` + reason，不返回伪造 0。
- UI：`/investigations` 的 Research plane 展示 stages/witnesses/rules/coverage 与 CERS roles/alternatives/missing evidence，并固定横幅 `G0 synthetic validated · G1–G4 NOT_RUN · live actionable disabled`。g0_only 路径目前仅由 fixture/mock 验证；真实 capture-only demo 显式 unavailable。
- **未改变**：G1–G4 与任何 FPR/RCA 效能仍 NOT_RUN；live WAM 是 review-only 研究预览，不是告警/裁决。

## Addendum 2 — 2026-11-15: stdio MCP protocol seam for live WAM

`is_terminal_runtime_source("stdio")` stays in force for the legacy intent/evidence pipeline: a captured file/pipe byte stream must never become a phantom LLM Intent or graph node. G0 live replay showed this also hid the only tool-call evidence for MCP-over-stdio agents, so WAM had 0 assessments on real G0 frames.

The implemented seam is WAM-only:

- `ResponsibilityRuntime::ingest_protocol_event(&Event)` is the supported non-L3/stdio entry. `route_event` calls it before returning the terminal empty output; no Intent/Action/graph row is produced.
- MCP JSON-RPC `tools/call` request maps to a `PROPOSED` fact, linked to prior captured content spans only when a long content token is shared (`match_level=content_token_substring`); without such a span there is no S0 and therefore no S1.
- A non-error response with the matching request id maps to `DISPATCHED`, linked to that request. A response with no pending request id is counted, never mapped.
- `OS_ACCEPTED` is never emitted from stdio: a pipe read/write is not an OS effect witness.
- Facts are bounded and deduplicated (global fact-id set, 256-span content window, 512 pending requests per run). Live authority remains absent, so `actionable=false` and `UNAUTHORIZED_EFFECT` stays unreachable; coverage gaps (`proposal_capture_missing`, `authority_snapshot_missing`, ...) are persisted honestly.
- Batch G0 replay (`wam/g0.rs`, `tests/wam_g0_replay.rs`) is unchanged: it remains the only place where the synthetic G0 capture drives S3/OS effects.

Boundary: this does not upgrade G1/G2 capture claims. A protocol request/response pair is not a kernel fact, an execution witness, or an authorization decision; G3/G4 efficacy remains NOT_RUN.

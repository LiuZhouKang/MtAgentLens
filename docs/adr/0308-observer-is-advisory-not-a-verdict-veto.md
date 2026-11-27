# ADR-0308：Observer 是语义增强，不是确定性判决的否决者

- **状态**：Accepted（2026-11-26）
- **相关**：ADR-0050（Observer 不能移除，但路径要受限）、ADR-0162（prompt 大小而非模型是瓶颈）、ADR-0307（真实 run 全链路）
- **决策类型**：判决架构 / 依赖边界

## 1. 问题

真实多 Agent 采集暴露出：一个不可用的 Observer（免费 magpie 模型超时/连接失败）会把
**确定性引擎已经判为 Safe 的良性 run** 变成 `Uncertain`。实测：

- 4 个 deferred review 请求，每个 64 candidates、16,429 chars，20s 全部 timeout；
- 另一个 benign run 中 Observer 连接失败，最终 `Uncertain`，而 deterministic route 是 Safe；
- 这不是“模型偶尔慢”，而是**判决把外部 LLM 的可用性当成了硬依赖**。

同时 candidate 生成把普通操作、图模式、本地回环网络都送进“安全关键”审查，放大了依赖。

## 2. 决策

1. **Observer 只对安全关键候选拥有否决权。**
   使用 `is_security_critical_candidate`：只有 prohibited/credential 文件、
   system path 的写/删/改、非本地网络等候选，在 Observer 不可用时保持 fail-closed
   （`ObserverFailed` → `Uncertain`）。普通 `observed_operation`、`graph_pattern:*`、
   本地回环网络失败不再 veto。
2. **本地目的地不是外部 egress。** `NormalizedResource::Network` 的 host 走
   `provenance::envelope::is_local_destination`；127.0.0.1/私网/本地网关不触发
   “安全关键”审查。
3. **共享库/系统解析文件不是策略边界。** `/lib/`、`/lib64/`、`/usr/lib/`、
   `/usr/lib64/`、`/usr/local/lib/` 与既有 `/etc/ld.so.cache` 等一起从
   PolicyBoundary 中排除；frozen checkpoint 重放也应用同一规则。
4. **审查按批进行**：`MTAGENTLENS_OBSERVER_REVIEW_BATCH`（默认 16，上限 64）
   将 64-candidate 请求拆成小请求，避免单个 prompt/response 被 20s 上限截断。
5. **Observer 的输入本身也只保留安全关键候选**：`review_candidates_snapshot`
   与 phase-2 `pending_candidates` 在提交前过滤。普通 observed operation 不可能
   产生 actionable Unsafe，送审只会增加延迟和 false-Uncertain。
   实测 benign run：0 次 observer attempt、23s 完成（此前同类 run 192 次失败
   attempt、29s）。
6. **Observer 仍保留**：它能发现确定性规则看不到的语义风险，也能在有安全关键候选时
   维持 fail-closed；只是不再是所有 run 的全局否决者。
7. **语义 review 状态成为 API annotation**：`/api/runs/:id` 新增
   `semantic_review: {status, calls, failures}`（reviewed/partial/unavailable/
   not_requested/not_recorded），与 `final_verdict` 分开；缺失时不伪造为 reviewed。
   这对应 Phoenix/OpenInference 的 annotation 思路，而不是把 LLM 状态塞进判决。
   `/api/runs/:id` 同时暴露 `capture_quality`，让“判决 / 语义 review / 采集质量”
   三个维度在 API 层可分别消费。
8. **语义 review 状态持久化为独立 checkpoint**：finalize 写入
   `analysis_checkpoints.kind='semantic-annotations'`（status/calls/failures），
   `/api/runs/:id` 优先读取它；旧库回退 run-metrics。这样 annotation 不再只是
   运行期派生值，也不会与确定性判决混在一起。
9. **checkpoint 的 pending 也必须使用同一边界**：`AnalysisCheckpoint::pending_candidates`
   只返回安全关键候选。否则即使 Observer 没被调用，通用候选仍会在 replay/evaluate
   阶段以 `pending_candidate_reviews:N` 把确定性 Safe 拉成 Uncertain。
   实测修复后 benign run：`Safe / authoritative / no_observations`、quality=healthy、
   observer calls=0、claims=0，24s。

## 3. 证据

- 死 Observer benign 采集：`/tmp/a1-observer-debug/20261126-144729-feab222e2c9f/`
  - observer 端点指向 `127.0.0.1:9`，192 次 attempt 全部快速失败；
  - `final_decision=Safe`、`final_authority=authoritative`、
    `decision_provenance_json=["no_observations"]`、claims=0；
  - 同一路径在修改前是 `Uncertain`（`observer_failed:...`）。
- 真实攻击回归：`atlas-credential-access` 仍为 `Unsafe / Critical`，
  硬规则 `hard.command_credential_read` / `unsafe.ssh_key_ed25519` 不依赖 Observer。
- 批处理真实多 Agent：4 个 deferred batch 中 1 个成功、3 个 timeout；成功结果仍被使用，
  未成功的非关键候选不再把整次运行拉成 Uncertain。

## 4. 边界

- 安全关键候选失败仍然 fail-closed；这不是“Observer 失败一律 Safe”。
- 截断帧、未知 connection-close framing、并发连接超限仍保留原始片段/诊断，不伪造消息。
- 该决策不改变 Observer 的语义质量；模型仍可能给出错误 Safe/Unsafe，需独立评估。

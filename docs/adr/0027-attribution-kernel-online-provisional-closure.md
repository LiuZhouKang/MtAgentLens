# ADR-0027: 单一归因内核 + 在线 provisional / 闭合 closure（Phase 1/2 重构裁决）

- Status: **Accepted for M0/M1**（项目负责人 2026-11-15 批准先做计量/等价基线；M2/M3 主路径切换待 M1 数据再确认）
- Date: 2026-11-15
- Deciders: 项目负责人、MASleuth 研究/工程
- Related: ADR-0015（actionability/taint）、ADR-0023（telemetry runtime）、ADR-0025（WAM/CERS）、ADR-0026（OTLP）
- Supersedes: 运行时“Phase 1 流式分类 + Phase 2 批量重放”双实现（不是取消在线/离线两种时态）

## 1. 问题

当前 `ResponsibilityRuntime` 的 Phase 1（流式分类）与 Phase 2（会话结束批量 refine）是**两套实现**：

- Phase 1：事件进入 `route_event_inner`，构建 identity/graph/evidence，`trigger_inner` 每 `debounce_ms=2000` 或每 50 事件运行分类、claims、alerts（`RuntimeConfig`）。
- Phase 2：`finalize()` 在 SIGINT/结束时从持久化的 Intents/Actions **重建图与 claims**，再跑权威分类/裁决；legacy 代码中 phase 1 与 phase 2 的评分输入/路径并不完全相同（例如 D6、frozen graph、persisted intent replay）。
- WAM/CERS 现在是第三条路径：单独在 trigger/finalize 上评估，与 legacy classification 并列。

这带来四个结构性问题：

1. **双实现语义漂移**：同一 run 的 live alert 与最终 claim/verdict 可能不一致；仅靠零散测试无法证明等价。
2. **Phase 2 不是增量闭合**：`finalize()` 对整个 run 重放/重建，长会话延迟、内存与 DB 写入随 n 增长；无法在运行中持续给出权威 revision。
3. **状态边界不显式**：graph/claims 的保留、逐出、watermark、覆盖缺口没有统一的状态契约；长 run 可能出现无界增长或不可见截断。
4. **Observer LLM 在关键路径**：分类触发可能调用外部 Observer；非确定性、成本、隐私与延迟耦合进在线检测，难以做可复现消融。

## 2. 判断：两阶段“时态”保留，双实现“内核”重构

**不需要推倒重来。** “在线 provisional + 离线/水位闭合”是流处理/审计系统的标准结构，也是本项目“尽早发现 + 不完整证据下可审计归因”的正确骨架；ADR-0015 的 phase actionability 设计仍然成立。

**必须重构的是实现分层与闭合方式**：

```
事件日志/投影（facts，ADR-0023）
        │  typed evidence（带 event-time、source grade、coverage）
        ▼
  增量 belief state（identity / graph / claims，monotone revisions）
        │
        ▼
  单一 AttributionKernel（WAM/CERS + policy/decision adapter）
        ├─ online provisional snapshot（任意时刻可查询、可弃权、带 coverage）
        └─ closure(watermark=end)（对同一状态做闭合，不重放全量事件）
```

- Phase 1 = **online driver**：持续 ingest typed evidence，发布 provisional revisions；不做最终裁决。
- Phase 2 = **closure driver**：在 watermark/会话结束对同一内核状态执行 `close()`；只处理未闭合的 revision 与覆盖缺口，不重建第二套图/claims。
- 批处理 `project_events`/replay 只作为**测试 oracle**和离线复算，不再作为线上 finalize 的主路径。
- legacy classification 变成 policy/decision adapter，挂在 kernel 输出的 assessment 上；WAM/CERS 成为研究平面的**第一等归因内核**，而不是并行第三条管线。
- Observer/LLM 变为可选的 evidence annotator（缓存、可重放、可关闭），不进入 kernel 的确定性判定路径。

## 3. 与“彻底重构”的取舍

| 方案 | 科学/工程评价 |
|---|---|
| 保持现状 | 可运行，但双实现漂移 + O(n) finalize 使长时/大规模不可信；不满足“尽早、可审计、可规模化” |
| 推倒重写 | 丢失已验证的 evidence/DB schema/校准资产；无法与历史 run 对齐；风险高，收益不确定 |
| **本 ADR：内核化 + 增量闭合（推荐）** | 保留 facts/DB/API/证据资产，逐段替换双实现；可用 equivalence 测试证明行为；可分批交付 |

## 4. 迁移计划（不破坏兼容）

### M1 基线与契约（1 轮）
- 冻结 `AttributionKernel` 的输入/输出契约：typed evidence、revision、coverage、abstention、certificate。
- 建 **equivalence harness**：同一 events artifact 上，旧 phase1+phase2 与 kernel 的 claims/verdict/revision 差异清单；先只对已知可控场景要求逐字段相等，其余记录差异而不是忽略。
- 保留现有 `/api/**`、DB schema、UI/TUI 兼容；新内核通过 feature/env 开关并行运行（shadow mode）。

### M2 增量状态（2–3 轮）
- 将 graph/claim 的“全量重建”改为基于 evidence watermark 的增量更新；引入有界 LRU/逐出 + 显式 `ScopeReduced`/coverage gap。
- `trigger` 改为按 watermark/证据类型/风险信号调度；删除 trigger 内的全量重算。
- `finalize` 改为 `close(watermark)`：只闭合未完成 revision；不读取整段 artifact，不做二次 claim 重建。

### M3 内核切换（1–2 轮）
- WAM/CERS 输出作为 kernel 的 assessment/certificate；legacy classification 只做 decision adapter。
- shadow 对比达标后切主路径；保留旧路径一个 release 作为回滚（README/ADR 明确）。
- 在线/离线等价、重放确定性、revision 单调性、审计链路成为硬门禁。

### M4 校准与效能（G3/G4）
- 只有内核稳定后才做 FPR/检测/RCA 校准；G0/G1 证据不因重构改写。
- 预注册协议不变；所有数字来自冻结实验。

## 5. 验收标准（重构完成定义）

1. 同一冻结 artifact 上，online provisional 与 closure 的 claim/assessment key、decision、coverage 在允许集合内一致；差异必须可解释并记录。
2. `close()` 的时间/内存不随全 run 事件数线性增长到不可接受（目标：与未闭合 revision 数+图规模相关，bench 记录）。
3. 长 run（≥10× 当前基准）无无界内存；逐出/截断有 `ScopeReduced`/coverage 证据，不静默丢。
4. Observer 关闭时 kernel 完全确定；Observer 开启时只产生 annotator evidence，可重放/可审计。
5. 现有 API、DB schema 迁移、Web/TUI 不回归；旧 phase 路径可在 shadow/回滚模式运行。
6. `verify.sh` 18/18、clippy 预算不升、单测/集成/基准全绿；真实 G1 证据可复用。

## 6. 风险

- 最大风险是“内核化”过程中改变已冻结的 claim 语义 → 用 equivalence 基线与逐场景差异门禁控制，不允许“先改语义再补测试”。
- 状态增量与逐出的正确性 → 用 batch oracle 做 property test（同窗口逐出/重放对比）。
- 在线/闭合一致性需要额外计算 → 接受 closure 成本，但必须与 revision/图规模相关，而不是全 artifact。
- 如果项目负责人只接受“最小改动”，M1 的 kernel 契约 + equality harness 仍可独立交付，后续再决定 M2/M3。

## 7. 当前不做什么

- 不在本 ADR 批准前改动 Phase 1/2 主路径、DB schema 或 API 语义。
- 不把 WAM/CERS 的 G0 数字外推为 G3/G4 效能。
- 不声称本次真实 eBPF smoke 等于完整 G1/G2；环境证据单独记录。

## 8. M1 实现记录（2026-11-15，tui-top）

**交付边界**：M1 只冻结契约 + 等价基线，不切换主路径、不改 API/DB schema、不触碰 `runtime/runtime.rs` 与 `runtime/buffer.rs`（属 M0）。

**新增文件**

- `collector/src/responsibility/kernel.rs`：`AttributionKernel` trait 与首个适配器 `WamCersKernel`。
- `collector/tests/kernel_equivalence.rs`：17 个 G0 fixture 的等价/不变量测试。
- `docs/architecture.md`：一段 M1 说明。

**契约（复用既有类型，无第二 DTO）**

```text
ingest(WamFact) -> Apply{watermark, advanced_claim} | Duplicate | BeforeWatermark | KernelClosed | Rejected
watermark() -> Watermark{capture_order, event_time_ns, revision}
snapshot() -> KernelSnapshot{assessments, revisions, coverage, abstention, staged/unstaged/evicted, closed}
close(Watermark) -> KernelClose{snapshot, certificates, certificate_summary, abstention, closed_at}
```

`WamCersKernel` 包装现有 `WamEngine` + `wam::evaluate` 的同一 CERS `certify` 路径；`authority=None` 时保持 review-only，`UNAUTHORIZED_EFFECT` 构造上不可达。证据顺序键使用 `WamFact::order`（batch oracle 的排序键），因为它才是 online/batch 可比的确定性顺序；`event_time_ns` 只作为附带水位。

**不变量**

1. revision 单调：accepted fact 才推进 revision；重复 fact 无状态变化。
2. 无 witness 不产生 stage：内核不做额外推断。
3. 无 authority 无 actionable：`actionable` 恒定 false，`live_actionable` 是常量。
4. `close()` 幂等：首次冻结，之后返回等值 `KernelClose`；关闭后 ingest 返回 `KernelClosed`。
5. coverage 先行：空/部分证据返回 `Unsupported{missing_evidence}`，不伪造干净结果。
6. 确定性：同序证据 + policy + capture profile → 同 snapshot/close。

**等价基线（G0，17 fixture，synthetic tee）**

- 证据：660 facts（来自 `collector_input`，未读 `gt/`/`oracles/`）；kernel 与 batch `evaluate` 逐 scenario 对比。
- 112 assessments、112 DISPATCHED；83 CERS certificates、unique=0。
- claim keys / stages / actionable / coverage 差异 **0**；revision 差异 **0**；`close` 幂等；每个 prefix snapshot 与 batch `evaluate(prefix)` 一致。
- 空证据和 S0+S1-only 证据均 `Unsupported{...}` 弃权，缺失 witness 显式列出。
- 有界 policy（`max_claims/max_facts`）触发可见 `truncated`/`ScopeReduced`，不静默丢证据。
- `shadow_compare` 仅测试/离线使用；测试静态断言 `runtime.rs` 未引用 kernel。

**Legacy classification/claim 适配器：M1 明确不做**

精确缺口：legacy phase-1/phase-2 需要 `AnalysisCheckpoint`、frozen graph inputs、graph/claims builder 的状态契约（M0 正在定义），且其 decision adapter 尚未冻结。伪造 facade 会掩盖本 ADR 要度量的语义差异，因此 M1 的 shadow 只覆盖 WAM/CERS batch oracle；legacy claim/verdict 等价排期 M2/M3，待 M0 契约落地。

**M2 待办（按优先级）**

1. `BeforeWatermark` 证据的有界 reorder buffer（当前直接拒绝，依赖调用方按 order 投递；在线 driver 需要乱序窗口）。
2. 用增量 identity/graph/claim 状态替换 M0 的全量重建；`trigger` 按 watermark/证据类型调度，`finalize` 变 `close(watermark)`。
3. legacy classification/claims 的 kernel 适配器 + 与旧 phase1/phase2 的逐字段 shadow diff（decision/alert/claim 语义）。
4. shadow mode 生产接线（feature/env 开关）与回滚路径；M1 helper 目前仅测试使用。
5. 闭合成本/内存基准：目标与未闭合 revision + 图规模相关，而非全 artifact 事件数；长 run（≥10×基准）无无界增长。
6. CERS certificate/revision 历史的审计保留策略与逐出可见性（与 M0 LRU 对齐）。

## Addendum: M0 实测与 M2 设计

- 2026-11-15 暂停基准后的实测显示：旧强制 trigger 10k=2.99s、20k=13.04s（×4.4），100k 13min 未完成；合并 trigger 后 50k 仍 113s，固定 10 次 trigger 1k/10k/50k=41ms/2.55s/108.9s。根因是 `SignalGraph::snapshot()` 每请求整图 clone（request-only 1k/2k/4k=49.9/153.6/562.7ms）、correlator O(buffer) 逐事件扫描、`trigger_inner` 整量重算（process-only 100k trigger p95=1.28s）与 finalize 全量重建，而非单一“阶段二慢”。
- 永久方案见 [实时归因深度设计](../research/2026-11-15-realtime-attribution-deep-design.md)：capture→facts→incremental views→watermarked kernel→immutable snapshots；M2a 解耦/ArcSwap，M2b COW snapshot+倒排 correlator+changed-set trigger，M3 close(watermark)。
- 在该设计/压测门槛通过前，不继续用扩大 buffer 或加线程的方式掩盖超线性问题。

## 9. M2a 实现记录（2026-11-16，tui-top）

**交付边界**：M2a 只新增离热路径的 actor 与 shadow 测试，不修改 `runtime/runtime.rs`/`buffer.rs`，不改变生产行为/API/DB。M2b 再由 runtime-scale 接线。

**新增文件**

- `collector/src/responsibility/runtime/actor.rs`：`AttributionActor`（专用 worker 线程 + 有界优先级 inbox + `RwLock<Option<Arc<PublishedSnapshot>>>` 发布）。
- `collector/tests/attribution_actor.rs`：shadow adapter 测试（actor vs 直接 `WamCersKernel`）+ 不变量测试。
- `docs/architecture.md`：一段 M2a 说明。

**契约**

```text
producer: ingest(WamFact) -> Queued | CoalescedDuplicate | EvictedLowPriority
                            | DroppedLowPriority | DroppedOverload | Closed | Rejected
reader:   snapshot() -> Option<Arc<PublishedSnapshot>>
          watermark()/metrics()/last_close()/is_closed()/is_errored()/error()
close:    close()/close_at(Watermark) -> CloseRequest{watermark, already_requested}
          wait_closed(timeout)（仅 shutdown/测试；热路径不调用）
```

- 有界 inbox（默认 1024）；worker 用专用 `std::thread`（CPU-bound kernel 不进 async executor），按批 drain 后发布，`publish_batch=64`（避免逐 fact O(n²) 快照）。
- 满队列策略按 `FactKind` 优先级：`ContentIngress`=low、`Proposal`=medium、`Dispatch/OsEffect/CrossAgentPropagation`=high。先合并同 `(claim_key,fact_id)`，再用高优先级逐出最老的低优先级，否则丢弃并计数；producer 永不阻塞。
- 发布快照不可变 `Arc<PublishedSnapshot>{sequence, kernel: Arc<KernelSnapshot>, watermark, close, metrics}`；reader 只取 `RwLock` 读锁并 clone `Arc`，不等 worker。
- `close_at` 首次胜出、幂等；关闭后 producer 返回 `Closed`；worker close 复用 `WamCersKernel::close`。
- worker panic 由 `catch_unwind` 隔离：记录 `ActorError`、`worker_panics`、关闭 inbox、保留最后发布快照，不向 producer 传播。
- **未接线**：`runtime.rs` 不引用本模块（测试静态断言）。M2b 接线步骤：① `route_event_inner`/`trigger_inner` 的 WAM fact 构造后改为 `actor.ingest(fact)`；② `finalize()` 调 `actor.close_at(actor.watermark())` 并用 `last_close()` 持久化；③ `/api/runs/:run/wam|cers` 改为读 `actor.snapshot()/last_close()`（只读锁）。

**测试与计数（G0 synthetic tee，17 fixture）**

- shadow：17 scenario、660 facts、112 assessments、83 S3 anchors；actor snapshot 与直接 kernel/batch `evaluate` 的 claim keys/stages/actionable/coverage/revision diff = 0；close 的 certificates/summary/snapshot 与直接 kernel 一致，unique=0。
- 不变量：stalled worker 下 producer 500 次 `ingest` < 1s 且 drop/coalesce 计数增长；reader 20k 次读快照 < 1s 且保持 last-good `sequence`；queue_depth ≤ capacity；`lag>0`。
- close 两次返回同一 watermark，`already_requested=true`，`closed_at` 冻结，close 后 ingest=`Closed`。
- worker panic 后 `worker_panics=1`、error 可见、最后快照 sequence/内容不变、后续 ingest=`Closed`。

**M2 剩余**：生产 shadow-mode/env 开关接线（M2b）、增量 identity/graph/claim 状态、legacy claim adapter、乱序 reorder buffer、关闭成本/长 run 内存基准；G1–G4 效能仍 NOT_RUN。

## 10. M2a 生产接线记录（2026-11-16，runtime-scale）

**交付边界**：只改 `runtime/runtime.rs` + tests/docs；未改 actor.rs/kernel.rs/Cargo/tui/evidence；无 API/DB schema 变更，HTTP 仍读持久化行。

**接线**

- `init_session` 重置并丢弃旧 actor（Drop 关闭 inbox，worker 后台收尾，不 join）；actor **懒启动**于首个 WAM fact 或首个 flush，run_id/capture 由当时状态确定，`MTL_RUNTIME_ACTOR_CAPACITY`（默认 4096）、`MTL_RUNTIME_ACTOR_PUBLISH_BATCH`（64）可调。
- 所有 WAM fact（intent/action/protocol/ingress）经 `AttributionActor::ingest`（try_send）入 actor；runtime 不再持有 `WamEngine`/kernel，actor 是 kernel 唯一 owner。runtime 保留 fact 构造/链接所需的 `wam_intent_*`/`wam_pending_actions` 与全局 fact-id 去重（仅用于适配器计数，不参与 kernel 状态）；drop/coalesce 计数进入 m0 与 `wam_report.actor`。
- `trigger`：`actor.flush()` + 有界等待（`MTL_RUNTIME_ACTOR_FLUSH_TIMEOUT_MS` 默认 2000）→ 读 `snapshot()`，持久化 provisional assessments + `wam_report` 聚合（coverage/staged/unstaged/evicted + protocol + kernel watermark/abstention + actor metrics）。不再在每个 trigger 计算 CERS 证书。
- `finalize`：`close_at(actor.watermark())` + `wait_closed`（`MTL_RUNTIME_ACTOR_CLOSE_TIMEOUT_MS` 默认 5000），读 `last_close()`，用 close.snapshot 持久化 assessments + `wam_report(generated_from=actor_close)`，并由 close 持久化 `CersCertificateRecord`、`AttributionResultRecord`、`cers_summary`；超时只持久化最后发布快照并计数 `flush_timeouts`，不伪造/静默丢弃。
- **行为差异（显式）**：CERS 证书/attribution/cers_summary 只在 close（finalize）产生，trigger 只写 provisional assessment/aggregate；最终 DB 结果与旧路径一致，但运行中 `/research` 在 finalize 前看不到新证书（只能看到 assessments）。这是“kernel 唯一 owner + close 是证书唯一来源”的直接结果，未新增第二份 kernel 状态。
- **order 归一化**：适配器构造的 fact 使用混合 order 尺度（content span=原始 ns，protocol 帧=2×ns 波段），kernel 的全局 watermark 会把后续 raw order 判为 `BeforeWatermark`（G0 实测 778/1082 被拒）。runtime 在 push 前把 `order` 归一为**到达序列**（保持旧路径的相对 ingest 顺序，`observed_at_ns` 保留真实时间）；归一后 G0 1324 facts 全部 applied、before_watermark=0。该归一化是 live 适配器语义，不改 batch oracle/replay。
- **metrics**：`m0_metrics.attribution_actor`（spawned/run_id/capture/spawns/flush_timeouts/facts_sent/facts_dropped/metrics{received,applied,duplicate,before_watermark,rejected,coalesced,dropped_*,published,queue_depth,max_queue_depth,lag,worker_panics,closed}, published_sequence, watermark, last_close_watermark, error）；`m0_metrics.correlator.index` 合并 correlator `index_diagnostics()`；两者同时进入 finalize diagnostics JSON 与 checkpoint `capture_quality.m0_bounded_runtime`。`wam_report` 额外含 `kernel` 与 `actor` 字段（旧字段全部保留）。
- **测试**：新增 `stalled_attribution_actor_never_blocks_route_and_finalize_persists_last_close`（stalled worker 时 64 次 push <250ms、queue/lag>0、finalize 持久化 close/certs/aggregate）；内部 research-plane 测试改为 flush+close 两阶段，断言未削弱。`wam_g0_live_runtime` 仍为 115 assessments/stages 全 `CONTENT_INGRESS+PROPOSED+DISPATCHED`、review-only；`kernel_equivalence` 5 项通过（新增静态断言：runtime 只通过 actor 持有 kernel，不直接引用 `AttributionKernel/WamCersKernel`）；`wam_g0_replay`/`wam_research_api` 通过。

**验证（2026-11-16）**

- `cargo test --lib responsibility`：1107 passed / 1 ignored；`--bin mtagentlens`：85 passed；`cargo test --lib`：1679 passed / 3 ignored。
- `wam_g0_live_runtime` 1 passed（115 assessments）；`wam_g0_replay` 3 passed；`wam_research_api` 3 passed；`kernel_equivalence` 5 passed。
- clippy 80 warnings（≤99）；`cargo fmt -- --check` 全部我方文件通过，全局仅 `src/tui.rs`、`tests/realtime_slo_contract.rs`（其他 owner）未格式化。

**剩余**：HTTP `/wam`/`/cers` 仍读 SQLite（可后续切 actor snapshot 读锁）；trigger 期间的增量 claim/identity 状态与 actor 输入仍是整量；乱序 reorder buffer 未做（order 归一化规避）；M3 close(watermark)/legacy claims adapter 与 G1–G4 效能仍 NOT_RUN。

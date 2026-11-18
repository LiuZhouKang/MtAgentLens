# 实时 Agent 归因的永久架构：从双阶段同步运行时到有界增量归因

- 日期：2026-11-15
- 状态：**设计分析（不改变代码）**；对应 ADR-0027 的 M2/M3 设计输入
- 证据：`docs/research/2026-11-15-responsibility-m0.md`、`docs/research/2026-11-15-g1-capture-smoke.md`、`docs/research/2026-11-15-g1-pilot.md`
- 目标：在保留“在线 provisional + 闭合 closure”两时态的前提下，把采集/投影/归因/服务解耦，做到**实时、低开销、可规模化、可审计**，而不是继续给同步双阶段打补丁。

## 0. 一句话结论

当前问题的根因不是“阶段二慢”，而是**热路径里存在三个超线性/全量操作**：

1. 每个 captured request 都整图 `SignalSnapshot` 克隆；
2. correlator 逐事件 O(buffer) 交叉匹配；
3. trigger 对累积图整量重算，finalize 对全 run 重建。

永久解法是把系统改成 **capture → facts → incremental views → watermarked kernel → immutable snapshots** 的 SEDA/CQRS 结构，并让所有归因输入/中间状态有界、可逐出、带 coverage；不是把 Phase 2 挪到线程池就结束。

## 1. 实测证据（M0，release，合成事件）

| 场景 | 结果 | 结论 |
|---|---|---|
| 强制每 50 事件 trigger，10k | wall 2.99 s，201 triggers，trigger p95 1.98 ms，route 3674 ev/s | 小规模可接受 |
| 同上 20k | wall 13.04 s，403 triggers，p95 3.72 ms，route 1652 ev/s | 事件×2 → wall×4.4，已超线性 |
| 同上 100k | 13 min 100% CPU，未完成，人工终止 | 旧行为不可用 |
| 合并 trigger 后（默认 debounce），10k | 3.07 s，3 triggers，route 3326 ev/s | trigger 合并有效 |
| 合并后 50k | 113.02 s，58 triggers，route 446 ev/s | 仍超线性 → 瓶颈不在 trigger 次数 |
| 固定 10 次 trigger，1k/10k/50k | 41 ms / 2.55 s / 108.9 s | 每事件成本随图增长 |
| request-only，fixed 10 triggers，1k/2k/4k | 49.9 / 153.6 / 562.7 ms；snapshot p50 5/10/19 µs | **整图 snapshot 每请求克隆是主因之一** |
| process-only 100k（无 snapshot） | wall 14.88 s，route 12,236 ev/s，trigger p50 785 ms / p95 1.28 s | 原始 route 尚可；整量 trigger 是另一主因 |
| process-only 1M | 290.5 s 仅推进部分，未完成 | finalize/trigger 仍需闭合设计 |
| bounded GraphDeltaBuffer 100k | 修复 tiny-cap 切片 panic 后未重跑 | M2 需重跑 |

这些是**合成压力测试**，不是 G1/G3/G4 效能；但它们已经足以否定“当前同步双阶段可以支撑全球实时多用户”的假设。

## 2. 代码级根因

### 2.1 `SignalGraph::snapshot()` 是整图深拷贝
`collector/src/responsibility/signals/signal_graph.rs:526` 每次把 processes/parent/child/tls/message 等 HashMap 全部 clone。调用点在每个 captured request 的 dispatch 路径上（旧代码甚至两次）；图越大，单次 snapshot 越贵，request-only 的 wall 呈 3–4× 增长。

### 2.2 correlator 逐事件扫描窗口
`EvidenceCorrelator`（`evidence/correlator.rs:223`）以 `IntentBuffer`/`ActionBuffer` 的 10k/120s 窗口做交叉匹配；每来一个 action/intent 都可能 O(buffer) 扫描。M0 观察到 process-only 100k 时 `action_buffer=10000` 顶格；这是明确的可扩展性瓶颈。

### 2.3 trigger 整量重算
`trigger_inner` 对累积 graph/claims 做分类/评分；即使合并触发，单次在 100k process-only 仍 p50 785 ms / p95 1.28 s。它不是“偶尔慢”，而是**每次触发都重算全图**；事件率越高，用户看到的 provisional 结果越晚。

### 2.4 finalize 全量重建
`finalize()` 用 `std::mem::take` 取走整个 `GraphDeltaBuffer.intents/actions`（`runtime.rs:2367`），从 frozen graph 重建 claims，再逐条 `write_blocking`；与 Phase 1 的 claim 通过 logical key 做 confirmed/dismissed refinement。长 run 的时间/内存随全 run 增长，且存在双实现语义漂移。

### 2.5 状态无界/无水位
`GraphDeltaBuffer` 的 Vecs 直到 M0 才加 cap；此前长 run 无界。更根本的是没有 event-time watermark、没有“旧证据何时可关闭”的契约，导致所有下游都倾向保留全部历史。

### 2.6 热路径与归因同任务
`process()` 先 `route_event`（含 snapshot、correlator、persistence），再在同一个 loop 里 `trigger().await`。任何归因变慢都会阻塞后续事件消费；HTTP/TUI 虽独立读投影，但采集端到端延迟被拖。

## 3. 从全球顶级系统吸收什么

| 来源 | 吸收的原则 | 不照搬的部分 |
|---|---|---|
| **Apache Flink / Beam**（watermark、keyed state、checkpoint、backpressure） | event-time watermark；keyed state；增量 checkpoint；有界队列反压 | 不引入 Flink 运行时/集群 |
| **Kafka Streams / RisingWave / Materialize**（state store、增量视图维护） | 增量 view maintenance；state store + changelog；查询读物化视图 | 不引入 Kafka/外部 DB |
| **DBSP**（Budiu et al., VLDB 2023, arXiv:2203.16684） | 把关系/图操作写成增量差分，输入 delta → 输出 delta | 不实现完整 DBSP 代数；只对 correlator/claims 采用差分思想 |
| **Differential Dataflow / Naiad/Timely**（McSherry; Murray et al., SOSP 2013） | 数据流上的增量计算 + frontier/watermark | 不引入 timely 运行时 |
| **SEDA**（Welsh et al., SOSP 2001） | 阶段化队列、每阶段并发/批处理、显式过载策略 | 不照搬线程池参数 |
| **OpenTelemetry Collector**（receiver/processor/exporter、memory_limiter、queue） | 有界队列、内存限制器、背压、可观测丢弃；采集不阻塞导出 | 不照搬其 pipeline 配置模型/外部进程 |
| **AgentSight**（eBPF 低开销采集） | 内核侧事实、用户态解析、丢失诊断 | 不复制其实现 |
| **Langfuse / Phoenix**（异步摄入/评估） | 写入与评估解耦；评估异步、可重放 | 不引入其服务端依赖 |
| **DSH / Agent Prism**（轨迹/span 语义） | 只展示见证事实、未知保持未知 | 不复用其 UI 运行时 |

核心判断：**单机单二进制 + 进程内 SEDA/CQRS** 比引入 Flink/Kafka/ClickHouse 更符合本项目“低开销、零外部依赖”的定位；吸收的是 watermark、增量视图、有界队列、checkpoint 思想，而不是重型基础设施。

## 4. 目标架构（永久方案）

```
┌──────────────────────────────────────────────────────────────────────┐
│ L0 Capture（eBPF, per-CPU ringbuf, batch, drop counters）             │
└───────────────┬──────────────────────────────────────────────────────┘
                │ bounded lock-free/mpsc batch
┌───────────────▼──────────────────────────────────────────────────────┐
│ L1 Fact Log（append-only segmented, checksum, rotation/retention）   │
│     single writer; fsync policy; no consumer can block capture       │
└───────┬───────────────────────────────┬──────────────────────────────┘
        │                               │
┌───────▼──────────────┐      ┌─────────▼────────────────────────────┐
│ L2 Projection Views  │      │ L3 Evidence Normalizer               │
│ incremental folds    │      │ typed evidence + event-time + grade  │
│ ArcSwap snapshots    │      │ dedupe + watermark generator         │
└───────┬──────────────┘      └─────────┬────────────────────────────┘
        │                               │ bounded per-run actor inbox
        │                     ┌─────────▼────────────────────────────┐
        │                     │ L4 Attribution Kernel (per run)      │
        │                     │ incremental WAM/CERS + policy        │
        │                     │ revisions, certificates, coverage    │
        │                     │ bounded state + LRU + watermarks      │
        │                     └─────────┬────────────────────────────┘
        │                               │ immutable PublishedSnapshot
┌───────▼───────────────────────────────▼──────────────────────────────┐
│ L5 Serving（HTTP/TUI）：只读 ArcSwap snapshot + lag/coverage/finalizing│
└──────────────────────────────────────────────────────────────────────┘
┌──────────────────────────────────────────────────────────────────────┐
│ L6 Offline/Eval：batch oracle、G0–G4、回放/校准（不参与线上裁决）      │
└──────────────────────────────────────────────────────────────────────┘
```

### 4.1 四个硬边界

1. **Capture 永不等待归因**：L0→L1 只做 append/批处理；归因输入队列满时**合并/采样/丢弃归因输入**并计数，绝不反压 ringbuf。事实日志完整。
2. **归因永不扫描全历史**：所有匹配有索引；trigger 只处理 changed set；close 只处理未闭合 revision。
3. **读路径永不等待写路径**：L5 读取已发布 `Arc` snapshot；写者用 `ArcSwap` 原子替换；HTTP p99 与归因负载解耦。
4. **所有降级显式**：队列深度、coalesced/dropped、evicted、coverage gap、watermark lag 都进入 API/UI；不静默丢、不伪造。

### 4.2 关键数据结构

- `SignalGraphState`：把现有多个 HashMap 收进一个 `Arc<SignalGraphState>`；`snapshot()` 返回 `Arc::clone`（O(1)）；写入用 `Arc::make_mut`（仅当旧 snapshot 仍被持有时才 COW）。由于 runtime 单线程、snapshot 只在该事件/trigger 内短暂持有，正常路径**零整图克隆**；旧 snapshot 存活时只克隆被修改的 map（或整体 state，按实现取舍）。
  - 备选：`im`/`rpds` 持久化 HAMT（O(log n) 更新、O(1) snapshot），但当前 registry 无缓存；先用 Arc COW 验证收益，避免新增依赖。
- `EvidenceCorrelator`：按 `(pid, tool_name, args_digest)`、`(pid, time_bucket)` 建倒排索引；新 intent/action 只查候选桶；窗口用 ring + TTL 索引淘汰；跨进程/跨 session 用有界二级索引。匹配算法仍是现有评分，但复杂度从 O(buffer) 降到 O(candidates)。
- `AttributionKernel`（M1 已建）：`ingest(fact) -> delta revisions`；`snapshot()` O(1)（内部持久化/COW）；`close(watermark)` 只闭合 pending；CERS 证书按 revision 增量。
- `PublishedSnapshot`：`ArcSwap<Arc<...>>`；每次内核发布 revision 时构建；读侧无锁。
- `Checkpoint`：事实日志 offset + kernel watermark/revision + bounded state digest；启动可恢复，不需要全量重放；batch oracle 仅测试。

### 4.3 调度与水位

- 输入带 `event_time_ns` 与 `ingest_seq`；watermark = min(event_time) - allowed_lateness（可配置，默认 2s；无界流用 periodic watermark）。
- trigger 由三类信号合并：watermark 前进、changed claim/risk 变化、显式 flush；不再用固定事件数强制全量。
- 每个 run 一个 actor（或按 run 分片）；actor inbox 有界（如 8k facts），满时按“低价值/重复/已闭合”优先级合并；永不阻塞事实写入。
- closure 在 watermark/会话结束时由同一 actor 执行：`close(watermark)` 只遍历 pending claims 和对应 evidence，不重建全图。

### 4.4 内存与保留

- 活跃窗口 + 活跃 claim 的 evidence 保留；已闭合/已过期证据进入摘要/证书，不保留原文；LRU 逐出产生 `ScopeReduced`/coverage gap。
- 目标：24h、10M events 的 run 常驻 <300MB；单事件平均成本 O(1) + O(活跃 claim) 摊销。
- 事实日志保留由 retention 策略独立控制；归因状态不依赖历史全文。

## 5. 性能/SLO 目标（必须进门禁）

| 指标 | 目标 | 当前/备注 |
|---|---|---|
| 采集开销 | <2% CPU @1k ev/s；10k ev/s 无 ringbuf 丢失 | G1 smoke 已证明可捕获；开销待正式 bench |
| route 吞吐（单核） | ≥20k ev/s（process-only 合成） | 当前 process-only 12.2k ev/s |
| 在线可见延迟 | p99 <200ms（事件写入→projection snapshot） | telemetry runtime 已有 warm p95<1ms；attribution 另计 |
| provisional 归因 | p95 <500ms，p99 <2s @1k ev/s | 当前 100k process-only trigger p95 1.28s，不可接受 |
| closure | p99 <2s @1M events；不随全 run 事件数线性增长 | 当前 finalize 82–124ms @50–100k，1M 未完成 |
| 内存 | 24h/10M events <300MB；无无界 Vec | 当前 cap 已加但未验证 1M |
| HTTP 读 | p99 <20ms，不受归因负载影响 | 读路径已 Arc snapshot + 8MiB cap |
| 并发 run | ≥10 runs 同机无相互阻塞 | 待压测 |
| 降级透明度 | 100% 队列/逐出/覆盖缺口可在 API/UI 看到 | M0 已加部分指标 |

## 6. 迁移路线（不破坏现有证据/API/DB）

- **M0（完成，待收口）**：有界 buffer、trigger 合并、latency/caps 指标、压力脚本/partial 数字。
- **M1（完成）**：`AttributionKernel` 契约 + WAM/CERS adapter + 17 G0 等价基线（112 assessments，0 diffs）。
- **M2a 热路径解耦**：`process()` 只做 capture forward + 有界 enqueue；新增 per-run `AttributionActor`（独立 tokio task/线程）消费 evidence，持有 kernel；`ArcSwap` 发布 snapshot；读侧切到 published snapshot；旧 legacy 分类作为 actor 内的 policy adapter shadow。
- **M2b 消除超线性**：`SignalGraph` Arc COW snapshot；correlator 倒排索引；trigger changed-set/watermark；bounded evidence store；压测 1k/10k/100k/1M，硬性 SLO。
- **M3 闭合**：`finalize()` → `close(watermark)`；只闭合 pending revision；持久化 checkpoint；删除全量 replay 主路径（保留 batch oracle）。
- **M4 服务/UX**：API/TUI/Web 展示 revision/watermark/lag/finalizing/coverage；online 与 closure 差异必须解释；旧路径 shadow 一个 release 后移除。
- **M5 验证**：G0/G1 证据复用；G3/G4 校准；soak/soak-failure/过载/断连/轮转；`verify.sh` 增加性能门（不升 clippy/ignore 预算）。

## 7. 为什么不是别的方案

| 方案 | 判断 |
|---|---|
| 只把 finalize 放进后台线程 | 只解决结束暂停，不解决 per-request snapshot/correlator/trigger 超线性；用户仍会感到慢 |
| 只加大 buffer/线程 | 延迟更差、内存更差；无界问题变成 OOM |
| 引入 Flink/Kafka/ClickHouse | 单机单二进制产品变成运维系统；开销、部署、隐私都不符合；且仍需改归因逻辑 |
| 推倒重写 | 丢失已冻结的 G0/G1 证据、DB schema、API/UI 与等价基线；风险大于收益 |
| **进程内 SEDA + 增量视图 + COW snapshot + watermark kernel（推荐）** | 保留单二进制/API/证据，逐段替换；每步可用等价/压测证明 |

## 8. 风险与开放问题

1. Arc COW 在“旧 snapshot 长期存活”时会复制；需要保证 snapshot 生命周期短/只读，或用持久化 HAMT。先测量再决定是否引入 `im`。
2. 增量 correlator 的候选召回必须与旧全量算法等价；需要 shadow diff（同窗口结果集）门禁。
3. changed-set trigger 可能漏掉全局模式（需要周期性全图 slow-path，例如每 N 秒/水位），必须显式且预算化。
4. close 的 watermark 语义与 late evidence：需要允许迟到证据的 revision 或明确丢弃策略；不能静默改变历史结论。
5. 多 run 公平性：per-run actor 配额/优先级，防止一个恶意 run 占满 CPU。
6. 持久化 checkpoint 的崩溃一致性：log offset + kernel revision 原子提交；需要 fsync/校验/恢复测试。
7. 真实 eBPF 开销/丢失在目标内核需单独 benchmark，不能用合成数字替代。

## 9. 下一步（等待设计确认后执行）

1. 冻结本设计 + ADR-0027 M2 验收指标（第 5 节 SLO）。
2. 先做 M2a（actor + ArcSwap + 读路径），不改归因语义；shadow 对比。
3. 再做 M2b 的三个热点（SignalGraph COW、correlator 索引、changed-set trigger），每项单独压测/等价门禁。
4. 最后 M3 close；旧 phase 路径只保留 shadow/回滚一个 release。

## 10. 参考

- Apache Flink: watermarks, keyed state, checkpoints, backpressure — https://flink.apache.org/
- Apache Beam programming model — https://beam.apache.org/documentation/programming-guide/
- Kafka Streams state stores / changelog — https://kafka.apache.org/documentation/streams/
- RisingWave / Materialize incremental view maintenance — https://risingwave.com/ , https://materialize.com/docs/
- DBSP: Automatic Incremental View Maintenance for Rich Query Languages, arXiv:2203.16684
- Differential Dataflow (McSherry et al.) / Naiad: SOSP 2013
- SEDA: staged event-driven architecture, SOSP 2001
- OpenTelemetry Collector (memory_limiter/queue/backpressure) — https://opentelemetry.io/docs/collector/
- AgentSight — project docs/README
- Langfuse / Phoenix async ingestion & eval — https://langfuse.com/docs , https://github.com/Arize-ai/phoenix
- MtAgentLens ADR-0015/0023/0025/0026/0027/0028

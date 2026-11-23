# Responsibility Runtime M0：有界缓冲、触发合并与压力基线（部分结果）

- 日期：2026-11-15
- 状态：**部分完成（partial）**；用户要求暂停基准执行先做架构复盘，本文只记录已完成测量、已落地改动与未完成项
- 关联：[ADR-0027](../adr/0027-attribution-kernel-online-provisional-closure.md) M0、[ADR-0015](../adr/0015-alert-actionability-and-taint-authorization.md)
- 范围：`collector/src/responsibility/runtime/**`、`collector/tests/responsibility_bench.rs`、`scripts/bench-responsibility.sh`
- 未改变：归因语义、HTTP/DB schema、ON/OFF 主路径划分、frontend

## 1. 结论摘要

1. **确认生产实时性根因之一**：`process()` 旧逻辑每 `trigger_every_n=50` 事件强制调用 `trigger()`，与 `debounce_ms` 无关；`trigger_inner` 成本随图/claims 增长，因此高事件率下是 O(n²)。release 实测：混合负载 10k 事件 = 2.99 s / 201 次 trigger；20k = 13.04 s / 403 次（事件 ×2 → wall ×4.4）。100k 在旧逻辑下运行约 13 分钟仍 100% CPU、无结果，被人工终止（18:34–18:47，未完成，非通过）。
2. **已落地触发合并策略**：事件计数只产生 trigger *请求*；全量 trigger 最多每 `min_interval`（默认 = `debounce_ms`，可用 `MTL_RUNTIME_TRIGGER_MIN_INTERVAL_MS` 覆盖）执行一次，请求被合并计数；结束时的 dirty flush 不受限，`RunEnd` 仍必写。10k 触发 201→3（请求 9853，合并 9851），20k 403→9（请求 19559，合并 19551），50k 58 次 trigger（请求 47158，合并 47101）。新增 coalescing 回归测试（300 事件/阈值 1 → trigger ≤5、RunEnd 存在）。
3. **触发合并不是充分修复**：即使不再强制触发，**route 热路径本身仍随累积状态增长**，"mixed 100k + 默认 correlator/默认图" 仍约 9 分钟 100% CPU 未完成。已定位并量化两个 route 侧放大项（M2 目标）：
   - `SignalGraph::snapshot()` **克隆整个信号图**（processes / message bindings / native tool observations）；旧代码每个 captured request 调两次。现已改为每事件一次，并新增 `latency.snapshot` 埋点。request-only 缩放（固定 10 次 trigger，correlator 上限 512）：
     | 事件 | wall | route ev/s | snapshot p50/p95/max | snapshot 次数 |
     |---|---|---|---|---|
     | 1k | 49.9 ms | 24,913 | 5 / 10 / 22 µs | 500 |
     | 2k | 153.6 ms | 14,673 | 10 / 20 / 52 µs | 1000 |
     | 4k | 562.7 ms | 7,498 | 19 / 43 / 46 µs | 2000 |
     snapshot 单次成本与次数随图增长（5→10→19 µs，次数 ×2），wall 每翻倍 ×3.1/×3.7 → 超线性证据。
   - `EvidenceCorrelator` 流式缓冲默认 **10,000 条 / 120 s**；每个新 intent 扫 action buffer、每个新 action 扫 intent buffer（O(buffer)），并对每个匹配候选做打分。process-only 100k 结束时 `action_buffer=10000`（触顶）。该模块不在 M0 写域（`responsibility/evidence/**`），本轮只通过 `MTL_RUNTIME_CORRELATOR_BUFFER_MAX` / `_TTL_SECS` 提供**测量用**上限旋钮，并把当前 buffer 长度暴露在 `m0_metrics.correlator`；其逐出计数/coverage 信号留 M2。
4. **GraphDeltaBuffer 有界化已完成**：nodes/edges/intents/actions/evidence/timeline + intent 签名集均有大默认上限、`MTL_RUNTIME_MAX_BUFFER_*` 可覆盖；超限批量逐出最旧项、累计计数；`scope_reduced`/`coverage_gaps=scope_reduced` 与 caps/占用进入 `m0_metrics`、finalize 诊断 JSON 和持久化 checkpoint 的 `capture_quality.m0_bounded_runtime`，不静默丢。正常路径（未触顶）顺序/行为不变（有测试）。
   - **压测发现并修复一个真实缺陷**：tiny caps 下同一事件内 dispatch 的 push 逐出旧项，`[before..]` 切片会 panic。已改为 `new_items_start(before, len)=min`，并加回归测试（100 cap 批量逐出 + route/trigger/finalize 不 panic、计数可见）。原 bounded 100k 运行因此 panic（0.16 s），修复后未再跑（按暂停指令）。
5. **finalize 仍在线且可测**：10k/20k/50k 混合负载 finalize p50 ≈ 36.3 / 55.3 / 82.6 ms；`latency.finalize` 已埋点。M2 的 `close(watermark)` 目标仍未实现。

## 2. 已完成测量（release，合成事件；非 G1 证据）

所有数字来自 `scripts/bench-responsibility.sh` / `collector/tests/responsibility_bench.rs` 的已结束运行；同一台机器、同一 release 构建。触发延迟为 `trigger_inner` 墙钟（含分类/claims/persist/emit）。

### 2.1 修复前（旧强制触发，`MTL_RUNTIME_TRIGGER_MIN_INTERVAL_MS=0` 等价复现）

| 负载 | 事件 | wall | trigger 次数 | route ev/s | trigger p50/p95/max | finalize | peak RSS |
|---|---|---|---|---|---|---|---|
| mixed | 10k | 2.99 s | 201 | 3,674 | 1.07 / 1.98 / 2.14 ms | 34.2 ms | 51.2 MB |
| mixed | 20k | 13.04 s | 403 | 1,652 | 1.90 / 3.72 / 4.09 ms | 52.8 ms | 69.5 MB |
| mixed | 100k | **未完成**（人工终止，~13 min 100% CPU，无 BENCH_RESULT） | — | — | — | — | — |

事件 ×2 → wall ×4.4，且 100k 在预算内不可完成，确认强制触发 O(n²) 行为。

### 2.2 修复后（触发合并，`debounce_ms=2000`，默认 correlator/默认 caps）

| 负载 | 事件 | wall | triggers（请求/合并） | route ev/s | trigger p50/p95/max | finalize | peak RSS |
|---|---|---|---|---|---|---|---|
| mixed | 10k | 3.07 s | 3 (9853/9851) | 3,326 | 3.13 / 3.20 / 3.20 ms | 36.3 ms | 49.9 MB |
| mixed | 20k | 14.82 s | 9 (19559/19551) | 1,365 | 4.42 / 5.68 / 5.68 ms | 55.3 ms | 70.9 MB |
| mixed | 50k | 113.02 s | 58 (47158/47101) | 446 | 9.63 / 15.19 / 15.97 ms | 82.6 ms | 94.1 MB |
| mixed | 100k | **仍不可完成**（合并已生效但 route 侧 O(graph snapshot)/O(correlator window) 主导；~9 min 100% CPU 后人工终止） | — | — | — | — | — |
| mixed（correlator 上限 512） | 100k | 487.5 s | 245 (88040/87796) | 208 | 24.2 / 36.9 / 41.9 ms | 130.0 ms | 134.7 MB |

说明：10k/20k 的 wall 与修复前接近，因为该规模 route 成本占主导、触发总数差异对 wall 影响有限；修复的价值在**触发次数与图增长解耦**（403→9 次 trigger；20k 时 trigger 总量从 ~0.8 s 降至 ~0.05 s），以及避免触发次数随事件数线性×图规模增长。

### 2.3 固定 trigger 次数（10 次 + 最终 flush）下的成本缩放（mixed）

| 事件 | wall | route ev/s | trigger p50/p95/max | finalize | peak RSS |
|---|---|---|---|---|---|
| 1k | 41 ms | 31,265 | 0.15 / 0.29 / 0.29 ms | 5.0 ms | 19.9 MB |
| 10k | 2.55 s | 4,032 | 1.52 / 2.69 / 2.69 ms | 32.1 ms | 49.6 MB |
| 50k | 108.92 s | 461 | 7.47 / 17.21 / 17.21 ms | 82.8 ms | 94.9 MB |

固定触发次数下 wall 仍超线性（10k→50k ×42.7），说明**route/状态累积**而非 trigger 次数是剩余主因；与 1.3 的 snapshot/correlator 证据一致。

### 2.4 进程/信号-only（无 captured request body → 无 snapshot 克隆）

| 事件 | wall | triggers（请求/合并） | route ev/s | trigger p50/p95 | finalize | peak RSS | correlator action buffer |
|---|---|---|---|---|---|---|---|
| 100k | 14.88 s | 8 (99608/99601) | 12,236 | 785 / 1,284 ms | 124.0 ms | 146.2 MB | 10,000（触顶） |
| 1M | **未完成**（wall 290.5 s、CPU 101%、无 BENCH_RESULT） | — | — | — | — | — | — |

process-only 证明：**没有 snapshot 克隆时 route 很快（12k ev/s）且触发合并生效**；但 trigger 自身在 100k 图/buffer 下 p50 高达 785 ms、p95 1.28 s——这是 `trigger_inner` 对累积图/claims 的整量重算成本（M2 的"按 watermark/类型调度 + 不整量重算"目标）。1M 未完成，不宣称线性通过。

### 2.5 其他已观测

- ingest-only（mixed，无 trigger）：100k 在 420 s 超时无结果（另一轮被暂停指令终止）；在 snapshot/correlator 未解前不作为可复现基线。
- bounded GraphDeltaBuffer（100k）：原运行 panic（见 1.4），修复后未重跑。
- 持久化：已完成运行的 `persistence.dropped_before_writer/rejected/write_failures` 均为 0。

## 3. 已落地改动

1. `GraphDeltaBuffer` 显式上限 + 逐出计数 + `scope_reduced`/`coverage_gaps` + `status_json`（`buffer.rs`）；runtime `m0_metrics()`、finalize 诊断 JSON、checkpoint `capture_quality.m0_bounded_runtime`。
2. `TriggerPolicy`：`MTL_RUNTIME_TRIGGER_MIN_INTERVAL_MS`（0=不限，仅测试/对照）、`MTL_RUNTIME_TRIGGER_COUNT_ENABLED`（0=false 时关闭 count 请求，仅时间触发）、count threshold = `trigger_every_n`；`m0_metrics.trigger_policy` 暴露 requests/coalesced/triggers/events_since_last/last_age。
3. `latency` 新增 `finalize`、`snapshot`（以及 route total_ns/total_count、trigger 入口 buffer 占用分布）；`ResponsibilityRuntime::m0_metrics()` 为内部状态 API（无 HTTP/DB schema 变化）。
4. route 切片安全：`new_items_start()`；只保留一次 signal snapshot/request（原来两次）。
5. 压力工具：`collector/tests/responsibility_bench.rs`（env 驱动、非 `#[ignore]`、走真实 `process()`），`scripts/bench-responsibility.sh`（多 case、release、结果 JSONL + markdown 表）；支持 `MTL_BENCH_WORKLOAD=mixed|process|request`、`MTL_RUNTIME_CORRELATOR_BUFFER_MAX/_TTL_SECS` 测量旋钮。

## 4. 未完成 / M2 入口

1. **SignalGraph::snapshot 克隆**：principal route 热点（每 captured request O(graph)）；需要 Arc/incremental snapshot 或按事件复用而不复制全图。M0 只做到"每事件一次 + 计量"。
2. **EvidenceCorrelator 流式窗口**：默认 10k/120s，逐事件 O(buffer) 交叉匹配；需要增量索引/时间窗裁剪 + 逐出计数与 `scope_reduced` coverage（该模块不在 M0 写域）。
3. **trigger_inner 整量重算**：process-only 100k trigger p95 1.28 s；M2 按 watermark/evidence 类型调度并删除全量重算。
4. **finalize 仍全量**：36→55→83 ms（10k→50k）线性尚可，但尚未 `close(watermark)`；1M/长 run 未证明。
5. **1M mixed / 真实 artifact**：按暂停指令未执行；需要先完成 1/2/3 再重测。
6. 合成事件不是 G1 证据；只证明运行时成本与有界性，不证明检测质量。

## 5. 复现

```bash
cd collector
# 单点（release）：默认触发合并，10k
MTL_BENCH_EVENTS=10000 MTL_BENCH_DEBOUNCE_MS=2000 MTL_BENCH_TRIGGER_EVERY=50 \
  cargo test --release --test responsibility_bench responsibility_m0_bench -- --nocapture
# 旧强制触发对照（小规模，勿用于 100k）
MTL_BENCH_EVENTS=10000 MTL_BENCH_DEBOUNCE_MS=2000 MTL_BENCH_TRIGGER_EVERY=50 \
MTL_RUNTIME_TRIGGER_MIN_INTERVAL_MS=0 \
  cargo test --release --test responsibility_bench responsibility_m0_bench -- --nocapture
# 全 case（按当前脚本；100k/1M 需要在 M2 修复后重跑）
scripts/bench-responsibility.sh
```

环境：Linux 本机、release build、单进程合成流；wall/RSS 受机器负载影响，数字用于同机前后对照，不跨机器比较。

## 6. M2b addendum：SignalGraph O(1) COW snapshot + changed-set trigger（2026-11-16）

本轮对应 task-31 / ADR-0027 M2b hotspot #1；scope 仅 `signals/**`、`runtime/runtime.rs`、tests、本文与 `docs/architecture.md`。未触碰 evidence/correlator、kernel、API/DB/frontend。

### 6.1 实现

1. **SignalGraph COW snapshot**
   - 可快照状态收进单个 `Arc<SignalSnapshot>`；`snapshot()` 返回 `Arc::clone`（O(1)）。
   - 所有写入走 `Arc::make_mut`：仅当有旧 snapshot 仍存活时才整体 COW 一次；runtime 在 route 事件内取 snapshot、用完即 drop，正常路径**零整图克隆**。
   - 为保持旧 `snapshot()` 的冻结语义，写入时同步维护：`parent_map`（live 边覆盖 lineage memory）、`message_conversation_bindings`/`native_tool_call_observations` 的 canonical 排序、`SignalMetrics` 增量计数；lineage memory、orphans、TLS collisions、lost counters 为 live-only 字段。
   - 新增 7 个测试：同状态 snapshot 为同一 Arc；旧 snapshot 在后续 mutation 下不可见；唯一 owner 时 mutation 复用分配、有 snapshot 存活时才 COW；drop 后无 retention；eviction 后 lineage memory 仍出现在 snapshot；reparent 的 child_map 一致；canonical 行序无需 snapshot 排序。
   - 兼容性调整：`lost_event_count` 改为 `record_lost_events()`/`lost_event_count()`（内部需刷新 snapshot metrics）；测试用 `observe_thread()` 替代直接写 map。快照字段/查询 API/PartialEq 行为不变。
2. **Changed-set / budgeted trigger**
   - 新增 `TriggerChanges`：自上次 full trigger 以来的事件数、distinct pid 集、intent/action/evidence 增量；`m0_metrics.trigger_changes` 暴露。
   - 安全跳过：仅当 changed set 为空**且** delta buffer 无待处理项时跳过整量 trigger，计入 `trigger_paths.skipped_no_changes` 与全局 `TRIGGER_SKIPPED_TOTAL`；claims/alert 不会因此丢失（输入确实为空）。
   - 其余情况走显式 full slow path，计入 `trigger_paths.full_recomputes` 与全局 `TRIGGER_SLOW_PATH_TOTAL`；可选 `MTL_RUNTIME_TRIGGER_BUDGET_MS` 统计超时次数（`budget_exceeded`），但 full 计算仍完成，不静默丢 claim。
   - `GraphDeltaBuffer::has_any_pending()`：把 intents/actions 纳入 pending 判断（旧 `has_pending` 只含图 delta；behavioral scoring 测试证明只用旧判断会误跳过 intent/action 批次）。
   - 新增 3 个 gate 测试：无变化跳过并计数；route 后 full path 运行且 changed set 清空；仅 buffer 中有 action（无 routed event）仍走 full path。

### 6.2 M2b 压测（release，同机，合成事件；bounded，单 case ≤300 s timeout）

**request-only**（fixed 10 次 trigger + final flush，correlator 上限 512）：

| 事件 | M0 wall | M2b wall | M0 snapshot p50 | M2b snapshot p50/p95 | route ev/s (M2b) | trigger p50/p95 (M2b) | finalize | peak RSS |
|---|---|---|---|---|---|---|---|---|
| 1k | 49.9 ms | **39 ms** | 5 µs | 0 / 0 µs | 37,518 | 78 / 273 µs | 5.6 ms | 21.7 MB |
| 2k | 153.6 ms | **111 ms** | 10 µs | 0 / 0 µs | 21,867 | 341 / 558 µs | 7.6 ms | 28.5 MB |
| 4k | 562.7 ms | **268 ms** | 19 µs | 0 / 0 µs | 16,782 | 351 / 722 µs | 11.5 ms | 39.6 MB |
| 10k | — | 1,560 ms | — | 0 / 0 µs | 6,748 | 1,097 / 1,967 µs | 31.3 ms | 58.3 MB |
| 50k | — | 33,120 ms | — | 0 / 0 µs | 1,523 | 2,395 / 2,691 µs | 53.9 ms | 75.4 MB |
| **100k** | 未完成（此前 mixed 100k 超时） | **148,096 ms（完成）** | — | 0 / 0 µs | 679 | 3,015 / **41,274 µs** | 130.3 ms | 84.8 MB |

**process-only**（rate-limited live path：debounce 2000 ms，trigger_every=50，默认 correlator/caps；无 captured request body，route 不调用 snapshot）：

| 事件 | wall | route ev/s | triggers | trigger p50/p95 | finalize | peak RSS |
|---|---|---|---|---|---|---|
| 1k | 13 ms | 677,168 | 2 | 88 / 966 µs | 8.7 ms | 18 MB |
| 2k | 15 ms | 576,796 | 2 | 74 / 1,944 µs | 6.3 ms | 20 MB |
| 4k | 26 ms | 541,742 | 2 | 68 / 3,699 µs | 8.3 ms | 25 MB |
| 10k | 70 ms | 495,459 | 2 | 93 / 19,227 µs | 17.5 ms | 36 MB |
| 50k | 1,661 ms | 45,035 | 2 | 78 / 435,273 µs | 61.2 ms | 94 MB |
| **100k** | **10,520 ms**（M0: 14,880 ms） | 17,364 | 6 | 706 / **1,185,859 µs** | 134.9 ms | 145 MB |

结论：
- COW snapshot 把 request-only 的 snapshot 成本降到测量下限（p50=0 µs），1k/2k/4k wall 相对 M0 分别 −22%、−28%、−52%；100k request-only 首次在 300 s 预算内完成（148 s）。
- process-only 100k 由 14.9 s 降至 10.5 s（含 trigger 次数 8→6 与机器波动，不能全部归因 COW），但趋势一致；两类 workload 的 100k 都完成，无 >5 min runaway。
- **下一瓶颈**：`trigger_inner` 整量重算。request-only 100k trigger p95 41 ms、process-only 100k trigger p95 1.19 s；route 吞吐随累积 buffer 下降（request-only 100k 仅 679 ev/s，而 snapshot 已近似免费），剩余成本主要在 trigger 对全量图/claims 的重算与 evidence correlator 窗口（task-32 负责）。finalize 仍线性到 ~130 ms（100k）；M2a actor（task-33）与 kernel 增量闭合仍是后续。

### 6.3 复现

```bash
cd collector
# request-only，fixed 10 triggers（1k 示例；n=2k/4k/10k/50k/100k 同理，every=n/10）
MTL_BENCH_MODE=m2b-request-1000 MTL_BENCH_WORKLOAD=request MTL_BENCH_EVENTS=1000 \
MTL_BENCH_DEBOUNCE_MS=0 MTL_BENCH_TRIGGER_EVERY=100 MTL_RUNTIME_CORRELATOR_BUFFER_MAX=512 \
  timeout 300 cargo test --release --test responsibility_bench responsibility_m0_bench -- --nocapture
# process-only（rate-limited）
MTL_BENCH_MODE=m2b-process-100000 MTL_BENCH_WORKLOAD=process MTL_BENCH_EVENTS=100000 \
MTL_BENCH_DEBOUNCE_MS=2000 MTL_BENCH_TRIGGER_EVERY=50 \
  timeout 300 cargo test --release --test responsibility_bench responsibility_m0_bench -- --nocapture
```

## 7. M2b addendum：EvidenceCorrelator 倒排索引（2026-11-16，task-32）

本轮对应 ADR-0027 M2b hotspot #2；scope 仅 `responsibility/evidence/**`、`collector/tests/**`、本文与 `docs/architecture.md`。未触碰 `runtime/runtime.rs`、`signals/**`、kernel、API/DB/frontend。

### 7.1 设计与语义

旧的 `on_intent`/`on_action` 每个事件**克隆整段 counterpart buffer** 并对每个元素跑 `match_args_detailed`/lineage，成本 O(buffer)；默认 10k 窗口时 10k 事件实测 wall 18.8–82 s，且 RSS 由 linked evidence 撑到 GB 级（见 §7.2 前值）。

新实现（`evidence/correlator_index.rs` + `correlator.rs` 流式路径）：

1. **精确 process 过滤**：每个事件只对 buffer 中**不同 pid 集合**调用 `SignalSnapshot::is_descendant_or_same`（O(#pids)），得到精确 eligible pid 集合，而不是逐 item 调 `can_correlate`。
2. **参数倒排索引**：以 64-bit FNV key 建 `(pid, key) → seq` buckets。key 集合是 `argument_matcher` L1–L5 判定条件的**超集**：
   - path↔path：raw、normalized、组件 prefix/suffix、basename、lowercase 8-gram（L5 需要 ≥8 字符）；
   - command↔command：lowercase 全串 + 3-gram（L5 需要 ≥3 字符）；
   - command↔path：lowercase 3-gram（双向）+ basename 等值；
   - url↔url：lowercase host、3-gram、port（L4 仅端口相等也能匹配）；
   - command↔url：lowercase 3-gram。
   索引桶按 pid 分键，查询只访问 eligible pid 的桶；candidate 按 buffer seq 升序合并去重，保持与旧全扫描**相同的遍历顺序**（因此 evidence 顺序、below-cutoff 诊断顺序、linked 去重均不变）。
3. **lineage 覆盖**：lineage 不共享参数，单独覆盖——spawn-capable intent 可匹配 strict descendant action（按 pid 桶取），新 action 只查 strict ancestor pid 的 spawn bucket。
4. **短参数 fallback**：字符串长度低于匹配器最小值的参数（command/url host <3、basename <3、或单 item key 数 >256）不插 key，改标记 fallback；查询该 item 时扫 eligible pid 桶（正确性优先），`fallback_items`/`fallback_queries` 计数可见，不静默丢候选。
5. **有界/逐出**：buffer 增加单调 insertion seq（`buffer.rs`）；eviction 后 query 逐桶 pop stale 前缀，dead items 超过 live 且 >1024 时从 live buffer 重建 index（`rebuilds` 计数）；index 内存上界 = buffer cap × 每 item key 上限，不随 run 长度无界增长。`index_diagnostics()` 暴露 live/bucket/fallback/dead/rebuild/candidate 计数（`mtagentlens.correlator-index/v1`）。

### 7.2 差分等价（旧全扫描保留为 test oracle）

- `correlator.rs` 内保留 `on_intent_scan`/`on_action_scan`（`#[cfg(test)]`，与旧实现逐字一致）作为 oracle；`set_oracle_mode` 仅测试可用，生产无开关。
- 随机差分测试：5 个进程（含父子链）、240 事件×多类参数（path/command/url/content/openflags、短参数、共享前缀、空串、端口差异）、buffer cap 64；每步比较 evidence（去掉随机 evidence_id 后逐字段）、非链接诊断、correlation_count、buffer 长度 → **0 差异**。
- 补充：TTL/ring 逐出 + rebuild 的流式等价（120 事件 cap 8）→ 0 差异；短参数 fallback 用例（command `py` ↔ path basename）→ oracle 与 index 都 1 条 L4 证据，fallback counter >0。
- `collector/tests/correlator_index_equivalence.rs`：冻结序列覆盖 L1/ProcessLineage/L3/L1(command↔path basename)+无匹配候选，逐 level 断言；3000 事件 cap 8 的 ring 流断言 linked 数精确、live 计数与 buffer 一致、rebuild/dead counter 可见。均无 `#[ignore]`。

### 7.3 压测（release，同机，合成请求型 workload，env-gated test）

Workload：每事件交替 intent/action；路径为 `/<唯一哈希>/<唯一哈希>.bin`（无共享组件前缀/8-gram，避免把 L5 合法匹配误当索引失效）；intent 与紧随 action 同路径，约 2/3 事件形成 1:1 link；buffer 默认 10k/120s。`before` = oracle 全扫描，`after` = 倒排索引，同一进程同 workload（`MTL_CORRELATOR_BENCH_EVENTS=n`）：

| 事件 | before wall | before p50/p95 | after wall | after p50/p95 | wall 加速 | p50 加速 | corr（前后） | before/after peak RSS |
|---|---|---|---|---|---|---|---|---|
| 1k | 755 ms | 805 / 1,435 µs | **19 ms** | **13.9 / 18.5 µs** | **40.6×** | **57.8×** | 502 / 502 | 10.4 / 21.9 MB |
| 2k | 2,860 ms | 1,395 / 2,859 µs | **38 ms** | **13.8 / 18.9 µs** | **74.6×** | **101×** | 1,010 / 1,010 | 11.7 / 35.3 MB |
| 4k | 12,042 ms | 2,990 / 5,965 µs | **74 ms** | **15.3 / 18.6 µs** | **162.8×** | **195×** | 2,040 / 2,040 | 14.3 / 41.1 MB |
| 10k | 31,068 ms | 3,000 / 5,881 µs | **216 ms** | **17.1 / 21.3 µs** | **144.0×** | **175×** | 5,114 / 5,114 | 22.6 / 114.7 MB |

- after 吞吐 46k–54k ev/s 且 1k→10k wall 近线性（19→216 ms，×11.4 / 事件×10）；candidate 数 max=1（索引精确命中），无 O(buffer) 扫描。
- 生产入口（`collector/tests/correlator_bench.rs`，公开 API，release）after：1k 23 ms / 44.5k ev/s / p50 15.7 µs；2k 44 ms；4k 82 ms / 50.4k ev/s；10k 229 ms / 44.9k ev/s，p95 ≤22.6 µs。
- route 级（`responsibility_bench`，mixed/request，1k–10k）：mixed 1k 48.3k→66.3k ev/s、4k 20.7k→24.3k、10k 11.9k→13.2k ev/s（+11–37%）；request-only 在噪声内（±5%，该 workload 不产生 action，correlator 非主成本）。
- **代价**：index 内存约每 item 数十 key；10k 满窗口 after peak RSS 114.7 MB（before 22.6 MB），与 buffer cap×key 数成比例，eviction/rebuild 后回落；这是用内存换 O(1) 查询的显式取舍。
- **剩余瓶颈**：路径共享长公共前缀（如 `/workspace/project/`）会同时放大 L3 prefix 与 L5 8-gram 桶，candidate 仍可能接近窗口大小——这属于匹配语义本身（这些 pair 确实可能匹配），不是索引失效；下一步可用 path 组件 trie + 更细的每 item key 采样/热度分层。trigger 整量重算与 kernel 闭合仍是 M2 主瓶颈（§6）。

### 7.4 复现

```bash
cd collector
# 差分等价（正常单测，无 ignore）
cargo test --lib "responsibility::evidence::correlator::tests"
cargo test --test correlator_index_equivalence
# before/after 同 workload（oracle vs index），n=1k/2k/4k/10k
MTL_CORRELATOR_BENCH_EVENTS=4000 cargo test --release --lib   "evidence::correlator::tests::m2b_correlator_bench" -- --nocapture
# 生产入口 correlator 吞吐
MTL_CORRELATOR_BENCH_EVENTS=4000 cargo test --release --test correlator_bench   correlator_bench -- --nocapture
```


## 2026-11-18：多实例并发（B4 首个真实测量）

B4 一直列着"10 并发 / 24h / 生产负载"未测。24h soak 不现实，但**并发**可以
真实测量，本轮补上。

### 方法

`scripts/bench-responsibility.sh --concurrency N` 启动 N 个**完全隔离**的实例
（各自 tempdir + 独立 SQLite），每个 `taskset` 绑定到一个**不同的物理核**。
结果写入 `$MTL_BENCH_DIR/concurrency.json`。

两个必须避免的测量陷阱（都已修进脚本）：

1. **超线程**：本机 `cpu0/cpu1` 是同一物理核的两个线程。按 `0..N-1` 绑核会把
   实例两两塞进同一执行单元，扩展率被凭空腰斩（实测：5 个物理核上跑 10 实例
   只有 39.5%）。
2. **异构核**：本机 P-core 5.2–5.4GHz、E-core 3.9GHz。混入 E-core 会让"8 实例"
   变成两台不同机器的平均（实测 E-core 实例 100k vs P-core 163k ev/s）。

脚本按 `core_id` 去重、按 `cpuinfo_max_freq` 优先选 P-core，取每核首线程。

### 实测（500k events/instance, process workload, debounce 2000ms）

| 配置 | 总吞吐 | 每实例 | 扩展效率 |
|---|---:|---:|---:|
| 1 实例 @ 1 P-core | 242k | 242k | — |
| 1 实例 @ 8 P-cores | 325k | 325k | 17%（多核） |
| **8 实例 @ 8 P-cores** | **1304k** | **163k** | **67.4%** |
| 10 实例 @ 5 物理核（HT 对） | 956k | 96k | 39.5% |
| 10 实例 @ 10 物理核 | 1502k | ~150k | 62% |

**所有配置：`dropped_before_writer=0`、`write_failures=0`、
`storage_exhausted=false`。** 并发不破坏持久化完整性。

### 结论与边界

- **单实例不能有效利用多核**：8 核只带来 1.34x（17% 多核效率）。横向扩展靠
  多实例，不靠单实例多核——这直接支持"每 agent 一个 collector"的部署形态。
- **8 实例扩展到 67.4%**，每实例 163k ev/s 仍远高于真实 agent 负载。
- 边界：500k 事件、单次运行、非 24h soak；未测 10 并发在 8 P-core 上的排队
  行为（会超订）；未测生产负载（真实 agent 的混合 syscall/网络）。

### 2026-11-18 续：单实例多核效率 17% 的机理（不是缺陷）

第 38 轮测到单实例 8 核只带来 1.34x（17% 多核效率）。本轮追根因。

**先说结论：瓶颈是串行事件循环，不是线程池大小，也不是缺陷。**

`ResponsibilityRuntime::process(stream)` 是单一 `async` 循环，事件按顺序
`route_event`。生产端一个 task、消费端一个循环，因此**同一时刻只有一个事件
在 route**——再多 worker 线程也不会并行化它。这是有序事件流的设计前提
（顺序是归因正确性的基础），不是可调参数。

### 实测证据（500k events, process workload）

| 绑核 | worker_threads | 吞吐 |
|---|---:|---:|
| cpu0 | 1 | 293k |
| cpu0 | 2 | 235k |
| cpu0 | 8 | 217k |
| 0-7 | 1 | **365k** |
| 0-7 | 2 | 347k |
| 0-7 | 8 | 323k |
| 0-7 | 32 | 365k |

两个反直觉但一致的规律：

1. **worker 越多不一定越快**：绑单核时 worker=1 (293k) 明显优于 worker=8
   (217k)，多出来的线程只是争抢同一个核。
2. **worker=2 与 worker=32 在 8 核上等价**（347k vs 365k，噪声内）。所以 bench
   原先硬编码 `worker_threads = 2` **不构成测量偏差**——这曾是我的怀疑，实测
   否证了它。

### 顺带修正

`#[tokio::test(flavor = "multi_thread", worker_threads = 2)]` 的属性值无法在
运行时改变，把 bench 改成显式 runtime 构建 + `MTL_BENCH_WORKER_THREADS`
（默认仍为 2，保持历史数字可比），并把 `worker_threads` 写进 `BENCH_RESULT`
使每份结果自带该维度。

### 边界

- 未改动生产 runtime；生产用 `#[tokio::main]`（默认 = CPU 核数），实测与
  worker=2 吞吐等价，故 bench 结论可外推到生产。
- 未测"多事件并发 route"是否可行/是否需要——那会改变归因语义，属于架构变更，
  不在本轮范围。当前证据只说明：**要扩展吞吐，加实例而不是加线程**。

### 2026-11-18 续二：驱逐修复后的 mixed-1M 重跑（RSS 改善约 2 倍，仍未达标）

handoff 长期标注"驱逐修复后的 mixed-1M 未重跑"。本轮补上，并新增过程采样。

**新增能力**：`RssSampler` 在 bench 运行期间每 100ms 采样一次 `VmRSS`，结果写入
`BENCH_RESULT.rss_growth_mb`（`first/last/max/max_at_ms/trace`）。只有起止两点
无法区分"持续累积"与"一次大分配"，轨迹可以。

**实测（1M events, debounce 2000ms, trigger_every 50, taskset 0-7）**

| 负载 | wall | route ev/s | peak RSS | 文档旧值 |
|---|---:|---:|---:|---:|
| mixed-1M | 7.45s | 282k | **363 MB**（3 次：363/364/362） | ~700 MB |
| process-1M | 5.04s | 304k | **209 MB** | 292 MB |

**结论一：驱逐修复真实有效**。mixed-1M 从 ~700MB 降到 **363MB（约 −48%）**，
process-1M 从 292MB 降到 **209MB（约 −28%）**。这两个数字此前都没有重测过。

**结论二：仍未达到 300MB 目标**。mixed-1M 363MB 超预算 21%。所以
"内存 <300MB @10M/24h" 仍是 **PARTIAL**，不能因为改善显著就宣布达标。

**轨迹形态**（mixed-1M）：0ms 9.3MB → 1s 89MB → 2s ~116MB → 6.5s 287MB →
7.3s 峰值 362.7MB，最后一段（6.5s→7.3s）仍在爬升。说明**内存随时间近似线性
增长**，不是一次性分配——这与"保留窗口 + 驱逐"的预期一致，也解释了为什么单纯
调小 cap 收效有限（§已记录的负结果）。

**边界**：单机、单次 1M、未做 10M/24h；采样 100ms 粒度可能错过瞬时峰值（但
`VmHWM` 同步记录，363MB 是 HWM，不受采样粒度影响）；未做 heap 级归因（本机无
heaptrack/valgrind/dhat），因此"剩余 63MB 超预算来自哪里"仍未定位。

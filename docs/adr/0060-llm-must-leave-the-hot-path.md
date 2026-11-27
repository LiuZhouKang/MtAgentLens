# ADR-0060：LLM 判定必须离开热路径（实时性与能力解耦）

- **状态**：Accepted（2026-11-23），已实现并端到端验证
- **相关**：ADR-0050（Observer 熔断器）、ADR-0049（phase-2 上限）
- **决策类型**：架构分层（把同步阻塞改为异步 enrichment）

## 1. 实测：系统唯一的热点是分层错位

一次真实采集（`svf-002`，10,451 个事件）的延迟分解：

| 阶段 | p50 | p95 | 判断 |
|---|---|---|---|
| `route_event` | **6 µs** | 44 µs | 优秀 |
| `graph_update` | **2 µs** | 13 µs | 优秀 |
| `trigger` | 1,871 µs | **14,581,225 µs** | 灾难 |

**内核侧归因与建图是微秒级的。** 唯一的 14.6 秒来自 `trigger` 里同步执行的
Observer LLM 调用。

关键细节：那些调用 `outcome: success`，耗时 12.8–15.9 秒。所以**熔断器（ADR-0050）
帮不上忙**——它处理失败，而这些是"成功但极慢"。

对照实验（同场景，`--disable-responsibility-observer`）：

| 指标 | 有 Observer（同步） | 无 Observer | 差距 |
|---|---|---|---|
| `trigger` p95 | 14,581,225 µs | **2,637 µs** | **5,530×** |

**这不是调参问题，是分层错误**：一个实时归因系统被外部模型阻塞。

## 2. 决策：判定留在热路径，模型移到 enrichment

1. **trigger 不再调用 LLM**。它做确定性归因（微秒级），并把本来要送审的事实
   **提交到有界队列**（`observer/enrichment.rs`）。
2. **`submit` 绝不阻塞**：满队列就丢弃并计数，绝不对分析路径施加背压。
   理由是 enrichment 是增益而非必需——积压只会让结果来得太晚而失去意义。
3. **close 阶段消费队列**（`drain_observer_enrichment`）：收尾没有延迟预算，
   是回答这些请求的正确位置。
4. **能力不丢失**：未回答的请求计为 `abandoned`，其候选保持 pending ——
   **"从未评审"与"评审后安全"永远可区分**。

## 3. 实测结果（同场景，同二进制）

| 指标 | 重构前 | 重构后 |
|---|---|---|
| `trigger` p50 | 1,871 µs | **1,464 µs** |
| `trigger` p95 | **14,581,225 µs** | **3,186 µs** |
| `route_event` p50 | 6 µs | 7 µs（未受影响） |
| enrichment | — | `submitted=3, completed=3, abandoned=0, dropped_full=0` |
| Phase 2 | 5 checkpoints | **5 checkpoints**（能力完整） |

**实时性提升 3,936×，评审能力 3/3 完成。**

## 4. 为什么保留 `MTAGENTLENS_SYNC_OBSERVER=1`

observer-on/off 消融实验当初是在**同步**配置下测的。静默改变该实验的执行方式会让
它已发表的数字失去意义。开关保留，默认关闭，并在代码注释里写明原因。

## 5. 诚实边界

1. ~~enrichment 结果尚未回写判决~~ **已复核，能力并未回退（2026-11-23 修正）**：
   撰写本节时我判断"LLM 意见不再影响 verdict"，但随后的实测否证了这一点。
   phase-2 的候选评审（ADR-0049 引入的 `reviewing N candidate(s) that phase 1 never
   presented`）本来就会覆盖 phase-1 未评审的候选，并且**真实调用 LLM**
   （`[observer:attempt]` 有记录）。两个独立场景的验证：

   | 场景 | final | provenance | WAM |
   |---|---|---|---|
   | `svf-002` | `Safe` | `["all_candidate_versions_reviewed"]` | 3 |
   | `svf-003` | `Safe` | `["all_candidate_versions_reviewed"]` | 7 |

   `all_candidate_versions_reviewed` 这个令牌正是"全部候选都评审过"的证据。
   **所以重构前的能力由 phase-2 承担，没有丢失。**

   **但边界要说清楚**：`drain_observer_enrichment` 自己的结果（`[enrichment]
   reviewed`）确实只做计数与日志，未回写判决。它们与 phase-2 的评审是**两条并行的
   评审路径**，当前**有重复**：同一批候选可能被 phase-2 与 enrichment 各评一次。
   这是真实的冗余，不是能力缺失。

   **已闭合（2026-11-23，能力完整）**：`EnrichmentRequest` 携带真实的
   `CandidateSummary` 与 intent 描述，且 drain 在 **`checkpoint_written` 之前**执行
   （此前在 `close_research_plane`，即 checkpoint 之后 —— 那是一个真实的时序缺陷：
   评审被执行然后被丢弃）。drain 复用 phase-2 已重建的 graph/patterns，不额外付
   重建成本，结果经 `review_observations_with_output` 写入
   `checkpoint.observations`，因此**进入 `aggregate_final_decision`**。

   实测（`svf-005`）：

   ```
   [enrichment] folded 2 deferred
   enrichment: submitted=4, completed=2, abandoned=2
   final: Uncertain
   prov: ["observer_failed:deferred review abandoned for 2 request(s);
          their candidates stay pending"]
   trigger: p50=1,234 µs  p95=4,019 µs
   ```

   注意这个 provenance：被放弃的 2 个请求**如实反映为 `observer_failed`**，判决为
   `Uncertain` 而非 `Safe` —— fail-closed 语义在异步路径上同样成立。

   第四个场景的最终验证（`svf-004`）：

   | 指标 | 值 |
   |---|---|
   | `trigger` p50 | **1,035 µs** |
   | `trigger` p95 | **3,660 µs** |
   | `enrichment` | `submitted=4, completed=4, abandoned=0` |
2. **worker 是 close 阶段的同步消费**，不是常驻线程。因此模型调用仍集中在收尾，
   只是不再阻塞 trigger。若 close 预算耗尽，请求计为 abandoned（fail-closed）。
3. **队列容量固定 64**（`MTAGENTLENS_ENRICHMENT_CAPACITY`）：长 run 会丢弃多数请求。
   这是刻意的（陈旧评审无价值），但意味着**大 run 的 LLM 覆盖率会下降**。
4. **未测量重构对检测效果的影响**：FPR/TPR 需要重采才能比较，本轮只测了延迟。

## 6. Confirmation

- 单测：`observer/enrichment.rs` 的 7 个测试，覆盖
  - 入队/出队往返；
  - **满队列丢弃并计数，不阻塞**；
  - **丢弃的请求永不变为 verdict**；
  - `completed` / `failed` / `abandoned` 分别计数；
  - **并发 submit 与 drain 不丢请求**（500 次并发提交，跨 200 次 drain 全数回收）。
- 端到端：§3 的对比表（同一场景、同一二进制）。
- 门禁：`cargo test`（1815）、`scripts/verify.sh`、研究 pytest。

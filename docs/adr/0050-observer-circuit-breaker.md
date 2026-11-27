# ADR-0050：Observer 熔断器——把 LLM 裁决变成有界、可自愈的依赖

- **状态**：Accepted（2026-11-23），已实现并端到端验证
- **相关**：ADR-0049（phase-2 必须有硬上限）、ADR-0025（研究平面）
- **决策类型**：架构级韧性（实时性保障）

## 1. 为什么不是"移除 Observer"

在决定移除还是重构之前，先量化 Observer 的实际价值。对冻结 FuxiBench 语料的
`runs.decision_provenance_json` 做令牌统计（2026-11-23）：

```
observer_uncertain: 42      hard_violation: 28
all_candidate_versions_reviewed: 19
advisory_pattern_uncertain: 17
observer_unsafe: 4
```

**`observer_*` 占 46/111 个判决令牌**——它是真实的裁决路径，不是装饰。
移除它会把大量 `Uncertain` 变成 `Safe`（危险的假阴性）。因此决策是
**保留裁决者、约束通路**，而不是删掉能力。

## 2. 为什么"调参"不够

ADR-0049 已经把配置 clamp 到 20 s / 2 次重试，但实测仍不收敛，原因有二：

1. **hyper 的连接/TLS 阶段不可被 `tokio::time::timeout` 中断**，所以"20 s 超时"
   实际吃满 20 s，一个 batch（attempt × retries）就超过 60 s 预算。
2. **重试是盲目的**：网关连续失败时，每个候选都从头重试一遍，把一次故障放大成
   整批阻塞。

per-call 超时只能约束*单次调用*，不能约束*一条会持续失败的依赖*。这正是
[decoupled NLI for low-latency LLM observability](https://doi.org/10.5281/zenodo.20566863)
所描述的形态：把判定器从关键路径上解耦，用熔断器让通路有界且自愈。

## 3. 决策：熔断器（circuit breaker）

新增 `collector/src/responsibility/observer/circuit.rs`，三态语义（刻意保守）：

| 状态 | 行为 |
|---|---|
| **Closed** | 调用放行；一次成功重置失败计数 |
| **Open** | 在 `cool_down` 内立即拒绝，不排队、不重试 |
| **HalfOpen** | cool-down 后放行**恰好一次**探测；成功则闭合，失败立即重新打开 |

默认 `failure_threshold = 3`（约等于一次完整重试循环，一个坏候选即可触发）、
`cool_down = 60 s`。

**接入两处**：
- phase-1 流式分类：熔断打开时跳过 LLM 评审，由静态分数裁决（fail-closed）；
- phase-2 finalize：熔断打开时记录 `ObserverFailed` 并停止评审，剩余候选留 pending
  （→ `Uncertain`）。

**关键纪律**：熔断器只决定"是否花时间"，**从不决定答案**。打开 = 等同于一次失败的
评审，永远不会把判决变成 Safe。

## 4. 同时修复的配置缺陷：`max_tokens`

排查中发现网关**不遵守 `thinking: {"type":"disabled"}`**（实测请求仍产生 199 个
thinking token）。这让 `max_tokens` 直接决定延迟与可用性：

| `max_tokens` | 单次调用 | 结果 |
|---|---|---|
| 4096 | 9.7 s | 正常，但把延迟放大到 20 s 超时边缘 |
| 512 | — | **失败**：`no text block; the model returned nothing usable`（推理吃光预算） |
| **1536** | ~5.5 s | **正常**，留足推理+答案空间 |

## 5. 实测验证

同一场景（`g3c2-000`，`--duration-s 85`），修复前后对比：

| 指标 | 修复前（ADR-0049 后） | 修复后 |
|---|---|---|
| `checkpoint_written` | 90,639 ms | **13,524 ms** |
| `after_close` | 90,673 ms | **13,555 ms** |
| checkpoints | 仅 `wam_report` | **全部 5 个** |
| `final_decision` | `NULL` | **`Safe`** |
| provenance | 无 | `["all_candidate_versions_reviewed"]` |

**finalize 提速 6.7 倍，且 Phase 2 从"从不完成"变为完整产出。**

## 6. 诚实边界

1. **熔断器在健康网关上未触发**（`circuit open` 计数 0）——它的价值在故障路径上，
   本次实测覆盖的是"网关正常但慢"的情形。故障注入测试覆盖了状态机本身
   （7 个单测），但没有在真实网关上验证 trip → cool_down → 恢复的完整循环。
2. **`max_tokens=1536` 是针对当前网关行为的经验值**：若网关修复了 `thinking`
   参数，这个值应重新评估。它写在代码注释里，不是魔法常数。
3. **phase-2 仍是同步的**：本次没有把评审移出 finalize（ADR-0049 §5 的建议）。
   现在它是有界的（熔断 + 预算 + 13.5 s 实测），但**没有真正解耦**。若未来需要
   finalize 进入亚秒级，仍需异步化。
4. **per-run 熔断器**：每个 run 独立，一个 run 的故障不会静默另一个 run 的证据，
   但也意味着每个 run 都要重新学一遍"网关坏了"。

## 7. Confirmation

- 单测：`observer/circuit.rs` 的 7 个测试（阈值、重置、cool-down、探测、重开、
  计数器语义）。
- 契约测试：`scripts/tests/test_adr_0050_consistency.py` 钉住
  （a）三态语义存在、（b）打开时不改变答案（fail-closed）、
  （c）两个调用点都前置检查、（d）`max_tokens` 的取值理由被记录。
- 端到端：§5 的对比表（人工验证，命令在 ADR-0049 中）。
- 门禁：`cargo test`（1802）、`scripts/verify.sh`。

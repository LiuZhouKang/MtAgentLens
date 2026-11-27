# ADR-0345：小规模评审批必须同批并发

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0344、ADR-0339
- **决策类型**：调度正确性（部分改进）

## 1. 问题

`drain_observer_enrichment_into` 用 `units.chunks(concurrency)` **顺序**等待每个
chunk，而 `deadline` 在循环前只算一次。默认 `concurrency=4`，当 review unit
多于 4 时，第一个 chunk 吃掉大部分 30s 预算，后续 chunk 被饿死并计为
`abandoned`（fail-closed → Uncertain）。

## 2. 决策

新增纯函数 `review_concurrency(configured, units)`：**unit 数 ≤ 8 时全部并发**
（一次 chunk），更大时仍用配置上界（避免灌爆网关）。
单测 `small_review_sets_run_in_one_chunk` 覆盖 0/1/4/6/8/20 与配置 2/4/16。

## 3. 证据与诚实结论

- 单测通过；`cargo test --lib` 1944 passed。
- **但真实捕获 `b101` 仍有 2 批 abandoned**，且该 run
  `capture_quality:degraded`、`presented` 回升到 241,916。说明此 run 事件负载重，
  放弃的主因是**模型延迟超过 30s 预算 + 捕获降级导致候选激增**，而不是并发调度。
  本 ADR 的并发修复对"unit 数略多于 concurrency"的情形是正确的，但**不能单独
  消除放弃**。

## 4. 后续（明确）

真正消除良性 `Uncertain` 需要同时：
1. 降低捕获降级（事件丢失 → 图变大 → 候选与评审激增）；这是更根本的问题；
2. 让评审预算与被评候选数匹配（按候选数缩放单批耗时上限），而不是固定 30s；
3. 上述改动都必须在**机器/网关无并发压力**时用真实捕获验证，否则测量噪声
   （`presented` 在 13k–240k 间大幅波动）会掩盖真实效果。

## 5. 边界

- 并发上限保护网关；不同时超过 8 路；
- 容器内 Agent 观测按指令延后。

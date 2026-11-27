# ADR-0334：finalize 必须区分 LLM 延迟与本地计算

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0333（batch reassign）
- **决策类型**：可观测性 / 诊断正确性

## 1. 问题：一个被误判的"瓶颈"

ADR-0333 记录 `checkpoint_encoded` 占 8.3 s，并据此把它列为"下一个优化目标"。
但 `__mem!` 标记只给出**累计耗时**：`checkpoint_encoded` 与上一个标记
`review_request_done` 之间包含了两件事——

1. `drain_observer_enrichment_into()`：**真实 LLM 调用**；
2. `encode_json_value()`：serde + zstd + base64。

两者被合并成一个 8.3 s 的区间，于是本地序列化被当成了瓶颈。

## 2. 决策

在 finalize 阶段标记中**显式分离**这两个成本：

- `enrichment_drained`：Observer enrichment（LLM 往返）结束时；
- `encode_start`：即将序列化时；
- `checkpoint_encoded`：序列化完成时。

这样任何一次 finalize 都能立刻回答"时间是花在等模型，还是花在本地计算"。

## 3. 证据（真实捕获 `obs-v3`，带真实 magpie Observer）

```text
review_request_done   338 ms
enrichment_drained   4880 ms   ← 4542 ms 是 LLM 往返
encode_start         4883 ms
checkpoint_encoded   4924 ms   ← 本地编码仅 41 ms
checkpoint_written   4942 ms
evaluated            5012 ms
```

独立测量佐证：18.4 MB 未压缩 checkpoint 的 zstd(L1) + base64 在 shell 中耗时
**28 ms**，与 41 ms 同量级。

结论：**本地编码不是瓶颈**（41 ms），4.5 s 是模型网关延迟。ADR-0333 §5 的
"checkpoint_encoded 8.3 s 需优化"判断被本 ADR 更正。

## 4. 为什么不"优化" LLM 延迟

enrichment 已经并发执行（3 个并发请求 4.0 s wall，串行约 9 s）。4.5 s 是
`workbuddy/deepseek-v4.1-flash` 单次推理的实际延迟，属于外部依赖，不在
本地算法优化范围内。可选方向（预算裁剪、更小模型、缓存）都会改变裁决语义，
需要单独评估，不能作为性能补丁引入。

## 5. 边界

- 新增标记只增加可观测性，不改变 finalize 行为；
- 标记开销为一次 `Instant::elapsed()`，可忽略；
- 容器内 Agent 观测按指令延后。

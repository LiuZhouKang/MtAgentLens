# ADR-0312：session state intervals 是 span 的派生视图

- **状态**：Accepted（2026-11-26）
- **相关**：ADR-0309（内部 span 语义分类）、Braintrust 四支柱 state transitions
- **决策类型**：API 数据模型

## 1. 问题

span 树能回答“发生了什么”，但没有直接的“Agent 处于什么状态、持续多久”视图。
状态（LLM 调用 / tool / memory / effect）如果由每个消费者从 span 重新推导，
会得到不一致的边界，也容易把 open span 当成已完成。

## 2. 决策

新增 `GET /api/runs/:run/sessions/:session/states`：

```json
{
  "schema": "mtagentlens.states/v1",
  "run_id": "...",
  "session_id": "...",
  "data": [
    {
      "state": "llm | tool | memory_read | memory_write | process | effect | agent | unknown",
      "span_id": "...",
      "parent_span_id": "...",
      "name": "...",
      "start_ns": 123,
      "end_ns": 456,
      "open": false
    }
  ]
}
```

- 每个 interval 直接来自一个 span，保留 `span_id` 回链；
- `end_ns` 缺失/`open=true` 时**不伪造**完成时间；
- 状态由 `semantic_kind` 映射，不是新的推断层；
- 结果按 `start_ns` 稳定排序；
- 响应附 `dominant_state` / `dominant_duration_ns`（独占时长最大的状态）；
- 响应附 `summary`：每个状态的 `intervals`、`duration_ns`、`open`；
  `duration_ns` 是**独占时长**（扫描线把每个时间片记给最深的活跃 interval），
  不是把嵌套 span 时长直接相加；`open` 的 interval 不贡献时长。

## 3. 证据

- `states_endpoint_projects_spans_into_state_intervals`：fixture 投影出非空
  intervals，且每个 interval 都有 `span_id`/`state`；
- route 测试 `session_states_route_is_distinct_from_spans_route`。

## 4. 边界

- 不是完整的“工作记忆前后快照”；只表达 span 生命周期；
- UI 尚未消费；后续可在 session deck 增加 state ribbon；
- 容器内状态仍按指令延后。

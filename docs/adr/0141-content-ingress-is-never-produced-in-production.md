# ADR-0141：ContentIngress 的生产路径是 `ingress_fact`，不是 `content_ingress_from_event`

> **⚠️ 结论已更正（2026-11-23，本轮实测）**：本文的"`content_ingress_from_event`
> 未被生产代码调用"**是事实但结论错了**——runtime 用的是另一个函数
> `ingress_fact(&span, &claim)`（`runtime.rs:2850`），它同样产生
> `FactKind::ContentIngress`，输入来自 `captured_span(event)`（需
> `NETWORK_PAYLOAD` 事件）。
>
> **实测新采集的 `wam_report`**：
>
> | 字段 | 值 |
> |---|---|
> | `staged_claims` | **3** |
> | `unstaged_facts` | 62,111 |
> | `protocol.requests` | 0（无 MCP） |
> | `research_preview` | `g0_only` |
>
> **WAM 确实在工作**——staged 了 3 个 claim。但 `frozen-analysis.wam_assessments`
> 是 `None`，所以那 3 个 assessment 没进 checkpoint。
>
> **这确认了 ADR-0138 的第一层解释**：`close_research_plane`（`runtime.rs:4817`）
> 在 checkpoint 序列化（`:4179`）之后，assessment 被算出来又丢弃。
>
> 所以真正要修的是**顺序缺陷**，不是接线。



- **状态**：Accepted（2026-11-23），**缺陷确认**；修复评估中
- **相关**：ADR-0139（WAM 需要 MCP 流量）、ADR-0140（R1 已验证正确）
- **决策类型**：分层错位（adapter 有函数，runtime 不调用）

## 1. 上轮的假设被部分推翻

ADR-0139 说 WAM"需要 MCP 流量"因而结构性不可用。ADR-0140 §8 提出：

> R2 不需要 authority snapshot——它的条件是四阶段齐全，**理论上在非 MCP 场景也可能触发**。

本轮验证，发现：

- `native_tool_call` **存在**（4/5 intents，格式 `OpenAi`）→ `Proposal` 层可用；
- `captured_text` 需要 HTTP 响应体 → 测试场景有 LLM 网关流量 → **理论上可用**；
- **但 `content_ingress_from_event` 在生产代码中从未被调用**。

## 2. 证据

grep 全仓：

```
collector/src/responsibility/wam/collector_adapter.rs:798   ← 测试内部
```

**`content_ingress_from_event` 的唯一调用点在它自己的测试里。**

而 `ingest_wam_action` 在 runtime 中被调用 4 次（2893、2912、2923、4000、3534），
它只产生 `OsEffect` / `Dispatch` 类 fact，**不产生 `ContentIngress`**。

## 3. 后果

R2 需要：

```
ContentIngress + Proposed + Dispatched + OsAccepted
       ↑
    永远缺失
```

**所以 R2 永远不触发**——不是因为数据不足，而是因为**生产代码不产生第一环**。

这解释了 `wam_report.coverage.gaps` 里的 `edges: 0`：没有 ContentIngress，
`Proposal` 的 `links_witnessed` 检查必然失败（它要求 link 指向已见证的 fact）。

## 4. 因此 ADR-0139 的结论需要细化

| 层 | 是否可用 |
|---|---|
| R1（需要 S4 authority） | 需要 authority snapshot，且需要 S3 |
| **R2（指令到动作）** | **需要 ContentIngress，生产代码不产生** |
| R3（跨 Agent） | 依赖 R2 |

**所以 WAM 在非 MCP 场景不可用的原因，不只是"没有 MCP 帧"，
而是"生产代码从不产生内容入口 fact"。**

## 5. 为什么这是缺陷而不是设计

`collector_adapter.rs` 的 `content_ingress_from_event` 有完整实现、有测试、
有文档（"Translate a captured analyzer event into a standalone content-ingress fact"）。

**它被写出来了，但没接线。** 这是接线遗漏，不是有意省略。

## 6. 修复评估（未实现）

需要在 runtime 的事件处理路径上调用 `content_ingress_from_event`：

- 输入：HTTP 响应事件（含 `body`/`text_content`）；
- 输出：`WamFact { kind: ContentIngress }`；
- 需要生成 `claim_key`（当前 `ingest_wam_action` 如何生成，需查）；
- 需要保证 `order` 单调（`WamFact.order` 是确定性顺序）。

**代价**：每次 HTTP 响应都产生一个 fact，可能增加内存与 CPU。WAM 的
`max_claims` / `max_witnesses_per_claim` 有界，但**未测影响**。

## 7. 诚实边界

1. **未验证接线后 R2 是否真的触发**：`claim_key` 的生成方式、`links` 的匹配
   都可能不成立。**这是修复前必须验证的。**
2. **未测 `captured_text` 在真实采集上的命中率**：HTTP 响应体是否被
   `PayloadNormalizer` 保留、是否含 `body` 字段，**未查**。
3. **未评估性能影响**：每次 HTTP 响应一个 fact。
4. **`content_ingress_from_event` 的 claim_key 参数**：调用方必须提供，
   而 runtime 的事件处理路径未必知道 claim_key。**这是设计问题，不只是接线。**
5. **未测 R2 触发后的判决影响**：R2 → `Uncertain`（非 actionable），
   所以它**不会**让判决变 Unsafe——影响有限。

## 8. 下一步

第 4 条是关键：**`content_ingress_from_event` 需要 `claim_key`，而 runtime 的事件
处理路径可能不知道它**。

这不是简单接线——它涉及"事件如何归属到 claim"这个架构问题。

**在查清 claim_key 的生成方式之前不动手。**

如果 claim_key 无法在事件处理时确定，那么正确做法可能是：**先在
`ingest_wam_action` 里用已有的 claim_key 补一个 ContentIngress fact**（若该
action 关联的 evidence 含内容）。

## 9. Confirmation

- 零生产调用点：§2。
- R2 的第一环缺失：§3。
- 接线遗漏而非设计：§5。

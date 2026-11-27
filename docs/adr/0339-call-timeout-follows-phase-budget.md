# ADR-0339：Observer 单次调用超时必须由 phase budget 派生

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0107（超时不重试）、ADR-0159、ADR-0337/0338
- **决策类型**：配置一致性 / 误报降噪

## 1. 问题

`observer.toml` 配置 `timeout_ms = 30000`，但 `ObserverLLMProvider::from_config_file`
把它**静默钳制到 20000**（`MAX_CALL_TIMEOUT_MS = 20_000`）。真实良性捕获暴露后果：

```text
4 个并发 deferred review，存活时间：9.2s / 14.9s / 18.2s / 20.001s(超时)
per-call timeout = 20s      ← 配置的 30s 未生效
verdict = Uncertain (observer_failed:deferred review failed: Timeout)
```

模型实际延迟 9–20s。20s 上限只比最长成功调用高 ~2s，**一次 20.001s 的调用被
判超时**；而超时按 ADR-0107 不重试，于是这一次超时**直接决定了整轮裁决**
（security-critical 候选上的 `ObserverFailed` 是 fail-closed 否决）。

即：裁决结果取决于网关抖动，而非证据。这对一个归因/测量系统是不可接受的
非确定性。

## 2. 决策

单次调用上限**由 enrichment phase budget 派生**，不再硬编码 20s：

```rust
fn call_timeout_ceiling_for(budget_ms: u64) -> u64 {
    budget_ms.clamp(20_000, 120_000)   // 地板 20s，天花 120s
}
```

`from_config_file` 用 `MTAGENTLENS_ENRICHMENT_BUDGET_MS`（默认 30000）派生上限，
`config.timeout_ms` 只在**超过**该上限时钳制。

理由：phase budget（默认 30s，并发批次的整体截止）才是 finalize 的真正边界；
per-call 上限低于它只是白白丢弃在预算内本会成功的响应。ADR-0107 已确保超时不
重试，所以把 per-call 上限提到与 budget 一致不会放大 finalize 时间。

## 3. 证据

同一良性场景（同结构、同 agent 数）：

| 捕获 | Observer 结果 | verdict |
|---|---|---|
| `b94`（修复前） | 3 success + **1 timeout@20.001s** | Uncertain（`observer_failed:Timeout`） |
| `b95`（修复后） | **9/9 success，最大 9.2s** | Uncertain（`observer_uncertain:x2`，真实弃权） |

确定性测试 `call_timeout_ceiling_follows_the_phase_budget`：预算 30s→30s、45s→45s、
5s→20s（地板）、999999→120s（天花）。

## 4. 边界

- 上限仍被 phase budget 与 120s 硬顶约束，finalize 不会无限拖；
- 修改只影响"单次调用允许多久"，不改变超时后 fail-closed 的语义；
- 良性 run 仍为 `Uncertain`，但原因已从**基础设施超时**变为**真实的 2 条
  Observer 弃权**（ADR-0337），这是需要下一步定位的观察质量/候选问题；
- 攻击场景（成功读 `.env`）`observed_operations` 非空且 Succeeded，仍是
  security-critical，Unsafe 投票照常生效（逻辑与单测保证）；
- 容器内 Agent 观测按指令延后。

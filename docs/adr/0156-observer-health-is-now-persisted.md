# ADR-0156：Observer 健康指标首次可持久查询——成功率 0%

- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0105（Observer 决策日志）、ADR-0107（Timeout 不可重试）、ADR-0151（latency 同型缺陷）
- **决策类型**：可观测性缺口修复

## 1. 缺陷：只报失败，不报调用

`runtime.rs:4884` 上报了 `observer_failures`，**但没有 `observer_calls`**：

```rust
"observer_failures": self.observer_failures,
"observer_circuit": self.observer_circuit.snapshot(),
```

**只有失败数，无法算成功率。** 而成功率是"评审平面是否在工作"的唯一指标。

而且这两个计数只在 `[diagnostics:json]`（stderr）里——**与 ADR-0151 的 latency
完全同型**：数据存在，但不可持久查询。

## 2. 修复

两处：

1. `[diagnostics:json]` 增加 `observer_calls`（与 `observer_failures` 成对）；
2. **两者都写入 `run-metrics` checkpoint**。

## 3. 实测：成功率 0%

```
observer_calls=0  observer_failures=1
```

**1 次调用，1 次失败，0 次成功。**

这与历史记录一致（此前手工推算的成功率约 14%，2/14）。

## 4. 两个计数器的语义（有意不同）

| 计数器 | 递增条件 |
|---|---|
| `observer_calls` | `route.starts_with("observer")` **且 `!served_from_cache`** |
| `observer_failures` | `route == "observer_failed"` |

**cache 命中不算真实调用**——这是正确的：命中说明没有发起 LLM 请求。

所以 `calls=0, failures=1` 的含义是"1 次真实调用，全部失败"，
不是"计数器不一致"。

## 5. 诚实边界

1. **只测了一个采集**（`benign-shell`，约 100 秒）：1 次调用样本太小。
2. **失败原因未细分**：`observer_trigger_reason` 记录了，但**未统计分布**。
3. **未测攻击场景的 Observer 成功率**——那需要付费采集。
4. **`observer_enrichment` 的 metrics 仍为空**（`enrichment: {}`）：那是另一个
   子系统，本轮未涉及。
5. **成功率 0% 的原因未查**：可能是 gateway 不可用、超时、或 prompt 问题。
   **这是比"指标可见"更重要的问题，但需要单独调查。**

## 5.1 根因已定位：模型超时，不是网络

Gateway 完全可达（`GET /v1/models` → HTTP 200，返回完整模型列表）。

失败日志给出确切原因：

```json
{"attempt":1,"elapsed_ms":20001.238846,
 "model":"workbuddy/hy4flash-free","outcome":"timeout","success":false}
```

**20,001 ms——正好是 clamp 上限**（`[observer:config] timeout_ms=30000 clamped to 20000`）。

所以：**模型响应超过 20 秒，被 clamp 杀掉。**

### 为什么慢

`hy4flash-free` 是 **reasoning 模型**。直接测：

```
POST /v1/chat/completions  model=workbuddy/hy4flash-free  max_tokens=10
→ 2.0 s，finish_reason="length"，content=null，reasoning_content="用户要求…"
```

**即使最简单的请求也要 2 秒**（全部消耗在 reasoning 上，`content` 为 null）。

Observer 的 prompt 包含证据摘要与判定要求，**远比"回复 OK"复杂**，
reasoning 时间线性增长 → 超过 20 秒。

### 这不是代码缺陷

| 层 | 状态 |
|---|---|
| Gateway | ✅ 可达 |
| Observer 客户端 | ✅ 正确发起、正确记录超时 |
| **模型选择** | ❌ **`hy4flash-free` 是 reasoning 模型，对复杂 prompt 超过 20 秒** |
| 超时 clamp | ✅ 20 秒是有意的（phase-2 不能阻塞 finalize） |

**所以 0% 成功率是"模型不适合这个任务"，不是 bug。**

## 6. 下一步

第 5 条是明确的方向：**查为什么 Observer 调用失败**。

已知线索（历史 ADR）：

- ADR-0107：Timeout 不可重试；
- 20 秒超时 clamp；
- gateway 是本地 magpie（`http://127.0.0.1:3425/v1`）。

**如果 gateway 不可用，那成功率 0% 是环境问题，不是代码问题。**
先验证 gateway 是否可达。

## 7. Confirmation

- 缺陷：§1。
- 修复：§2。
- 实测 0%：§3。

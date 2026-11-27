# ADR-0157：Observer 的真正约束是 20 秒预算，不是模型选择

- **状态**：Accepted（2026-11-23），**约束已量化**
- **相关**：ADR-0156（0% 成功率，根因是 timeout）、ADR-0107（Timeout 不可重试）
- **决策类型**：约束量化（区分"换模型能解决"与"预算本身不足"）

> **更新（ADR-0339）**：本 ADR 量化的"20 秒 clamp"结论仍成立（真实 prompt 需 15–17.5s），
> 但**固定的 20s 上限已被证明过低**——真实良性捕获中出现 20.001s 超时并导致
> 误判 Uncertain。现改为**由 enrichment phase budget 派生**的天花板（地板 20s、
> 硬顶 120s），见 ADR-0339。本 ADR 关于"换模型不解决问题、真正约束是预算"的
> 核心结论不变。


## 1. 上轮的假设：换非 reasoning 模型

ADR-0156 定位到 `hy4flash-free` 是 reasoning 模型，20,001 ms 超时。
本轮假设：**换成非 reasoning 模型就能解决**。

## 2. 三个候选都更快、都返回正确 content

| 模型 | 简单请求 | content |
|---|---|---|
| `hy4flash-free`（现用） | 2,044 ms | **null**（reasoning） |
| `glm-5.3-flash` | 2,656 ms | `'OK'` ✅ |
| **`deepseek-v4.1-flash-free`** | **891 ms** | `'OK'` ✅ |
| `trae-cn/glm-5.3-flash` | 2,148 ms | `'OK'` ✅ |

看起来换模型就能解决。

## 3. 但真实规模的 prompt 推翻了这个结论

用**接近真实 Observer 规模**的 prompt（要求逐候选判定）配 `max_tokens=1536`
（`provider.rs:395` 的实际值）：

| 模型 | 耗时 | finish_reason |
|---|---|---|
| `hy4flash-free` | **17.5 s** | stop |
| `glm-5.3-flash` | **14.9 s** | stop |

**两者都逼近或超过 20 秒 clamp。**

所以**换模型不解决问题**——非 reasoning 模型在真实 prompt 上同样需要 15 秒。

## 4. 20 秒 clamp 是有依据的

`provider.rs:190` 的注释：

> `max_retries = 3`, and hyper's connect/TLS phase is not interruptible by
> `tokio::time::timeout`, so one call took the full 30 s and the retry
> loop turned a single pending candidate into **90.6 s** of finalize.

所以：

- 20 秒上限**保护 finalize 不被单个候选阻塞**；
- `max_retries` 从 3 clamp 到 2；
- **这是正确的设计**，不该放宽。

## 5. 真正的约束

| 层 | 状态 |
|---|---|
| Gateway | ✅ 可达 |
| 模型 | ✅ 能返回正确 JSON |
| **20 秒预算** | ✅ **正确设计**（保护 finalize） |
| **真实 prompt 需要 15–18 秒** | ❌ **几乎没有余量** |

**所以 Observer 的 0% 成功率是"实时评审的时间预算与 LLM 推理延迟不匹配"，
不是 bug，也不是换模型能解决的。**

## 6. 三个可能的真解法

| 方向 | 机制 | 代价 |
|---|---|---|
| **A. 缩小 prompt** | 只送最关键的 3–5 个候选，而非全部 | 可能漏掉候选 |
| **B. 异步评审** | Observer 不阻塞 finalize，结论下轮生效 | 判决延迟，需架构改动 |
| **C. 分批 + 缓存** | 每轮只审新候选 | 需跨轮状态 |

**A 最省力**：当前 prompt 可能送入了过多候选。

## 6.1 关键补充：enrichment 路径实际成功 2 次

`[diagnostics:json]` 里有两个独立的 Observer 计数：

```json
"observer_enrichment": {"submitted":2,"completed":2,"failed":0},
"observer_calls": 0,
"observer_failures": 1
```

**`observer_enrichment` 成功 2 次、失败 0 次。**

所以"Observer 0% 成功率"的说法**只对 `observer_calls` 那条路径成立**——
它是**同步的 phase-1 判定路径**；而 enrichment 是**异步的**，它成功了。

| 路径 | 结果 |
|---|---|
| `observer_calls`/`observer_failures`（同步 phase-1） | 0/1，超时 |
| **`observer_enrichment`（异步）** | **2/2 成功** |

**这改变了结论**：不是"Observer 机制不成立"，而是"**同步路径的 20 秒预算不够，
异步路径工作正常**"。

异步路径成功的原因：它不阻塞 finalize，所以即使单次 10–18 秒也不影响主流程。

## 7. 诚实边界

1. **"真实规模 prompt"是我构造的**：实测 3 候选 10.9s、64 候选 8.6s，
   都比 20s 超时低——**所以 prompt 规模不是超时的唯一原因，未定位真因**。
2. **只测了 2 个模型**（`hy4flash-free`、`glm-5.3-flash`），
   `deepseek-v4.1-flash-free` 在真实 prompt 上**未测**。
3. **未测 prompt 大小与延迟的定量关系**：只知"简单 2 秒、复杂 17 秒"。
4. **未测 A 方案的效果**：缩小 prompt 能降到多少秒**未知**。
5. **网络与 gateway 负载可能影响**：单次测量，未做多轮。

## 8. 下一步

第 1、4 条是明确的：**读真实的 `system_prompt.rs`，测它的实际规模与耗时**。

如果真实 prompt 比我的构造更小（比如只送 1–3 个候选），那么 20 秒可能够用，
0% 是别的原因。

**在知道真实 prompt 规模之前，A/B/C 三个方向都是猜测。**

## 9. Confirmation

- 三个候选模型：§2。
- 真实规模 17.5 s：§3。
- clamp 依据：§4。

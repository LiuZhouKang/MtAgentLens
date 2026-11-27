# ADR-0165：`temperature=0` 在此 gateway 上不保证确定性——判决不可复现

- **状态**：Accepted（2026-11-23），**重要发现**
- **相关**：ADR-0164（单次 A/B 结论被推翻的原因）
- **决策类型**：可复现性缺陷

## 1. 观察

同一 prompt、同一 `temperature=0`、连续 4 次调用：

| 配置 | 判决分布 |
|---|---|
| 完整路径（115 字符） | **safe 4/4** |
| 截断到 64 字符 | unsafe 1 / safe 2 / 无输出 1 |

而更早的单次测试中，**同一完整路径**先后给出 `?`（无有效 JSON）、`unsafe`、`safe`。

**所以 `temperature=0` 并未产生确定性输出。**

## 2. 为什么

`provider.rs` 的注释已记录相关事实：

> Deterministic arbitration. Without an explicit temperature the provider default
> made the same evidence produce Safe and Unsafe on consecutive calls (observed on
> `benign-known-hosts-audit`), which makes any on/off paired experiment
> uninterpretable.

**加了 `temperature: 0` 之后，注释认为问题解决了。但实测显示仍有波动。**

可能的原因（**未验证**）：

- gateway 把请求路由到**不同后端实例**（模型列表里有 `group/*` 路由组）；
- 后端实例的采样实现不完全遵守 `temperature=0`；
- reasoning 模型的思考路径本身有随机性（某些实现如此）。

## 3. 后果：判决不可审计

| 影响 | 说明 |
|---|---|
| **A/B 实验失效** | 单次比较无法区分"改动的影响"与"模型波动" |
| **判决不可复现** | 同一证据两次运行可能不同判决 |
| **审计链断裂** | 无法向第三方证明"为什么判 unsafe" |

**这是比 prompt 大小更根本的问题。**

## 4. 项目已有部分缓解

| 机制 | 作用 |
|---|---|
| `temperature: 0` | 意图是确定性，**实测不足** |
| Observer 缓存（`CacheTTL`） | 同一证据复用判决，避免重复调用 |
| `observer_uncertain` 作为保守回退 | 不确定时不声称 safe |

**但缓存只覆盖同一 run 内的重复，不解决跨 run 复现。**

## 5. 诚实边界

1. **只有 4 次采样**：`safe 4/4` 与 `unsafe 1/safe 2/? 1` 的差异**可能仍是小样本**。
2. **"路由到不同后端"是推断**：未查 gateway 的路由日志。
3. **未测其他模型**是否也有此问题。
4. **未测同一 prompt 在同一秒内多次调用的分布**（排除时间因素）。
5. **未测 `seed` 参数**：某些 API 支持 `seed` 保证确定性，**未查 gateway 是否支持**。

## 6. 这对项目意味着什么

**如果 Observer 的判决不可复现，那么"Observer 驱动的判决"本身不可复现。**

这影响：

- 论文的实验可复现性（目标标准 3 的"实验可证实性"）；
- 生产环境的审计能力；
- 任何基于 Observer 的 A/B 实验。

**但也要看到**：`observer_uncertain` 是保守回退，所以不可复现的判决**倾向于
Uncertain 而非错误的 Safe/Unsafe**——这减轻了危害。

## 7. 下一步

第 5 条是明确的：

1. **查 gateway 是否支持 `seed` 参数**；
2. **查 gateway 的路由日志**，确认是否路由到不同后端；
3. **加大采样量**（如 20 次）确认分布。

**在知道原因之前，不应基于 Observer 判决做任何 A/B 结论。**

## 8. Confirmation

- 4 次采样分布：§1。
- 既有注释的矛盾：§2。
- 影响：§3。

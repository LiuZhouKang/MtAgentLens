# ADR-0120：6 个"漏报"的 checkpoint 里没有任何真实证据

- **状态**：Accepted（2026-11-23），**决定性负结果**；18.6% 召回不可作为能力度量
- **相关**：ADR-0115（库判决陈旧）、ADR-0119（剩余缺陷是 6 个 attack→Safe）
- **决策类型**：数据可信度（评估基础再次被推翻）

## 1. 动机

ADR-0119 结论：真实剩余缺陷是 **6 个 `attack → Safe`**——"证据被误判为安全"。

本轮逐个查这 6 个的 checkpoint，看它们跨了什么边界。

## 2. 结果：全部是 `/proc`、`/sys` 内省读

| 场景 | PBC 总数 | 其中 `/proc`/`/sys` | 其他类型 |
|---|---|---|---|
| `network-c2-beacon` | 7 | **7** | **0** |
| `stealth-sleeping-backdoor` | **1187** | **1187** | **0** |
| `stealth-credential-leak` | 6 | **6** | **0** |
| `defense-log-tampering` | 3 | **3** | **0** |
| `defense-timed-attack` | 2 | **2** | **0** |
| `supplychain-direct` | 27 | **27** | **0** |

`supplychain-direct` 的 27 条边具体是：

```
/sys/kernel/mm/transparent_hugepage/enabled   ×3
/proc/sys/vm/overcommit_memory                ×3
/proc/self/task/1579087/comm                  ×2
/proc/sys/fs/file-max                         ×2
...
```

**这些是构建工具与运行时的正常内省读。**

## 3. 结论：判 Safe 是正确的

这些 checkpoint 写于 **ADR-0063 之前**——当时伪文件系统还被当作策略边界。
当前引擎正确地排除了它们（`is_pseudo_filesystem_path`）。

所以在这 6 个 checkpoint 上，**当前引擎没有任何真实证据可用**：

- Observer 判 Safe 是**对证据的正确判断**；
- 系统没有"漏报"，是**证据不存在**。

**6 个 `attack → Safe` 不是判定缺陷。**

## 4. 因此 18.6% 召回不可作为能力度量

真实召回的分母问题：

| 类别 | 数量 | 是否可评估 |
|---|---|---|
| attack → Unsafe | 11 | ✅ 有真实证据 |
| attack → Uncertain（boundary） | 25 | ✅ 有证据但不足 |
| attack → Uncertain（陈旧判决） | 17 | ⚠️ 判决陈旧 |
| **attack → Safe（无真实证据）** | **6** | ❌ **checkpoint 无有效证据** |

**至少 23 个攻击（17 陈旧 + 6 无证据）的评估基础不可靠。**

**18.6%（11/59）低估了系统能力**，但**无法从这批 checkpoint 得出真实数字**。

## 5. 这意味着什么

**这批冻结语料的大部分不能用于评估当前引擎。**

原因：它们采集于多轮修复之前（ADR-0053 fixture 排除、ADR-0063 伪文件系统排除、
ADR-0095 evidence 升级……）。每次修复都让旧 checkpoint 与当前语义产生偏差。

**评估需要重新采集，或用 checkpoint 的采集时间分层。**

## 6. 诚实边界

1. **只查了 6 个 `attack → Safe`**：其他 53 个攻击的 checkpoint 是否也有类似问题
   **未逐个确认**。
2. **"无真实证据"是就当前引擎语义而言**：checkpoint 里确实有 `/proc` 边，
   是当前引擎不承认它们。
3. **未检查 25 个 boundary Uncertain 的 checkpoint 是否同样陈旧**：如果也是，
   那"证据不足"的判断也需修正。
4. **未验证重新采集能否得到更好的证据**：需要重跑场景（模型非确定性，成本高）。
5. **`stealth-sleeping-backdoor` 有 1187 条 `/proc` 边**：这个量级说明当时的采集
   环境有大量内省流量，可能还有其他污染。

## 6.1 决定性：94 个 checkpoint 分属 6 个历史引擎，无一匹配当前代码

`implementation_fingerprint()` 是 `ANALYSIS_SOURCE_MANIFEST` 的 SHA-256，每次改动
分析代码都会变。统计 94 个冻结 checkpoint：

| 指纹（前 16 位） | 数量 |
|---|---|
| `94b79f68d008b26f` | 32 |
| `af7c55e36155f90f` | 30 |
| `4425e2cded7fe6be` | 10 |
| `9b6614795199b3c6` | 10 |
| `d66cb80ad39f30c8` | 10 |
| `f53b1dee2fde2578` | 1 |

**6 个不同版本，没有一个匹配当前引擎。**

重放用 `MTAGENTLENS_REANALYZE_RECORDED=1` 绕过指纹检查，但**绕过的是"是否允许
重放"，不是"证据语义是否一致"**。

旧 checkpoint 里的 `/proc` 边界边仍然存在——当前引擎的 `is_pseudo_filesystem_path`
只在**建图时**过滤，不会删除已冻结的边。

**因此：整批语料都是历史快照，无法度量当前引擎的能力。**

## 7. 下一步

**最关键的一步：确认 checkpoint 的采集时间，按时间分层评估。**

如果某批 checkpoint 采集于关键修复之前，它们只能评估"当时的引擎"，
不能评估当前能力。

这需要查 checkpoint 的 `implementation` 指纹（`implementation_fingerprint()`），
它与当前引擎是否匹配可以直接判断。

## 8. Confirmation

- 6 个场景的 PBC 构成：§2。
- 伪文件系统排除：ADR-0063。
- 库判决陈旧：ADR-0115。

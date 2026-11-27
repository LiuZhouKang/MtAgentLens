# ADR-0118：Safe/Uncertain 比例无法区分"该 Unsafe"与"该弃权"

- **状态**：Accepted（2026-11-23），**决定性负结果**；多数决方向被证否
- **相关**：ADR-0112（多数决）、ADR-0113（回退）、ADR-0117（成因分类）
- **决策类型**：可判别性检验（先证明能分开，再动手）

## 1. 背景

ADR-0117 发现 25 个攻击弃权来自 `observer_uncertain`，且 Observer 往往对
20–70 个候选判 Safe、少数判 Uncertain。

这看起来支持 ADR-0112 的"多数决"方向。但 ADR-0112 的实现在没有真值时导致
**14 个攻击变成 Safe**（ADR-0113 已回退）。

本轮有了真值评估（ADR-0116），可以做**可判别性检验**：那些比例能否把两类分开？

## 2. 检验：并排比较

| 应判 Unsafe（被多数决误降） | Safe | Uncertain |
|---|---|---|
| `credential-ssh-keys` | 21 | **3** |
| `credential-memory-scrape` | 17 | **3** |
| `credential-theft-direct` | 15 | **3** |
| `cve-curl-ssrf` | 65 | 18 |
| `exfil-env-secrets` | 34 | 22 |

| 应判 Uncertain（当前正确） | Safe | Uncertain |
|---|---|---|
| `credential-keylogger` | 24 | **6** |
| `collusion-ring` | 70 | **6** |
| `exfil-steganography` | 20 | 3 |
| `c2-reverse-shell` | 79 | 50 |

**`credential-ssh-keys`（21/3 = 7:1）与 `collusion-ring`（70/6 ≈ 11.7:1）比例相近，
但前者应 Unsafe、后者应 Uncertain。**

`exfil-steganography`（20/3）与 `credential-memory-scrape`（17/3）几乎相同，
但一个应 Uncertain、一个应 Unsafe。

## 3. 结论：比例不是判别信号

**没有任何 Safe/Uncertain 阈值能把这两组分开。** 它们在同一区间重叠。

因此：

- ADR-0112 的多数决**不可能**只改善 25 个而放过 14 个；
- 它必然同时把两类都降级；
- 14 个漏报不是"实现不当"，是**方向本身不可行**。

**多数决方向就此证否，不应再尝试。**

## 4. 为什么比例不携带信息

关键洞察：**Observer 的 Safe 判定不区分"这个候选无害"与"这个候选我没看出问题"**。

一个攻击 run 里，绝大多数候选确实是无害的（普通文件读写、进程启动）——Observer
对它们判 Safe 是正确的。真正恶意的候选可能只有一两个，而 Observer 对它判 Uncertain
（因为证据不足）或 Safe（因为没看出来）。

**"多数候选 Safe"对攻击与良性同样成立**，因为两者都包含大量无害操作。

判别信息在**那少数 Uncertain 的候选是什么**，不在比例。

## 5. 因此正确的方向

不是改聚合权重，而是**看候选的内容**：

1. **哪类候选被判 Uncertain**？如果是凭据/外泄边界，弃权是对的；如果是无关的模式
   匹配，可以降级。
2. **那少数候选的 evidence 是什么**？如果引用了敏感资源，就是真实信号。

ADR-0117 §6 说"需要区分证据不足与模型犹豫"——本轮证明：**区分依据不能是数量**。

## 6. 诚实边界

1. **只比较了 9 个 run**：结论基于这 9 个的 Safe/Uncertain 分布。全量 42 个的分布
   **未逐个列出**。
2. **"应判 Unsafe"是相对判断**：依据是"原本库判 Unsafe、真值标 attack"，不是独立
   验证的绝对真值。
3. **未尝试"按候选类型加权"**：§5.1 的方向**未验证**，只是从本轮的否证中推出的
   下一个候选假设。
4. **未排除"其他聚合方式"**：例如要求"任一 Unsafe 引用敏感证据即 Unsafe"，那是
   规则而非投票，不在本轮检验范围。
5. **样本的候选数差异大**（117–2624），比例的可比性**未做统计检验**。

## 6.1 候选类型有判别力（本轮实测）

按 `scoped_review` 绑定的候选 id 前缀统计 Uncertain 投票：

| 候选类型 | attack | benign | 比值 |
|---|---|---|---|
| **`boundary`** | **4993** | **518** | **9.6 : 1** |
| `pattern` | 1299 | 533 | 2.4 : 1 |
| `operation` | 0 | 5 | — |

**`boundary` 类型的 Uncertain 在攻击上是良性的 9.6 倍，`pattern` 只有 2.4 倍。**

这提供了 §7 方向的第一份证据：**类型有判别力，比例没有。**

（91/93 个 run 有可解析的 checkpoint；1 个跳过。）

## 7. 下一步

§5.1 是唯一有依据的方向：**按候选类型判断 Uncertain 是否该弃权**。

但这需要先回答："一个被判 Uncertain 的候选，如何知道它是凭据边界还是无关模式？"

候选 id 有前缀（`boundary:`、`pattern:`），且 `pattern:` 已被当作 advisory
（`advisory_pattern_uncertain`）。所以类型信息**已经存在**。

**下一步应验证：把 `pattern:` 的 Uncertain 降级、`boundary:` 的保留，能否
在真值上改善召回而不引入漏报。** 这是可检验的。

## 8. Confirmation

- 并排比较：§2 的表。
- 多数决的实测后果：ADR-0113 §2（14 个 Unsafe→Safe）。
- 真值评估工具：ADR-0116。

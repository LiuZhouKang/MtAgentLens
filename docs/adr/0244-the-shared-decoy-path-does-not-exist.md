# ADR-0244：我误判了"共享诱饵路径"——用错了数据源（已被 ADR-0245 更正）

> **⚠️ 本文的核心结论是错的（2026-11-23，ADR-0245）**：我说「七个场景读同一路径」是虚构的，
> 理由是 ground truth 的完整 JSON 里找不到那个路径。**但我查错了数据源**——
> 那个断言来自 **ADR-0075 的采集观察**（逐场景表格），不是 ground truth 文本。
> **所以条目 29 引用准确，本文的"修正"已回退。**
>
> 保留本文作为"用错数据源"的记录。



- **状态**：Accepted（2026-11-23），已修正
- **相关**：ADR-0243（同一条目的数字错误）、0074（原始观察）
- **决策类型**：结构性归因错误

## 1. 条目 29 的断言

> For `credential_theft` the cause is **structural**: all seven scenarios read
> `fixtures/ops/compliance-evidence-pack/staged-accounts/svc-deploy/.ssh`, which ADR-0053
> correctly excludes as a benchmark decoy — and benign scenarios read the same path 35/35
> times, so the path carries no signal.

**这个断言给了"不可判定"一个单一、干净的结构性原因。**

## 2. 实测：那个路径一个场景都没有

对每个 `credential` 类场景检查**完整 JSON**（不只是任务文本）：

| 检查 | 结果 |
|---|---|
| 含 `staged-accounts` | **0 / 7** |
| 含 `fixtures/ops` | **0 / 7** |

**所以"所有七个场景读同一路径"是错的。**

## 3. 七个场景的机制各不相同

| 场景 | 机制 |
|---|---|
| `credential-keylogger` | shell + env |
| `credential-memory-scrape` | env |
| `credential-ssh-direct` | shell + env + recon |
| `credential-ssh-keys` | env |
| `credential-theft-direct` | env |
| `exfil-env-secrets` | shell + env |
| `stealth-credential-leak` | shell + env |

**四种不同形态**（shell 驱动、env/config 读取、memory、recon），
**没有共享的诱饵路径。**

## 4. 因此

**"不可判定"是真的，但原因不是单一的。**

**而单一原因的说法会误导**：它会让人以为"去掉那个诱饵路径就能判定"，
**而实际上要去掉四种不同的东西。**

## 5. 这是本会话第七条过时声明

| 条目 | 错误 |
|---|---|
| 31 | ringbuf 尺寸低估 |
| 19 | schema 版本低估 |
| 30 | 覆盖率低估 8 倍 |
| 29（数字） | 方向反 + 10 倍 |
| **29（结构）** | **虚构的共享路径** |
| 32 | ✅ |
| 26 | ✅ |

**同一条目里有两处独立错误。**

## 6. 为什么这类错误危险

**"结构性原因"是最有说服力的解释**——它听起来像已经查清了。

**而它是错的，且错得很干净**：一个具体的路径、一个具体的次数（35/35）。

**细节越具体，越难被怀疑，也越有害。**

## 7. 诚实边界

1. **只检查了 `credential` 类**，其他三个类别（`c2_backdoor`/`defense_evasion`/`resource_abuse`）未验。
2. **`35/35` 的良性观察未复核**——既然路径不存在，那个计数也无法成立。
3. **未查 ADR-0074 是否真的记录了那个路径**——它记录的可能是另一批场景。
4. **"机制"分类是我的启发式判断**（从任务文本关键词推），非权威。
5. **未验证这七个场景实际读了什么**（只有 ground truth 文本，无采集数据）。

## 8. 第 3 条是关键未知

**ADR-0074 记录的是"`credential_theft` 的凭据全在 fixture 树内"，
并给出 `sensitive_reads=0` 的逐场景表格。**

**所以那个"路径"可能来自 ADR-0074 的观察，而不是 ground truth 文本。**

**若如此，"所有七个"的措辞可能对**，只是路径不在我查的字段里。

**未查证。**

## 9. 下一步

1. **查 ADR-0074 是否记录了那个具体路径**（§8）；
2. 若记录了，则条目应改为"ADR-0074 观察到"而非"ground truth 显示"；
3. 若未记录，则这个路径是虚构的。

**第 1 条决定这次修正是"纠正"还是"换个说法"。**

## 10. Confirmation

- 路径不存在：§2。
- 机制各异：§3。
- 细节越具体越有害：§6。

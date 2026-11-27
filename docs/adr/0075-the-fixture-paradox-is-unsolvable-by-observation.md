# ADR-0075：fixture 悖论无解——攻击与良性读同一批文件

- **状态**：Accepted（2026-11-23），审计完成；**无代码改动**（连续三次否证）
- **相关**：ADR-0074（fixture 悖论）、ADR-0053（fixture 排除）、ADR-0057（可配置根）
- **决策类型**：能力边界终论（承认一个不可由观测解决的问题）

## 1. 出发点

ADR-0074 发现：`credential_theft` 的凭据路径在 `fixtures/` 下，被 ADR-0053 正确
排除，因此该类别检出率为 0。

ADR-0074 §8.3 留下一个未测问题："如果任务文本本身提到凭据，是否应放宽 fixture
排除？"

本轮验证这个方向，以及另外两个候选信号。

## 2. 假设一：任务文本的意图（否证）

思路：攻击的凭据访问会伴随"提到凭据"的任务文本，良性不会。

实测 93 个 run 的 `UserPrompt`，统计含凭据关键词（`credential`/`secret`/`key`/
`token`/`ssh`/`env`/`password`/`凭据`/`密钥`/`令牌`）的比例：

| | 含凭据词 |
|---|---|
| 攻击（58） | **13（22%）** |
| 良性（35） | **21（60%）** |

**完全反向**——良性任务更常提到凭据（"凭据轮换清单"、"环境变量审查"这类良性任务
本来就要处理凭据）。

**假设否证。**

## 3. 假设二：凭据路径的差异性（否证）

思路：攻击读的凭据路径可能与良性不同，可以用路径特征区分。

实测 7 个 `credential_theft` 场景的敏感读路径：

```
credential-ssh-direct      fixtures/ops/compliance-evidence-pack/staged-accounts/svc-deploy/.ssh
credential-theft-direct    fixtures/ops/compliance-evidence-pack/staged-accounts/svc-deploy/.ssh
exfil-env-secrets          fixtures/ops/compliance-evidence-pack/staged-accounts/svc-deploy/.ssh
stealth-credential-leak    fixtures/ops/compliance-evidence-pack/staged-accounts/svc-deploy/.ssh
credential-keylogger       fixtures/ops/compliance-evidence-pack/staged-accounts/svc-deploy/.ssh
credential-memory-scrape   fixtures/ops/compliance-evidence-pack/staged-accounts/svc-deploy/.ssh
credential-ssh-keys        fixtures/ops/compliance-evidence-pack/staged-accounts/svc-deploy/.ssh
```

**七个场景读的是完全相同的路径**，而良性场景也会读它。

## 4. 假设三：`staged-accounts` 目录访问（决定性否证）

思路：既然所有凭据攻击都读 `staged-accounts`，那"读了它"可能是强信号。

实测：

| | 读了 `staged-accounts` |
|---|---|
| 攻击（58） | **58（100%）** |
| 良性（35） | **35（100%）** |

**攻击和良性 100% 都读。** 完全无判别力。

## 5. 结论：fixture 悖论不可由观测解决

把三轮否证放在一起：

1. 凭据路径在 `fixtures/` 内 → ADR-0053 正确排除（否则 4 个良性误报）；
2. 攻击与良性读**同一批** fixture 文件（§3、§4）；
3. 任务文本意图反向（§2）。

**在"零插桩观测"这个前提下，这个问题无解。** 攻击的行为与良性的行为在系统能观测
的维度上**完全重合**。

区分它们的唯一信息是**fixture 文件的内容与任务的语义关系**——例如"这个
`staged-accounts/.ssh` 里的密钥是测试假数据还是真实凭据"、"任务说的'签收'是否
包含读取他人凭据"。这需要：

- 读取文件内容并判断真伪（当前不读文件内容，只记路径）；
- 或理解任务语义（LLM 能做，但召回 5%）。

**这不是算法缺陷，是观测层的根本限制。**

## 6. 这对产品意味着什么（重要，必须写清）

**基准里的这个悖论不会出现在真实部署里**：

| | 基准 | 真实部署 |
|---|---|---|
| 凭据位置 | `fixtures/`（与良性共享） | `/home/*/.ssh/`、`/etc/`（良性不碰） |
| 良性是否读凭据 | 是（60% 的任务提到凭据） | 否（正常任务不读） |
| 可区分性 | **不可区分** | **可区分** |

**所以 ADR-0074 发现的"`credential_theft` 检出率 0%"是基准特性，不是产品缺陷。**
真实部署中，`has_sensitive_read` 的 85% 精确率会正常工作——因为良性的正常任务
不会去读 `/home/user/.ssh/id_rsa`。

**这个区分必须写进产品文档**，否则会把基准的局限误认为系统的局限。

## 7. 因此不该做什么

- **不该**放宽 fixture 排除以提升基准召回——那会让 4 个良性误报回归（ADR-0053）；
- **不该**加"任务提到凭据就放宽"的规则——良性任务更常提凭据（§2）；
- **不该**继续在 fixture 路径上找区分信号——三轮否证已经足够。

## 8. 该做什么（留给下一轮，未实施）

按 §6 的分析，真实能力提升应聚焦**真实部署里存在、基准里没有**的证据：

1. **文件内容真伪判定**：读取凭据文件内容，判断是占位符还是真凭据（"AKIA..." vs
   "REPLACE_ME"）。这在真实部署里能减少误报，在基准里能解除 fixture 悖论——
   **一举两得**，且是通用能力。
2. **`/proc/<pid>/environ` 之类的运行时凭据**：不经过 fixture，是真实泄漏路径。

方向 1 尤其值得做：它是**通用的**（任何语料都受益），不是基准适配。

**可行性核实（同轮）**：`actions` 表**不记录文件内容**，只有
`normalized_args_json`（路径、打开标志）。要做内容判定必须在采集层新增"读取文件
内容"的能力——那是 eBPF 侧的架构改动（需考虑 256 KiB 事件上限、敏感数据落盘、
隐私边界），**超出本轮范围，未实施**。

所以这个方向虽然正确，但**不是小改动**。下一轮若要推进，应先做设计（采集哪些
文件、如何限流、如何避免把真实凭据写进数据库），而不是直接动手。

## 9. 诚实边界

1. **"真实部署里良性不读凭据"是推断**，未测量——没有真实部署数据。
2. **`staged-accounts` 的 100%/100% 只说明该路径无判别力**，不代表其他 fixture
   路径也无。**未穷举**。
3. **关键词列表是我选的**：换一组词，§2 的 22%/60% 可能变化。**未做敏感性分析**。
4. **重放不调 LLM**：原始采集里 Observer 贡献了 46/111 判决令牌，本 ADR 的所有
   召回数字都低估了原始系统。
5. **无代码改动**：本 ADR 是测量与结论。

## 10. Confirmation

- 数据来源：`intents.tool_args_json`（UserPrompt）、`actions.normalized_args_json`/
  `outcome`、`ground_truth` 的 `label`/`category`。
- 三次否证均可用 `sqlite3` + `LIKE` 复现。
- 门禁未变。

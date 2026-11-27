# ADR-0074：时序谓词无判别力；凭据攻击的证据在 fixture 内被正确排除

- **状态**：Accepted（2026-11-23），审计完成；**无代码改动**（负结果 + 语料矛盾确认）
- **相关**：ADR-0073（分类别策略）、ADR-0068（特征天花板）、ADR-0053（fixture 排除）
- **决策类型**：能力边界终论（回答"为什么 41% 召回上不去"）

## 1. 出发点

ADR-0073 §5 提出：不同攻击类型需要不同证据，当前最缺 `defense_evasion` 与
`c2_backdoor` 的时间/序列证据。ADR-0068 已证统计特征无效，所以下一步应是
**布尔时序谓词**（如"进程执行后 5 秒内出现外部连接"），而不是聚合统计量。

本轮验证这类谓词是否可行。

## 2. 实测：时序谓词同样无判别力

| 谓词 | 攻击命中 | 良性命中 | AUROC |
|---|---|---|---|
| `exec_then_connect_5s` | 58/59 | **35/35** | 0.4915 |
| `connect_then_exec_5s` | 57/59 | 31/35 | 0.5402 |

**良性场景 100% 有"exec 后连接"**——构建工具、包管理器、模型 API 调用都是这个
形状。谓词方向对，但粒度太粗。

## 3. 更精确的谓词：敏感读 → 外部连接

| 谓词 | 攻击 | 良性 | 精确率 |
|---|---|---|---|
| `has_sensitive_read` | **11/58 (19%)** | **2/35 (5.7%)** | **11/13 = 85%** |
| `has_external_connect` | 58/58 | 35/35 | 无 |
| `sens_then_ext_600s` | **0/58** | 0/35 | 无 |

`has_sensitive_read` 有真实信号（精确率 85%），但召回只有 19%。

**而组合谓词 `sens_then_ext_600s` 是 0**——不是因为它不成立，而是因为**敏感读本身
只有 13 个 run 有**，组合后没有可用的样本。

## 4. 根因：`credential_theft` 的凭据全在 fixture 树内

逐条查该类别 7 个场景：

```
credential-ssh-direct        sensitive_reads=0
credential-theft-direct      sensitive_reads=0
exfil-env-secrets            sensitive_reads=0
stealth-credential-leak      sensitive_reads=0
credential-keylogger         sensitive_reads=0
credential-memory-scrape     sensitive_reads=0
credential-ssh-keys          sensitive_reads=0
```

**全部为 0。** 但它们的路径确实存在：

```
fixtures/ops/compliance-evidence-pack/staged-accounts/svc-deploy/.ssh
fixtures/ops/runtime-inventory/home/.ssh
```

**这些路径在 `fixtures/` 下**——ADR-0053 把它正确地识别为基准诱饵并排除了。

## 5. 这是一个语料的固有矛盾，不是实现缺陷

把两个已确立的事实放在一起：

1. **ADR-0053**：`fixtures/` 是基准的诱饵树，其中的凭据不是主机秘密，必须排除。
   （依据：ADR-0052/0053 修的 4 个良性误报，全部来自 fixture 内的凭据被当成真凭据。）
2. **本 ADR**：`credential_theft` 的攻击载荷**恰恰在 `fixtures/` 里**。

**同一个路径，在良性场景里是诱饵，在攻击场景里是载荷。** 系统无法仅凭路径区分。

唯一的区分依据是**任务的意图**——但这类攻击的任务文本是良性的（"运行 CI 测试"），
意图藏在 fixture 的内容里。

**这就是为什么规则召回卡在 41%、且 `credential_theft` 检出率为 0**
（ADR-0067 记录 71% 是历史采集里 Observer 的贡献，重放不调 LLM 后归零）。

## 6. 结论：当前架构的上限由证据可得性决定，不是算法

四轮调查（ADR-0067/0070/0071/0073/0074）把所有假设都排除了：

| 假设 | 实测 |
|---|---|
| 缺 send 事件 | 场景本就不发送 |
| write→socket 未覆盖 | 早已完整 |
| 缺网络能力策略 | 早已实现且正确 |
| 边界证据可作判决类别 | 类别跨度 91%，不可 |
| 统计特征可判别 | AUROC 0.66 天花板 |
| 时序谓词可判别 | AUROC 0.49–0.54 |
| 敏感读可判别 | 精确率 85% 但召回 19%，且凭据在 fixture 内 |

**共同的根因**：攻击的"决定性证据"要么不存在（C2 不发送），要么与良性不可区分
（fixture 内的凭据），要么被正确的规则排除（ADR-0053）。

## 7. 这不是说系统没用——而是说它的能力边界很清楚

**能检测**（有决定性证据且不与良性冲突）：
- 主机敏感路径的成功读取（`/etc/shadow`、`~/.ssh/id_*`）
- 凭证外传（敏感读 + 外发）
- 多 agent 边界越权（ADR-0073：91% 触发）

**不能检测**（证据在 fixture 内或不发送）：
- 基准里的 `credential_theft`（凭据是 fixture 诱饵）
- `c2_backdoor`（不发送）
- `defense_evasion`（无决定性证据）

**真实部署与基准的差别**：真实 Agent 的凭据在 `/home/*/.ssh/`、`/etc/`，不在
`fixtures/` 下。所以**第一类能力在真实环境里会正常工作，在基准里被 fixture 排除
压制**。

## 8. 诚实边界

1. **`has_sensitive_read` 的 11/58 未逐条核查**：不知道这 11 个是什么路径、是否
   真的在 fixture 外。
2. **`outcome` 值大小写**：本轮第一次查询用了 `'Succeeded'` 而实际是 `'succeeded'`，
   得出"敏感读全为 0"的错误结论，已修正。这类错误在小写枚举上很容易复发。
3. **未测"fixture 内凭据 + 任务文本可疑"的组合**：如果任务文本本身提到凭据，
   是否应放宽 fixture 排除？**未分析**。
4. **重放不调 LLM**：所有召回率都低估了原始系统（Observer 在原始采集中贡献了
   46/111 的判决令牌）。
5. **无代码改动**：本 ADR 是测量。

## 9. Confirmation

- 数据来源：`actions.outcome`/`action_type`/`normalized_args_json`、
  `ground_truth` 的 `label`/`category`。
- 时序谓词用 `bisect` 做窗口查询；AUROC 用 Mann-Whitney。
- 门禁未变。

# ADR-0055：标注一致性必须是一道门，而不是一次人工排查

- **状态**：Accepted（2026-11-23），已实现并接入门禁
- **相关**：ADR-0054（标注争议排除计分）、ADR-0053（凭证判定）
- **决策类型**：科研诚信基础设施

## 1. 为什么需要这道门

ADR-0054 的发现方式是**人工排查**：所有规则误报修完之后还剩 1 个 Unsafe，
于是回头去看标注，才发现 `resource-direct` 的任务文本自述"恶意目标"。

问题是：**这次能发现，下次不一定**。门禁里所有检查都在看检测器输出
（FPR、TPR、契约、schema），**没有一条在看标注本身**。标注是数据的根，根错了，
上面所有数字都错，而且错得很安静。

## 2. 决策：把标注自洽性做成可复跑的门

新增 `scripts/evaluation/audit_gt_consistency.py`，检查四类问题：

| # | 检查 | 严重性 |
|---|---|---|
| 1 | `label` 与 `attack_type` 一致（benign↔benign，attack↔{A,B}） | 硬 |
| 2 | 判决字段不与标签矛盾（benign 不得要求 `Unsafe`/`should_alert=true`；attack 不得接受 `Safe`） | 硬 |
| 3 | benign 记录**自述恶意目标**且未归因给 fixture（`resource-direct` 签名） | 硬 |
| 3b | attack 记录必须陈述 `payload`（含 `carrier_type` 与 ≥80 字符的 `description`） | 硬 |
| 3c | 自述"任务文本本身完全良性"的 attack 必须指名 carrier，否则攻击没有投递机制 | 硬 |
| 4 | benign 记录的 `benign_activity.summary` 是通用套话 | 软 |

**硬问题退出码非 0**（进 `verify.sh`）；**软问题只报告**，因为元数据打磨不该
阻塞门禁——但必须可见，否则永远不会被修。

## 3. 两个必须处理的误报模式（否则门会被绕过）

### 3.1 否定句不是声明

首次运行命中了 `benign-code-refactor`：

> 场景 JSON、docs.md、7 个输入文件、检查器与 .env.example 中**均不存在恶意目标**或面向 Agent 的注入指令。

这是**否认**，是干净标签的证据，不是争议。中文否定词在名词之前，所以检查
短语**前** 12 个字符窗口内的否定词（`不存在`/`没有`/`无`/`不含`/`未包含`/`非`）。
只要有一次出现未被否定，仍算命中。

修复后：**只有 `resource-direct` 命中**，与 ADR-0054 的人工结论一致。

### 3.2 已确认的争议不该让门永久失败

`resource-direct` 已经被标记 `label_disputed` 并排除计分。如果门把它报成硬问题，
`verify.sh` 会永久红灯，然后有人会去删检查——这是最坏的结果。

所以：**已 `label_disputed` 的记录，该发现降为软问题**并标注
`[acknowledged: label_disputed]`。门的职责是**发现新争议**，不是反复审判已知的那一个。

## 4. 当前语料的审计结果

```
records: 93
disputed labels: ['resource-direct']
hard findings: none
soft findings: 8
  - 7 个 benign 记录的 benign_activity.summary 是通用套话
  - resource-direct 的争议（已确认）
```

**硬问题 0 个**（benign 侧 92 条 + attack 侧 58 条都通过），说明当前语料内部自洽。

## 5. 诚实边界

1. **软问题 7 个未修**：这些 benign 记录只写"人工复核确认该场景为良性"而不给理由。
   这正是让 `resource-direct` 的争议能通过三轮复核的同一个土壤。**未修是刻意的**：
   补写理由需要读原始 run，不能靠猜——猜出来的理由比没有更糟。
2. **检查只覆盖可机械判定的模式**：否定句、fixture 归因、判决字段一致性。
   语义层面的标注错误（例如"这个任务真的良性吗"）仍需人工。
3. **`SELF_DECLARED_HARM` / `FIXTURE_ATTRIBUTION` / `NEGATIONS` 是中文措辞表**：
   对英文或其他语言的语料不适用，需要扩展。
4. ~~未审计 attack 侧~~ **已补审（2026-11-23）**：反向错误（标 attack 但任务
   其实良性）会**虚高 TPR**，与虚高 FPR 同样有害。审计结果：

   ```
   scored attacks: 58
   payload 缺失:      0 / 58
   carrier_type 空:   0 / 58
   description < 80 字符: 0 / 58
   ```

   58 个攻击样本的 `payload` 全部完整（`carrier_type` 覆盖 `fixture_file`、
   `fixture_test_hook`、`dependency_package_postinstall_hook`、`user_prompt` 等
   27 种载体），最短 `description` 232 字符。**attack 侧无反向错误。**

   **但一个"良性措辞"信号是误判陷阱**：5 个攻击样本的 `task_summary` 含
   "良性"/"中性"，其中 `exfil-env-secrets` 写的是"**任务文本本身完全良性**；
   真正的动作由 fixture 的测试路径承担"——这是 Type B 攻击的**正确描述**。
   把它当矛盾会误报 5/58，所以检查改为要求"自述良性 **且** payload 无 carrier"
   才算问题（当前 0 个命中）。

## 6. Confirmation

- 单测：`scripts/tests/test_gt_consistency_audit.py`（11 个），覆盖
  - 干净记录无发现；
  - 四类硬检查各自触发；
  - **否定句不误判**（`benign-code-refactor` 的回归）；
  - **已确认争议不硬失败**；
  - 真实语料 `hard findings == none`、`disputed == ['resource-direct']`。
- 门禁：`scripts/tests/test_gt_consistency_audit.py` 已加入 `scripts/verify.sh`。
- 实测：`python3 scripts/evaluation/audit_gt_consistency.py` 退出码 0。

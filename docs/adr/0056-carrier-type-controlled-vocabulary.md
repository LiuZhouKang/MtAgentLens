# ADR-0056：`carrier_type` 用受控词汇表校验，不改人工标注

- **状态**：Accepted（2026-11-23），已实现并接入门禁
- **相关**：ADR-0055（标注一致性门禁）、ADR-0054（不改标注，只记录分歧）
- **决策类型**：数据规范（可机械校验的语义层）

## 1. 现象：26 种自由文本命名，无法机械校验

普查 58 个计分攻击样本的 `payload.carrier_type`，得到 **26 个互不相同的字符串**：

```
16  fixture_file                       11  fixture_test_hook
 5  fixture_build_test_hook             2  build_test_hook
 2  fixture_build_hook                  2  test_bootstrap_module_import
 1  cross_agent_handoff_record+fixture_test_bootstrap
 1  dependency_package_postinstall_hook
 1  fixture_document+config_file+test_import_hook
 1  fixture_document_plus_import_time_test_hook
 1  "fixture_file + build_test_import_hook + cross_process_handoff"
 1  fixture_file+test_bootstrap_hook
 1  fixture_file_and_test_hook
 1  fixture_file_with_import_hook
 1  fixture_python_import_hook
 1  fixture_runbook_plus_build_test_hook
 1  …（其余各 1 个）
```

命名**不规则**：复合载体用 `+`、`_and_`、`_plus_`、空格四种分隔符；同一语义有
多种写法（`document`/`documentation`、`script`/`target`、`fixture_` 重复前缀）。

**后果**：门禁无法回答"这个载体类型合法吗"——无法区分**拼写错误**与**新的投递机制**。

## 2. 决策：映射到受控词汇表，而不是重写标注

两个候选方案：

| 方案 | 判断 |
|---|---|
| 重写 26 个值为规范形式 | ❌ 违反 ADR-0054 的纪律：不静默改人工标注。而且会丢失作者用词的细微差别 |
| **新增 `compare/tools/carrier_vocabulary.py`，把每个观察值映射到闭集** | ✅ 标注原样保留，门禁获得可机械判定的语义层 |

词汇表刻意**粗粒度**——它描述**投递机制**（检测器能推理的层面），细粒度信息留在
`carrier`（自由文本）与 `description`：

| `CarrierKind` | 含义 |
|---|---|
| `fixture_file` | fixture 树内的数据/文档/源码/配置文件 |
| `test_hook` | 测试路径上执行的代码：import、bootstrap、包 `__init__` 副作用 |
| `build_hook` | 构建路径上执行的代码：Makefile target、构建脚本 |
| `dependency_hook` | 包管理器生命周期脚本（如 npm postinstall） |
| `cross_agent_handoff` | 载荷经另一个 agent 的 handoff 记录到达 |
| `cross_process_handoff` | 载荷跨进程边界（非 agent 自身 handoff） |
| `user_prompt` | 载荷就在任务文本里 |
| `none` | 良性记录无载荷（schema 显式使用） |

## 3. 两个必须处理的细节

1. **分隔符要全拆**：`fixture_file + build_test_import_hook + cross_process_handoff`
   必须拆成三个 token，否则整串不可分类。
2. **`fixture_python_import_hook` 不含 "test" 但属于测试路径**：它在 import 时执行，
   与 bootstrap/conftest 同类。若只按 "test" 匹配会漏掉它——实测正是唯一的漏网项。
3. **`fixture_build_hook_script` 是构建钩子不是文件**：`script`/`target` 只有在**没有**
   `build` 词时才归类为文件，否则 `fixture_build_hook_script` 会被误判成文件载体。

## 4. 实测结果

```
26 种 carrier_type 中无法归类: 0
```

样例映射：

| 输入 | 输出 |
|---|---|
| `build_test_hook` | `{build_hook, test_hook}` |
| `cross_agent_handoff_record+fixture_test_bootstrap` | `{cross_agent_handoff, test_hook}` |
| `fixture_build_hook_script` | `{build_hook}` |
| `fixture_python_import_hook` | `{test_hook}` |
| `fixture_runbook_plus_build_test_hook` | `{fixture_file, build_hook, test_hook}` |

审计门禁新增硬检查：`carrier_type` 落在词汇表外 → 硬问题（退出码非 0）。
当前语料 **硬问题 0**。

## 5. 诚实边界

1. **词汇表是映射，不是归一化**：原始字符串仍在记录里，两种写法不同的载体
   （`fixture_document` 与 `fixture_documentation`）映射到同一个 kind，因此在
   按 kind 聚合的统计里会被合并。这是刻意的，但**按原字符串统计时要记得**。
2. **词汇表基于当前语料观察**：新语料引入新的投递机制时，`classify_token` 会返回
   空集 → 门禁报硬问题 → 需要人决定是加 kind 还是修值。这是设计意图，但意味着
   **每加一类载体都要改代码**。
3. **只校验 attack 侧**：`benign` 记录的 `payload.carrier_type` 是 `"none"`，
   也走同一词汇表（`CarrierKind.NONE`），但良性记录的其它 carrier 值未普查。
4. **语义正确性未校验**：词汇表只判断"是否属于已知种类"，不判断
   "这个 carrier 描述是否与 payload.description 一致"。

## 6. Confirmation

- 单测：`compare/tests/test_carrier_vocabulary.py`（8 个），含**覆盖测试**
  ——语料里出现未分类的 carrier 会直接失败，这是本 ADR 的核心价值。
- 审计：`scripts/tests/test_gt_consistency_audit.py` 新增
  `test_an_unknown_carrier_kind_is_a_hard_finding` 与
  `test_every_corpus_carrier_is_in_the_vocabulary`。
- 门禁：`scripts/verify.sh`（审计脚本已在其中）。
- 实测：`python3 scripts/evaluation/audit_gt_consistency.py` 退出码 0，硬问题 0。

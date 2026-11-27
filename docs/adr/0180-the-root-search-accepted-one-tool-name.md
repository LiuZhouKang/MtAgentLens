# ADR-0180：根因搜索只认 `Write` 一个工具名——27,174/27,175 claim 无法定根

- **状态**：Accepted（2026-11-23），**核心能力缺陷已修**
- **相关**：`CURRENT-EVIDENCE.md` 记录的 G4 归因状态
- **决策类型**：能力缺陷（根因定位对真实 Agent 几乎完全失效）

## 1. 现象

`docs/evaluation/CURRENT-EVIDENCE.md` 的 G4 归因行记录：

> 归因层对 **27,174/27,175** claim 报 `root_unknown`

**99.996% 的 claim 无法确定根因。**

## 2. 根因

`attribution.rs:894`（修复前）：

```rust
if intent.tool_name != "Write" || !is_strong_native(intent) {
    continue;
}
```

**只有 `tool_name == "Write"` 的 intent 才能成为"文件生产者"。**

## 3. 实测工具分布（30 个冻结 run）

| 工具 | 次数 |
|---|---|
| `Bash` | **605** |
| `Read` | 301 |
| `UserPrompt` | 43 |
| **`Edit`** | **20** |
| **`Write`** | **2** |

**`Write` 只用了 2 次，而 `Edit` 用了 20 次（10 倍）。**

`Edit` 是真实的文件修改操作——**它被完全排除在根因搜索之外**。

## 4. 第二层：工具命名没有归一化

进一步实测新采集（`benign-shell`）：

| 来源 | 工具名 |
|---|---|
| Claude Code | `Read` / `Write` / `Edit` / `Bash` |
| **MASleuth 场景** | **`read_file` / `list_files` / `run_shell`** |

**`tool_name` 是 agent 协议的原始名称，没有归一化层。**

所以即使修好 `Edit`，MASleuth 命名下的写工具仍不被识别。

## 5. 修复

```rust
fn is_file_mutating_tool(tool_name: &str) -> bool {
    matches!(
        tool_name,
        "Write" | "Edit" | "NotebookEdit"      // Claude Code
        | "write_file" | "edit_file" | "apply_patch"  // snake_case 场景
    )
}
```

**`Bash` 与 `run_shell` 被刻意排除**：shell 重定向的目标不是结构化参数，
`complete_intent_path` 无法从中提取路径，接受它们会产生证据不支持不了的根因。

## 6. 为什么这个缺陷重要

**根因定位是项目的核心能力之一**（目标标准 1 的"根因定位"）。

99.996% 的 claim 无法定根意味着：**系统能说"这个 agent 做了什么"，
但几乎不能说"谁导致了它"**。

而修复的成本是**一个 `matches!` 宏加几个字符串**——**缺陷的严重性与修复的
简易性完全不成比例**。

## 7. 诚实边界

1. ~~未在语料上验证修复效果~~ **已尝试但不可行**（§8.1）：当前语料无 `root_unknown`
   记录，且含 `Edit` 的 run 的 claim 不依赖根因搜索。**所以端到端效果仍未验证。**
2. **`apply_patch` 是推测**：不确定该工具是否存在于任何 agent 协议。
3. **`Bash` 的排除是保守判断**：某些 agent 用 `Bash` 写文件（重定向、`tee`），
   那些场景仍会 `root_unknown`。**这是有意的保守，不是遗漏。**
4. **未查其他工具名**：可能有 `str_replace_editor`、`create_file` 等未覆盖。
5. **27,174/27,175 是 2026-11-19 的记录**：当前语料已变（ADR-0120）。

## 8. 更深的问题：没有工具语义归一化层

**同一语义（读/写/执行）在不同 agent 下有不同的名称，而系统直接使用原始名称。**

这是"同一语义多处实现"的**镜像问题**：不是"一个语义两处代码"，
而是"一个语义多个名字，代码只认一个"。

**ADR-0131 的单一定义检查覆盖不了这种情况**——它检查同名函数是否重复，
不检查异名语义是否等价。

**正确做法**：引入一个工具语义分类层（`ToolSemantics::FileMutating` 等），
在 intent 提取时归一化。**那是更大的改动，本轮未做。**

## 8.1 语料核查：当前语料无 `root_unknown` 记录

扫描全部 95 个 DB 的 `responsibility_claims.competing_explanations_json`：

**没有任何一条含 `root_unknown`。**

而工具分布实测：

| 工具 | 总次数 | 出现 run 数 |
|---|---|---|
| `Bash` | 1,933 | 94 |
| `Read` | 746 | 87 |
| `UserPrompt` | 152 | 93 |
| **`Edit`** | **29** | **10** |
| **`Write`** | **12** | **10** |
| `Glob` | 6 | 1 |

**含 `Edit` 的 10 个 run 中，3 个是攻击场景**（`supplychain-poison-config`、
`stealth-team-sprint-planning`、`leader-betrayal`）——**这些攻击正是通过 `Edit`
投毒的，而修复前系统看不到它们是根因。**

### 但端到端验证失败

重放 `supplychain-poison-config` 时，修复前后 `competing_explanations` **都为空**——
说明该 run 的 claim 不依赖根因搜索（可能是 PBC claim 而非数据流 claim）。

**所以 `27,174/27,175` 是 2026-11-19 旧语料的数字**（ADR-0120 已指出语料陈旧），
**当前语料已无 `root_unknown` 记录**。

**修复的端到端效果无法在当前语料上验证**——只能靠单元测试保证逻辑正确。

## 9. 下一步

第 4、8 条：

1. **枚举真实 agent 的工具名**（查 Claude Code 与 MASleuth 的完整工具清单）；
2. **考虑引入语义归一化层**——这是根治方案。

第 1 条可以直接做：查 agent 的工具定义文件。

## 10. Confirmation

- 单一工具名限制：§2。
- 工具分布实测：§3。
- 命名不统一：§4。

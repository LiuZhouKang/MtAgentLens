# ADR-0181：工具语义收敛到 `tool_vocabulary`，不再散落在调用点

- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0180（根因搜索只认 `Write`）
- **决策类型**：消除重复（同一语义两处判断）

## 1. 问题

ADR-0180 修了 `attribution.rs` 里的 `is_file_mutating_tool`，但那个函数是**新加在调用点**的。

**而 `types/tool_vocabulary.rs` 已经是工具名的单一归属地**——它的模块文档明确写着：

> These lists are Claude Code's tool names. A different agent CLI exposes different
> ones (`exec`, `wait`, `sessions_yield`, ...), which land in `IntentClass::Unknown`.
> The original name is **never** lost... **Making the table profile-driven is the
> follow-up.**

**所以工具语义本该在 `tool_vocabulary`，我又在 `attribution.rs` 造了第二处。**

这正是 ADR-0130（字节语义三处实现）的同型错误。

## 2. 收敛

`tool_vocabulary` 新增：

```rust
pub enum ToolFileEffect { Write, Edit, Read, None }

pub fn classify_file_effect(tool_name: &str) -> ToolFileEffect
pub fn is_file_mutating_tool(tool_name: &str) -> bool   // Write | Edit
```

`attribution.rs` 删除本地副本，改为：

```rust
crate::responsibility::types::tool_vocabulary::is_file_mutating_tool(&intent.tool_name)
```

## 3. 为什么需要新的分类而不是复用 `classify_intent_class`

`classify_intent_class` 只回答"这是 side effect 还是 agent 协调"：

| 工具 | `classify_intent_class` | `classify_file_effect` |
|---|---|---|
| `Read` | `SideEffect` | **`Read`** |
| `Write` | `SideEffect` | **`Write`** |
| `Bash` | `SideEffect` | **`None`** |

**粗分类无法回答"是否写文件"**——而根因搜索正需要这个。

## 4. 测试

`tool_vocabulary` 新增两个测试：

- `file_effect_covers_both_spellings`：`Write`/`write_file`、`Edit`/`edit_file`、
  `Read`/`read_file`、以及 `Bash`/`run_shell` → `None`；
- `only_write_and_edit_count_as_mutating`：正反两面共 11 个工具名。

**全量 1868 通过。**

## 5. 诚实边界

1. **`create_file`/`apply_patch` 是推测**：不确定这些名字是否存在于任何 agent 协议。
2. **仍未做 profile-driven 表**：`tool_vocabulary` 的文档说那是 follow-up，
   本轮只扩展了硬编码表。
3. **未枚举真实 agent 的完整工具清单**：只覆盖了实测出现的 6 个
   （`Bash`/`Read`/`Write`/`Edit`/`Glob`/`UserPrompt`）加推测的几个。
4. ~~`IntentClass` 对 snake_case 仍返回 `Unknown`~~ **已修**（§6.1），
   且端到端验证：新采集 `intent_class` 全部为 `side_effect`。
5. **端到端效果仍未验证**（ADR-0180 §8.1 已说明语料限制）。

## 6. 第 4 条是一个真实的相关缺口

`classify_intent_class("read_file")` 返回 `Unknown`，而
`IntentEvent::refresh_matching_eligibility` 用 `intent_class == SideEffect` 门控关联。

**所以用 snake_case 的 agent，其 intent 可能无法匹配到 action。**

**这与 ADR-0180 是同一个根因（工具名不归一化）的另一个后果。**

## 6.1 已修复：snake_case 工具名加入 `SIDE_EFFECT_TOOLS`

```rust
"read_file", "write_file", "edit_file", "create_file",
"apply_patch", "list_files", "run_shell",
```

**端到端验证成功**：新采集的 `benign-shell` 里 `intent_class` 分布为
**`side_effect` 4/4**——修复前这些会是 `unknown`（因为 `read_file` 等不在表里），
而 `unknown` 的 intent 无法通过 `refresh_matching_eligibility` 的门控。

**所以这些 intent 现在能匹配到 action——归因链路打通了。**

这是**唯一一个端到端验证成功的修复**（ADR-0180 的根因搜索因语料限制无法验证）。

## 7. 下一步

第 4、5 条：

1. **把 snake_case 工具名加入 `SIDE_EFFECT_TOOLS`**——让 `classify_intent_class`
   也能识别它们；
2. **评估 profile-driven 表的必要性**——那是根治方案。

第 1 条是低风险的具体改进，且与 ADR-0180 同源。

## 8. Confirmation

- 收敛到一处：§2。
- 需要新分类的理由：§3。
- 测试：§4。

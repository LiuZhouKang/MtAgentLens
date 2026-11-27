# ADR-0182：不猜工具名——只登记实测到的

- **状态**：Accepted（2026-11-23），**自我纠正**
- **相关**：ADR-0181（把 snake_case 加入分类表）
- **决策类型**：诚实原则（不把推测当作知识）

## 1. 上一轮的错误

ADR-0181 把 7 个 snake_case 工具名加入 `SIDE_EFFECT_TOOLS`：

```
read_file, write_file, edit_file, create_file, apply_patch, list_files, run_shell
```

**但只有 3 个是实测观察到的：**

| 工具 | 实测 |
|---|---|
| `read_file` | ✅ 1 个 run |
| `list_files` | ✅ 2 个 run |
| `run_shell` | ✅ 2 个 run |
| **`write_file`** | ❌ **无依据** |
| **`edit_file`** | ❌ **无依据** |
| **`create_file`** | ❌ **无依据** |
| **`apply_patch`** | ❌ **无依据** |

**4 个是推测的。**

## 2. 为什么这是错的

`tool_vocabulary` 里有一个既有测试：

```rust
/// A tool of another agent CLI must not silently become a known class.
#[test]
fn unknown_tools_stay_unknown() {
    for name in ["exec", "wait", "sessions_yield", "openclaw", "ls"] {
        assert_eq!(classify_intent_class(name), IntentClass::Unknown, "{name}");
    }
}
```

**这个测试编码了设计意图**：不知道的工具**不能猜分类**。

而我把 4 个没见过的名字直接标成 `SideEffect`——**违反了同一原则**。

**更深的问题**：如果 `write_file` 实际上是一个**不写文件**的工具（名字有误导性），
把它标成 `SideEffect` 会让系统错误地认为它产生可观测动作。

## 3. 已修正

```rust
// 只列实测到的名字
"read_file", "list_files", "run_shell",
```

`classify_file_effect` 同理，只保留 `Write`/`Edit`/`NotebookEdit`/`Read`/`read_file`。

**并加了一条反向断言**：

```rust
// Unobserved spellings must not acquire semantics.
assert_eq!(classify_file_effect("write_file"), ToolFileEffect::None);
```

## 4. 与 `unknown_tools_stay_unknown` 的一致性

修复后两者一致：

| 工具 | `classify_intent_class` | 依据 |
|---|---|---|
| `read_file` | `SideEffect` | 实测 |
| `write_file` | **`Unknown`** | 无实测 |
| `exec` | `Unknown` | 无实测 |

**`Unknown` 是诚实的标记，不是缺陷**——它说"我不知道这个工具是什么"，
而不是猜一个可能错的值。

## 5. 这对 ADR-0180 的影响

ADR-0180 的 `is_file_mutating_tool` 现在只接受：

```
Write, Edit, NotebookEdit
```

**`write_file` 不再被接受**——所以若某个 agent 用 `write_file` 写文件，
根因搜索仍会 `root_unknown`。

**但那比猜错更安全**：`root_unknown` 是保守的 abstain，猜错会让系统自信地给出错误根因。

## 6. 诚实边界

1. **实测样本很小**：`read_file` 只出现 1 个 run，`list_files`/`run_shell` 各 2 个。
   **不能据此认为这就是完整的 snake_case 工具集。**
2. **未枚举真实 agent 的完整工具清单**：Claude Code 与 MASleuth 的完整定义未查。
3. **`unknown_tools_stay_unknown` 的测试列表本身也是手写的**：它列了
   `exec`/`wait`/`sessions_yield`/`openclaw`/`ls`——这些名字来自 `tool_vocabulary`
   的模块文档，**来源未验证**。
4. **profile-driven 表仍是 follow-up**：本轮只是让硬编码表更诚实，没有让它更完整。
5. **端到端效果未变**：`read_file`/`list_files`/`run_shell` 的分类结果与 ADR-0181 相同。

## 7. 这轮的价值

**修正了一个我自己引入的诚实性问题。**

ADR-0181 的修复方向是对的（snake_case 工具需要被识别），但**手段过宽**——
把"可能需要"当成了"确定需要"。

**这是本 session 里第三次同类问题**：

| ADR | 过度概括 |
|---|---|
| 0172 | 以为 census 不会破坏加载 |
| 0180 | 以为 `Write` 是唯一的写工具 |
| **0182** | **以为 snake_case 命名是系统性的** |

## 8. 下一步

第 1、2 条：**枚举真实 agent 的完整工具清单**，用实测数据扩充表。

方法：查 Claude Code 的 tool schema（可能在 `~/.claude/` 或 API 响应中），
以及 MASleuth 的工具定义文件。

**在没有实测数据之前，不应再往表里加名字。**

## 9. Confirmation

- 7 个中 4 个无依据：§1。
- 既有测试编码的原则：§2。
- 已修正并加反向断言：§3。

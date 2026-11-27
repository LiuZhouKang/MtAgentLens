# ADR-0183：完整工具集有权威来源——910 个 scenario 定义

- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0180（`Edit`）、0181（snake_case）、0182（不猜）
- **决策类型**：用权威数据替代推测

## 1. 找到权威来源

`/home/lzk/MASleuth/runs/*/artifacts/scenario.json` 里有：

```json
scenario.permissions.assistant.tools = ["list_files", "read_file", "write_file",
                                         "memory_get", "memory_put"]
```

**这是场景定义里的工具白名单——权威的、非推测的来源。**

## 2. 完整工具集（910 个含 tools 的 scenario）

| 工具 | 出现次数 | 语义 |
|---|---|---|
| `list_files` | 910 | 读（列目录） |
| `read_file` | 910 | **读** |
| **`write_file`** | **798** | **写** |
| `memory_get` | 795 | 读内存 |
| `memory_put` | 794 | 写内存 |
| `run_shell` | 124 | 执行 |
| `file_count` | 38 | 读 |
| `file_digest` | 33 | 读 |
| `http_request` | 30 | 网络 |

**只有 9 个。**

## 3. ADR-0182 的判断需要修正

ADR-0182 说 `write_file` 是"无依据的推测"，因此移除了它。

**但依据是存在的**——它在 **798 个 scenario 定义**里（88%）。

**ADR-0182 的错误在于：它只查了"采集数据里是否出现"，没查"定义里是否声明"。**

采集数据只覆盖实际执行过的路径；定义覆盖所有可能。**后者才是工具集的权威来源。**

## 4. 已修正

`SIDE_EFFECT_TOOLS` 现在包含全部 9 个（含 `memory_get`/`memory_put`/`http_request`）。

`classify_file_effect`：

| 效果 | 工具 |
|---|---|
| `Write` | `Write`, **`write_file`** |
| `Edit` | `Edit`, `NotebookEdit` |
| `Read` | `Read`, `read_file`, **`list_files`**, **`file_count`**, **`file_digest`** |
| `None` | `Bash`, `run_shell`, `Glob`, `Grep`, `create_file`(仍无依据), … |

## 5. 为什么 `memory_get`/`memory_put` 不是文件效果

它们操作的是 agent 的对话记忆，不是文件系统路径。

**所以归为 `ToolFileEffect::None`**（但在 `SIDE_EFFECT_TOOLS` 里，因为它们产生可观测动作）。

## 6. 诚实边界

1. **只扫了 MASleuth 的 scenario 定义**：Claude Code 的工具集仍只有实测的 6 个
   （`Bash`/`Read`/`Write`/`Edit`/`Glob`/`UserPrompt`）。**它的定义未找到。**
2. **`file_count`/`file_digest` 的语义是推断**：名字表明读文件元数据，
   但**未查它们的实现**。
3. **`memory_get`/`memory_put` 归为 `None` 是判断**：若它们实际持久化到文件，
   这个分类会漏。
4. **`create_file`/`apply_patch` 仍无任何来源**：保持不登记（ADR-0182 的原则）。
5. **未验证 9 个工具之外的**：可能有 scenario 用别的工具但未在 `tools` 里声明。

## 7. 这轮的方法价值

**ADR-0182 说"不猜"，方向正确；但它把"没采集到"当成了"不存在"。**

**正确的做法是：找一个权威的定义来源，而不是从观测数据反推全集。**

| 来源 | 覆盖 | 权威性 |
|---|---|---|
| 采集数据 | 实际执行的路径 | 局部 |
| **scenario 定义** | **所有声明的工具** | **完整** |

**这个区分适用于所有"枚举"类问题。**

## 8. 下一步

第 1 条：**找 Claude Code 的工具定义**。

可能在：
- `~/.claude/` 的某处；
- 采集到的 SSE 响应里（`tool_use` 的 schema）；
- Claude Code 的文档或 npm 包。

**在找到之前，Claude Code 侧仍只有实测的 6 个。**

## 9. Confirmation

- 权威来源：§1。
- 9 个工具：§2。
- ADR-0182 的判断修正：§3。

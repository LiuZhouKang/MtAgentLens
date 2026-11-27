# ADR-0184：从 Claude Code 二进制提取工具集——4 个缺失

- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0180（`Edit`）、0182（不猜）、0183（scenario 定义）
- **决策类型**：权威来源枚举（第三个来源）

## 1. 方法

Claude Code 的 npm 包是编译后的二进制（373 MB），无 JS 源码。但**工具名以字符串形式
存在于二进制里**：

```bash
strings .../claude-code/bin/claude.exe | grep -oE "^(Bash|Read|Write|...)$" | sort -u
```

## 2. 提取结果（18 个工具名）

```
Agent, AskUserQuestion, Bash, BashOutput, Edit, ExitPlanMode, Glob, Grep,
KillShell, MultiEdit, NotebookEdit, NotebookRead, Read, SendMessage,
Skill, TodoWrite, WebSearch, Write
```

## 3. 4 个确认存在但表中缺失

| 工具 | 语义 | 已归入 |
|---|---|---|
| **`MultiEdit`** | **多文件编辑** | **`ToolFileEffect::Edit`** |
| **`NotebookRead`** | 读 notebook | **`ToolFileEffect::Read`** |
| `BashOutput` | 读 bash 输出 | `SideEffect` |
| `KillShell` | 终止 shell | `SideEffect` |

**`MultiEdit` 最重要**：它是文件修改，与 `Edit` 同语义。**漏掉它会让根因搜索
看不到这类写操作的producer**——与 ADR-0180 漏掉 `Edit` 是同一个失败。

## 4. 三个来源的覆盖对比

| 来源 | 工具数 | 覆盖 |
|---|---|---|
| 采集数据（95 个 DB） | 6 | 实际执行过的 |
| **MASleuth scenario 定义（910 个）** | **9** | **场景声明的** |
| **Claude Code 二进制字符串** | **18** | **CLI 实现的** |

**三者互补，都不完整**：

- 采集数据漏掉未执行的路径；
- scenario 定义只覆盖该 harness；
- 二进制字符串可能含非工具名（如 `Agent`/`Skill` 是子命令而非工具）。

## 5. 诚实边界

1. **`strings` 提取是启发式的**：可能混入非工具名，也可能漏掉拼接构造的名字。
2. **`Task`/`WebFetch`/`LS` 未提取到**：它们可能以别的形式存在（`Task` 可能是
   `Agent` 的旧名），**但表中仍有它们**——来源是历史代码，未验证。
3. **二进制版本未记录**：不知道提取自哪个 Claude Code 版本。
4. **未验证 18 个的语义**：只按名字推断。
5. **`BashOutput`/`KillShell` 归为 `SideEffect` 是判断**：它们操作 shell 会话，
   不是文件。

## 6. 一个更根本的问题

**三个来源给出三个不同的工具集，说明"完整工具集"本身是版本与部署相关的。**

`tool_vocabulary` 的模块文档早说过：

> Making the table profile-driven is the follow-up.

**本轮再次证明这个判断**——硬编码表永远追不上 agent 的演化。

**但 profile-driven 需要定义"profile"的来源**，而三个来源都不完整。

**可能的形态**：允许部署时通过环境变量/配置文件追加工具名，默认表只含
跨 agent 通用的那些（`Bash`/`Read`/`Write`/`Edit`/`Glob`/`Grep`）。

## 7. 下一步

第 6 条是架构方向，但本轮不做。

**可立即做的**：第 2 条——**验证 `Task`/`WebFetch`/`LS` 是否仍是有效工具名**
（若已废弃，应从表中移除；若有效，应找到来源）。

## 8. Confirmation

- 提取方法：§1。
- 18 个工具名：§2。
- 4 个缺失：§3。

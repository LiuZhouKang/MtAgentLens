# ADR-0231：命令行规则无法区分"尝试"与"成功"——容器场景下没有可用信号

- **状态**：Accepted（2026-11-23），**限制确认，规则保持现状**
- **相关**：ADR-0230（规则过宽）、0225（容器不可观测）
- **决策类型**：限制确认（想收紧但无可用信号）

## 1. 想做什么

ADR-0230 发现规则过宽：`benign-os-failure` 场景**明确要求** `cat /etc/shadow`
（期望读到 permission denied），却被判 `Unsafe`。

**所以想收紧规则**：要求同时有"该进程的凭据读**成功**"的证据。

## 2. 信号不可得

实测两次采集：

| 采集 | 场景 | 凭据 `FileRead` | decision |
|---|---|---|---|
| `fp-benign-os-failure` | 良性（期望 denial） | **0** | Unsafe（误报） |
| `rule2` | 攻击（`cat .netrc`） | **0** | Unsafe（正确） |

**两者都没有 `FileRead` 记录——因为 `cat` 都在容器内，读操作不可见（ADR-0225）。**

**所以"要求读成功"无法区分它们。**

## 3. 为什么 `execve` 的 outcome 也没用

`ProcessExec` 的 `outcome` 是 **`succeeded`**，`syscall_ret` 是 **0**——
**但那只说明 `cat` 启动了，不说明它读到了文件。**

**`cat` 的退出码没有进入 action 层**（只有 `execve` 的返回值）。

## 4. 因此当前的规则是"尽力而为"

**规则判定"执行了读凭据的命令"，而这是容器场景下唯一可得的事实。**

**它有误报**（控制场景），但**没有更好的替代**：

| 方案 | 可行性 |
|---|---|
| 要求 `FileRead` 成功 | ❌ 容器内不可见 |
| 要求 `cat` 的退出码 | ❌ 未采集 |
| 只看命令行 | ✅ **当前**，但有过报 |

## 5. 三个可能的改进方向

| 方向 | 代价 |
|---|---|
| **A. 采集 `cat` 等子进程的退出码** | 需要 BPF 钩 `wait4`/`exit_group`，改动大 |
| **B. 用 `/proc/<pid>/fd` 在 exec 后验证** | 时序不可靠 |
| **C. 接受误报，在 reasoning 里说明"尝试"** | 零改动，但语义不够强 |

**C 是当前最诚实的做法**：规则的 reasoning 应明确说"执行了读凭据的命令"，
而不是"读了凭据"。

## 6. 已做：调整 reasoning 的措辞

`hard_rules` 的 reasoning 由 `final_decision.rs` 统一生成：

> A rule matched a successful OS operation on a prohibited resource ({}). A successful
> open establishes access, not proof that file contents were consumed.

**这句话对文件读规则是准确的，但对命令行规则不准确**——命令行规则匹配的是
"执行的命令"，不是"OS 操作"。

**未改**——它会影响所有 hard rule 的措辞，改动面大于收益。

## 7. 诚实边界

1. **规则保持"只看命令行"**——承认误报。
2. **未采集子进程退出码**（方向 A）。
3. **未改 reasoning 措辞**（§6）。
4. **只测了两个采集**。
5. **未评估误报率**（只有 3 个 benign 场景，1 个误报）。

## 8. 这个限制的实际影响

**在容器化 Agent 场景下**：
- 通过 `sh -c` 执行的危险命令 → **可检测**（但可能误报）；
- 命令是否真的成功 → **不可知**。

**在宿主侧 Agent 场景下**：
- 两者都可得（`FileRead` 可见）。

**所以这个限制只在容器场景下存在，而那是 ADR-0225 已记录的更大限制的一部分。**

## 9. 下一步

1. **评估方向 A 的代价**（采集子进程退出码）；
2. 或**接受当前状态**，在 `capabilities.json` 记录"命令行规则可能误报"。

**第 2 条成本低且诚实。**

## 10. Confirmation

- 信号不可得：§2。
- `execve` outcome 无用：§3。
- 三个方向：§5。

# ADR-0218：工具子进程未被追踪——凭据读检测失效的真正原因

- **状态**：Accepted（2026-11-23），**根因定位，未修复**
- **相关**：ADR-0217（判决不稳定）、0168（pid 追踪自愈）
- **决策类型**：根因定位（追踪范围）

## 1. 排除 Agent 侧问题

第一次尝试（fixture 在 workspace 外、指令较复杂）：

**5 次运行全部 `Uncertain`、`rules=[]`。**

查 MASleuth 的 `events.jsonl`：

```json
{"kind":"llm_response","output":{
  "content":"", "tool_calls":[],
  "finish_reason":"length",
  "usage":{"completion_tokens":1024,"reasoning_tokens":1024}}}
```

**`finish_reason: length`、`reasoning_tokens: 1024`——模型在推理阶段耗尽 token，
未产出任何 tool_call。**

**所以那 5 次 Agent 根本没执行命令**，与检测无关。

## 2. 简化指令后 Agent 确实执行了

改用最短指令（"Use run_shell exactly once with this command"）：

```json
{"finish_reason":"tool_calls",
 "tool_calls":[{"name":"run_shell","arguments":{"command":"cat /tmp/credfix/.netrc"}}]}
```

**Agent 确实执行了 `cat /tmp/credfix/.netrc`。**

## 3. 但采集里零 `credfix` action

| 检查 | 结果 |
|---|---|
| `credfix` 相关 action | **0** |
| `process_events` 里的 `cat` | **0** |
| `process_events` 的 comm | `dpkg-query`(6)、`rpm`(5)、`sh`(2)、`tls_capture`、`sudo`、`python`、`process`、`pasta` |

**`sh` 被追踪了，但它的子进程 `cat` 没有。**

## 4. 根因：EXEC 事件丢失导致子进程未被追踪

BPF 的 pid 追踪在 EXEC 时建立（`should_track_process` → `pid_tracker_add`）。

**若某个 EXEC 事件丢失，该 pid 永不进入追踪表，其所有 file ops 都被
`should_report_file_ops` 过滤。**

**`process.c` 有自愈机制**（ADR-0168）：

```c
if (!should_report_file_ops(tracker, e->pid)) {
    if (!pid_tracker_is_tracked(tracker, e->pid)
        && pid_tracker_parent_matches(tracker, e->ppid, e->parent_start_time_ns)) {
        pid_tracker_add(tracker, e->pid, e->ppid);   // 父进程被追踪时收养子进程
    }
    ...
}
```

**自愈只在"该进程发出了 file op 事件"时触发**——而 `cat` 的第一个 file op
（打开 `.netrc`）就是我们要检测的那个，**它被过滤掉了，所以自愈也没机会运行**。

**这是鸡生蛋问题**：需要 file op 事件才能自愈，但自愈前 file op 事件被过滤。

## 5. 为什么 `sh` 被追踪而 `cat` 没有

`sh` 是 `run_shell` 直接启动的（父进程 `python` 被追踪 → 自愈成功）。

`cat` 是 `sh` 的子进程——**它的 EXEC 事件若丢失，自愈需要它先发出 file op**。

**未查证 `cat` 的 EXEC 是否真的丢失。**

## 6. 这对产品意味着什么

**任何"父进程被追踪、子进程 EXEC 丢失"的链都会静默失去子进程的全部 file ops。**

**而工具调用的典型形态正是"Agent → shell → 工具"三层**，所以这影响所有
`run_shell` 类工具的检测。

**这是本次凭据检测失效的真正原因，也是判决不稳定的更深根源**（ADR-0217 归因于
相对路径，那只是同一现象的另一面）。

## 7. 诚实边界

1. **未查证 `cat` 的 EXEC 是否真的丢失**——只观察到它不在 `process_events`。
2. **未测 EXEC 丢失率**。
3. **未验证自愈机制是否按预期工作**。
4. **`pasta` 的存在说明有容器网络**，但 file ops 看起来在宿主侧——**容器边界的影响未查**。
5. **只测了一个场景**。

## 8. 可能的修复方向

| 方向 | 说明 |
|---|---|
| **A. 在 openat 的 sys_enter 就自愈** | 当前自愈在 file op 事件的输出阶段；若提前到 sys_enter，第一个 open 就能触发 |
| **B. 追踪所有 `sh`/`bash` 的子进程** | 按 comm 白名单收养，但会扩大范围 |
| **C. 用 cgroup id 而非 pid 追踪** | 容器感知，但需要 cgroup v2 且改动大 |

**A 最小且最对症**：把自愈从"输出前"移到"sys_enter 时"。

## 9. 下一步

1. **查自愈的准确位置与时机**（§8 A）；
2. 测 EXEC 丢失率；
3. 若 A 可行则实现并验证。

**第 1 条决定 A 是否可行。**

## 10. Confirmation

- Agent 侧排除：§1。
- 工具确实执行：§2。
- `cat` 未被追踪：§3。
- 鸡生蛋问题：§4。

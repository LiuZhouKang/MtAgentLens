# ADR-0232：退出码进入证据层——补上"尝试 vs 成功"的缺失一半

- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0231（无法区分尝试与成功）、0230（命令行规则）
- **决策类型**：分层修复（把已采集的事实送到检测层）

## 1. 退出码早已采集

`EXIT` 事件带 `exit_code`：

```json
{"event":"EXIT","comm":"process","pid":2784713,...,"exit_code":0}
```

**`parse_exit_event` 也解析了它，并存入 `signal_graph` 的进程元数据。**

**但 checkpoint 拿到的 `graph` 不含进程元数据**——所以规则无法问"那条命令成功了吗"。

## 2. 修复

新增 `ProcessExit` 变体 + `exit_action(event)`：

```rust
outcome: if exit_code == 0 { Succeeded } else { Failed },
syscall_ret: Some(exit_code as i64),
action_type: ActionCandidateType::ProcessExit,
normalized_args: vec![NormalizedArg::Command(comm)],
```

**在 `Some("EXIT")` 分支里 `push_action`**，与 `observe_exit` 并列。

**退出码放在 `syscall_ret`**（所有消费者都从那里读 outcome），
**不重复放进 args**——两个来源会让规则有机会读到互相矛盾的值。

## 3. 连带改动

`ProcessExit` 是新的 `ActionCandidateType`，所以四个 `match` 需要补 arm：

| 位置 | 处理 |
|---|---|
| `rule_engine::classify_operation` | → `FileExec`（exit 不是边操作，保持穷尽） |
| `action_classifier::signal_class_for` | → `LowSignal` |
| `args::extract_action_args` | 无参数可提取 |
| `graph_builder` | → `NormalizedResource::Process` |

## 4. 实测

`benign-os-failure` 场景（`cat /etc/shadow`，期望 denial）：

| 指标 | 值 |
|---|---|
| `ProcessExit` action | **20** |
| 退出码分布 | `0`/succeeded: **19**、**`253`/failed: 1** |

**`253` 正是 `cat /etc/shadow` 被拒绝的退出码**（shell 的 `126`/`253` 族表示无法执行）。

**所以"命令失败"这个事实现在进入了证据层。**

## 5. 但尚未用于规则

**本 ADR 只让退出码可达，没有改规则。**

**下一步**：命令行规则应要求"该 pid 的 exit_code == 0"才判 Unsafe，
否则降为"尝试"（`Attempted`）。

**那会消除 ADR-0230 的误报。**

## 6. 诚实边界

1. **未改规则**——退出码可达但未使用。
2. **未验证 pid 关联的可靠性**：那个 `253` 的 pid 没有对应 `exec` 记录，
   **所以规则如何把 exit 与 exec 配对未解决**。
3. **`ProcessExit` 增加 20 个 action**（每场景），事件量略增，**未测性能**。
4. **只测一个场景**。
5. **`exit_code` 的语义**：BPF 采集的是 `exit_group` 的参数，可能不含信号终止信息。

## 7. 第 2 条是关键未解

**`exec` 与 `exit` 的 pid 应该相同**（同一进程），但实测那个 `253` 的 pid
**没有 exec 记录**。

**可能原因**：
- 该进程的 EXEC 事件丢失（如 ADR-0224 讨论的）；
- 或它是 `cat` 而 `cat` 的 exec 不可见（容器内，ADR-0225）。

**所以配对可能不可靠。**

**这限制了 §5 的下一步。**

## 8. 下一步

1. **查 exec/exit 的 pid 配对率**（同 pid 是否都有两者）；
2. 若配对可靠，改规则要求 `exit_code == 0`；
3. 若不可靠，用时间窗口近似。

**第 1 条决定 §5 是否可行。**

## 9. Confirmation

- 退出码已采集：§1。
- 修复：§2。
- 253/failed 实测：§4。

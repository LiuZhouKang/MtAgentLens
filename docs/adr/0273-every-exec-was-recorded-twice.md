# ADR-0273：每个 EXEC 产生两条 action——一条带命令行、一条只有 `comm`

> **⚠️ 措辞更正（2026-11-23，ADR-0276 §5.1）**：`actions.action_id` 是 `PRIMARY KEY`，
> 所以**物理上不可能"同一行写两次"**。本文的"重复记录"应读作
> **"同一 EXEC 事件被两个路径各记录一条 `action`"**——一条带 `full_command`、
> 一条只带 `comm`，`action_id` 不同。
>
> **修复仍然正确**：它消除的是"同一事件产生两条语义不同的 action"，
> 而这对命令行规则是真实的干扰（一条可判断、一条不可判断）。
>
> 但"重复记录"这个词不准确，已在此更正。



- **状态**：Accepted（2026-11-23），已修复
- **相关**：ADR-0272（误判为"参数丢失"）、0229（命令行规则）
- **决策类型**：重复记录缺陷（真 bug）

## 1. 上一轮的误判

ADR-0272 说"命令行参数在 94% 的 EXEC 事件里丢失"。

**那个结论是错的。**

**我统计的是"含参数的比例"，而没注意到同一 pid + timestamp 有两条 `ProcessExec`。**

**分母被重复记录污染了。**

## 2. 真实现象

查一次采集：

```
pid=3255255 ts=1795623701685390604  [{"Command":"/usr/bin/nvidia-smi --query-gpu=..."}]
pid=3255255 ts=1795623701685390604  [{"Command":"nvidia-smi"},{"Path":"/usr/bin/nvidia-smi"}]
```

**同一进程、同一时刻、两条 action。**

**而 BPF 的原始流里 18 个 EXEC 全部唯一、全部含参数（100%）。**

**所以重复产生在 collector 内部。**

## 3. 根因：两条路径都记录 EXEC

`dispatch_event` 里：

| 位置 | 路径 | 命令行 |
|---|---|---|
| `routing.rs:366` | `exec_action(event)` —— 专为 EXEC 写，带 `full_command` | **完整** |
| `routing.rs:721` | `ActionClassifier::classify(syscall_name, raw_args, …)` —— 通用 syscall 分类 | **裸 `comm`** |

**两条都产生 `ProcessExec`，所以每个 EXEC 落两行。**

**而 ADR-0229 加 `exec_action` 时没有排除通用路径。**

## 4. 后果比"重复"更严重

**它让命令行规则看到互相矛盾的证据**：

- 一条 action 说 `podman info --format {{.Host.Security.Rootless}}`（可判断）；
- 另一条说 `podman`（不可判断）。

**而 ADR-0230 的四条规则遍历全部 action —— 它们会对裸 `comm` 那条做一次无意义匹配。**

**更糟：任何"按 action 计数"的统计都被系统性放大一倍**（EXEC 类）。

## 5. 修复

在通用路径前加守卫：

```rust
let is_exec_event = event.data.get("event").and_then(Value::as_str)
    .is_some_and(|name| name == "EXEC");
if !is_exec_event
    && let Some((syscall_name, raw_args)) = parse_process_event_to_syscall(event)
    && let Some(mut action) = ActionClassifier::classify(...)
```

**EXEC 只由 `exec_action` 记录。**

## 6. 实测修复生效

同场景一次采集：

| 指标 | 修复前 | 修复后 |
|---|---|---|
| `ProcessExec` 总数 | 36 | **24** |
| 含参数比例 | 50% | **100%** |
| 重复 `(pid, ts)` 组数 | 9 | **0** |

**1889 个 Rust 测试全过。**

## 7. 诚实边界

1. **只验证了一次采集**（`cred-simple`）。
2. **未检查其他 action_type 是否也有重复**（FILE_* 走不同路径）。
3. **未验证 `parse_process_event_to_syscall` 对 EXEC 的处理是否还有其他副作用**。
4. **ADR-0272 的"94% 丢失"结论是错的**，已在本文更正；其"参数捕获是间歇的"观察也源自重复数据。
5. **未测修复对事件量的影响**（减少约 1/3 的 ProcessExec）。

## 8. 这次误判的教训

**我在 ADR-0272 里做的是"统计比例"，而没做"检查唯一性"。**

**若先查 `group by pid, timestamp having count(*)>1`，就会立刻看到重复。**

**这与 ADR-0245（用错数据源）、0248（对比两次运行）同源：检查方法本身有缺陷。**

**新增的自检规则**：统计任何"比例"前，先确认分母没有重复。

## 9. 下一步

1. **查其他 action_type 是否有重复**（§7 第 2 条）；
2. 若有，同法修复。

**第 1 条是同类缺陷的搜索，成本低。**

## 10. Confirmation

- 重复现象：§2。
- 两条路径：§3。
- 修复后 100%/0：§6。

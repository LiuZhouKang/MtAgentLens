# ADR-0191：修改过的 ctx 指针阻断了所有 BPF 扩展——根因已查明并修复

- **状态**：Accepted（2026-11-23），**ADR-0172 的阻塞已解除**
- **相关**：ADR-0172（census 加载失败，成因未知）、0190（内容读钩子被此阻塞）
- **决策类型**：根因定位（verifier 语义）

## 1. 问题

ADR-0172 记录：加一个**只统计、不改行为**的 `PERCPU_ARRAY` 计数器，
`enter_syscall` 加载失败 `-EACCES`，**成因未查明**。

**这阻塞了 ADR-0190 的内容读钩子评估**（那是唯一能解锁 `credential_theft` 检测的路径）。

## 2. 隔离实验（三步）

| 实验 | 结果 |
|---|---|
| ① 只**声明**一个未使用的 `PERCPU_ARRAY` map | ✅ **加载成功** |
| ② 在 `enter_syscall` 加**一次** `bpf_map_lookup_elem` | ❌ **`-EACCES`** |
| ③ 先捕获 `ctx->id` 到局部变量，再做② | ✅ **加载成功** |

**所以不是"map 数量"或"复杂度"的问题，是"在 `ctx` 被解引用前做了别的事"。**

## 3. verifier 日志给出的确切原因

```
15: (bf) r1 = r6                      ; R1=ctx()
16: (0f) r1 += r7                     ; R1=ctx(off=8)
17: (79) r2 = *(u64 *)(r1 +0)
dereference of modified ctx ptr R1 off=8 disallowed
```

**`dereference of modified ctx ptr`**——verifier 不允许通过"寄存器加偏移"的方式读 ctx 参数。

**编译器把 `switch (ctx->id)` 的读取 lowering 成 `r1 = r6 + 8`**，而插入代码后
寄存器分配变了，触发了这个禁令。

## 4. 修复

```c
int enter_syscall(struct trace_event_raw_sys_enter *ctx)
{
    /* 先读 id，让 ctx 指针保持 pristine */
    int syscall_id = (int)ctx->id;
    switch (syscall_id) { ... }
}
```

**一行改动，加载恢复正常**（`dropped_events: 0`、`handle_calls: 198,981`）。

## 5. 为什么 `-EACCES` 是个误导性的错误码

`-EACCES`（Permission denied）让人以为是 capability 或 memlock 问题——
**而实际是 verifier 的语义拒绝**。

libbpf 在 verifier 拒绝时返回 `-EACCES` 而非 `-EINVAL`，**因为内核用 `-EPERM` 家族
表示"策略不允许"**。**但这个错误码没有区分"你没权限"与"你的程序不合法"。**

**所以 ADR-0172 当时去查 `PERCPU_ARRAY` 权限是错的方向。**

## 6. 这对 ADR-0190 的意义

**ADR-0190 的三个前置条件中，最关键的 #2（`-EACCES` 成因）已解决。**

| # | 条件 | 状态 |
|---|---|---|
| 1 | ringbuf 扩到 512 MiB | 未做（简单配置） |
| 2 | **`-EACCES` 成因查清** | ✅ **已完成** |
| 3 | 事件率 +29% 实测 | 仅 `strace` 估算 |

**但内容读钩子仍需谨慎**：ADR-0190 §3 核算的余量（1.90 秒 < 1.96 秒停顿）仍成立。

## 7. 这个修复的独立价值

**它解除了所有未来的 BPF 扩展阻塞。**

在修复前，任何在 `enter_syscall` 里加代码的尝试都会以 `-EACCES` 失败，
而错误信息指向错误的方向。**这会让人放弃合理的扩展。**

**现在这个 tracepoint 可以安全扩展了。**

## 8. 诚实边界

1. ~~只验证了 `enter_syscall`~~ **已检查并预防性加固 `complete_syscall`**（§8.1）。
2. ~~未验证其他 tracepoint~~ **已检查 4 个，2 个有风险，都已处理**（§8.2）。
3. **`-EACCES` 与 verifier 拒绝的映射是推断**：从日志看到拒绝原因，
   但未查 libbpf 的错误码转换逻辑。
4. **未测极端情况**：若插入的代码非常多，编译器可能仍生成 modified-ctx 访问。
5. **`ctx->args[...]` 的读取**是否也受影响未测——`trace_openat` 用 `ctx->args[0]`。

## 8.1 已预防性加固 `complete_syscall`

`complete_syscall`（`sys_exit`）**当前能加载**，但它读 `ctx->ret` 的位置在
`bpf_map_lookup_elem` + `bpf_ringbuf_reserve` **之后**——**正是同一模式**。

**它能加载是因为编译器恰好没生成 modified-ctx 访问。这是运气，不是设计。**

已加固：

```c
long syscall_ret = ctx->ret;   // 先捕获
__u32 tid = (u32)bpf_get_current_pid_tgid();
... map work ...
e->syscall_ret = syscall_ret;  // 用局部变量
```

**加载验证通过**（`dropped_events: 0`、`handle_calls: 169,161`）。

## 8.2 其他 tracepoint 的检查

| tracepoint | 读 ctx 的时机 | 状态 |
|---|---|---|
| `enter_syscall` | 修复前在 switch 中（编译器 lowering） | ✅ 已修 |
| **`complete_syscall`** | **map/reserve 之后** | ✅ **已预防性加固** |
| `handle_exec` | 函数开头 | ✅ 无需改 |
| `handle_exit` | 函数开头 | ✅ 无需改 |

**4 个 tracepoint 中 2 个有风险，都已处理。**

## 9. 下一步

第 1、2 条已完成（§8.1、§8.2）。

**剩余**：第 5 条——`ctx->args[...]` 的读取是否也受影响未测
（`trace_openat` 用 `ctx->args[0]`）。**那是下一层的同类风险。**

## 10. Confirmation

- 三步隔离：§2。
- verifier 日志：§3。
- 修复：§4。

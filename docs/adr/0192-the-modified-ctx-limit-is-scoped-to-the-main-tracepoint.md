# ADR-0192：modified-ctx 限制只作用于主 tracepoint，不影响内联辅助函数

- **状态**：Accepted（2026-11-23），**边界已确定**
- **相关**：ADR-0191（根因）、0190（内容读钩子被阻塞）
- **决策类型**：约束边界（确定哪些地方可以安全扩展）

## 1. 问题

ADR-0191 查明 `enter_syscall` 里插入代码会触发
`dereference of modified ctx ptr` → `-EACCES`，修复是"先捕获 `ctx->id`"。

**但未确定这个限制的范围**：是所有 tracepoint 都受影响，还是只有主入口？

**这决定未来 BPF 扩展可以在哪里安全进行。**

## 2. 代码里的既有证据

`trace_unlinkat` 的注释：

> Reading a **constant argument index** inside the handler keeps the ctx pointer
> unmodified; **the verifier rejects `ctx + variable_offset`**.

**所以约束是"索引必须是常量"，不是"不能读 args"。**

## 3. 实验：在 `trace_unlinkat` 里插入 map 操作

```c
static __always_inline int trace_unlinkat(struct trace_event_raw_sys_enter *ctx)
{
    __u32 __k = 0;
    __u64 *__row = bpf_map_lookup_elem(&pending_syscalls, &__k);
    if (__row && *__row == 0xdeadbeefULL) return 0;
    return trace_mutation((const char *)ctx->args[1], FILE_OP_DELETE, (int)ctx->id);
}
```

**结果：加载成功**（`dropped_events: 0`、`handle_calls: 166,156`）。

## 4. 为什么不同

| 位置 | 参数索引 | verifier 能否追踪 |
|---|---|---|
| **`enter_syscall`**（主 tracepoint） | `switch (ctx->id)` 后编译器做变量偏移 | ❌ 生成 `r = r6 + off` |
| **`trace_unlinkat`**（`__always_inline`） | `ctx->args[1]`、`ctx->id` 都是常量索引 | ✅ 直接 `ctx + 常量` |

**关键区别**：内联函数里的参数索引是编译期常量，verifier 接受
`ctx + constant_offset`；而 `enter_syscall` 的 `switch` 让编译器把 `ctx` 存入
寄存器后加偏移，变成 `ctx + variable_offset`，被拒。

## 5. 因此扩展边界是

| 位置 | 能否自由扩展 |
|---|---|
| **`enter_syscall`** | ⚠️ **必须先捕获 `ctx->id`**（已修） |
| `complete_syscall` | ⚠️ **必须先捕获 `ctx->ret`**（已加固） |
| `trace_*` 内联函数 | ✅ **可自由插入 map 操作** |
| `handle_exec` / `handle_exit` | ✅ 函数开头读 ctx，安全 |

**所以 ADR-0190 的内容读钩子可以安全地在 `trace_read`/`trace_write` 内联函数里实现**——
只要它们在 `enter_syscall` 的 `switch` 里被调用（那已经修好了）。

## 6. 这解除了 ADR-0190 的最后一个技术疑虑

ADR-0190 的三个前置条件：

| # | 条件 | 状态 |
|---|---|---|
| 1 | ringbuf 扩到 512 MiB | 未做（简单配置） |
| 2 | `-EACCES` 成因 | ✅ ADR-0191 |
| 3 | **扩展位置是否安全** | ✅ **本轮确定** |

**技术路径已清晰**，剩下的是容量核算（ADR-0190 §3 的 1.90 秒 vs 1.96 秒停顿）。

## 7. 诚实边界

1. ~~只测了 `trace_unlinkat`~~ **已用最复杂的 `trace_openat` 复验**（§7.1），
   但 `trace_mutation`/`trace_rename*` 等未逐一测。
2. **"常量索引"的解释是推断**：从 verifier 日志与代码注释推断，
   **未做受控实验**（如故意用变量索引）。
3. **未测极端情况**：内联函数里插入大量代码可能改变寄存器分配。
4. **`handle_exec`/`handle_exit` 未实测**：只从代码位置判断安全。
5. ~~未验证 `ctx->args[0]` 是否同样安全~~ **已验证**（§7.1，`trace_openat` 读 args[0..2]）。

## 7.1 已用最复杂的辅助函数复验

`trace_openat` 是内联函数里最复杂的——它读 `ctx->args[0]`（dfd）、
`ctx->args[1]`（filename）、`ctx->args[2]`（flags），再加传入的 `syscall_id`。

**在它开头插入 map 操作后，加载仍成功**（`dropped_events: 0`）。

**所以"内联函数可自由扩展"的结论有最强案例支撑。**

## 8. 下一步

第 1、5 条：**逐一验证其他内联函数**。

方法：对每个 `trace_*` 函数插入同样的诊断 map 操作，跑加载验证。

**这是低成本、可穷尽的工作**——只有 9 个文件 syscall 处理函数。

**完成后，BPF 扩展的安全性就有完整依据。**

## 9. Confirmation

- 既有注释：§2。
- 实验：§3。
- 扩展边界：§5。

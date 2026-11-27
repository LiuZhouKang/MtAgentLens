# ADR-0125：fd→path 映射是采集内容读写的先决条件（**已被 ADR-0126 回退**）

> **⚠️ 已回退（2026-11-23，ADR-0126）**：这个映射在 5 次采集中让 **4 次丢包**
> （0 / 4,574 / 7,122 / 22,044 / 19,955）。`bpf_map_update_elem` 在每次 open 时执行，
> 而 open 是最频繁的文件 syscall（20 个 run 共 190,328 次）。已移除。
> 本文保留作为"为什么需要它、以及为什么当前不可行"的记录。

- **状态**：Accepted（2026-11-23），**先决基础设施已实现**；read/write 钩子待加
- **相关**：ADR-0124（缺口与可行性测量）
- **决策类型**：先修先决条件（把"缺基础设施"与"缺功能"分开）

## 1. 为什么不能直接加 read 钩子

`read(2)` 的参数是**文件描述符**，不是路径：

```c
ssize_t read(int fd, void *buf, size_t count);
```

要回答"Agent 读了哪个文件"，必须知道 `fd → path`。而探针**从不保存这个映射**：
`trace_openat` 把 `ctx->ret` 写进事件的 `file_op.fd` 字段就结束了。

所以加 read 钩子前，必须先有 fd→path 映射。**这是先决条件，不是可选项。**

## 2. 实现

新增 BPF hash map：

```c
struct {
    __uint(type, BPF_MAP_TYPE_LRU_HASH);
    __uint(max_entries, 8192);
    __type(key, __u64);      /* (pid << 32) | fd */
    __type(value, char[MAX_FILENAME_LEN]);
} fd_path SEC(".maps");
```

**key 必须包含 pid**：fd 号是进程局部的，pid 100 的 fd 3 与 pid 200 的 fd 3 是
不同文件。只用 fd 会串味。

在 `sys_exit_openat` 处（`ctx->ret >= 0` 时）写入。用 `LRU_HASH` 而非普通
`HASH`：fd 数量不可控，LRU 让满时自动淘汰最旧的，不需要在用户态维护回收。

## 3. 为什么先做这个而不是一次做完

ADR-0124 已确认 read+pread 是 openat 的 45%——**频率不是阻碍**。真正的成本在
"为每个 read 事件找到路径"，而这一步需要新 map + 新写入点 + verifier 验证。

把它单独做成一个 ADR：

- 改动小、可独立验证（map 存在、被写入）；
- **不改变任何现有事件流**（纯新增 map，不产生新事件）；
- 为后续 read/write 钩子提供地基，且如果后续测量发现钩子开销不可接受，
  这个 map 也可以留着（未来 mmap 分析同样需要）。

## 4. 诚实边界

1. **map 有容量上限（8192）**：一个高 fd 数的进程（如构建系统）可能被 LRU 淘汰，
   导致某些 read 无法归属。**未测量淘汰率。**
2. **未处理 `dup`/`dup2`/`fcntl(F_DUPFD)`**：复制 fd 后新 fd 没有映射。
   这是已知缺口，**本轮不做**。
3. **未处理 `close`**：fd 关闭后映射仍留着，可能被后续复用的同号 fd 误用。
   LRU 会缓解但不会消除。
4. **未加 read/write 钩子**：本 ADR 只做地基。
5. **`MAX_FILENAME_LEN` 的 value 大小**：每个条目 ~256 字节 × 8192 ≈ 2 MiB 内核内存，
   **未评估对低内存环境的影响**。

## 5. 下一步

地基完成后，加 `read`/`write` 钩子的成本变得可控：

- `sys_enter_read`：查 map 得路径，`sys_exit_read` 取返回值（字节数）；
- 只捕获字节数 + 路径，不捕获内容（避免隐私与体积问题）；
- 测量事件增量与 verifier 开销。

**若事件增量超过 45% 的预期，说明有重复计数，需要复查。**

## 6. Confirmation

- map 定义与写入点：§2。
- 先决条件的论证：§1。

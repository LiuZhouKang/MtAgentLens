# ADR-0124：内容读写未被采集——分层错位的第五次出现，但改动大

- **状态**：Accepted（2026-11-23），**缺陷确认，修复未做**
- **相关**：ADR-0121（第四次同模式）、`docs/capabilities.json` 首条局限
- **决策类型**：能力缺口评估（诚实标注，不轻率动手）

## 1. 数据

20 个冻结 run 的 action 类型统计：

| action 类型 | 数量 |
|---|---|
| `FileOpen` | **190,328** |
| `ProcessExec` | 1,993 |
| `FileDelete` | 1,037 |
| **`FileRead`** | **367** |
| `NetworkConnect` | 343 |
| `FileRename` | 301 |
| `FileOverwrite` | 16 |
| `FileWrite` | 10 |

**`FileRead` : `FileOpen` = 1 : 518。**

## 2. 根因：BPF 侧没有 read/write 钩子

`process.bpf.c` 的 `sys_enter` 只处理 9 个文件 syscall：

```
__NR_open, __NR_openat, __NR_rename, __NR_renameat, __NR_renameat2,
__NR_rmdir, __NR_truncate, __NR_unlink, __NR_unlinkat
```

**没有 `read`、`pread64`、`write`、`pwrite64`。**

而分析层的 `action_classifier.rs:62` **已经支持**：

```rust
"read" | "pread64" | "preadv" | "readv" => Some(ActionCandidateType::FileRead),
"write" | "pwrite64" | "pwritev" | "writev" => Some(ActionCandidateType::FileWrite),
```

**这是"同一语义两处实现、只做了一处"的第五次**（前四次：ADR-0052/0053 凭证、
0087 根因候选、0090 intent 级 PBC、0121 重放边过滤）。

## 3. 为什么这重要

"打开了凭据文件"与"读取了凭据内容"是**不同的事实**：

- 前者可能只是 `stat`/`open` 探测；
- 后者才是**实际窃取**。

当前系统只能观测前者。对"凭据窃取"这类攻击，**最关键的证据缺失**。

同样，"以写模式打开"（已捕获 `FileOverwrite` 16 个）与"实际写入 5 MB 数据"
（未捕获）也是不同事实——后者才是勒索软件/后门植入的确凿信号。

## 4. 为什么本轮不做

修复需要：

1. 在 `sys_enter`/`sys_exit` 增加 `read`/`write` 系列（6+ 个 syscall）；
2. **新建 fd→path 的 BPF map**（当前只在 open 事件里记 fd，没有持久映射）；
3. 处理 `read` 的缓冲区指针（`sys_enter` 时 buffer 未填充，需 `sys_exit` 取）；
4. 决定是否捕获内容（隐私/体积问题）还是只捕获字节数；
5. eBPF verifier 复杂度校验 + 真实加载验证；
6. 性能影响评估（`read`/`write` 是最高频 syscall，钩子会显著增加开销）。

**这不是一个 ADR 能安全完成的改动**，且第 6 点有真实风险：给最高频 syscall 加钩子
可能把丢包问题（ADR-0122 刚修好）重新引入。

## 5. 一个更便宜的部分改进

**只捕获字节数，不捕获内容**：

- `sys_exit_read` 的返回值就是读到的字节数；
- `sys_exit_write` 同理；
- 不需要 fd→path 映射（可以只报"某 fd 读了 N 字节"），但那样归因价值有限；
- 若要路径，仍需 fd→path 映射。

**代价低于捕获内容，但仍需改 BPF + 验证 verifier。**

## 6. 诚实边界

1. **未验证 367 个 `FileRead` 的来源**：可能来自 WAM 或 stdio 路径，不是 process probe。
2. **未测钩子的性能影响**：`read`/`write` 频率远高于 `open`，开销可能不可接受。
3. **未评估隐私影响**：捕获内容会记录文件数据（凭据、源码），
   `docs/security/threat-model.md` 需要更新。
4. **`FileOverwrite` 16 个的语义未确认**：它来自 `flags` 判定，不是实际写入。
5. **未查其他采集器**（`stdiocap`）是否已覆盖部分读写。

## 6.1 可行性测量：读写 syscall 只占 open 的 45%

用 `strace -c` 测一个典型 Agent 负载（200 次 `cat /proc/version`）：

| syscall | calls |
|---|---|
| `openat` | 2,223 |
| **`read` + `pread64`** | **1,009（45%）** |
| `mmap` | 2,023 |
| `close` | 1,414 |

**结论：加 read/write 钩子会让事件量增加约 45%，不是数量级差异。**

这比预期乐观——ADR-0122 修好丢包后 ringbuf 有余量。

但 `mmap` 有 2,023 次（比 open 还多）：**内存映射读也是读取内容**，而它完全不产生
`read` syscall。所以即使加了 read/write 钩子，**仍会漏掉 mmap 读取**。

## 7. 结论与优先级

**这是确凿的核心能力缺口**，但：

- 改动跨 eBPF + verifier 验证 + 性能评估；
- 有把刚修好的丢包问题重新引入的风险；
- 需要先做**钩子开销的可行性测量**，而不是直接实现。

**按目标判定标准 (2)「优先修结构性缺陷，避免补丁式堆叠」，本轮不动手是正确的。**

下一步应该是：**先测"给 read/write 加钩子"的开销**——如果单事件开销增加超过 10%，
这条路不可行，需要换方案（例如只采样、或只在敏感路径上钩）。

## 8. Confirmation

- action 类型统计：§1。
- syscall 覆盖：§2 的列表与分类器源码。
- 分层错位第五次：§2。

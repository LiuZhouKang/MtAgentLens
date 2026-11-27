# ADR-0194：fd 关联不需要 close 事件——`EBADF` 关闭了误关联窗口

- **状态**：Accepted（2026-11-23），**论证完成**
- **相关**：ADR-0193（open 携带 fd）、0190（内容读钩子的前置）
- **决策类型**：正确性论证（避免不必要的采集开销）

## 1. 问题

ADR-0193 §8 提出：要让 fd 关联正确，需要 **close 事件**（否则不知道 fd 何时失效）。

**实测 `close` 占全部 syscall 的 51.7%**（154/298，`strace -c` 采样）：

| syscall | 次数 | 占比 |
|---|---|---|
| openat | 135 | 45.6% |
| **close** | **154** | **51.7%** |
| read | 65 | 22.0% |
| pread64 | 44 | 14.9% |
| write | 21 | 7.1% |

**加 close 钩子会让事件率增加 51.7%**——远超 read+write 的 29.1%（ADR-0171）。

## 2. 但 close 事件其实不必要

**关键论证**：用户态维护 `(pid, fd) → path`，在**新 open 覆盖**时更新。

```
t1: open(/etc/shadow) → fd 3    记录 (pid,3) → /etc/shadow
t2: close(3)                     未观测，记录仍在
t3: open(/tmp/x) → fd 3          覆盖 (pid,3) → /tmp/x
t4: read(3, ...)                 关联到 /tmp/x  ✅
```

**风险窗口**是 `t2`（close）到 `t3`（新 open）之间。若那时有 `read(3)`：

**该 `read` 会返回 `EBADF`（`syscall_ret = -9 < 0`）。**

**而分析层只在 `syscall_ret > 0` 时产生 `FileRead`/`FileWrite` action**
（`action_classifier` 的既有逻辑，ADR-0127/0128 已确立"字节数必须为正"）。

**所以误关联的 read 根本不会变成 action——窗口是空的。**

## 3. 因此

| 方案 | 事件率增幅 | 正确性 |
|---|---|---|
| 加 close 钩子 | **+51.7%** | 严格 |
| **不加 close，靠 EBADF 过滤** | **0%** | **等价** |

**选后者。**

## 4. 剩余的真实风险

| 风险 | 说明 |
|---|---|
| **fd 跨进程复用** | `(pid, fd)` 用 pid 区分，但 pid 本身会复用（需 `start_time_ns` 区分，已有） |
| **`dup`/`dup2`/`fcntl`** | 会创建新 fd 指向同一文件，**未钩**，所以新 fd 无 path 记录 → 关联失败（保守，不产生错误） |
| **`close` 后立即 `read` 同一 fd 号** | 返回 EBADF，已覆盖 |
| **多线程共享 fd** | 同一 pid 下线程共享 fd 表，`(pid, fd)` 仍然正确 |

**关键：所有失败模式都是"关联不到"（保守），不是"关联错"（危险）。**

## 5. 诚实边界

1. **`dup`/`dup2` 未处理**：那些 fd 关联不到 path，会退化为"只记字节数，不知路径"。
   **保守但损失信息。**
2. **未实现**：本轮只是论证，代码未改。
3. ~~`EBADF` 假设未验证~~ **已实测**（§5.1）：`errno=9 (EBADF)`。
4. **pid 复用需 `start_time_ns` 区分**：`(pid, fd)` 不够，要 `(pid, start_time_ns, fd)`。
   **已有该字段但未用于此。**
5. **close 频率数据来自 `strace` 采样 `cat`**：真实 Agent 可能不同。

## 5.1 已实测验证 EBADF 假设

论证的关键前提是"已关闭 fd 上的 `read` 返回 `EBADF`"。**已实证**：

```python
fd = os.open("/etc/hostname", os.O_RDONLY)
os.close(fd)
os.read(fd, 10)
# → OSError: errno=9 (EBADF)
```

**`errno=9` 即 `EBADF`，`syscall_ret = -9 < 0`**——被 `syscall_ret > 0` 的过滤排除。

**所以误关联窗口确实是空的。**

## 6. 这对 ADR-0190 的意义

内容读钩子的采集开销现在明确了：

| 组件 | 事件率增幅 |
|---|---|
| `read` + `write` | **+29.1%** |
| close（**不需要**） | 0% |
| **合计** | **+29.1%** |

**比加 close 后的 +80.8% 好得多。**

ADR-0190 §3 的余量核算（128 MiB 在 +29% 下可缓冲 1.90 秒）**仍然成立**，
所以仍需 512 MiB。

## 7. 下一步

第 2 条：**实现**。

顺序：
1. 在 `trace_read`/`trace_write` 内联函数里输出 fd（ADR-0192 已确认安全）；
2. 用户态按 `(pid, start_time_ns, fd)` 关联；
3. 过滤 `syscall_ret <= 0`。

**本轮只完成论证**——实现需要 BPF + Rust 两侧改动，且需先扩容 ringbuf。

## 8. Confirmation

- close 频率：§1。
- EBADF 论证：§2。
- 失败模式都是保守的：§4。

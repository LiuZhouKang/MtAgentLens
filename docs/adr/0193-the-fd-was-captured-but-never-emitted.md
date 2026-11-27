# ADR-0193：fd 被采集但从未输出——且头文件改动不触发重编

- **状态**：Accepted（2026-11-23），**两个缺陷已修**
- **相关**：ADR-0125（fd→path map 失败）、0190（内容读钩子的前置）、0192（扩展边界）
- **决策类型**：分层错位 + 构建系统缺陷

## 1. 缺陷一：fd 采集了但没输出

`process.bpf.c:423` 在 open 成功时记录描述符：

```c
if (e->type == EVENT_TYPE_FILE_OPERATION && e->file_op.op == FILE_OP_OPEN)
    e->file_op.fd = syscall_ret >= 0 ? syscall_ret : -1;
```

**但 `process_json.h` 的序列化不输出它**：

```c
printf("\"flags\":%d", e->file_op.flags);   // 有 flags
// 没有 fd
```

**所以 fd 在事件流里完全丢失。**

## 2. 为什么这重要

ADR-0125 尝试在 BPF 里建 fd→path map，**4/5 次采集丢包**——因为每次 open 都写 map。

**但若 open 事件携带 fd，read/write 事件也携带 fd，用户态就能按 (pid, fd) 关联**
——**完全不需要内核态 map**。

**fd 被采集却未输出，正是这条路走不通的原因。**

## 3. 缺陷二：头文件改动不触发重编

`bpftools/Makefile:212`：

```make
$(OUTPUT)/$(1).o: $(1)/$(1).c $(wildcard $(1)/$(1).h include/*.h) ...
```

**`$(1)/$(1).h` 只匹配 `process/process.h`，不匹配 `process/process_json.h`。**

**所以改 `process_json.h` 不会重建 loader——改动静默丢失。**

本轮实测：改完后 `bin/process` 时间戳仍是旧值，`strings` 里找不到新格式串。

**已修**：`$(wildcard $(1)/*.h include/*.h)`。

## 4. 实测验证

修复后：

```
CC       .output/process.o      ← 重编被触发
```

事件输出：

```json
{"event":"FILE_OPEN","filepath":"/dev/null","flags":577,"fd":3,...,"syscall_ret":3}
```

**`fd: 3` 与 `syscall_ret: 3` 一致**——正确。

## 5. 对 ADR-0190 的意义

内容读钩子的技术路径现在**完整清晰**：

| 步骤 | 状态 |
|---|---|
| BPF 能安全扩展 | ✅ ADR-0191/0192 |
| **open 事件携带 fd** | ✅ **本轮** |
| read/write 事件携带 fd | 待实现（同一模式） |
| 用户态 (pid, fd) 关联 | 待实现 |
| **不需要内核态 fd→path map** | ✅ **关键** |

**避开了 ADR-0125 失败的原因。**

## 6. 诚实边界

1. **未实现 read/write 事件**：本轮只让 open 携带 fd，那是关联的一端。
2. **fd 复用问题未解决**：同一 pid 的 fd 会被 close 后复用，用户态关联需处理。
3. **`close` 事件未输出**：无法知道 fd 何时失效。
4. **未测 fd 在事件中的额外体积影响**：每事件多约 10 字节，**未评估**。
5. **`process_json.h` 是否还有其他未输出的字段未审计**。

## 7. 第 2、3 条是关联正确性的前提

fd 关联若不处理复用与 close，会产生**错误的关联**——比不关联更糟。

**正确做法**：用户态维护 `(pid, fd) → (path, open_time)`，在 close 事件或新 open 覆盖时失效。

**但 close 事件当前不输出。**

## 8. 下一步

第 1、3 条：

1. **让 read/write 事件携带 fd**（同一模式，`trace_read`/`trace_write` 内联函数）；
2. **让 close 事件携带 fd**（否则关联无法失效）。

**在 3 完成前，fd 关联是不安全的。**

## 9. Confirmation

- 采集了但没输出：§1。
- 构建系统缺陷：§3。
- 实测 `fd: 3`：§4。

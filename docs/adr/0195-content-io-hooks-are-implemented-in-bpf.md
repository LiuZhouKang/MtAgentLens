# ADR-0195：内容读写钩子已在 BPF 侧实现——`FileRead : FileOpen` 从 1:518 起解

- **状态**：Accepted（2026-11-23），**BPF 侧完成，Rust 侧待接线**
- **相关**：ADR-0124（缺口）、0190（评估）、0191/0192（扩展边界）、0193（fd 输出）、0194（无需 close）
- **决策类型**：能力实现（项目最大能力缺口的第一步）

## 1. 改动

| 项 | 内容 |
|---|---|
| ringbuf | 128 MiB → **512 MiB**（ADR-0190 核算的余量要求） |
| `file_op_kind` | 加 `FILE_OP_READ = 4`、`FILE_OP_WRITE = 5` |
| 新函数 | `trace_io(ctx, syscall_id, op)` —— 只记 fd 与字节数，无 path |
| `sys_enter` 分支 | `read`/`pread64` → READ，`write`/`pwrite64` → WRITE |
| `file_op_event_name` | 加 `FILE_READ`/`FILE_WRITE` |
| 主循环过滤 | `is_open` 检查改为"非 open 且非 READ/WRITE 才丢弃" |

**设计要点**：事件不携带 path（`filepath: ""`），因为 fd 是身份，用户态按
`(pid, start_time_ns, fd)` 从 open 事件解析路径（ADR-0193/0194）。

## 2. 实测：钩子工作

```json
{"event":"FILE_READ","comm":"cat","pid":1898477,"filepath":"","fd":3,
 "start_time_ns":62127254029689,...,"outcome":"succeeded","syscall_ret":832}
```

**`fd: 3` + `syscall_ret: 832`（字节数）** —— 正是内容读采集需要的两个事实。

## 3. 事件率代价（实测，非估算）

| 指标 | 加钩子前 | 加钩子后 | 变化 |
|---|---|---|---|
| `handle_calls`（同 20s 采集） | 170,548 | **324,902** | **+90%** |
| 100 ms 峰值 | 17,830/s | **55,540/s** | **+211%** |
| `dropped_events` | 0 | **0** | 无丢包 |

**增幅 +90%，远超 ADR-0171 估算的 +29%。**

**原因**：ADR-0171 的 29.1% 来自 `strace -c` 采样 `cat`——而真实负载里
`read`/`write` 占比高得多。**这是"用简单命令估算真实负载"的又一次教训。**

**但 512 MiB 下仍零丢包**：55,540/s 峰值下 512 MiB 可缓冲约 6.5 秒
（`512 MiB / 700 B ≈ 767k events / 55,540 ≈ 13.8 秒`，保守按 2 倍事件尺寸算约 6.9 秒）。

## 4. Rust 侧尚未接线

`file_access_audit.rs` 不认识 `FILE_READ`/`FILE_WRITE`，所以事件被采集但**不产生
`FileRead`/`FileWrite` action**。

**所以 `FileRead : FileOpen = 1 : 518` 的改善尚未生效**——需要 Rust 侧：

1. 识别新事件类型；
2. 维护 `(pid, start_time_ns, fd) → path`；
3. 按 `syscall_ret > 0` 产生 action（ADR-0194 的 EBADF 论证）。

## 5. 诚实边界

1. **Rust 侧未接线**：缺口仍在，只是 BPF 侧已就绪。
2. **事件率 +90% 的影响未全量评估**：只测了一次 20 秒采集。
3. **未测长时间运行的稳定性**：512 MiB 常驻内存的长期影响未知。
4. **`pread64`/`pwrite64` 的 fd 参数位置未验证**：`pread64(fd, buf, count, offset)` 的
   fd 是 `args[0]`，与 `read` 相同——**但未实测**。
5. **未测 `readv`/`writev`**：它们用 `iovec` 数组，字节数是返回值之和，**未钩**。
6. **`filepath: ""` 可能影响既有消费者**：`file_access_audit` 按 `filepath` 分类，
   空路径可能被误判。**未查。**

## 6. 第 6 条是一个真实风险

既有代码按 `filepath` 做策略判定（`is_sensitive_path`、`is_pseudo_filesystem_path`）。

**空 `filepath` 的事件进入既有路径可能产生错误行为**——例如被当作"根路径"或触发误判。

**Rust 侧接线时必须显式处理空 path**，不能让它落到既有逻辑里。

## 7. 下一步

**Rust 侧接线**（顺序）：

1. `file_access_audit` 识别 `FILE_READ`/`FILE_WRITE`，**显式跳过空 path**；
2. 新增 fd→path 关联器（`(pid, start_time_ns, fd)`）；
3. 产生 `FileRead`/`FileWrite` action，过滤 `syscall_ret <= 0`；
4. 用真实采集验证 `FileRead : FileOpen` 比例改善。

**第 4 步是本轮工作的真正验证**——若比例仍接近 1:518，说明接线有误。

## 8. Confirmation

- 改动清单：§1。
- `FILE_READ` 实测：§2。
- 事件率 +90%：§3。

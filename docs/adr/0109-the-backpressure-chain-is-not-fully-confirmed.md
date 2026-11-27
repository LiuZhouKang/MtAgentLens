# ADR-0109：背压链已确认到"Observer 导致丢包"，但中间机制未确认

- **状态**：Accepted（2026-11-23），**部分结论**；不要基于未确认的机制做修复
- **相关**：ADR-0108（Observer 丢 27,278 事件）
- **决策类型**：诊断边界的诚实划定

## 1. 已确认的事实

ADR-0108 用 A/B 证明：

| 配置 | Process `lost` | `capture_quality.status` |
|---|---|---|
| Observer ON | **27,278** | `degraded` |
| Observer OFF | **0** | `healthy` |

**Observer 是丢包的必要条件。** 这部分是实测，不是推断。

## 2. 未确认的部分：中间机制

我尝试沿链条回溯，逐环节排除了几个假设：

| 假设 | 检查 | 结论 |
|---|---|---|
| 事件率过高 | 366 events/s over 107 s | **排除**——这不是高负载 |
| Rust 读线程阻塞在队列 | `stdout_skipped = 0` | **排除**——队列未满 |
| `read_json_line` 慢 | `read_until` 是异步的 | **排除** |
| Observer 用阻塞调用 | `evaluate_with_deadline` 是纯 async | **排除** |
| tokio 单线程 | `#[tokio::main]` 默认 multi-thread | **排除** |

**每一条都排除了，但没有找到正面的机制解释。**

## 3. 剩余的可能机制

1. **`fflush(stdout)` 在管道满时阻塞**：C 侧每事件 `fflush`，若 Rust 读线程因 tokio 调度延迟（而非逻辑阻塞）未及时读，64 KiB 管道会满。这需要实测管道占用才能确认。
2. **`handle_event` 内的 `pid_tracker_*` 哈希查找**：若 tracker 大小与 Observer 相关（不太可能）。
3. **CPU 竞争**：Observer 的 JSON 序列化/HTTP 占用 CPU，使 C 侧消费者与 Rust 读线程都变慢。

**三者都未被证实。**

## 4. 为什么现在停下

按目标判定标准 (2)「优先修结构性缺陷，避免补丁式堆叠」：

**在没有确认机制的情况下改架构，就是在赌。**

具体风险：如果真因是 CPU 竞争，那么"把 Observer 移出消费线程"不会有任何效果——
因为问题不在线程结构，在资源竞争。

**已经有两次补救基于未确认的假设**：

- 队列容量 256 → 65536（注释说是为了吸收 LLM 停顿）；
- ringbuf 8 MiB → 32 MiB（注释说是为了吸收 Observer 停顿）。

**两次都是"加大缓冲"，两次都没解决。** 第三次不应该再猜。

## 5. 下一步：一个能区分的实验

要区分 §3 的三个机制，最便宜的办法是**测量 C 侧写 stdout 的耗时分布**：

- 若 `fflush` 耗时长（毫秒级）→ 管道满 → 机制 1；
- 若 `handle_event` 总耗时长但 `fflush` 短 → 机制 2；
- 若两者都短但 ringbuf 仍满 → 机制 3（CPU 竞争）。

这需要在 C 侧加计时并输出分布。**本轮不做**——它需要改 eBPF 侧代码并重新验证
verifier，属于下一个工作包。

## 6. 诚实边界

1. **只测了一个场景**（`benign-shell`，366 events/s）。
2. **"366/s 不是高负载"是判断**：若 C 侧每事件做 10 次 `printf` + 1 次 `fflush`，
   实际系统调用数可能是事件数的 10 倍以上。**未测量实际 syscall 数**。
3. **未测管道占用**：`/proc/<pid>/fd` 或 `fionread` 能给出实时占用，本轮未做。
4. **未测 CPU 占用**：Observer ON 时各线程的 CPU 分布未取。
5. **未排除"Observer 改变了事件产生速率"**：Observer 触发更多 runtime 工作，
   可能间接改变了采样行为。**未验证**。

## 7. 不要做的事

**不要**基于本轮结论直接"把 Observer 移出消费线程"或"再加大 ringbuf"。

前者在机制未确认时可能无效；后者已被证明只是推迟溢出（32 MiB 仍丢 27%）。

## 8. Confirmation

- A/B 数据：ADR-0108 §4.1。
- 逐环节排除：§2 的表，每项都有对应的代码检查或实测字段。
- 门禁：`scripts/verify.sh`、研究 pytest。

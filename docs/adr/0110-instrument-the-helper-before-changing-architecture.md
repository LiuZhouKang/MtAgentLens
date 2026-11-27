# ADR-0110：先给采集器加计时，再谈架构改动（实测被权限阻断）

- **状态**：Accepted（2026-11-23），**instrumentation 已完成并验证格式；实测未完成**
- **相关**：ADR-0109（机制未确认，禁止再猜）
- **决策类型**：可观测性优先（把"猜机制"变成"测机制"）

## 1. 动机

ADR-0109 逐环节排除了五个假设，却找不到丢包机制，并明确禁止第三次基于假设的改动
（此前两次"加大缓冲"——队列 256→65536、ringbuf 8→32 MiB——都没解决）。

它提出的区分实验是：**测 C 侧的 `fflush` 与 `handle_event` 耗时**。

## 2. 实现：7 个观测计数器

`bpftools/process/process.c` 新增：

```c
static uint64_t flush_ns_total, flush_ns_max, flush_calls, flush_ns_over_1ms;
static uint64_t handle_ns_total, handle_ns_max, handle_calls;
```

- `handle_event` 被包装：外层记总耗时，内层保持原逻辑；
- 每处 `fflush(stdout)` 包一层计时；
- 统计行新增 7 个字段（`flush_ns_avg`、`flush_ns_max`、`flush_over_1ms`、
  `handle_ns_avg`、`handle_ns_max` 等）。

**纯观测**：无重试、无丢弃、无行为改变。

## 3. 三个假设如何被区分

| 观测结果 | 结论 |
|---|---|
| `flush_ns_avg` 大（毫秒级）、`flush_over_1ms` 多 | **管道背压**是约束 |
| `handle_ns_avg` 大但 `flush_ns_avg` 小 | `pid_tracker` 开销 |
| 两者都小、ringbuf 仍满 | **CPU 竞争** |

## 4. 已验证的部分

| 检查 | 结果 |
|---|---|
| 编译 | ✅ `make build-bpf` 成功 |
| 二进制含新字段 | ✅ `strings` 命中 `flush_ns_avg` |
| JSON 格式合法 | ✅ 24 个字段，`json.loads` 通过 |
| Rust 侧兼容 | ✅ 按字段名读取，新增字段不影响 |
| 契约测试 | ✅ 3 个通过 |

## 5. 未完成的部分：实测

**本轮无法采集**：`sudo` 需要密码，`/tmp/mtl-askpass` 被系统清理后我无法重建
（我不持有用户密码，也不应该索取）。

所以 §3 的判别**尚未执行**。

## 6. 诚实边界

1. **判别实验未做**：instrumentation 就绪，但没有数据。ADR-0109 的问题**仍然开放**。
2. **计数器是 `uint64_t` 累加**：长时间运行的溢出风险未评估（按 20 秒超时、纳秒精度，
   2^64 纳秒 ≈ 584 年，可忽略）。
3. **`flush_over_1ms` 的阈值 1ms 是判断**：没有依据说明 1ms 是"慢"的分界。
4. **未测 `handle_event` 包装的开销**：两次 `clock_gettime` 每事件，理论上 <100ns，
   但**未测量**。
5. **只加了 Process 采集器**：SSL/stdio 采集器有同类问题**未instrument**。

## 7. 下一步

第 1 条需要一个能跑 `sudo` 的环境。两个选项：

1. **用户在终端里运行一次采集**，然后我读结果——这是最快路径；
2. **配置免密 sudo**（仅对 collector 二进制），但那需要用户决定。

在此之前，ADR-0109 的结论（禁止基于未确认机制改架构）**继续有效**。

## 8. Confirmation

- `bpftools/process/process.c`：7 个计数器 + `handle_event` 包装 + 统计行扩展。
- `scripts/tests/test_adr_0110_consistency.py`：3 个契约测试。
- JSON 格式验证：24 字段、`json.loads` 通过。
- 门禁：`make build-bpf`、`scripts/verify.sh`。

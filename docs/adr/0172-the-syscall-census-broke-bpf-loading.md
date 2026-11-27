# ADR-0172：syscall census 导致 BPF 加载失败——已回退

- **状态**：Accepted（2026-11-23），**尝试并回退**
- **相关**：ADR-0171（需要真实 syscall 分布）、0167（内容读缺口）
- **决策类型**：负结果（BPF 改动的真实风险）

## 1. 动机

ADR-0171 用 `strace -c` 采样 `cat`，得出 `read + write = 29.1%`——但那是**简单命令**，
不代表真实 Agent。

**要判断 read/write 钩子的真实代价，必须测真实 Agent 的 syscall 分布。**

## 2. 尝试

在 `enter_syscall` 前加一个 `PERCPU_ARRAY` 计数器，按类别统计
`read`/`write`/`open`/`other`，不改变任何输出行为。

**这个改动理论上无害**——只加计数，不改事件流。

## 3. 结果：BPF 加载失败

```
libbpf: prog 'enter_syscall': BPF program load failed: -EACCES
libbpf: prog 'enter_syscall': failed to load: -EACCES
libbpf: failed to load BPF skeleton 'process_bpf': -EACCES
Failed to load and verify BPF skeleton
```

**`-EACCES`**（权限拒绝），不是 verifier 的复杂度拒绝。

**采集器的表现**：`exit_status: 13`、`final_stats_seen: false`——
process 采集器完全失效，但**上层没有明显报错**，只是没有 process 数据。

**这是最危险的失败模式**：静默降级。

## 4. 为什么 -EACCES

**未确定**。可能：

- `PERCPU_ARRAY` map 在某些内核/权限配置下需要额外 capability；
- 新增 map 让整体 map 数量或内存超出 `RLIMIT_MEMLOCK`；
- `enter_syscall` 是热点 tracepoint，附加了过多逻辑后某些安全策略拒绝。

**未查到确切原因**——回退优先。

## 5. 已回退

BPF 源与 C 侧全部还原，验证：

```
{"event":"PROCESS_RINGBUF_STATS",...,"peak_window_calls":10582,"peak_fine_per_s":18860}
```

**加载正常，ADR-0170/0171 的峰值字段保留。**

## 6. 诚实边界

1. **`-EACCES` 的确切原因未查**：只知回退后正常。
2. **未尝试替代实现**：如用 `BPF_MAP_TYPE_ARRAY` 而非 `PERCPU_ARRAY`，
   或用 `bpf_get_smp_processor_id()` 分片。
3. **未测 `RLIMIT_MEMLOCK`**：128 MiB ringbuf + 新 map 可能触及限制。
4. **真实 Agent 的 syscall 分布仍未知**——本轮目标未达成。
5. **静默降级的风险未修**：采集器失效时上层只看到"没有 process 数据"，
   **没有明确告警**。这是比 census 更值得修的问题。

## 7. 第 5 条是更重要的发现

**BPF 加载失败时，系统没有明确报错。**

`exit_status: 13` 与 `final_stats_seen: false` 在 `CAPTURE_HEALTH` 里，
但**没有让采集失败**——它继续跑，产出不完整的分析。

**这与项目一贯的"诚实 abstain"原则矛盾**：应该标记 `capture_quality: degraded`
或直接失败，而不是静默地少采集一类数据。

**这是下一轮应该修的。**

## 8. 这轮的价值

**证明了 BPF 改动的真实风险**：即使"只加计数、不改行为"也会导致加载失败，
且失败是静默的。

**ADR-0167 记录过"给最高频 syscall 加钩子风险高"——本轮从另一个角度证实了这一点**：
连不加钩子、只加计数都会失败。

## 9. 下一步

第 5 条：**让 BPF 加载失败变成可见的失败**。

当前 `capture_quality` 有 `final_stats_seen` 字段，但需要确认它是否驱动了
`degraded` 标记。**若没有，这是确凿的分层错位。**

## 10. Confirmation

- 加载失败：§3。
- 回退验证：§5。
- 静默降级：§7。

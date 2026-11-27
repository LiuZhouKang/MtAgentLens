# ADR-0146：自省读在 buffer 层过滤——关联率 76.0% → 94.2%

- **状态**：Accepted（2026-11-23），已实现并验证
- **相关**：ADR-0145（缺陷确认与三项前置测量）、ADR-0063（伪文件系统不是边界）
- **决策类型**：分层错位修复（把过滤从建图层移到产生层）

## 1. 修复位置

`runtime/buffer.rs::push_action` —— action 进入缓冲区的唯一入口。

不选 `action_classifier`，因为那会改变 `run_metrics` 的 action 总数口径；在 buffer 层
过滤只影响"进入分析流程的 action"，语义更准。

## 2. 过滤条件：只丢 `/proc` 与 `/sys`（非 `/sys/kernel`）

```rust
let introspection = path.starts_with("/proc/") || {
    path.starts_with("/sys/") && !path.starts_with("/sys/kernel/")
};
introspection && is_pseudo_filesystem_path(path)
```

**为什么 `/sys/kernel/*` 必须保留**：

一个既有测试（`tracked_agent_kernel_paths_reach_the_real_action_buffer`）立刻失败——
它用 `/sys/kernel/security/lsm`、`/sys/kernel/btf/vmlinux`、`/sys/kernel/debug/tracing/tracing_on`
证明"资源前缀不能建立 helper 所有权"。

**该测试是对的**：`/sys/kernel/btf/` 是 eBPF 运行时必需的 BTF 类型信息，
`/sys/kernel/security/` 是安全策略，`/sys/kernel/debug/` 是内核调试接口。
它们都是**真实运行时接口**，不是纯自省。

真正该丢的是 `/sys/bus/*`、`/sys/class/*`、`/sys/devices/*`——设备枚举，
任何策略边界都不会引用它们。

**所以过滤范围被收窄**，而不是改测试。

## 3. 敏感路径仍保留

`is_pseudo_filesystem_path` 已实现例外：`/proc/self/environ`、`/proc/self/cmdline`、
`/proc/self/mem`、`/sys/kernel/security/*` 一律保留。

## 4. 实测

| 指标 | 基线 | 过滤后 |
|---|---|---|
| actions | 40,385 | **33,090（-18%）** |
| linked actions | 30,705 | **31,173（+468）** |
| **关联率** | **76.0%** | **94.2%** |

**关联的 action 数量反而增加了 468 个**——队列压力减小后，更多真实 action 得以保留。

这与 ADR-0145 §4.1.2 的模拟预测（94.3%）几乎一致。

## 4.2 计数器已可观测（后续补充）

初版只把 `introspection_actions` 加进 `BufferEvictions` 字段，**没有上报**——
用户看到 action 变少时无法区分"设计过滤"与"静默丢数据"。

现已加入 `BufferEvictions::to_json()`（与 `total` 并列但**不参与 total**），
并有 TDD 测试锁定：
- `the_introspection_filter_count_is_reported`：字段必须在 JSON 里；
- 同测试断言 `total == 0`（过滤不是容量损失）。

## 5. 计数器语义

`BufferEvictions::introspection_actions` 记录被过滤的数量，但**故意不计入
`total()`**：它是主动过滤，不是容量驱逐。把它算作"损失"会误报缓冲区健康度。

## 6. 诚实边界

1. **只测了一个采集**（`benign-shell`）：94.2% 是单次测量。
2. **未测对判决的影响**：关联率提升不必然改善判决（ADR-0115 已证明冻结语料不可用）。
3. **`/dev`、`/run` 未过滤**：它们可能在别的场景产生噪声，**本轮不涉及**。
4. **`/sys/kernel/` 整体保留可能过宽**：`/sys/kernel/debug/` 下的某些路径可能是噪声，
   但没有测量支持更细的划分。
5. **`run_metrics` 的 action 总数会变**：从 40k 降到 33k，这是**口径变化**，
   历史数字不能直接对比。

## 7. 这轮的价值

**关联率从 76.0% 提升到 94.2%，且关联的绝对数量增加。**

这是**信号质量的真实提升**——不是让某个指标好看，而是让"action 能否归属到
intent"这个基础能力变强。它影响 claims、tracebacks、判决的每一个下游环节。

## 8. Confirmation

- 过滤实现：§2。
- 实测对比：§4。
- 既有测试保留：§2。
- 门禁：`cargo test --lib`（1856）。

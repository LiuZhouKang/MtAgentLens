# ADR-0198：fd→path 关联可用（66.7%），但 open 事件本身稀缺

- **状态**：Accepted（2026-11-23），**关联实现，覆盖率受限**
- **相关**：ADR-0194（论证无需 close）、0197（fd 进入 action）、0146（自省过滤）
- **决策类型**：能力实现 + 约束发现

## 1. 实现

`GraphDeltaBuffer` 新增：

```rust
fd_paths: HashMap<(u32 pid, u64 start_time_ns, i32 fd), String>
pub fn record_fd_path(...)   // FILE_OPEN 时记录
pub fn path_for_fd(...)      // FILE_READ/WRITE 时解析
```

`routing.rs`：

- `FILE_OPEN` 且带 fd → 记录；
- `FILE_READ`/`FILE_WRITE` 且带 fd → 查表，命中则把 path 放进 `normalized_args`。

**标准流自动被排除**：它们没有 open 事件，所以查不到——**这正是 ADR-0197 §6 要的过滤器**。

**无需 close 事件**：ADR-0194 已论证（EBADF 关闭误关联窗口）。

## 2. 实测：关联逻辑正确，但覆盖率低

| 指标 | 值 |
|---|---|
| `FileOpen` | **246** |
| `FileRead` | 29,431 |
| 成功关联 | **164** |
| **关联率（相对 open 上限）** | **66.7%** |

**66.7% 说明逻辑正确**——2/3 的 open 能被后续 read 命中。

**样本路径正确**：`/usr/bin/bash`、`/usr/lib/python3.12/json` 等。

## 3. 但真正的约束是 open 事件稀缺

**`FileOpen` 只有 246 个，而 BPF 侧发出了 20 万+ 个 open 事件。**

**比例约 1:800。**

原因：ADR-0146 的自省过滤（`is_introspection_action`）删掉了绝大多数 open
（`/proc`、`/sys` 的读取），加上 `/dev/null`、共享库等也被过滤。

**所以 fd→path 关联的天花板受限于"保留下来的 open 数量"。**

## 4. 这是一个真实的架构张力

| 目标 | 手段 | 副作用 |
|---|---|---|
| 减少噪声 | ADR-0146 过滤自省读 | **open 事件变少** |
| 保留关联能力 | 需要 open 记录 fd→path | **依赖 open 事件** |

**两者冲突。**

**但不能简单回退过滤**——ADR-0146 把关联率从 76% 提升到 94.2%，代价是 open 变少。

## 5. 三个可能的解法

| 方向 | 说明 | 代价 |
|---|---|---|
| **A. 只过滤 action，不过滤 fd 记录** | 保留 open 的 fd→path，但不产生 FileOpen action | 需要分离两条路径 |
| **B. 让 BPF 在 read/write 事件里带 path** | 需要内核态 fd→path map | **ADR-0125：4/5 丢包** |
| **C. 接受低覆盖率** | 只对保留下来的 open 做关联 | 内容读的归因能力受限 |

**A 最合理**：`record_fd_path` 在过滤之前调用，这样 fd→path 表完整，而 action 仍然被过滤。

## 6. 诚实边界

1. ~~未实现方案 A~~ **顺序正确，方案 A 已在工作**（§7.1）。
2. **66.7% 是单次采集**：样本小（246 个 open）。
3. **未验证未关联的 33.3%**：可能是 open 后未 read（正常），也可能是关联失败。
4. **`(pid, start_time_ns, fd)` 的 start_time 一致性未验证**：若 open 与 read 的
   identity 解析时机不同，键会不匹配。
5. **未查 open 在何处被大量丢弃**（§7.2）——这是覆盖率的真正瓶颈。

## 7. 第 5 条可能是 33.3% 缺失的原因

`process_id.start_time_ns` 来自 identity 解析。若 open 事件与 read 事件的解析
时机不同（如 identity 尚未收敛），同一个进程会得到不同的 `start_time_ns`，
**键不匹配**。

**验证方法**：记录未命中时的键，看是否只差 `start_time_ns`。

## 7.1 已查：顺序正确，`start_time_ns` 一致，瓶颈在主进程

**顺序**：`record_fd_path`（`routing.rs` 约 640 行）在 `push_action`（705 行）**之前**，
所以方案 A 已隐含生效——fd→path 记录不被过滤影响。

**键一致性**：同一 pid 的 `FileOpen` 与 `FileRead` 的 `process_start_time_ns`
**完全相同**（实测 pid=2056339 两者都是 `1795590128647223349`）。

**所以键匹配没问题。**

**真正的瓶颈**：按 (pid, start_time) 分组统计：

| 类型 | pid | count |
|---|---|---|
| **FileRead** | **2056292** | **28,776** |
| FileRead | 2056339 | 157 |
| FileOpen | 2056339 | **139** |

**主进程（pid 2056292）有 28,776 个 `FileRead` 却没有任何 `FileOpen`。**

**原因**：主进程的 open 绝大多数是 `/proc`、`/sys`、共享库——**被 ADR-0146 的自省过滤删掉了**。

**所以 99% 的内容读来自一个"open 全被过滤"的进程，自然无法关联。**

## 7.2 因此方案 A 的边界是清楚的

方案 A（保留 fd 记录、过滤 action）**已经在工作**——但**它无法恢复"BPF 根本没发出"的 open**。

ADR-0146 的过滤发生在 `push_action`，**而 `record_fd_path` 依赖的是 action 层的
`FILE_OPEN` 事件**——那些事件在更早的环节（BPF 或 event 解析）就被丢弃了？

**未查证**。若过滤只发生在 `push_action`，那 `record_fd_path` 应能看到全部 open。

**实测矛盾**：BPF 发出 20 万+ open，但 `FileOpen` action 只有 246 个。
**说明 open 在到达 `record_fd_path` 之前就被大量丢弃。**

**下一步必须查这个丢弃点。**

## 8. 下一步

第 1、5 条：

1. **查 `record_fd_path` 与过滤的顺序**——若是过滤先，方案 A 未生效；
2. **查 33.3% 未命中的原因**——是否 `start_time_ns` 不一致。

**第 1 条最可能解释低覆盖率。**

## 9. Confirmation

- 实现：§1。
- 66.7% 关联率：§2。
- open 稀缺：§3。

# ADR-0252：容器局限改写为"启动顺序竞态"——从"未测量"到"已测量"

- **状态**：Accepted（2026-11-23），已改写
- **相关**：ADR-0225（原始"未测量"）、0250/0251（定位）
- **决策类型**：文档修正（未知 → 已测量）

## 1. 条目 33 原本说什么

> **Container-internal observability is UNVERIFIED, not established.** …
> Whether a tool the agent runs inside a container … produces host-side events the probe can
> attribute is **not measured**.

**那在写的时候是对的。** 此后 ADR-0249/0250/0251 把它测出来了。

## 2. 改写为已测量的竞态

新文本的核心：

> **Container-internal observability depends on probe start order — it is not a container
> boundary.** … A container runtime (`crun`/`conmon`) that starts **before** the probe never
> enters the tracker, so nothing it spawns is tracked either.

**证据**：

| 条件 | `credfix` | `cat` |
|---|---|---|
| 探针与场景同时启动 | **0** | **0** |
| **探针先起 4 秒** | **6–7** | **58** |

**机制**：`crun` 在 collector 采集里有 **14** 个 EXEC，早期探针下有 **810** 个
——**运行时进程树大部分早于 attach**。

## 3. 两个被否决的修复

| 修复 | 结果 |
|---|---|
| 加宽 `-c` 含容器运行时 | `conmon` 被追踪，但 `cat` 仍不可见，**事件量 +39%** → **回退** |
| 读 `process_snapshot_is_root` | 只 seed `target_pid` 或 comm 匹配 `-c`，**已存在的运行时被排除** |

**所以 `is_root` 判据不是唯一原因，而加宽它有代价无收益。**

## 4. 实际后果写清楚了

> In the benchmark harness the collector starts first and waits 4 s, yet the runtime is still
> warm from earlier runs, so the container path is **not covered**.

**这是诚实的**：harness 的 4 秒等待理论上够，但容器运行时是**跨运行预热**的，
所以仍然早于探针。

## 5. 剩余方向

> cgroup-based tracking is the remaining option and is unimplemented.

**明确标注为未实现**，且 ADR-0251 已记录加宽 `-c` 的代价，
**所以 cgroup 方案也需先评估事件量**。

## 6. 诚实边界

1. **未实现 cgroup 追踪**——只是记录为剩余方向。
2. **"跨运行预热"是推断**——未验证容器运行时是否真的在多次采集间常驻。
3. **未测 cgroup 方案的事件量**。
4. **只测了 podman**。
5. **`+39%` 是单次对比**。

## 7. 这一系列的价值

**从 ADR-0218 到 0252 共 35 条 ADR，把"容器内不可观测"从模糊结论变成了精确机制**：

| 阶段 | 认知 |
|---|---|
| 0218 | 以为是鸡生蛋（错） |
| 0219 | 以为是容器不可见（错） |
| 0225 | 记为"未测量"（诚实） |
| 0249 | tee 定位到探针侧 |
| **0250** | **`is_root` 判据过窄** |
| **0251** | **但它不充分，修复 +39% 无收益** |
| **0252** | **启动顺序竞态，已测量** |

**其中 0218/0219 是错的，0224/0245/0248 是自我更正。**

## 8. 下一步

**§6 第 2 条值得查**：容器运行时是否真的跨运行常驻。

**若是，则"探针先起"在生产部署下不可行**（运行时早已在跑），
**cgroup 是唯一出路。**

**若否，则只需确保探针先于容器启动。**

**这决定剩余方向是否值得投入。**

## 9. Confirmation

- 改写内容：§2。
- 两个否决的修复：§3。
- 35 条 ADR 的脉络：§7。

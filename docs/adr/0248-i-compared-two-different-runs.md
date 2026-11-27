# ADR-0248：我对比了两次不同的运行——pid 不可跨运行比较

- **状态**：Accepted（2026-11-23），**方法论错误**
- **相关**：ADR-0247（BPF 有、collector 没有的观察）
- **决策类型**：无效对比

## 1. 我做了什么

为定位"容器内 `cat` 在哪一层丢失"，我：

1. 起一个 `process -c python` 直采，输出到 `/tmp/probe.out`；
2. **同时**跑一次 `g3_live_batch` 到 `/tmp/probe1`；
3. 在 `/tmp/probe.out` 里找到 `cat`(pid=3151403) 的 EXEC 与 `FILE_OPEN /tmp/credfix/.netrc`；
4. 在 `/tmp/probe1` 的 `process_events` 里查 pid=3151403，**没有**；
5. 于是判断"BPF 有、collector 没有"。

## 2. 这个判断无效

**`/tmp/probe.out` 与 `/tmp/probe1` 是两次独立的采集进程。**

- `probe.out` 来自我手动起的 `process -c python`；
- `probe1` 来自 `g3_live_batch` 启动的 collector（它自己起 `process`）。

**两次运行的 pid 空间完全独立**——`probe1` 里根本不会有 3151403 这个 pid，
**因为那个 pid 属于另一次运行。**

**所以我"查不到"是必然的，与丢失无关。**

## 3. 正确的做法

**必须用同一次采集的 BPF 输出与其持久化结果对比。**

**可行方式**：
- 让 collector 保留原始 BPF 输出（如 `--keep-raw`），再与 DB 对比；
- 或直接读 collector 的日志（`<log>.log.1` 等）里的 EXEC 事件，与 `process_events` 对比。

**未做。**

## 4. 这个错误与前面几次的关系

| ADR | 错误 |
|---|---|
| 0245 | 用错数据源（ground truth vs 采集） |
| **0248** | **用错样本对（两次不同运行）** |

**同一种失败：对比了两个不该对比的东西。**

## 5. 但 §1 的观察本身仍有效

**`probe.out` 里有 `sh`(3151401) → `cat`(3151403) → `FILE_OPEN /tmp/credfix/.netrc`。**

**这证明：容器内的 `cat` 在 BPF 层可见。**

**而 ADR-0247 的观察（collector 的 `process_events` 里没有 `cat`）也仍有效**——
那来自 `probe1` 自己的采集。

**两个观察各自有效，但"BPF 有而 collector 没有"这个推论无效。**

## 6. 诚实边界

1. **ADR-0247 的结论未受影响**（它比较的是同一次采集内的 BPF vs 持久化？**未查**）。
2. **未重新做正确的对比**。
3. **`probe1` 的 28 条 `process_events` 与它自己的 BPF 输出未对比**。
4. **未查 collector 是否保留原始 BPF 输出**。
5. **ADR-0247 §8.1 的"缺失发生在 BPF 之后"是基于本次无效对比得出的，需撤回**。

## 7. 第 5 条是对 ADR-0247 的影响

**ADR-0247 §8.1 说"缺失确实发生在容器边界，且发生在 BPF 之后（BPF 直采时 `cat` 完整可见）"。**

**括号里的依据就是本次无效对比。**

**所以那句话需要撤回**——**BPF 直采能看到 `cat` 与"collector 那次 BPF 也看到了"是两件事。**

## 8. 下一步

1. **撤回 ADR-0247 §8.1 的"BPF 之后"判断**；
2. **用同一次采集做正确对比**（读 collector 日志里的 EXEC vs `process_events`）。

**第 1 条是必须的——否则错误结论留在文档里。**

## 8.1 已尝试：无法用现有产物做正确对比

§8 第 2 条要"用同一次采集做正确对比"。**尝试了三种路径**：

| 路径 | 结果 |
|---|---|
| collector 日志（`*.log.1` 等）里的 EXEC | **0 个**——`FileLogger` 的视图不含 Signals 层（与 ADR-0213 一致） |
| 保留的原始 `process` 输出 | **不存在**——`g3_live_batch` 不保留 |
| `process_events` 表 | 有，但**没有对应的 BPF 原始流可比** |

**所以无法用现有产物验证"同一次采集内 BPF 是否发出了 `cat` 的 EXEC"。**

### 要做的改动

**需要在 collector 侧保留原始 BPF 输出**（如新增 `--keep-raw` 或让 `process`
的 stdout 落盘），然后与 `process_events` 对比。

**未做**——那是采集管道改动，且只为诊断服务。

### 因此

**"容器内 `cat` 在哪一层丢失"这个问题，在现有产物下无法回答。**

**而 ADR-0247 的"BPF 之后"判断已撤回（见其注记）。**

**当前只知道**：
- BPF 直采**能看到**容器内 `cat`（`probe.out`，独立运行）；
- 那次 collector 的 `process_events` **没有** `cat`（`probe1`，独立运行）；
- **两者不可直接比较。**

## 9. 下一步

- 两次独立运行：§2。
- 正确做法：§3。
- 对 ADR-0247 的影响：§7。

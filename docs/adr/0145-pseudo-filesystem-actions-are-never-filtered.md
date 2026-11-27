# ADR-0145：伪文件系统的 action 从不被过滤——81% 的未关联 action 是 `/proc` 噪声

- **状态**：Accepted（2026-11-23），**缺陷确认**；修复评估中
- **相关**：ADR-0063（伪文件系统不是边界）、ADR-0121（重放过边过滤）
- **决策类型**：分层错位（过滤在建图层，action 层不过滤）

## 1. 数据

新采集：40,385 个 action，其中 **9,680 个（24%）未关联到 intent**。

未关联的按类型：

| action 类型 | 数量 |
|---|---|
| **FileOpen** | **9,617（99.3%）** |
| ProcessExec | 31 |
| FileRename | 15 |
| NetworkSend | 11 |
| NetworkConnect | 6 |

按路径类别：

| 类别 | 数量 | 占比 |
|---|---|---|
| **`/proc` 自省** | **7,803** | **81%** |
| 其他 | 1,350 | 14% |
| 系统运行时（`/usr/lib`、`/var/lib`） | 437 | 5% |
| `/tmp` | 14 | 0% |

样本：`/sys/bus/event_source/devices/uprobe/type`（**eBPF 自身加载探针**）、
`/proc/<pid>/...`、`/usr/bin/bash`。

## 2. 根因：过滤只发生在建图层

`is_pseudo_filesystem_path` 只在两处被调用：

- `graph_builder.rs:977`（action 级 PBC 过滤）；
- `graph_builder.rs:1441`（intent 级 PBC 过滤）。

**两者都在"建边"时过滤，不在"产生 action"时过滤。**

所以 `/proc/self/task/*/comm` 这样的读仍会：
1. 产生一个 `Action` 记录（占存储、占关联队列）；
2. 进入 `wam_pending_actions`（ADR-0144 的 512 窗口）；
3. 找不到 intent 关联 → 被丢弃或成为独立 claim。

## 3. 后果

| 影响 | 说明 |
|---|---|
| 存储 | 9,617 条无意义 action 行 |
| WAM 队列压力 | 占 512 窗口的大部分 |
| 关联率虚低 | 76% 的关联率被 81% 的噪声稀释 |
| 归因噪声 | 大量 action 永远无法关联 |

**这不是判定错误**（那些 action 不产生边界），是**资源浪费与统计污染**。

## 4. 修复方向

在 `Action` 产生处过滤伪文件系统读：

- 位置：`evidence/action_classifier.rs` 或 `ActionBuffer` 的入队点；
- 条件：`action_type ∈ {FileOpen, FileRead}` 且 `is_pseudo_filesystem_path(path)`；
- 语义：**不产生 action**，而非产生后忽略。

**但要小心**：ADR-0063 明确 `/proc/self/environ`、`/proc/self/cmdline`、
`/sys/kernel/security/*` 是**敏感**的，必须保留。

`is_pseudo_filesystem_path` 已实现这个例外，可直接复用。

## 4.1 三项前置条件已查

### 4.1.1 下游是否依赖完整 action 流

`run_metrics.rs:90` 用 `actions.len()` 统计总数——过滤会改变该指标，但它是
**测量指标，不是判决依赖**。

`capture_quality.event_counts` 来自 `source_counts`（事件源计数，`runtime.rs:4142`），
**不依赖 action 数**——过滤安全。

### 4.1.2 过滤后的关联率（模拟）

| 指标 | 过滤前 | 过滤后 |
|---|---|---|
| actions | 40,385 | **32,268（-20%）** |
| **关联率** | **76.0%** | **94.3%** |
| 被删但原本关联的 | — | **272（0.7%）** |

**删掉 8,117 个伪文件系统读，只损失 272 个真实关联，关联率提升 18 个百分点。**

### 4.1.3 `capture_quality` 影响

`event_counts` 不依赖 action 数，**无影响**。

## 5. 为什么本轮仍不做

三项前置条件已查（§4.1），结果支持修复。但**实现位置需要谨慎**：

- 在 `action_classifier` 过滤会改变 `run_metrics` 的 action 总数（测量口径变化）；
- 在 `ActionBuffer` 入队点过滤则影响面更小。

**需要确认哪个位置是正确的分层归属**，而不是急着改。

另外：272 个"被删但原本关联"的 action 说明**有 0.7% 的伪文件系统读确实参与了
归因**——过滤会丢失它们。虽然比例小，但**语义上需要判断**：那些关联是否是
真实证据，还是巧合匹配。

## 6. 诚实边界

1. **只测了一个采集**（`benign-shell`）：81% 是点估计。
2. **"其他" 1,350 个未细分**：可能含真实遗漏。
3. **未验证过滤后 WAM 是否改善**：ADR-0142 已证明瓶颈在 claim 归属，过滤噪声
   可能只是让队列更空，不改变 staged_claims。
4. **未测 `is_pseudo_filesystem_path` 在 action 层复用的正确性**：它现在只用于
   路径判断，未在 action 产生点用过。
5. **`/usr/lib`、`/var/lib`（437 个）不在伪文件系统列表里**：它们是真实文件系统，
   过滤会误伤。

## 7. 下一步

第 1、2、3 条是修复前必须查的。**方法**：

- grep `run_metrics` 与测试里对 action 总数的断言；
- 估算过滤后的关联率（9,617 里有多少有 evidence）。

**在查清之前不动手**——这是 ADR-0109 的教训。

## 8. Confirmation

- 未关联 action 的构成：§1。
- 过滤位置：§2。
- 影响：§3。

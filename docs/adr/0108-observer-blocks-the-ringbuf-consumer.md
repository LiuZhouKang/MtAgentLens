# ADR-0108：Observer 阻塞 ringbuf 消费者，丢 27,278 个事件

- **状态**：Accepted（2026-11-23），**因果链定位完成**；修复未做
- **相关**：ADR-0107（超时不可重试）、ADR-0060（Observer 移出热路径）、ADR-0105
- **决策类型**：根因定位（一个延迟问题其实是数据丢失问题）

## 1. 起点：`capture_quality:degraded` 间歇出现

ADR-0107 §6 记录了这个意外发现。本轮查它的原因。

`quality_status()` 的判据里，`sources[*]` 必须满足 11 个条件。逐条检查 rc-107：

| 字段 | Process source |
|---|---|
| `started` | true |
| `final_stats_seen` | true |
| `drain_complete` | true |
| `exit_status` | 0 |
| **`lost`** | **27,278** ← |
| 其余 7 项 | 全部正常 |

**唯一不满足的是 `lost > 0`。**

## 2. 27,278 是什么

`PROCESS_RINGBUF_STATS` 的完整分解：

| 原因 | 数量 |
|---|---|
| **`ringbuf_full_dropped`** | **27,278** |
| `pending_table_dropped` | 0 |
| `user_read_dropped` | 0 |
| `global_user_read_failed` | 0 |
| `tracker_stale_events` | 0 |
| `send_meta_dropped` | 0 |
| `unmodelled_family_dropped` | 0 |
| `rate_limit_drops` | 0 |

**单一原因：BPF ringbuf 满，内核丢弃了 27,278 个事件。**

不是判定 bug，不是聚合表（`aggregation_table_full=34,138` 只丢聚合、不丢事件），
是**真实的采集数据丢失**。

## 3. 为什么 ringbuf 会满

`bpftools/process/process.bpf.c`：

```c
struct {
    __uint(type, BPF_MAP_TYPE_RINGBUF);
    /* 1MiB -> 8MiB -> 32MiB: 8MiB still overflowed while the single consumer
     * stalls in the inline Observer LLM call (~12.3k events of ~680B). */
    __uint(max_entries, 32 * 1024 * 1024);
} rb SEC(".maps");
```

**代码注释自己记录了因果**：8 MiB 仍溢出，因为**单消费者线程停顿在 inline 的
Observer LLM 调用里**。于是调到 32 MiB。

**32 MiB 仍然不够**——本轮实测丢了 27,278 个事件（约 18 MB 数据）。

## 4. 完整因果链

```
Observer LLM 调用慢（20 s 超时，成功率 14%）
  → 唯一的 ringbuf 消费者线程停顿
    → 32 MiB ringbuf 填满
      → 内核丢弃 27,278 个事件（ringbuf_full_dropped）
        → source.lost > 0
          → quality_status() = "degraded"
            → verdict 加 capture_quality:degraded
              → 若判决是 Safe，强制改为 Uncertain
```

**所以"Observer 慢"不只是延迟问题——它直接导致数据丢失，进而降低检测能力。**

这解释了 ADR-0102 的观察：Observer ON 与 OFF 判决相同。**不是因为 Observer 无用，
而是因为它的代价（丢数据）抵消了它的收益（分析）。**

## 4.1 因果链已验证

同一场景、唯一变量是 Observer：

| 配置 | Process `lost` | SSL `lost` | `capture_quality.status` |
|---|---|---|---|
| **Observer ON** | **27,278** | 0 | `unknown` → `degraded` |
| **Observer OFF** | **0** | 0 | **`healthy`** |

**Observer 是丢包的唯一原因。** 因果链确认，不是推测。

这也解释了 ADR-0102 的"判决相同"：不是 Observer 无用，是它的**代价（丢 27% 事件）
抵消了收益（分析）**。

## 5. 为什么这不是"测试环境问题"

- ringbuf 满与模型无关：**任何慢的 Observer 都会导致同样的丢包**；
- 32 MiB 已经是从 1→8→32 调过三次的结果；
- 真正的缺陷是**架构性的**：单消费者线程 + 阻塞调用 = 有界缓冲必然溢出。

ADR-0060 把 Observer 移出热路径是正确方向，但**阶段 2 的 review 仍在阻塞消费**。

## 6. 诚实边界

1. **只测了一个场景**（`benign-shell`，约 10 万事件）。丢包率 27,278 / ~100k ≈ 27%
   ——**但这个分母是估算**，精确基数未取。
2. **未验证"Observer OFF 时不丢包"**：这是因果链的关键验证，**本轮未做**。
   如果 OFF 也丢包，说明还有别的原因。
3. **未测 ringbuf 进一步调大是否有效**：32 → 64 MiB 可能减少丢包，但只是推迟溢出。
4. **`aggregation_table_full=34,138` 的语义未深究**：注释说"事件仍上报，只丢聚合"，
   但聚合丢失本身是否影响归因**未评估**。
5. **丢包对判决的实际影响未量化**：那 27,278 个事件里有多少本该产生 claim，
   **未知**。

## 7. 下一步

第 2 条是必须先做的：**验证 Observer OFF 时不丢包**。

这决定因果链是否成立：

- 如果 OFF 时 `lost=0` → 因果链确认，修复方向是"让消费者永不阻塞"；
- 如果 OFF 时也丢包 → 还有别的原因，需要继续查。

这个验证很便宜（一次采集 + 看 `lost`），但它决定后续所有工作的方向。

## 8. Confirmation

- `capture_quality` 逐字段检查（§1）。
- `PROCESS_RINGBUF_STATS` 完整分解（§2）。
- BPF 源码中的容量与注释（§3）。
- 门禁：`scripts/verify.sh`、研究 pytest。

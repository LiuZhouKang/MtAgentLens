# ADR-0099：evidence 升级成本可忽略；finalize 的真瓶颈是 checkpoint 序列化（71 秒）

- **状态**：Accepted（2026-11-23），已测量；瓶颈定位完成，修复未做
- **相关**：ADR-0098（evidence 升级移到 finalize）、ADR-0049/0050（finalize 曾优化到 90.6 秒）
- **决策类型**：性能测量（验证上轮引入的风险，并发现更大的既有问题）

## 1. 动机

ADR-0098 §6.2 记录了本轮引入的风险：finalize 现在要 upsert 全部 evidence，
百万级 run 可能明显变慢。必须先测。

## 2. 第一个障碍：profile 开关根本传不进去

采集脚本用 `sudo -A env -- VAR=... collector` 启动，**只显式传递两个变量**：

```
MTAGENTLENS_AGENT_COMMS=...
MTAGENTLENS_IGNORE_FILE_COMM_PREFIXES=...
```

`MTL_RUNTIME_FINALIZE_PROFILE` 不在其中，**所以从采集脚本无法启用 finalize 性能剖析**。

这是一个可观测性缺陷：诊断开关存在，但唯一能复现问题的入口用不了它。
修复：把 `MTL_RUNTIME_FINALIZE_PROFILE`、`MTAGENTLENS_REANALYZE_RECORDED` 加入传递列表。

## 3. 实测：evidence 升级只占 135 ms

```
[FM] flushed              elapsed_ms=14402
[FM] checkpoint_written   elapsed_ms=85518   ← 71.1 秒
[FM] evaluated            elapsed_ms=86469
[FM] evidence_upgraded    elapsed_ms=86604   ← 本轮改动：135 ms
[FM] after_close          elapsed_ms=86714
```

| 阶段 | 耗时 |
|---|---|
| `flushed` → `checkpoint_written` | **71,116 ms** |
| `checkpoint_written` → `evaluated` | 951 ms |
| **`evaluated` → `evidence_upgraded`** | **135 ms** |
| `evidence_upgraded` → `after_close` | 110 ms |

**ADR-0098 引入的成本是 135 ms，占 finalize 的 0.16%——不构成回归。**

但它暴露了一个更大的既有问题：**checkpoint 写入占 finalize 的 82%**。

## 4. 根因：55.7 MB JSON 的单次序列化

checkpoint 存储后 5.1 MB，解压后 **55.7 MB**。构成：

| 字段 | 大小 |
|---|---|
| `actions` | 16.72 MB |
| `evidence` | 16.56 MB |
| `graph` | 13.18 MB |
| `evidence_refinements` | 6.45 MB |
| `graph_refinements` | 5.84 MB |

序列化路径（`encode_json_value`）：

```rust
let mut encoder = zstd::Encoder::new(Vec::new(), 1)?;
serde_json::to_writer(&mut encoder, value)?;     // 55.7 MB → JSON
let compressed = encoder.finish()?;              // zstd level 1
base64::encode(compressed)                       // 3.8 MB → 5.1 MB
```

**关键观察**：`actions`、`evidence`、`graph` 这些数据**已经分别写入数据库的
`actions`、`correlation_evidence`、`graph_nodes`/`graph_edges` 表**。checkpoint
为了"可重放"把它们**再序列化一遍**，形成第二份副本。

## 5. 这说明了什么

**checkpoint 的设计把"重放所需"等同于"全部原始数据的完整快照"。**

对 4 万 actions 的 run，这就是 55.7 MB / 71 秒。对百万级 run，按线性外推是
**~25 分钟**——远超 ADR-0049/0050 优化前的 90.6 秒。

**这是一个架构级的可扩展性问题**，不是参数调优能解决的。

## 6. 诚实边界

1. **只测了一个场景**（`benign-shell`，40,078 actions）。外推到百万级是**线性假设**，
   未验证。
2. **未测量序列化与压缩各占多少**：只知道合计 71 秒。可能 serde 慢、也可能 zstd 慢。
3. **未验证 checkpoint 内容是否真的都被重放用到**：`actions` 16.72 MB 里有多少被
   `evaluate()` 读取**未查**。
4. **未评估替代方案**：例如只存 ID 引用、从数据库表重建、或流式分块写入。
5. **未测更大 run 的实际表现**：本轮只有 4 万 actions 的样本。

## 7. 下一步

第 3 条是修复的前提：**checkpoint 里的 55.7 MB，有多少是重放真正需要的？**

如果大部分字段只是"数据库已有数据的副本"，那么可以改成引用（存 ID + 从表读），
把 checkpoint 从 55.7 MB 降到很小。这需要先验证重放读取路径。

这是比继续做小修复更重要的方向——**它直接决定系统能否处理大规模 run**。

## 8. Confirmation

- `scripts/evaluation/g3_live_batch.py`：诊断环境变量透传。
- `collector/src/responsibility/runtime/runtime.rs`：`evidence_upgraded` profile 点。
- 实测：`/tmp/rc-perf2` 的 `[FM]` 输出（§3）。
- 门禁：`cargo test --lib`（1840）、`scripts/verify.sh`。

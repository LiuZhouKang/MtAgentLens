# ADR-0178：采集完整性局限的审计——文档与代码一致

- **状态**：Accepted（2026-11-23），**审计完成**
- **相关**：ADR-0173..0177（完整性判定收紧与验证）
- **决策类型**：文档一致性审计

## 1. 背景

ADR-0173..0177 把 `quality_status` 从 6 项检查扩展到 23 项，但
`capabilities.json` 的条目 #26 仍只描述旧的"final stats + clean drain"。

**文档滞后于代码。**

## 2. 已更新

条目 #26 现在记录：

- `quality_status` 检查 **23** 个字段，是 `source_capture_complete` 13 项的**超集**；
- 新增项：`final_stats_seen`、`started`、`drain_complete`、`null` 退出码；
- **零事件 + 零丢包 → `unknown`**，同样降级 `Safe` → `Uncertain`；
- **两条降级路径都端到端验证过**（`degraded` 用 kill，`unknown` 用零事件）；
- 正常采集不误伤已验证。

## 3. 反向验证：代码真的是 23 项

用完整函数体提取 `.get("...")` 字段：

```
analysis, attach_error, attached, core_read, core_write, decode_status,
drain_complete, event_counts, exit_status, final_stats_seen, forced_kill,
initial_snapshot_complete, lost, parse_errors, persist_flush_failed,
process, rate_limited, sources, started, status, stderr_error,
stdout_error, stdout_skipped
```

**恰好 23 个，与文档一致。**

## 4. 检查两个源类型的安全性

`quality_status` 遍历所有 source，但字段集不同：

| 字段 | Process 源 | SSL 源 |
|---|---|---|
| `attached` | **不存在**（None） | 11 |
| `core_read` / `core_write` | **不存在**（None） | True |
| `started`/`drain_complete`/`final_stats_seen` | 有 | 有 |

**缺失字段返回 `None`，而检查写的是 `== Some(false)`**——所以不触发 degraded。

**两个源类型都不会被误伤。** 已用真实采集验证（`/tmp/qn1`）：
`Process` 12 个字段、`SSL` 14 个字段，判决 provenance 中无 `capture_quality`。

## 5. 顺带确认条目 #13 准确

条目 #13 说 persistence 背压丢行"counted as `lost_persist_count`, reported as
DEGRADED at finalize"。

验证：`runtime.rs:4163` 是 `"persist_dropped": self.persistence.lost_persist_count()`，
而 `quality_status` 检查 `persist_dropped`。

**名称映射正确，无不一致。**

## 6. 诚实边界

1. **只审计了 3 条局限**（#13、#26，及反向验证 #0/#29 已在 ADR-0167 做过）。
2. **"23 项"是静态文本提取**：不保证每项的判定语义都正确。
3. ~~`attached == Some(0)` 是否正确未评估~~ **已评估并补上缺失的一半**（§8.1）：
   SSL 源现在要求 `attached > 0` 存在，与 `source_capture_complete` 一致。
4. **未审计剩余 29 条局限**。
5. **文档更新是手动的**：无机制保证未来 `quality_status` 变更会同步更新
   `capabilities.json`。

## 7. 第 5 条是持续的维护风险

**`quality_status` 的检查项从 6 涨到 23，而文档只有一份手写的描述。**

若下次再改，很容易忘记同步。

**可能的缓解**：加一个契约测试，断言 `capabilities.json` 的 #26 提到的字段数
与代码中的实际数量一致。

**但这是脆弱的**（文档是自然语言）。**本轮未做。**

## 8. 下一步

第 3、4 条：

1. **评估 `attached == Some(0)` 是否正确**——某些源可能合法地无挂载；
2. **继续审计剩余 29 条局限**。

第 1 条是具体的潜在缺陷，值得查。

## 8.1 已修复：SSL 源必须报告 `attached > 0`

ADR-0174 声称 `quality_status` 是 `source_capture_complete` 的超集，但本轮发现一个例外：

| 场景 | `source_capture_complete` | `quality_status`（修复前） |
|---|---|---|
| `attached` 缺失 | ✅ 通过（`is_none_or`） | ✅ **通过**（漏判） |
| `attached = 0` | ❌ 失败 | ✅ 触发 degraded |

**`source_capture_complete` 对 SSL 有额外硬要求**（`common.rs:172`）：
`attached > 0` 必须成立。而 `quality_status` 只惩罚 `attached == 0`。

**所以一个 SSL 源若从未报告 `attached`，`quality_status` 返回 `healthy`** ——
但那个 TLS 探针可能根本没挂载，捕获不到任何明文。

**已修复**：

```rust
|| (source_name.starts_with("SSL:")
    && !source.get("attached").and_then(Value::as_u64).is_some_and(|c| c > 0))
```

**TDD 测试捕获了它**（修复前 `left: "healthy"`），修复后通过。

**验证正常采集不受影响**：`attached=11 > 0`，provenance 中无 `capture_quality`。

## 9. Confirmation

- 文档已更新：§2。
- 反向验证 23 项：§3。
- 两源类型安全：§4。

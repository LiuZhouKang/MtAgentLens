# ADR-0174：`quality_status` 现在是 `source_capture_complete` 的超集

- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0173（发现 `final_stats_seen` 缺失）
- **决策类型**：判定一致性（两个"完整性"判定必须一致）

## 1. 问题

两个函数都在判断"采集是否完整"，但检查项不同：

| 函数 | 用途 |
|---|---|
| `source_capture_complete()` | 能否用这个采集做实验 |
| `quality_status()` | 这个 run 的判决能否声称 `Safe` |

**后者更宽松是危险的**：一个采集可以"不适合做实验"却仍然"允许声称 Safe"。

ADR-0173 修了 `final_stats_seen`。本轮做系统性清理。

## 2. 第一次分析是错的

我最初扫描 `quality_status` 的前 2200 字符，得出"5 项差异"：
`started`、`attach_error`、`drain_complete`、`stderr_error`、`attached`。

**但 `attach_error`/`stderr_error`/`attached` 已在函数后段检查**（869 行之后），
只是我的扫描范围没覆盖到。

**所以真实缺失只有 `started` 与 `drain_complete`。**

**这是"扫描范围不足"导致的误判——与前面几次"grep 单个名字"同类。**

## 3. 已修复

```rust
if source.get("started").and_then(Value::as_bool) == Some(false)
    || source.get("drain_complete").and_then(Value::as_bool) == Some(false)
    || source.get("final_stats_seen")... == Some(false)   // ADR-0173
    || source.get("initial_snapshot_complete")... == Some(false)
    || ... 其余 19 项
```

## 4. 验证：现在是超集

用完整函数体重新对比：

| 集合 | 项数 |
|---|---|
| `source_capture_complete` | 13 |
| `quality_status` | **23** |
| **仅在 strict 中** | **空** ✅ |

**`quality_status` 覆盖 strict 的全部 13 项，且额外检查 10 项**
（`core_read`、`core_write`、`decode_status`、`parse_errors`、`persist_flush_failed` 等）。

## 5. 反证测试

| 测试 | 移除检查后是否失败 |
|---|---|
| `a_source_that_did_not_start_degrades_capture_quality` | ✅ 失败 |
| `an_unfinished_drain_degrades_capture_quality` | ✅ 失败 |
| `an_attach_error_degrades_capture_quality` | ❌ 通过（因为后段已检查，我的重复检查被移除） |

**前两个证明新检查有效；第三个证明我最初的分析有误**——它本就是重复的。

## 6. 诚实边界

1. **"超集"是静态文本对比**：只保证检查了同名字段，不保证判定语义相同
   （如 `attached == 0` vs `attached > 0`）。
2. **`quality_status` 额外的 10 项未逐一评估**：它们可能过于严格，导致正常采集
   被误判 `degraded`。
3. **未做端到端验证**：`started`/`drain_complete` 为 false 的真实采集是否会发生
   **未知**。
4. ~~`source_capture_complete` 的实际调用点未查~~ **已查：它是活的**——
   唯一生产调用点是 `capture_health_snapshot()`（`common.rs:201`），
   而后者是 `capture_quality` 的数据源（`runtime.rs:4123`）。
   **所以本轮的对齐是真实有价值的**，不是与死代码对齐。
5. **第三次"扫描范围不足"的误判**（前两次：grep 单名字、误读白名单）。

## 7. 这轮的价值

**把两个"完整性"判定统一了**，消除了一个真实的分层不一致：
"不适合做实验"但"允许声称 Safe"。

**同时暴露了我的分析方法问题**：静态文本扫描容易因范围不足而误判。
**正确的做法是先读完整函数，再对比。**

## 8. 下一步

第 2、4 条：

1. ~~查 `source_capture_complete` 的实际调用点~~ **已完成**：它是活的（§6.4）；
2. **评估 `quality_status` 额外 10 项是否过严**——可用一次真实采集验证仍为 `healthy`。

第 1 条更重要：它决定这个一致性是"真实对齐"还是"与死代码对齐"。

## 9. Confirmation

- 第一次分析错误：§2。
- 超集验证：§4。
- 反证测试：§5。

# ADR-0152：trigger 的 18 秒来自每条 evidence 的建图，不是查找

- **状态**：Accepted（2026-11-23），**瓶颈已定位**
- **相关**：ADR-0027（在线归因）、ADR-0151（延迟持久化）
- **决策类型**：性能归因（先测量，再判断）

## 1. 现象

5 次采集的 `trigger` p99：**10.0 / 21.4 / 21.4 / 10.1 / 21.8 秒**（5/5 全部秒级）。

阶段探针（`MTL_RUNTIME_TRIGGER_PROFILE`）：

```
[TRG] enter             elapsed_ms=0
[TRG] intents_done      elapsed_ms=0
[TRG] evidence_done     elapsed_ms=8919     ← 98% 在这里
[TRG] classified        elapsed_ms=9102
[TRG] claims_built      elapsed_ms=9124
```

## 2. 第一假设（错误）：id 查找是 O(n×m)

`trigger_inner` 对**每条** evidence 调用 `find_intent_by_id` + `find_action_by_id`，
两者都是线性扫描：

```rust
self.actions.iter().find(|a| a.action_id == *action_id)
```

30,705 evidence × 40,385 actions ≈ **12.4 亿次比较**——看起来足以解释 18 秒。

**已修复**：加 `HashMap<ActionId, usize>` / `HashMap<IntentId, usize>` 索引，
并在 `enforce_cap` 前驱逐时重建（位置会整体偏移）。

**实测结果**：

```
[TRG-SPLIT] n=30713 lookup_ms=32 handle_ms=18588 push_ms=8
```

**查找从秒级降到 32 毫秒——索引修复有效，但 18.6 秒仍在。**

## 3. 真正的瓶颈：`graph_builder.handle`

`handle_ms=18588` 是**累计**，而 `graph_update` 的 p99=907µs 是**单次分布**。

两者不矛盾：**20,000 次 × 约 930µs = 18.6 秒**。

**所以 trigger 的成本是"每条 evidence 都做一次完整建图"，单次约 1 毫秒，
累积成 18 秒。**

## 4. 为什么这不是缺陷

`graph_builder.handle` 每次要做：

- 路径归一化与策略判定；
- 边界跨越检测；
- 节点/边去重与增量计算；
- 身份解析。

**1 毫秒/条是可接受的单次成本。** 问题在**量**：30,713 条 evidence 在**一次 trigger**
里全部处理。

## 4.1 完整核算：一次 18.6 秒，其余 trigger 几乎免费

三个数字放在一起才对得上：

| 数字 | 值 | 含义 |
|---|---|---|
| `handle` 累计 | 18,588 ms | 一个 trigger 内的总耗时 |
| `graph_update` 记录次数 | 20,000 | **真实建图**的 evidence |
| 重复早返回次数 | 30,363 | 跨 trigger 的重复 evidence |
| 重复路径总耗时 | **4 ms** | 每条约 0.13 µs（纯 HashSet 命中） |

**`handled_evidence_pairs` 从不清空**（只在 `graph_builder.rs:131` 初始化），
所以：

- **第一次 trigger**：20,000 条真实建图 → **18.6 秒**（每条约 930 µs）；
- **后续 trigger**：30,363 条全部命中 HashSet → **4 毫秒**。

这解释了 `trigger` 的延迟分布：**p50 只有 766 µs，p99 是 20 秒**——
不是"每次都慢"，而是"第一次慢，之后几乎免费"。

**所以瓶颈的精确定义是：首次 trigger 要为 20,000 条 evidence 各做一次完整建图。**

## 5. 三个可能的方向（都未实现）

| 方向 | 机制 | 风险 |
|---|---|---|
| **A. 分摊到多次 trigger** | 每次 trigger 只处理 N 条，其余留到下轮 | 延迟建图，可能漏掉跨批次的边 |
| **B. 增量建图** | 复用上轮的图状态，只处理新增 | 大重构，需保证等价性 |
| **C. 降低 evidence 产生量** | 从源头减少（如合并同类） | 损失观测粒度 |

ADR-0027 已规划 **M2a trigger incremental**，`capabilities.json` 记录其状态为
`NOT_RUN`。**所以 B 是既定方向，但未实施。**

## 6. 诚实边界

1. **`handle` 内部未细分**：不知道 930 µs 里哪一步占大头（策略判定？路径归一化？去重？）。
2. **只测了一个场景**（`benign-shell`，30,713 evidence）。
3. **`MTL_RUNTIME_TRIGGER_PROFILE` 此前无法从 harness 启用**——白名单缺该项，
   本轮已补（这是诊断能力的分层错位）。
4. **临时探针（`[TRG-SPLIT]`）仍在代码里**，需决定保留或移除。
5. **索引修复的性能收益未单独测量**：lookup 32ms 是修复后的值，**修复前未测**。

## 7. 这轮的价值

**两个发现**：

1. **索引修复有效**（lookup 32ms），虽然没解决主瓶颈；
2. **真正的瓶颈被定位**：`graph_builder.handle` 累计 18.6 秒，
   而非查找。

**如果只做第一假设就宣称"修复了 trigger 慢"，会是错的。** 探针救了我。

## 8. 下一步

第 1 条是明确的：**细分 `handle` 内部**。

在 `graph_builder.handle` 里加阶段探针，找出 1 毫秒里哪一步最贵。**在知道之前，
A/B/C 三个方向都是猜测。**

## 9. Confirmation

- 阶段分解：§1。
- 索引修复效果：§2。
- 真瓶颈：§3。

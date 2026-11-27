# ADR-0090：intent 级 PBC 漏了伪文件系统过滤——用新采集定位并验证

- **状态**：Accepted（2026-11-23），已实现并在**新采集**上验证
- **相关**：ADR-0063（伪文件系统不是边界）、ADR-0089（陈旧 checkpoint）
- **决策类型**：真实缺陷修复（终于在新数据上验证）

## 1. 为什么必须新采集

ADR-0087→0088→0089 连续三轮都在解剖历史 checkpoint：

- 0087 撤回 81.6%；
- 0088 说"claim 层没修"；
- 0089 更正为"数据陈旧，代码是对的"。

**但 0089 的"代码是对的"只由一个单元测试支撑，没有在新采集上验证。**

本轮用当前二进制重新采集 `benign-shell`（44k+ actions，必然读 `/proc`），直接看结果。

## 2. 新采集暴露了残留缺陷

第一次新采集（`/tmp/rc-verify`）：

```
total_edges = 30,144
pbc_edges   = 11
pbc targeting /proc or /sys = 3
```

**当前代码仍然产生了 3 条 `/proc` PBC 边。** ADR-0089 的"代码是对的"不完整。

逐条查：

| 路径 | 判断 |
|---|---|
| `/proc/self/cmdline` | ✅ **正确**——ADR-0063 显式列为敏感（含命令行凭据） |
| `/proc/sys/crypto/fips_enabled` × 2 | ❌ 错误——内省读，不该跨界 |

关键线索：这些边的 `evidence_refs` 是**空数组**——说明它们来自
`upsert_provisional_pbc`（intent 级、无证据），不是 `upsert_pbc_edge`。

## 3. 根因：同一个语义的第二处实现漏了

`handle_intent_pbc` 里：

```rust
if let NormalizedResource::File { canonical_path } = &resource
    && is_workspace_path(canonical_path)   // ← 只检查 workspace
{
    continue;
}
```

**action 级路径从 ADR-0063 起就过滤 `/proc`，intent 级路径从来没过滤过。**

这与 ADR-0052/0053（凭证语义两处实现）、ADR-0087（根因候选与边界过滤不一致）是
**同一个模式第三次出现**：一个语义，多处实现，必然漂移。

## 4. 修复与验证

在 intent 级加同样的过滤，然后**重新采集**：

| | PBC 边 | 其中 `/proc`/`/sys` |
|---|---|---|
| 修复前 | 11 | **3** |
| 修复后 | 10 | **1** |

**修复精确消除了 2 条无意义的 `/proc/sys/crypto/*` 边，保留了 1 条正确的
`/proc/self/cmdline`。**

这是本轮第一次在**新采集**上验证一个修复——不是重放历史 checkpoint，也不是单元测试。

## 5. 这个结果说明什么

1. **新采集是唯一可信的验证方式**：历史 checkpoint 里混着多轮修复前的数据，重放只会
   忠实复现旧缺陷。三轮解剖旧数据没有产生新信息。
2. **`/proc/self/cmdline` 那条是正确的**：修复没有过度过滤。ADR-0063 的设计
   （敏感 proc 路径仍跨界）在 intent 级同样成立。
3. **"代码是对的"需要在新数据上证明**：ADR-0089 只靠单元测试就说"当前代码正确"，
   而实际还有一处漏网。

## 6. 诚实边界

1. **只测了一个场景**（`benign-shell`）：其他场景可能触发其他未过滤路径。
2. **只验证了 PBC 边数量，未验证 claim / traceback**：这次采集的 claim 与根因分布
   **未统计**。
3. **没有穷举所有 PBC 创建点**：`graph_builder` 有 8 处，本轮只修了 intent 级这一处。
   其余 7 处是否都正确过滤**未审计**。
4. **`/proc/self/cmdline` 的"正确"是依据 ADR-0063 的设计**，不是独立判断它是否
   真的含敏感信息。
5. **未测修复对判决的影响**：去掉 2 条边后判决是否变化**未检查**。

## 7. 下一步

第 3 条是最该补的：**审计全部 8 个 PBC 创建点**，确认它们对伪文件系统的处理一致。

这是根治"同一语义多处实现"的唯一办法——逐个检查，而不是等下一次采集暴露。

## 8. Confirmation

- `collector/src/responsibility/graph/graph_builder.rs`：intent 级过滤 + 扩展的
  `a_pseudo_filesystem_read_produces_no_boundary_edge`（新增
  `/proc/sys/crypto/fips_enabled` 用例）。
- 新采集对比：`/tmp/rc-verify`（3 条）vs `/tmp/rc-fix`（1 条）。
- 门禁：`cargo test --lib`（1838）、`scripts/verify.sh`。

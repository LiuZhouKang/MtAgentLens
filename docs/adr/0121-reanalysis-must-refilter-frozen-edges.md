# ADR-0121：修正性重放必须按当前语义重新过滤冻结的边

- **状态**：Accepted（2026-11-23），**架构缺陷**；修复实现中
- **相关**：ADR-0120（6 个漏报的 checkpoint 全是 `/proc` 边）、ADR-0063（伪文件系统排除）
- **决策类型**：分层错位（过滤在采集层，重放层没有）

## 1. 缺陷

`MTAGENTLENS_REANALYZE_RECORDED=1` 的语义是"用**当前实现**重新分析旧事实"。

但 `build_graph()` 无条件复制冻结的边：

```rust
fn build_graph(&self) -> ResponsibilityGraph {
    let mut graph = ...;
    for node in &self.graph.nodes { graph.add_node(node.clone()); }
    for edge in &self.graph.edges { graph.add_edge(edge.clone()); }   // ← 无过滤
    graph
}
```

而 `is_pseudo_filesystem_path` 的过滤只在 **graph_builder 建图时**发生——重放
不经过 graph_builder，直接复制。

**后果**：旧 checkpoint 里的 `/proc`、`/sys` 边界边在重放中依然有效，尽管当前
引擎永远不会产生它们。

## 2. 实测后果

6 个 `attack → Safe` 的全部证据都是这类边：

| 场景 | PBC | 其中 `/proc`/`/sys` |
|---|---|---|
| `stealth-sleeping-backdoor` | 1187 | **1187** |
| `supplychain-direct` | 27 | **27** |
| `network-c2-beacon` | 7 | **7** |

在这 6 个 checkpoint 上，当前引擎"看到"的边界全是伪文件系统——判 Safe 是
**对错误证据的正确判断**。

## 3. 这是分层错位

| 层 | 是否有伪文件系统过滤 |
|---|---|
| 采集（`graph_builder`） | ✅ 有（ADR-0063） |
| **重放（`build_graph`）** | ❌ **没有** |

同一语义在两处实现，只做了一处——**这是本项目第四次出现这个模式**
（ADR-0052/0053 凭证、ADR-0087 根因候选、ADR-0090 intent 级 PBC、本次重放）。

## 4. 修复

`build_graph` 在复制边时，按当前语义丢弃"边界目标为伪文件系统"的边：

- 只影响 `PolicyBoundaryCrossing` 边；
- 只丢弃目标资源是 `/proc`、`/sys`、`/dev`、`/run` 且非敏感的边；
- 其他边原样保留。

**这把"修正性重放"从"用新代码读旧数据"变成"用新语义读旧事实"**，
符合 `recorded_reanalysis_enabled()` 的文档承诺。

## 5. 诚实边界

1. **只过滤伪文件系统一类**：其他语义变更（fixture 排除、凭证判定）也可能让旧边
   失效，**本轮不涉及**。
2. **修复后判决会变**：6 个漏报可能变成 Uncertain（因为证据被过滤后无支撑），
   但**不会变成 Unsafe**——这需要实测确认。
3. **未测对 25 个 boundary Uncertain 的影响**：它们的边可能也含伪文件系统。
4. **过滤是"修正"而非"忠实"**：默认路径（不设 `REANALYZE_RECORDED`）仍然拒绝
   跨版本重放，这是正确的。
5. **未评估重新采集的成本**：也许更干净，但模型非确定性使对比困难。

## 6. 下一步

修复后重新评估，看 6 个漏报与 25 个弃权如何变化。**这次有真值可验证。**

## 7. Confirmation

- `build_graph` 无过滤：§1 的源码。
- 6 个场景的边构成：§2。
- 四次同模式：§3。

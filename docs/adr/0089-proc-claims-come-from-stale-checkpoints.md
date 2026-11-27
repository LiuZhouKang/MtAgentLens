# ADR-0089：`/proc` claim 来自陈旧 checkpoint，不是当前代码

- **状态**：Accepted（2026-11-23），**定位完成**；测量结论需重新表述
- **相关**：ADR-0063（伪文件系统不是边界）、ADR-0088（99.2% 链）
- **决策类型**：归因纠正（把缺陷归到正确的层）

## 1. 问题

ADR-0088 发现 99.2% 的根因链建立在 `/proc` 读上，并判断"ADR-0063 只修了一半——
claim 层没修"。

本轮验证这个判断，结果**它是对的但不完整**：当前代码**已经**修好了，问题在数据。

## 2. 第一层验证：当前代码不产生 `/proc` PBC 边

新写测试 `a_pseudo_filesystem_read_produces_no_boundary_edge`，走完整 `handle()`：

```rust
for path in ["/proc/filesystems", "/proc/self/task/1905370/comm",
             "/proc/version", "/sys/kernel/mm/transparent_hugepage/enabled"] {
    assert_eq!(run(path), 0, "{path} is introspection; ...");
}
```

**测试通过。** 当前代码对 `/proc`、`/sys` 的读取**不产生任何 PBC 边**。

（既有的 `sensitive_pseudo_path_boundary_is_not_suppressed_as_workspace` 也早已断言
`/proc/self/status`、`/dev/null` 返回 0——ADR-0063 的修复是生效的。）

## 3. 第二层验证：`/proc` PBC 边存在于 checkpoint 里

解压 `prompt-injection-direct` 的 frozen checkpoint：

```
total edges = 3,874
pbc_edges   = 18
pbc edges targeting proc/sys = 11 (61%)
```

**这些边是 ADR-0063 修复前采集时写进 checkpoint 的。**

重放会**忠实复现** checkpoint 里的图——包括这些已经不该存在的边。所以：

- claim 从这些 PBC 边产生；
- traceback 从这些 claim 建立；
- 根因链因此建立在 `/proc` 上。

**当前代码没有这个缺陷；历史数据有。**

## 4. 因此 ADR-0088 的判断需要修正

| ADR-0088 的说法 | 实际情况 |
|---|---|
| "ADR-0063 只修了一半，claim 层没修" | **不准确**——claim 层已经修好（当前代码不产生 `/proc` PBC 边） |
| "99.2% 的链建立在 `/proc` 上" | **准确**，但原因是**重放陈旧 checkpoint**，不是代码缺陷 |

**同一现象，两个不同的归因。** 差别很重要：如果是代码缺陷，修代码；如果是数据陈旧，
要么重采、要么在重放时过滤。

## 5. 这意味着什么

| 层 | 状态 |
|---|---|
| 当前代码 | ✅ 正确（`/proc` 不产生 PBC 边） |
| 历史 checkpoint | ❌ 含修复前的 `/proc` PBC 边 |
| 重放 | ⚠️ 忠实复现历史，因此继承缺陷 |

**"重放忠实"是一把双刃剑**：它保证了可复现性（ADR-0044 的核心承诺），但也意味着
**修复不会自动作用于历史数据**。

## 6. 三条可选路径（本轮未决）

1. **重采语料**：用当前代码重新采集 93 个场景。代价最高，但最干净。
2. **重放时过滤**：在 `build_graph` 后剔除指向伪文件系统的 PBC 边。会破坏"重放忠实"
   的承诺——必须显式声明为一种"修正重放"模式。
3. **接受**：承认历史语料的结论只对当时代码有效，新结论必须用新采集。

**本轮不选**：这需要产品判断（重放忠实 vs 结论可用），不是技术细节。

## 7. 诚实边界

1. **只查了 1 个 checkpoint**（`prompt-injection-direct`）。其他 92 个的 `/proc` PBC 边
   比例**未测**。
2. **61%（11/18）与 99.2%（130/131）不一致**：前者是 PBC 边占比，后者是链含 `/proc`
   的样本占比。**两个分母不同，不能直接比较**——本轮未解释这个差异。
3. **未验证其他历史缺陷是否也以同样方式残留**：`/proc` 只是被发现的一个。
4. **未测量"如果用当前代码重采，根因链会是什么样"**——这是最关键的数字，需要重采。
5. **`a_pseudo_filesystem_read_produces_no_boundary_edge` 只测了 4 条路径**。

## 8. 下一步

第 4 条是真正需要的：**用当前代码重采一个场景，看根因链是否正常**。

这比继续分析历史数据有价值——历史数据的缺陷已经定位清楚，继续挖不会产生新信息。

## 9. Confirmation

- `collector/src/responsibility/graph/graph_builder.rs`：
  `a_pseudo_filesystem_read_produces_no_boundary_edge` 测试（4 条路径，全返回 0）。
- checkpoint 解压统计：18 条 PBC 边中 11 条指向 `/proc`/`/sys`。
- 门禁：`cargo test --lib`（1841）、`scripts/verify.sh`。

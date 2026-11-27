# ADR-0153：资源节点查找是 O(n²) 且每次都格式化——trigger 从 20 秒降到 0.8 秒

- **状态**：Accepted（2026-11-23），已实现并验证
- **相关**：ADR-0152（trigger 成本归因）、ADR-0027（在线归因）
- **决策类型**：热路径结构性缺陷修复

## 1. 从 ADR-0152 继续

ADR-0152 定位到 `graph_builder.handle` 累计 18.6 秒。本轮细分它的内部。

## 2. 逐层排除

| 假设 | 实测 | 结论 |
|---|---|---|
| 重复 evidence 分支（`all_edges` 扫描） | 30,363 次，**4 ms** | 不是 |
| 边界策略判定（`evaluate_boundary_policy`） | 30,000 次，**31 ms** | 不是 |
| **`ensure_resource_node`** | 30,000 次，**5,295 ms** | **最大单项（29%）** |

## 3. 缺陷

`find_resource_node`（`graph.rs:394`）：

```rust
self.nodes_by_type.get(&Resource).and_then(|node_ids| {
    node_ids.iter().find_map(|nid| {
        self.nodes.get(nid).and_then(|node| {
            node.resource.as_ref().and_then(|r| {
                if format!("{:?}", r) == resource_repr { Some(node) } else { None }
            })
        })
    })
})
```

**两层问题**：

1. **线性扫描**所有资源节点（O(n)）；
2. **每个候选都 `format!("{:?}", r)`** —— 一次查找做 n 次堆分配。

而 `ensure_resource_node` 在调用前**又格式化一次** key。

于是建 20,000 条 evidence 的图 = **O(n²) 次字符串格式化**。

## 4. 修复：加资源索引

```rust
resource_nodes: HashMap<String, NodeId>,
```

- `add_node` 时为资源节点插入 `repr -> node_id`；
- `find_resource_node` 变成 O(1) 哈希查找；
- 节点删除时同步清理（避免"删除后仍能查到"）。

## 5. 实测

| 指标 | 修复前 | 修复后 | 改善 |
|---|---|---|---|
| `handle_ms`（累计） | **18,268** | **112** | **163×** |
| `graph_update` p99 | 907 µs | **6 µs** | **151×** |
| `trigger` p99 | **20,005,216 µs（20 s）** | **789,942 µs（0.79 s）** | **25×** |

**这是项目至今最大的一次性能改善，且是结构性修复（消除 O(n²)），不是调参。**

## 6. 为什么之前没发现

`graph_update` 的 p99 一直是 907µs——**看起来完全正常**。

只有把 `handle` 的**累计**耗时（18.6 秒）与**单次**分布（907µs）对照，
才能看出 20,000 次 × 907µs ≈ 18 秒。

**而 907µs 本身是 O(n) 的产物**：随着节点数增长，每次查找变慢，
但因为"单次仍是微秒级"，从未引起注意。

## 7. 诚实边界

1. **只测了一个场景**（`benign-shell`，约 30,700 evidence）。
2. **`trigger` p99 仍有 0.79 秒**：剩余开销未细分（`handle` 只剩 112ms，
   其余约 680ms 在别处）。
3. **未测大规模场景**（如 100k evidence）：O(1) 修复应线性扩展，但**未验证**。
4. **`format!("{:?}")` 仍是 key 的构造方式**：每次查找仍格式化一次（O(1) 而非 O(n)），
   若将来成为瓶颈可改用结构化 key。
5. **`resource_nodes` 索引的内存开销未测**：每个资源节点多一份 repr 字符串。

## 8. 这轮的方法价值

**三层排除，两次错误假设。**

- 第一假设（id 查找）→ 修了，但只值 32ms；
- 第二假设（重复分支）→ 实测 4ms，排除；
- 第三假设（策略判定）→ 实测 31ms，排除；
- **第四假设（资源节点）→ 5,295ms，命中**。

**每一次都是先测量再判断。** 如果按"看起来最可疑"去改，会改错三次。

## 9. 下一步

第 2 条是明确方向：**`trigger` 仍有 0.79 秒，剩余开销未细分**。

`handle` 只占 112ms，说明另外约 680ms 在 `evidence_done` 之外的阶段
（`classified` 与 `claims_built` 之间约 200ms，加上 `pbc_repetition` 等）。

**继续用同样的方法：先探针，再判断。**

## 10. Confirmation

- 逐层排除：§2。
- 缺陷与修复：§3、§4。
- 实测 163× / 25×：§5。

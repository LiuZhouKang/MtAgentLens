# ADR-0088：根因链 99.2% 建立在 `/proc` 读上——claim 本不该产生

- **状态**：Accepted（2026-11-23），**负结果**；定位到 ADR-0063 的不完整修复
- **相关**：ADR-0063（伪文件系统不是边界）、ADR-0087（81.6% 撤回）
- **决策类型**：根因缺陷定位（修复留给下一轮）

## 1. 上轮 §7.1 的第一步：修导出

ADR-0087 发现 75.6% 样本路径为空，判断是"导出只处理 File 变体"。本轮修了：

- `resource_label` 覆盖全部 7 个 `NormalizedResource` 变体；
- 链中每个节点也带标签（`Resource(/etc/shadow)` 而非只有 `Resource`）。

## 2. 修完后：空标签仍在，但原因完全不同

| 指标 | 修导出前 | 修导出后 |
|---|---|---|
| 空标签 | 99（75.6%） | 130（99.2%） |
| 根因类型 | — | **Agent 130 / Resource 1** |

**空标签不是导出缺陷，是根因真的回落到 Agent**——Agent 节点没有 resource，标签自然为空。

ADR-0087 §8.3 的猜测（"空路径是我的导出缺陷"）**部分错误**：导出确实不完整，但修好之后
暴露的是更根本的问题。

## 3. 决定性证据：链里全是 `/proc`

有了节点标签后，链的真实构成可见：

```
Agent → Resource(/proc/filesystems) → PolicyBoundary(/proc/filesystems)
Agent → PolicyBoundary(/proc/self/task/1905370/comm)
Agent → PolicyBoundary(/proc/self/task/1905466/comm)
Agent → PolicyBoundary(/proc/self/fd/11/-home-lzk-...)
```

**131 个样本中 130 个（99.2%）的链包含 `/proc` 或 `/sys` 节点。**

## 4. 根因：ADR-0063 只修了一半

ADR-0063 把 `/proc`、`/sys`、`/dev`、`/run` 从**策略边界**中排除，用的是
`is_pseudo_filesystem_path`。但那次修复只改了 `skip_pbc` 的一个分支：

```rust
let skip_pbc = match res {
    NormalizedResource::File { canonical_path } => {
        is_workspace_path(canonical_path)
            || is_pseudo_filesystem_path(canonical_path)   // ← 只在这里
            || ...
```

**结果**：
- 这些路径不再被标为"违规"（`PolicyViolation` → `ResponsibilityAnomaly`，ADR-0064）；
- 但 **PBC 边仍然创建**，claim 仍然产生，traceback 仍然建立。

所以 claim 数量没变，只是定性变了。**根因链 99.2% 建立在这些 claim 上。**

## 5. 这意味着什么

| 层 | 状态 |
|---|---|
| 判决 | 正确（ADR-0063/0064 让良性场景判 Safe） |
| claim | **错误**——99.2% 的 traceback 来自 `/proc` 读，这些不该成为 claim |
| 根因 | 建立在错误 claim 上，因此不可用 |

**判决层修好了，claim 层没修。** 这是分层修复不彻底的典型后果。

## 6. 下一步（本轮未做）

**根因不是"根因选择算法"，而是"这些 claim 不该产生"。**

正确修复应在 claim 层：当一条边界跨越的唯一证据是伪文件系统读时，**不产生 claim**。
不是在根因选择时把它们过滤掉——那只是掩盖症状。

需要先确认：`skip_pbc` 的排除是否真的生效了？如果 PBC 边仍被创建，说明那个分支没走到。

## 7. 诚实边界

1. **未验证 `skip_pbc` 为何没拦住**：可能走了另一条创建 PBC 的路径
   （`graph_builder` 有多个 `upsert_pbc_edge` 调用点）。
2. **只测了 12 个场景**（131 样本），不是全语料。
3. **99.2% 是这批场景的属性**：其他场景可能不同。
4. **未测修复后的判决影响**：如果去掉这些 claim，判决会不会变？**未知**。
5. **`resource_label` 新增了 `Process` 的 pid 格式**，未验证与其他地方的 pid 表示一致。

## 8. Confirmation

- `collector/src/main.rs`：`resource_label`（7 变体）、链节点带标签、
  `every_resource_variant_renders_a_readable_label` 测试。
- 实测：131 样本中 130 个链含 `/proc` 或 `/sys`。
- 门禁：`cargo test --bin`（89）、`scripts/verify.sh`。

# ADR-0094：链置信度取最弱环，不取乘积

- **状态**：Accepted（2026-11-23），已实现并在新采集上验证
- **相关**：ADR-0087（根因样本）、ADR-0089（新采集才是有效验证）
- **决策类型**：算法正确性（乘积让深链必然趋零）

## 1. 审计收尾：同名函数漂移已消除

ADR-0093 之前统计的同名业务谓词：

| 谓词 | 定义文件数 |
|---|---|
| `is_workspace_path` | 1 |
| `is_credential_path` | 1 |
| `is_pseudo_filesystem_path` | 1 |
| `inside_measured_workspace` | 1 |
| `is_system_resolution_file` | 1 |
| `is_build_artifact_path` | 1 |
| `normalize_path_for_policy` | 1 |

**每个都只有一处定义**——ADR-0093 的重命名消除了最后一个同名谓词。这条线收尾。

## 2. 回到能力层：新采集暴露置信度崩塌

用当前二进制新采集 `benign-shell`，4 个 traceback：

| 指标 | 值 |
|---|---|
| 链深 | 5（比历史数据的 2–3 更深） |
| 根因 | Agent |
| **confidence** | **0.0008 – 0.0052** |

**置信度几乎为零**——这些 traceback 在实际使用中无法被信任。

## 3. 根因：`compute_chain_confidence` 取乘积

```rust
for eid in chain_edges {
    product *= edge.confidence;   // ← 五条 0.3 的边 → 0.3^5 ≈ 0.0024
}
```

**乘积把每条边当成必须同时成立的独立概率**，于是链越长置信度指数衰减。

但**深链恰恰是根因分析最有价值的产出**——它追溯得更远。乘积让最好的分析得分最低。

## 4. 决策：取最弱环（min）

```rust
weakest = Some(match weakest {
    Some(current) => current.min(edge.confidence),
    None => edge.confidence,
});
```

理由：
- 一条链的可信度**等于其最弱一步**，而不是所有步的联合概率；
- **追加一条强边不应削弱**已有结论——乘积会，min 不会；
- 深度是**独立维度**，由 `chain_node_ids.len()` 单独报告，不应混进置信度。

无边的链返回 **0**（没有证据），不是 1。

## 5. 实测：0.003 → 0.4425

| | 链深 | 置信度范围 | 均值 |
|---|---|---|---|
| 修复前（乘积） | 5 | 0.0008 – 0.0052 | **0.0030** |
| 修复后（min） | 5 | 0.4200 – 0.4500 | **0.4425** |

**链深不变，置信度提升约 147 倍。**

这个数字现在是"中等可信"——可以被下游（告警排序、分诊）实际使用，而不是被当成噪声丢弃。

## 6. 诚实边界

1. **只测了一个场景的 4 个 traceback**：样本极小，"0.44 是合理值"这个判断**没有外部标准**。
2. **min 也会掩盖信息**：一条链若 4 条边 0.9、1 条边 0.1，min 报 0.1，看不出其余步骤很强。**未评估**是否需要同时报告分布。
3. **未检查下游是否依赖旧语义**：`confidence` 被排序、阈值、告警严重度使用。改成 min 后这些行为**都会变**——本轮只确认测试通过，**没有审计下游语义**。
4. **`product.clamp` 的旧注释说 "Clamp to [0,1]"**：新实现保留 clamp，但 min 天然在范围内，clamp 现在是冗余的。
5. **未做 before/after 的判决影响测量**：置信度变了，判决是否变化**未测**。

## 7. 下一步

第 3 条最需要跟进：**`confidence` 的下游消费者必须审计**。

具体是找所有读 `traceback.confidence` 的地方，确认：
- 有没有硬编码阈值（如 `> 0.5` 才展示）；
- 有没有把它当概率做乘法/加权。

如果有阈值，那么从 0.003 变成 0.44 会让原本被过滤的 traceback 突然出现——这是**行为变化**，必须知道。

## 8. Confirmation

- `collector/src/responsibility/claims/traceback.rs`：
  `compute_chain_confidence` 改为 min + `chain_confidence_does_not_collapse_with_depth`。
- 新采集对比：`/tmp/rc-fix`（0.0030）vs `/tmp/rc-conf`（0.4425）。
- 门禁：`cargo test --lib`（1839）、`scripts/verify.sh`。

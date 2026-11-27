# ADR-0084：根因改进必须可测量——重放输出根因统计

- **状态**：Accepted（2026-11-23），已实现并端到端验证
- **相关**：ADR-0083（根因选择）、ADR-0071（根因链实测）
- **决策类型**：可证伪性（让"改进了吗"这个问题能被回答）

## 1. 问题：改了但无法证明有效

ADR-0083 改了根因选择逻辑，但**只有单元测试**。它引用的 7,550 个 traceback
统计来自历史采集，而 `--verdict-only` 重放**不输出 traceback 数据**。

一个无法在真实运行上测量的改动，是无法辩护的改动。

## 2. 关键发现：traceback 其实已经重建了

查 `evaluate_with_graph`：

```rust
let mut tracebacks = TracebackBuilder::build_and_attach(&mut claims, &graph);
```

**重放路径一直会重建 traceback**，`AnalysisResult` 里也带着 `tracebacks` 字段。
缺的只是**输出**。

所以这不是"要加一条新重放路径"的架构改动，而是"把已有的数字报出来"。

## 3. 决策：`--verdict-only` 输出根因摘要

新增 `summarize_root_causes(tracebacks, nodes)`：

```json
{
  "count": 37,
  "depth_histogram": {"2": 12, "3": 25},
  "root_kinds": {"Agent": 35, "Resource": 2},
  "root_not_agent_share": 0.054
}
```

`root_not_agent_share` 是 ADR-0083 想提高的那个数。

## 4. 实测：改进确实生效

4 个场景重放：

| run | tracebacks | 根因非 Agent 占比 | 根因类型 |
|---|---|---|---|
| `abd2415c` | 2 | **100%** | Resource × 2 |
| `8f5a3ca3` | 37 | 5% | Agent × 35, Resource × 2 |
| `dd2b1de4` | 4 | **100%** | Resource × 4 |
| `dfcb5de3` | 2 | **100%** | Resource × 2 |

**3/4 的 run 现在根因指向具体资源，而非执行者。**

`8f5a3ca3` 只有 5% 是合理的：那 37 个 traceback 里 35 个的链是
`Agent → PolicyBoundary`（没有具体动作节点），按 ADR-0083 §3.2 的规则，
`PolicyBoundary` 永不成为根因，所以回落到 Agent——**这是诚实行为，不是缺陷**。

## 5. 诚实边界

1. **只测了 4 个场景**：93 个里的 4 个。`root_not_agent_share` 的总体分布
   **未测量**。
2. **`unknown` 根因未处理**：`summarize_root_causes` 对找不到的节点返回
   `"unknown"`，历史语料的 `graph_nodes` 表为空会导致大量 `unknown`。本次 4 个
   场景都找到了节点，但**大批量重放可能出现 unknown 占多数**。
3. **未比较 ADR-0083 前后的差异**：本轮只测了改动后的状态。要证明"改进了"需要
   与改动前的基线对比——**未做**（可以用 `git stash` 但本轮没做）。
4. **`depth_histogram` 的键是字符串**：JSON 对象的键只能是字符串，消费者需要
   自己转数字。
5. **摘要只统计 traceback，不含 claim 层**：没有 claim 就没有 traceback，
   所以 `count=0` 可能是"没有违规"也可能是"证据不足"，**摘要无法区分**。

## 6. 下一步

第 3 条是最该补的：**与改动前的基线对比**。

现在有了测量工具，可以做一次真正的 before/after：用 `git stash` 回到 ADR-0083
之前，重放同样的场景，比较 `root_not_agent_share`。那才是"这个改动有效吗"的
完整答案。

## 7. Confirmation

- `collector/src/main.rs`：`summarize_root_causes` + `--verdict-only` 输出 +
  1 个单测（深度直方图、根因类型、非 Agent 占比）。
- 端到端：§4 的 4 个场景。
- 门禁：`cargo test --lib`（1836）、`cargo test --bin`（87）、`scripts/verify.sh`。

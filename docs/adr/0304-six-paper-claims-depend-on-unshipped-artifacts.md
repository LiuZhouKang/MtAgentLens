# ADR-0304：6 条论文 claim 依赖不会分发的本地产物——11% 不可复现

- **状态**：Accepted（2026-11-23），**缺陷确认，未修复**
- **相关**：ADR-0239（claim 验证器）
- **决策类型**：可复现性缺陷

## 1. 发现

ADR-0239 的验证器让 54 条 claim 全部通过。**但那是在本机上。**

**其中 6 条的 `artifact` 是绝对路径**：

```
/home/lzk/MtAgentLens/local/workpackages/2026-10-25-e3-fix4/attack.json
/home/lzk/MtAgentLens/local/workpackages/2026-10-25-e3-fix4/e2-summary.json
/home/lzk/MtAgentLens/local/workpackages/2026-10-25-e3-fix4/summary.json
```

**而 `local/` 被 `.gitignore:57` 忽略，`git ls-files local/workpackages` 为空。**

**所以这 6 条依赖不会随仓库分发的产物。**

## 2. 哪 6 条

| claim | 内容 |
|---|---|
| `e2.pbc_auroc` | pure-activity baseline PBC rank AUROC 0.528 |
| `e2.benign_pbc_mean` | benign PBC mean 0.72 |
| `e2.attack_pbc_mean` | attack PBC mean 1.77 |
| `e3.grid_points` | 阈值网格 25 个点 |
| `e3.verdict_invariant` | 判决在阈值网格上不变 |
| `e4.first_dimension` | LOO 第一维移除 |

**这 6 条正是论文的实验性结论（PBC 基线、阈值敏感性、消融）。**

## 3. 因此

**换一台机器，`test_paper_claims_traceable.py` 会因这 6 条失败。**

**而那 6 条是论文最需要被复核的部分**——实验数字，不是配置常量。

**其余 48 条的 artifact 在 `local/workpackages/2026-10-25-rc-fix4`（相对路径）——
但那个目录同样被 gitignore！**

**所以实际上是 54 条全部依赖本地产物。**

## 4. 第 3 条是更严重的发现

**`artifact_root` 是 `local/workpackages/2026-10-25-rc-fix4`（相对路径），
但 `local/` 被 gitignore。**

**所以整个 claim 契约依赖本机状态。**

**验证器在 CI 或新克隆上会全部失败。**

## 5. 诚实边界

1. **未确认是否有其他机制分发这些 artifact**（如发布包、对象存储）。
2. **未评估"是否应该分发"**——实验产物可能太大或有许可限制。
3. **未修**——修它需要决定分发策略。
4. **`compare/tests/test_paper_claims_artifact.py` 已存在**，它如何处理缺失 artifact 未查。
5. **本文档的 `note` 说"every number must be traceable"——而实际上 100% 依赖本机。**

## 6. 第 4 条是必须查的

**既有的 `compare/tests/test_paper_claims_artifact.py` 可能已经处理了缺失情况
（如 skip 或 xfail）。**

**若它 skip，则这个问题早被知晓；若它 assert，则 CI 里应该一直红。**

**未查。**

## 7. 三个可行方案

| 方案 | 说明 |
|---|---|
| **A. 把 artifact 纳入版本控制** | 简单，但可能太大 |
| **B. 生成脚本 + 校验和** | 分发脚本而非数据，用 sha256 固定 |
| **C. 明确标注"需本地产物"** | 诚实但不可复现 |

**B 最符合"可复现研究"的惯例**——但需要那些生成脚本存在且可重跑。

## 8. 下一步

1. **查既有测试如何处理缺失 artifact**（§6）；
2. 评估方案 B 的可行性（生成脚本是否存在）；
3. 若不可行，选 C 并在文档明确标注。

**第 1 条决定这个问题是否已被知晓。**

## 9. Confirmation

- 6 条绝对路径：§1。
- 全部 54 条依赖 local/：§3-4。
- 三个方案：§7。

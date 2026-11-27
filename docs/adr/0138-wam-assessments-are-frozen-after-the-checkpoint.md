# ADR-0138：WAM 在语料上从未启用；顺序缺陷真实但不可观测

> **⚠️ 结论已更正（2026-11-23，本轮实测）**：查 `wam_report` 的 coverage 发现
> `gaps: ["proposal_capture_missing", "authority_snapshot_missing", "scope_reduced"]`、
> `edges: 0`。根因不是顺序缺陷，而是 **WAM 需要 `authenticated_runtime`**：
>
> ```rust
> authenticated_runtime: self.config.authority.is_some()
> ```
>
> 未配置 `MTAGENTLENS_AUTHORITY_KEY` 时，WAM 拿不到 L3 模型输出提案，
> 因此**产生 0 个 assessment**——`frozen_wam_assessments = None` 是结果，不是原因。
>
> **顺序缺陷仍然存在**（checkpoint 在 4179、`close_research_plane` 在 4817），
> 但在 WAM 未启用的语料上它不可观测。要验证它，必须先启用 authority 配置。



- **状态**：Accepted（2026-11-23），**缺陷确认**；修复评估中
- **相关**：ADR-0047（WAM 进入判决）、ADR-0066（研究平面被忽略）
- **决策类型**：顺序缺陷（与 ADR-0060 follow-up 同一类）

## 1. 现象

ADR-0047 给 `final_decision.rs` 加了 `WamActionableUnsafe` 分支——WAM 的
`actionable && Unsafe` 结论能直接成为判决。

但实测 38 个 run 的 provenance：**WAM token 数量为 0**。

## 2. 根因：checkpoint 在 WAM 冻结之前序列化

代码路径：

| 行 | 动作 |
|---|---|
| **4179** | `wam_assessments: self.frozen_wam_assessments.clone()` ← 写进 checkpoint |
| **4817** | `self.close_research_plane().await` ← 这里才设置 `frozen_wam_assessments` |

`frozen_wam_assessments` 初始为 `None`（1071 行），只在 `close_research_plane`
（3572/3577）里被赋值。

**所以 checkpoint 序列化时它永远是 `None`。**

28 个 checkpoint 实测：**全部 `wam_assessments = None`**。

重放时 `if let Some(assessments) = &self.wam_assessments` 永远不成立——
`final_decision.rs` 的 `WamActionableUnsafe` 分支是**死路径**。

## 3. 这是同一类缺陷的第二次

`runtime.rs:4416` 的注释已经记录了第一次：

> Draining in `close_research_plane` was a real ordering defect: it runs after
> `checkpoint_written`, so the reviews were performed and then discarded.

**Observer enrichment 被修了（移到 checkpoint 之前 drain），但 WAM 的
`frozen_wam_assessments` 踩了同一个坑，没被一起修。**

这是"修一处漏一处"的又一例——与 ADR-0129（字节语义修了 WAM 漏了归因层）同型。

## 4. 为什么不能简单地把 `close_research_plane` 提前

它在 4817 行调用，位置有原因：**它要关闭 attribution actor、flush WAM 聚合、
写 wam_report**——这些是**收尾工作**，依赖最终状态。

直接提前会破坏这些。

## 5. 可能的修复方向（未实现）

1. **把 WAM 冻结与收尾拆开**：只把"冻结 assessments"这一步提前到 checkpoint 之前，
   收尾（persist/flush）留在原处；
2. **checkpoint 序列化时读当前 WAM 快照**：而不是等 `close_research_plane`；
3. **在 checkpoint 之后重新写一次**：代价是二次序列化 55 MB（ADR-0099 已证明昂贵）。

第 1 条最合理，但需要确认"冻结 assessments"是否依赖收尾才能拿到完整数据。

## 6. 诚实边界

1. **未确认 WAM 在语料上是否真的产生过 `actionable && Unsafe`**：即使修复顺序，
   若 WAM 从未得出该结论，token 仍为 0。
2. **未测修复的代价**：把冻结提前可能需要移动数据所有权，改动面未知。
3. **28/93 个 checkpoint 抽样**：其余 65 个未查（但那 2 个旧 schema 的除外）。
4. **ADR-0066 的"贡献 0 个 token"结论现在有了新解释**：不是 WAM 无用，
   而是**它的结论从未进入 checkpoint**。
5. **未评估修复对判决的影响**：WAM 若真产生 Unsafe，会让一些 run 从
   Uncertain 变 Unsafe——**这是能力提升还是误报，需要真值验证**。

## 7. 下一步

第 1 条是必须先确认的：**WAM 在语料上产生过 `actionable && Unsafe` 吗？**

如果从未产生，那么修复顺序不会改变任何判决——那是**数据问题**（WAM 判定太保守），
不是顺序问题。

如果有产生，那么修复顺序会让那些结论进入判决——**这是真实的能力提升**。

**在确认之前不动手**——这是 ADR-0109 的教训。

## 8. Confirmation

- checkpoint 与 `close_research_plane` 的行号：§2。
- 28 个 checkpoint 全部为 `None`：§2。
- 同类顺序缺陷：§3。

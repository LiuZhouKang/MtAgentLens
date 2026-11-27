# ADR-0343：评审候选扇出的机制定位（下一轮目标）

- **状态**：Accepted（2026-11-27，**仅定位，未修复**）
- **相关**：ADR-0341（负担诊断）、ADR-0342（读边收窄）
- **决策类型**：根因定位记录

## 1. 现象与已排除的解释

真实良性捕获 `b99`（45 s）的负担诊断：

```text
review_candidates_presented = 400,626
review_candidates_sent      = 44      （已由 ADR-0341/0342 从 390 降到 44）
review_candidate_buckets    = {"credential": 44}
```

`presented` 仍 40 万。逐条排除：

- **不是重复候选**：`graph_candidates_with` 已调用
  `coalesce_boundary_candidates`（按 `(subject, resource)` 合并），
  `boundary:merged:<digest>` 保证同一主体同一资源只有一个候选；
- **不是 operation 回退**：ADR-0342 已过滤纯良性读边，且回退路径仅在
  `graph_candidates_with` 为空时启用；
- **是跨 trigger 的累计重建**：`presented` 在 `trigger_inner` 的 phase-1
  送审点累计，而该点在**每次 trigger 都从全图重建一次候选列表**。
  40 万 ÷ 约 20 次 trigger ≈ **每次 trigger 2 万候选**。

## 2. 机制

```text
trigger_inner
  → review_candidates_with(graph, patterns, sensitive_egress)
      → graph_candidates_structural(graph, patterns)   ← 遍历全图边
      → coalesce_boundary_candidates(...)              ← 去重后仍 O(边数)
  → retain(is_security_critical_candidate)             ← 只剩 44
```

即：**去重发生在遍历全图之后**，每次 trigger 仍要扫全部 crossing 边并为每条
构造一次 CandidateSummary（含 `refresh_candidate_version` 的 digest）。
图有 2 万 crossing 边时，每次 trigger 2 万次构造，20 次 trigger 就是 40 万次。

## 3. 为什么本轮不改

正确的修法是**增量/缓存候选构造**（只在图新增边时更新，或按
`(edge_count, 最后边 id)` 记忆化），或**把去重前移到遍历内**（按
`(subject, resource)` 直接聚合，避免为每条边建对象）。

两者都改变 `presented` 的语义或需要跨 trigger 缓存一致性证明，且必须验证
**Unsafe 召回不下降**（ADR-0113 的教训：任何候选收窄都可能漏掉真实违规）。
在无法用真实语料回归验证的情况下修改，风险高于收益，因此本轮只记录机制。

## 4. 下一轮的验收标准

1. 良性 run 的 `review_candidates_presented` 从 ~40 万降到与
   `sent` 同量级（≤ 10× `sent`）；
2. 攻击 run 仍判 `Unsafe`，`PolicyViolation`/`Critical` 不减少；
3. 单测覆盖"图未变时复用候选"与"图新增边时增量更新"；
4. 全门禁绿。

## 5. 边界

- 本轮无代码改动；工作区保持上一轮已验证的绿状态
  （lib 1942 / verify 2276 / pytest 3621 / audit 9）；
- 容器内 Agent 观测按指令延后。

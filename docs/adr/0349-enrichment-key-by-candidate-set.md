# ADR-0349：deferred 评审的去重键必须是候选集本身

- **状态**：**Reverted（2026-11-27）**——见 §6 实测召回回退
- **相关**：ADR-0341（负担诊断）
- **决策类型**：去重正确性

## 1. 问题

deferred 评审请求的 `EnrichmentRequest.key` 原为 `"{run_id}:{cache_key:?}"`，而
`cache_key` 是**图类型签名**（edge/node 类型集合 + subject）。这个键有两个缺陷：

1. **误并**：不同候选集若图类型签名相同，会被 `drain_coalesced` 当成同一条，
   其中一个候选集**被静默丢弃、从未评审**——对涉及真实违规的候选集而言是
   危险的低估；
2. **漏并**：同一候选集在两次 trigger 间若图类型签名变化（图增长引入新类型），
   键变化 → 被重复评审，浪费模型时间并重复计数 Uncertain。

`cache_key` 作为 **Observer 结果缓存**的键是合理的（图型相近可复用先验），但作为
**评审队列去重**的键是错的：去重的语义单位是"候选事实集合"。

## 2. 决策

新增 `candidate_set_digest(&[CandidateSummary]) -> String`：对候选的
`(id, version)` 集合排序去重后取摘要。deferred 评审的 key 改为
`"{run_id}:{candidate_set_digest(snapshot)}"`。Observer 结果缓存仍用 `cache_key`。

单测 `candidate_set_digest_tracks_exact_set_identity`：顺序无关、集合不同则不同、
版本变化则不同。

## 3. 证据

- 客观缺陷（误并导致候选集从未评审）由代码路径与去重语义证明；
- `cargo test --lib` 1946 passed。

## 4. 诚实边界

本轮**未做真实捕获复测**以观察良性 `observer_uncertain:x5` 是否变化——预算所限。
下一步应在干净环境跑良性/攻击对照，确认：①良性弃权数变化；②**攻击仍 `Unsafe`**
（去重正确性修复不应漏掉真实违规候选集）。若误并曾被用于良性，修正后良性弃权可能
上升而更诚实，而不是下降。

## 5. 边界

- 只改 deferred 队列去重键，不改 Observer 缓存键，不改裁决逻辑；
- 容器内 Agent 观测按指令延后。

## 6. 实测与回退（重要）

干净对照复测暴露该改动**降低攻击召回**：

```text
攻击 ca2（去重前）: 8 条评审 → 3 Unsafe + 5 Uncertain → Unsafe
攻击 ca3（去重后）: 3 条评审 → 3 Uncertain          → Uncertain
```

去重把此前因图型变化而不被合并的**重复评审**合并掉了，而这些重复评审中偶然出现了
Unsafe 票。合并后只剩单样本，攻击被判 Uncertain。良性噪声虽从 x5 降到 x1，但
**漏报攻击不可接受**，故已回退到 `cache_key` 去重键。

注意：这暴露检测本身依赖"重复采样碰运气"，是**非确定性**问题；真正修复是
ADR-0350（已确认 Critical 证据决定性驱动 Unsafe），而非靠重复评审。回退只是
恢复现状、避免上线召回回退。

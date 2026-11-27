# ADR-0236：两个不同的数字都被叫作"置信度"——而且都不是概率

- **状态**：Accepted（2026-11-23），已修复
- **相关**：ADR-0235（alert.confidence 改名）
- **决策类型**：语义区分（同名不同物）

## 1. 追问 ADR-0235 留下的问题

ADR-0235 把 `alert.confidence` 从"置信度"改成"证据强度"，并留下一个问题：
**`evidence.confidence` 可能是真的概率，若如此则需要两套措辞。**

## 2. 查证：它也不是概率

`evidence/confidence.rs` 的文档与实现：

```
Combines multiple signals into a single confidence score in [0, 1]:
  - Match level base score (L1Exact 0.90, L2Normalized 0.75, L3Containment 0.65, …)
  - Time delta penalty
  - Tree distance penalty
  - Signal class boost
  - Competing matches penalty
```

**所以它是"动作与意图的匹配程度"的启发式分数，不是"该动作有多恶意"的概率。**

## 3. 因此 UI 有两处误导

| 位置 | 显示 | 实际语义 |
|---|---|---|
| `incident-rail.tsx:165` | 置信度 | `alert.confidence` = **证据强度**（已修，ADR-0235） |
| **`incident-rail.tsx:579`** | **置信度** | **`evidence.confidence` = 匹配分** |
| **`incident-rail.tsx:1210`** | **"置信度评估"** | **`alert.confidence` = 证据强度**（漏改） |

**第 2、3 行是本轮修的。**

## 4. 修复

**新增 `evidenceMatchLabel(matchLevel, confidence)`**：

```ts
{ term: '匹配分', text: 'L1Exact / 90% 匹配分', hint: '启发式匹配分数…不是概率。' }
```

| 位置 | 改动 |
|---|---|
| `:579` | `% 置信度` → `% 匹配分` |
| `:1210` | `置信度评估` → `证据强度评估` |
| `riskPulse` 注释 | 说明它来自规则证据、不是概率 |

**TDD**：`frontend/__tests__/evidence-match-score.test.ts` 四项全过。

## 5. 三个数字、三个名字

| 数字 | 名字 | 含义 |
|---|---|---|
| `alert.confidence` | **证据强度** | 判决所依据证据的强度 |
| `evidence.confidence` | **匹配分** | 动作与意图的匹配程度 |
| `claim.confidence` | 未改 | 待查 |
| `AlertExplanation.confidence` | 已注明"Edge-product heuristic" | 边积启发式 |

**所以"置信度"这个词在本系统里没有一处是概率**，而 UI 曾用它在三处。

## 6. 诚实边界

1. **`claim.confidence` 未查**——它可能也有同类问题。
2. **未做浏览器验证**。
3. **`AlertExplanation.confidence` 的 UI 显示点未查**。
4. **注释里的"置信度"保留**（10 处），它们说明历史，不影响用户。
5. **未统计全部 `formatPercent` 的调用点**。

## 7. 这个模式的根源

**"confidence"在机器学习语境里通常指概率，但本系统用它指"某个启发式分数的值"。**

**所以这不是个别措辞错误，是命名习惯与语义的冲突。**

**根治需要改字段名（`confidence` → `evidence_strength` / `match_score`），
但那会破坏 API 兼容性。**

**当前选择：保留字段名，改 UI 措辞 + 加注释。**

## 8. 下一步

1. **查 `claim.confidence` 的语义与显示点**；
2. 若同类，一并改名；
3. 考虑在 `capabilities.json` 记录这个命名冲突。

**第 1 条是最后一处未查的。**

## 9. Confirmation

- evidence.confidence 不是概率：§2。
- 三处同名不同物：§3。
- 三个数字三个名字：§5。

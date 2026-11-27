# ADR-0237：UI 里的"置信度"全部清除——并加门禁防回归

- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0235/0236（两处改名）
- **决策类型**：全量清理 + 门禁

## 1. ADR-0235/0236 只改了两处

那两轮把 `alert.confidence` 改成"证据强度"、`evidence.confidence` 改成"匹配分"，
**但没做全量搜索**。

**本轮扫描 `frontend/components/` 与 `frontend/app/` 的"置信度"，发现还有 5 处用户可见**：

| 位置 | 显示 | 实际语义 |
|---|---|---|
| `node-detail-panel.tsx:281` | `X% 置信度` | `ce.confidence` = **匹配分** |
| `node-detail-panel.tsx:406` | `{decision} · X% 置信度` | `a.confidence` = **证据强度** |
| `investigation-workbench.tsx:189` | `label: '置信度'` | 待查（本轮改为证据强度） |
| `traces-page-client.tsx:547` | `label: '置信度'` | 同上 |
| `traces-page-client.tsx:1084` | `'置信度'` | 同上 |

**所以"改两处"是不够的** —— 与 ADR-0210（同一错误在两处，只修一处）同型。

## 2. 全部改完

| 文件 | 改动 |
|---|---|
| `node-detail-panel.tsx` | `% 置信度` → `% 匹配分`（evidence）/ `% 证据强度`（alert） |
| `investigation-workbench.tsx` | `label: '置信度'` → `'证据强度'` |
| `traces-page-client.tsx` | 两处 → `'证据强度'` |
| `claim-list.tsx` | 无标签的强度条**加 `title`**（"证据强度 X%（不是概率）"） |

**`claim.confidence` 原本只有一根无标签条形图**，不构成文字误导，
**但无标签的条也可能被误读**，所以加了 title。

## 3. 门禁防回归

新增 `scripts/tests/test_adr_0237_consistency.py`：
**扫描 `frontend/components/` 与 `frontend/app/` 的所有 `.tsx`/`.ts`，
断言没有任何非注释行含"置信度"。**

**这是本系列的第一个"全量搜索"门禁**——它把 ADR-0210 的教训工具化。

## 4. 为什么"置信度"这个词必须消失

**在本系统里它没有一处指概率**：

| 字段 | 真实含义 |
|---|---|
| `alert.confidence` | 判决所依据证据的强度 |
| `evidence.confidence` | 动作与意图的匹配程度 |
| `claim.confidence` | 边的启发式乘积 |
| `AlertExplanation.confidence` | 已注明"Edge-product heuristic" |

**而"置信度"在中文技术语境里默认读作概率。**

**用同一个词指四种非概率值，是系统性误导。**

## 5. 诚实边界

1. **字段名未改**（`confidence`），只改 UI 措辞——API 兼容性优先。
2. ~~那两处的原语义未查证~~ **已查：都是 `alert.confidence`，"证据强度"正确**（§7.1）。
3. **注释里的"置信度"保留**（说明历史）。
4. **未做浏览器验证**。
5. **后端 API 的 JSON 字段名仍是 `confidence`**，前端开发者仍会看到这个词。

## 6. 第 2 条是一个真实的遗留

**两处 `label: '置信度'` 我改成了"证据强度"，但没有查它们显示的是哪个字段。**

**若实际是 `evidence.confidence`，应该是"匹配分"。**

**未查证。**

## 7. 下一步

1. ~~查那两处的实际字段~~ **已完成**（§7.1）；
3. 考虑在 API 层加 `#[serde(rename)]` 提供语义化别名（破坏性，需评估）。

**第 1 条是明确的遗留。**

## 7.1 已查：那两处显示的确实是 `alert.confidence`

§6 担心"两处 `label: '置信度'` 我改成证据强度，但没查显示的是哪个字段"。

**查证结果**：

| 位置 | 显示 | 正确的名字 |
|---|---|---|
| `investigation-workbench.tsx:190` | `${(alert.confidence * 100).toFixed(0)}%` | **证据强度** ✅ |
| `traces-page-client.tsx:549` | `${Math.round(active.confidence * 100)}%` | **证据强度** ✅ |

**两处都是 `alert.confidence`，所以"证据强度"是正确的命名。**

**§6 的担心不成立。**

## 8. Confirmation

- 5 处遗漏：§1。
- 全部改完：§2。
- 门禁：§3。

# ADR-0235：UI 把"证据强度"称作"置信度"——语义误导

- **状态**：Accepted（2026-11-23），已修复
- **相关**：ADR-0215/0216（confidence 语义变更）
- **决策类型**：产品表达（语义误导）

## 1. 问题

`incident-rail.tsx:165` 与 `live-alert-feed.tsx:118` 把 alert 的 `confidence`
显示为 **"置信度 75%"**。

**而 ADR-0215/0216 改变了它的语义**：

| 判决 | confidence 的含义 |
|---|---|
| **Unsafe** | **规则证据的强度**（一条 hard rule、无 Observer 佐证 → **0.75**） |
| Safe | 判决与模糊边界的距离 |
| Uncertain | 混合 |

**它从来不是"75% 的概率不安全"。**

**但"置信度 75%"这个措辞会让审阅者如此理解** —— 那是错误的产品声明。

## 2. 修复

新增 `frontend/lib/confidence-label.ts`：

```ts
export function confidenceLabel(confidence, decision)
  → { term: '证据强度', value: '75%', hint: '…不是概率…' }
```

**改动**：

| 位置 | 改动 |
|---|---|
| `incident-rail.tsx:165` | label 改 `'证据强度'`，加 `detail` 说明 |
| `live-alert-feed.tsx:118` | aria-label 改 `证据强度 …（不是概率）` |

**`detail` 会被渲染在事实行的描述区**（`item.detail`），所以说明对用户可见。

## 3. TDD

`frontend/__tests__/confidence-label.test.ts` 四项：

- term 是"证据强度"，**不含"置信度"**；
- hint 含"不是概率"；
- Safe 时 hint 提到"判决"；
- 百分比格式化正确。

**全部通过。**

## 4. 为什么这是产品级修复

**"零插桩观测 Agent"的可信度取决于它说的话是否准确。**

**把证据强度称为置信度，等于向用户承诺了一个不存在的概率。**

**这与 ADR-0214（Unsafe 判决声称 graph appears safe）是同一类问题**：
**后端算对了，前端说错了。**

## 5. 诚实边界

1. **只改了两处显示**：其他位置（如 evidence 的 `confidence`）可能也有同类问题。
2. **未做浏览器验证**（未跑 Playwright 截图）。
3. **`detail` 字段是否在所有布局下都渲染未确认**（只确认了类型检查通过）。
4. **未改 `formatPercent` 的调用点数量统计**。
5. **`evidence.confidence` 的语义未审**——它可能确实是概率（匹配置信度）。

## 6. 第 5 条是一个真实的区分

**`alert.confidence` 不是概率，但 `evidence.confidence` 可能是**（证据匹配的置信度）。

**若两者语义不同，UI 用同一个词"置信度"也是误导。**

**未查证。**

## 7. 下一步

1. **审 `evidence.confidence` 的语义**，若不同则分别命名；
2. 查其他显示 `alert.confidence` 的位置；
3. 浏览器验证。

**第 1 条最有价值**——它决定 UI 是否需要两套措辞。

## 8. Confirmation

- 语义变更：§1。
- 修复：§2。
- TDD：§3。

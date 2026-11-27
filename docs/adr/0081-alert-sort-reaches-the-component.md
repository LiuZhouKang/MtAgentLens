# ADR-0081：排序能力到达组件层——分诊链路真正交付

- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0079（后端排序）、ADR-0080（API 校验 + store）
- **决策类型**：产品交付（把"能力存在"变成"用户可用"）

## 1. 三轮追踪的同一个模式

| ADR | 做了什么 | 用户能看到吗 |
|---|---|---|
| 0079 | 后端 `get_alerts_by_weight` + `?sort=weight` | ❌ |
| 0080 | API 客户端 + store `setAlertSort` | ❌ |
| **0081** | **页面排序 + 切换控件** | ✅ |

连续三轮都在修同一类缺口：**数据层做了、API 做了、store 做了，但用户还看不到**。
这不是巧合——每层单独测试都绿，没有测试断言"用户在界面上能用"。

## 2. 决策：纯函数排序 + 轻量控件

**排序抽成纯函数**（`frontend/lib/alert-sort.ts`）：

```ts
orderAlertsForDisplay(alerts, sort): ResponsibilityAlert[]
```

- 返回新数组，**不修改输入**；
- `time`：时间倒序；
- `weight`：decision → severity → 时间（**时间只作末位 tiebreak**）。

**为什么在前端排序而不是每次请求后端**：
- 分面过滤与排序是两个正交维度，客户端组合更灵活；
- 切换是**即时**的，不产生网络往返；
- 后端排序（ADR-0079）仍保留，供 API 消费者使用。

**两处排序键必须一致**——若前后端不一致，切换排序时列表会跳动。这条写进了
`alert-sort.ts` 的注释。

**控件**（`AlertSortToggle`）：两个 `aria-pressed` 按钮（时间/证据），
重复点击已选项**不触发**（避免无意义的重新加载丢掉滚动位置）。

## 3. 接入

页面（`investigations-page-client.tsx`）：

```
alerts → filterAlertsByFacet（分面）→ orderAlertsForDisplay（排序）→ useAlertModels
```

顺序重要：**先过滤再排序**。反过来会让分面计数与列表顺序脱节。

## 4. 实测

| 层 | 验证 |
|---|---|
| 纯函数 | 5 个测试：time 序、weight 序、同 decision 内 severity、不改输入、空/单元素 |
| 控件 | 3 个测试：默认选中时间、点击触发切换、重复点击不触发 |
| 页面 | 接入后全量 672 个前端测试通过 |

## 5. 诚实边界

1. **未做真实浏览器验证**：vitest 用 jsdom。Playwright E2E **未运行**——视觉布局、
   焦点顺序、暗色主题下的对比度**未验证**。
2. **控件位置未经设计评审**：直接放在分面控件上方，没有与设计稿对齐。
3. **后端排序现在冗余**：前端自己排序后，`?sort=weight` 对 UI 不再必要。它仍是
   有效的 API 能力（供脚本/第三方），但**两条路径的一致性靠人工保证**——
   没有测试断言前后端排序结果相同。
4. **`confidence` 未参与前端排序**：后端用它作第三键，前端只用了 decision →
   severity → 时间。**这是真实的不一致**（见 §6）。
5. **未测大列表性能**：每次切换都重排全部告警。几百条无妨，几万条**未测**。

## 6. §5.4 的不一致需要说明

后端 `get_alerts_by_weight` 的排序键是：

```
decision → severity → confidence DESC → timestamp DESC
```

前端 `orderAlertsForDisplay` 的是：

```
decision → severity → timestamp DESC
```

**少了 confidence**。这意味着同 decision、同 severity 的告警，前后端可能给出不同
顺序。

**为什么本轮没对齐**：ADR-0065 测得 `confidence` 的 AUROC 只有 0.53——把它作为
区分手段本身就值得怀疑。贸然在前端复制一个弱信号，不如先决定它是否该留在排序里。

**这是已知的技术债，不是疏忽。** 下一步应决定：要么两边都去掉 confidence，要么
两边都保留并加一致性测试。

## 7. Confirmation

- `frontend/lib/alert-sort.ts` + `frontend/__tests__/alert-sort-order.test.ts`（5 测试）。
- `frontend/components/investigation/alert-sort-toggle.tsx` +
  `frontend/__tests__/alert-sort-toggle.test.tsx`（3 测试）。
- `frontend/components/investigation/investigations-page-client.tsx`：排序接入。
- 门禁：`vitest`（672）、`scripts/verify.sh`、研究 pytest。

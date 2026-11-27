# ADR-0078：分诊链路闭环——API → UI，并用真实 HTTP 验证

- **状态**：Accepted（2026-11-23），已实现并端到端验证
- **相关**：ADR-0077（API 暴露 triage）、ADR-0076（写入 triage）
- **决策类型**：能力闭环（把"字段存在"变成"运维可见"）

## 1. 上轮留下的两个缺口

ADR-0077 §5 明确记录：

1. **UI 未消费**：`triage_tier` 到了 API，但前端类型里没有它，界面上看不到；
2. **无端到端 HTTP 测试**：只单元测了 `read_final_verdict`，没验证路由与序列化。

本轮把两个都补上。

## 2. 前端：类型 + 展示

**类型**（`frontend/lib/api.ts` 与 `run-selector.tsx` 各一处）：

```ts
triage_tier?: 'low' | 'moderate' | 'high' | 'critical';
boundary_crossings?: number;
```

两个字段都是**可选**，注释写明"缺失表示未分诊，不是 low"——与 ADR-0077 的
"不发明缺失值"纪律一致。

**展示**（`entryLabel`）：`Uncertain` 的 run 现在显示 `待复核·高`，而不是统一的
`待复核`。

```ts
const tier = entry.run.final_verdict?.triage_tier;
const base = tier ? `待复核·${TRIAGE_LABELS[tier]}` : '待复核';
```

`TRIAGE_LABELS` 紧邻 `entryLabel` 定义，避免两个映射漂移。

## 3. 端到端 HTTP 测试

用既有的 `RunFixture` + `issue_get` 走完整 `handle_request`：

1. 写 summary + alerts DB（后者创建 live schema）；
2. 向 `runs` 插入 `final_decision='Uncertain'` 与
   `decision_provenance_json=["observer_uncertain:x1","triage:high","boundary_evidence:250"]`；
3. `GET /api/runs/triage-run`；
4. 断言响应体 `final_verdict.triage_tier == "high"` 且 `boundary_crossings == 250`。

**这补上了 ADR-0077 §5.2 的缺口**：现在验证的是"客户端真的收到"，而不只是
"解析函数返回了"。

## 4. 实测

| 层 | 验证 |
|---|---|
| 数据层 | `runs.decision_provenance_json` 含 `triage:`（ADR-0076 重放确认） |
| 单元 | `read_final_verdict` 解析正确（ADR-0077 的 2 个测试） |
| **HTTP** | **`GET /api/runs/{id}` 返回 `triage_tier`（本轮新增）** |
| **UI** | **`待复核·高` 出现在 run label（本轮新增）** |

测试数：Rust 1828（+1）、前端 658（+2）、研究 pytest 2607。

## 5. 诚实边界

1. **UI 只在 `run-selector` 展示**：`/overview`、`/investigations` 等页面是否也该
   显示分诊等级**未评估**。selector 是最小可见位置，不是完整方案。
2. **无排序/筛选**：API 返回 tier，但列表不支持按 tier 排序。运维仍需人工扫视。
3. **`待复核·高` 是中文硬编码**：项目其他 UI 文案也是中文，但**未接入 i18n**。
4. **端到端测试只覆盖一个 tier**：`high`。`low`/`moderate`/`critical` 的映射
   由前端单测覆盖，但未走 HTTP。
5. **未验证真实浏览器的渲染**：vitest 用 jsdom，不是真实浏览器。Playwright E2E
   **未运行**。

## 6. 这轮的方法论价值

**"写了字段但没人读"这类缺口很难被发现**，因为：

- 单元测试全绿（解析逻辑对）；
- 类型检查通过（字段是可选的）；
- 没有测试断言"客户端收到"。

只有把链路画出来（`DB → read_final_verdict → run_summary_value → handle_request →
client → UI`）并逐段验证，才能发现中间断了一环。

ADR-0077 发现了 API 层断裂，本轮补上了 HTTP 与 UI 两层。**这条链现在闭合了。**

## 7. Confirmation

- `frontend/lib/api.ts`、`frontend/components/system/run-selector.tsx`：类型与 label。
- `frontend/__tests__/run-selector.test.tsx`：
  `shows the triage tier on an Uncertain run`、
  `does not invent a tier for a Safe run`。
- `collector/src/server/web.rs`：
  `handle_request_serves_the_triage_tier_on_the_run_summary`。
- 门禁：`cargo test`（1828）、`vitest`（658）、`scripts/verify.sh`、研究 pytest。

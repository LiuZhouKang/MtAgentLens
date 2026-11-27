# ADR-0080：非法排序参数必须报错，并让前端真正可用

- **状态**：Accepted（2026-11-23），已实现并端到端验证
- **相关**：ADR-0079（告警按证据排序）、ADR-0078（链路闭环）
- **决策类型**：API 契约严谨性 + 产品可用性

## 1. 两个缺口（ADR-0079 §5 记录）

1. **`sort` 参数无校验**：`?sort=bogus` 静默回退到 recency；
2. **前端未接入**：`?sort=weight` 可用，但 UI 仍调默认端点。

## 2. 决策一：非法值返回 400

```rust
let alert_sort = match alert_sort_param(req.uri().query()) {
    Ok(sort) => sort,
    Err(value) => {
        return Ok(bad_request_json(&format!(
            "unknown sort value {value:?}; expected \"time\" or \"weight\""
        )));
    }
};
```

解析收敛到一个函数 `alert_sort_param`，返回 `Result<AlertSort, String>`：

| 输入 | 结果 |
|---|---|
| 无参数 | `Ok(Time)` |
| `sort=` / `sort=time` | `Ok(Time)` |
| `sort=weight` | `Ok(Weight)` |
| 其它 | `Err(value)` → 400 |

**为什么静默回退是危险的**：调用方无法区分"我要的排序生效了"和"我的参数被忽略了"。
一个把 `sort=sev` 拼错的前端会看到时间序结果，并以为自己拿到了严重度序。

## 3. 决策二：前端接入

**API 客户端**（`frontend/lib/api.ts`）：

```ts
getAlerts: (id: string, sort: 'time' | 'weight' = 'time') => ...
```

- `time`（默认）**不发 `sort` 参数**，保持历史请求形状；
- `weight` 发 `?lean=1&sort=weight`——`lean` 与 `sort` 是**正交**选项，必须共存。

**Store**（`frontend/lib/store.ts`）：

- 新增 `alertSort: 'time' | 'weight'` 状态；
- 新增 `setAlertSort(sort)`：记录选择，有活动 run 时重新加载；
- **加载 run 时沿用当前排序**（`api.getAlerts(runId, get().alertSort)`），否则切换
  run 会把用户的排序选择丢掉；
- 重新加载失败时写 `errorMessage` 而**不静默保留旧顺序**——否则开关显示证据序、
  列表却是时间序。

## 4. 实测

| 层 | 验证 |
|---|---|
| 解析 | `handle_request_rejects_an_unknown_alert_sort`（400 + 错误信息含 `sort`） |
| 接受 | `handle_request_accepts_the_known_alert_sorts`（`time`/`weight` 均 200） |
| 客户端 | `getAlerts` 默认不发 `sort=`、`weight` 发 `sort=weight` 且保留 `lean=1` |
| Store | 默认 `time`；切 `weight` 重新加载并传参；无 run 时只记录状态不发请求 |

测试数：Rust 1833（+2）、前端 664（+6）。

## 5. 诚实边界

1. **UI 组件未加切换按钮**：store 与 API 已就绪，但**没有可见的控件**让用户切换。
   `setAlertSort` 目前只能由代码调用——这是与 ADR-0078 同类的问题，本轮推进到
   store 层，**未到组件层**。
2. **`sort` 只校验值，不校验重复**：`?sort=time&sort=weight` 会取第一个（`time`）。
   未定义语义，也未测试。
3. **`confidence` 仍是排序第三键**：ADR-0065 测得 AUROC 0.53，把它作为主要区分
   手段值得怀疑。**未改**。
4. **未测大列表性能**：`ORDER BY` 带三个 `CASE` 无法走索引。
5. **400 响应体格式未与其它错误统一**：`bad_request_json` 是既有 helper，但
   `alerts` 端点的其它错误（如 `alerts_schema_error`）用 500。**未审计一致性**。

## 6. 下一步

第 1 条是这条链的最后一段：**组件层**。

`/traces` 或告警面板需要一个排序切换（默认"时间"、可切"证据"），并把它接到
`setAlertSort`。做完之后，ADR-0079 → 0080 这条"让分诊可用"的工作才算真正交付到
用户手上。

## 7. Confirmation

- `collector/src/server/web.rs`：`AlertSort`、`alert_sort_param`、400 分支、2 个
  HTTP 测试。
- `frontend/lib/api.ts`、`frontend/lib/store.ts`：排序参数与状态。
- `frontend/__tests__/api-live.test.ts`（+3）、
  `frontend/__tests__/store-alert-sort.test.ts`（3 个新测试）。
- 门禁：`cargo test`（1833）、`vitest`（664）、`scripts/verify.sh`、研究 pytest。

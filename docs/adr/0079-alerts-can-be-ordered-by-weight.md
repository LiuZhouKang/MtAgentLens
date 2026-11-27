# ADR-0079：告警可按证据强度排序（opt-in，不改默认契约）

- **状态**：Accepted（2026-11-23），已实现并端到端验证
- **相关**：ADR-0076/0077/0078（triage 链路）
- **决策类型**：运维可用性（让有限的注意力投向最该看的地方）

## 1. 现象：告警只按时间排序

`get_alerts_desc` 是 REST `/alerts` 的契约，排序键只有一个：

```sql
ORDER BY timestamp_ns DESC
```

实测（`role-progressive` 场景）：`Critical`/`Unsafe` 与 `Info`/`Safe` 按钟表交错。
加上 64/93 的 run 判 `Uncertain`，运维队列被低信号行淹没，少数决定性行被埋掉。

## 2. 决策：新增 opt-in 排序，不动默认契约

**不修改 `get_alerts_desc`**——它的注释明确写着 "the REST `/alerts` contract"，
静默改排序会破坏所有既有消费者。

新增：

```rust
pub fn get_alerts_by_weight(&self, run_id: &str) -> Result<Vec<ResponsibilityAlert>>
```

排序是**全序且稳定**：

```sql
ORDER BY
  CASE decision WHEN 'Unsafe' THEN 0 WHEN 'Uncertain' THEN 1 ELSE 2 END ASC,
  CASE severity WHEN 'Critical' THEN 0 WHEN 'Warning' THEN 1 ELSE 2 END ASC,
  confidence DESC,
  timestamp_ns DESC
```

**时间是最末的 tiebreak，不是主键**——一条旧的 `Unsafe` 必须排在新的 `Safe` 之前。

API：`GET /api/runs/{id}/alerts?sort=weight`。

## 3. 两条测试层次

1. **DB 层**（`reader.rs`）：直接插入三行不同 decision/severity，断言
   `get_alerts_by_weight` 的顺序。刻意按"最旧的决定性行先插入"，避免把插入顺序
   误当成排序结果。
2. **HTTP 层**（`web.rs`）：走完整 `handle_request`，同时断言
   - 默认 `/alerts` 仍是 recency 序（`["safe-new","unsafe-old"]`）；
   - `/alerts?sort=weight` 是证据序（`["unsafe-old","safe-new"]`）。

**第二个断言是这次改动的关键**：它同时保护了"新功能生效"和"旧契约不变"。

## 4. 实测

| 层 | 结果 |
|---|---|
| DB 排序 | `unsafe-old > uncertain-mid > safe-new` ✅ |
| 同 decision 内 | `critical-old > warning-new > warning-old` ✅ |
| HTTP 默认 | `["safe-new","unsafe-old"]`（recency 不变） ✅ |
| HTTP `?sort=weight` | `["unsafe-old","safe-new"]` ✅ |

测试数：Rust 1831（+3）。

## 5. 诚实边界

1. **前端未接入**：`/alerts?sort=weight` 可用，但 UI 仍调默认端点。**用户看不到
   这个能力**——这与 ADR-0078 修的是同一类问题，本轮只做到 API 层。
2. **`confidence` 的判别力已证不足**：ADR-0065 测得 AUROC 0.53。把它放在排序第三位
   意味着同 decision、同 severity 的告警主要按一个弱信号排。**未评估**这样排是否
   比按时间更好。
3. **`sort` 参数无校验**：`?sort=bogus` 会静默回退到 recency。**没有报错**，
   消费者可能误以为自己拿到了证据序。
4. **未测大列表性能**：`ORDER BY` 带三个 `CASE` 表达式无法走索引。对几百条告警
   无所谓，对几万条**未测**。
5. **只支持一种非默认排序**：没有 `sort=severity` 或 `sort=time_asc`。

## 6. 下一步

第 1、3 条是明确的缺口：

- **前端接入**：告警列表加排序切换，默认 recency、可切证据序；
- **参数校验**：`?sort=` 只接受已知值，否则 400——静默回退是危险的，因为调用方
  无法区分"我要的排序"和"你给我的排序"。

第 2 条值得单独思考：既然 `confidence` 判别力弱（AUROC 0.53），也许排序应改用
**证据数量**（boundary crossings / claim 数），而不是 confidence。这需要先测量
两者在告警层面的排序质量。

## 7. Confirmation

- `collector/src/responsibility/persistence/reader.rs`：`get_alerts_by_weight` + 2 个
  DB 层测试。
- `collector/src/server/web.rs`：`sort=weight` 解析、`serve_alerts_api` /
  `serve_alerts_from_db` 参数透传、1 个 HTTP 层测试。
- 门禁：`cargo test`（1831）、`scripts/verify.sh`、研究 pytest。

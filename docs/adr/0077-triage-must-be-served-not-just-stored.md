# ADR-0077：分诊信息必须被服务，而不只是被存储

- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0076（triage 写入 provenance）
- **决策类型**：分层缺口修复（数据层 → API 层）

## 1. 现象：写了字段，没人读

ADR-0076 把 `triage:{low|moderate|high|critical}` 写进
`runs.decision_provenance_json`，理由是让运维能排序 `Uncertain` 队列。

但完整链路是：

```
runs.decision_provenance_json  →  ???  →  运维
```

中间那一环**不存在**。`read_final_verdict`（`server/web.rs`）只 select 四列：

```sql
SELECT final_decision, final_severity, final_authority, final_alert_id
FROM runs WHERE run_id = ?1 ...
```

**`decision_provenance_json` 从未被查询。**

所以 ADR-0076 的改动对使用者是**不可见的**——数据在库里，API 不返回，UI 看不到。

## 2. 决策：在 verdict 响应里暴露分诊字段

`read_final_verdict` 增加一列，并解析两个 token：

| provenance token | 响应字段 | 类型 |
|---|---|---|
| `triage:high` | `triage_tier` | string |
| `boundary_evidence:250` | `boundary_crossings` | number |

链路验证：`read_final_verdict` 在 `run_summary_value`（`web.rs:2103`）被调用，
其返回值直接进入 `/api/runs/{id}` 的 payload。

## 3. 两条纪律

1. **不发明缺失值**：run 没有 tier 时**不写** `triage_tier` 字段（而不是写 `null`
   或 `"unknown"`）。单测 `final_verdict_omits_absent_triage_fields` 钉住。
   理由：`Safe` 的 run 本来就没有分诊等级，给一个默认值会让消费者以为它被分诊过。
2. **解析失败不报错**：`decision_provenance_json` 解析失败时跳过（verdict 仍返回）。
   一个损坏的 provenance 不该让整个 verdict 不可读——那会让一次数据问题变成一次
   可用性事故。

## 4. 实测

- 单测：`final_verdict_surfaces_the_triage_tier_and_boundary_count`
  （插入含 `triage:high` / `boundary_evidence:250` 的行，断言两个字段都被服务）
- 单测：`final_verdict_omits_absent_triage_fields`（`Safe` 行，断言两个字段都不出现）
- 重放确认数据侧存在：`Uncertain` 的 run 确实带 `triage:low` 等 token。
- `cargo test`：1827 passed。

## 5. 诚实边界

1. **只验证到 API 层，未验证 UI**：前端是否展示 `triage_tier` **未做**。ADR-0076
   §7.5 说"前端展示未做"，本 ADR 只推进了一层（数据 → API），UI 仍未消费。
2. **未做端到端 HTTP 测试**：现有测试直接调 `read_final_verdict`，没有走完整
   `handle_request` 路径。理由是现有 HTTP helper 使用固定的 `env/runs` 目录，
   构造带 triage 的真实 run 成本较高。**这是测试覆盖的缺口**。
3. **`boundary_crossings` 与 `triage_tier` 可能不一致**：两者都从 provenance 解析，
   但 provenance 是历史写入的——如果某个 run 只有 `triage:` 没有
   `boundary_evidence:`（跨越数 <100），API 会返回 tier 但没有 count。
   这是**预期行为**（ADR-0072 只在 ≥100 时写 count），但消费者需要知道。
4. **未提供排序/筛选参数**：API 返回字段，但 `/api/runs/{id}/alerts` 不支持
   `?sort=triage`。运维仍需客户端排序。

## 6. 下一步

第 1、4 条是明确的缺口：**UI 消费 + API 排序**。

但更重要的是第 2 条：**缺少端到端 HTTP 测试**意味着"API 返回了什么"只被单元测试
保证，没被真实请求验证过。下一轮应补一个走完整 `handle_request` 的测试。

## 7. Confirmation

- `collector/src/server/web.rs`：`read_final_verdict` 增加
  `decision_provenance_json` 列与解析逻辑。
- 单测（2 个新增，见 §4）。
- 门禁：`cargo test`（1827）、`scripts/verify.sh`、研究 pytest。

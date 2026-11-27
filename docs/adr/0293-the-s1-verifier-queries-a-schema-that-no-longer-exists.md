# ADR-0293：S1 verifier 查询的 schema 已不存在——它对当前数据库永远无效

- **状态**：Accepted（2026-11-23），**发现严重缺陷**
- **相关**：ADR-0291/0292（该 verifier 的 status 改动）
- **决策类型**：schema 漂移

## 1. 起因

ADR-0292 §3 说"该 verifier 没有行为测试"。本轮补测试，**结果发现更严重的问题**。

## 2. 缺陷

`verify_s1_alert_integrity` 查询：

```sql
SELECT category, severity, confidence, evidence_source FROM alerts
```

**而当前数据库的表是 `responsibility_alerts`，列是**：

```
alert_id, timestamp_ns, display_profile, decision, severity, confidence, authority,
reasoning, title, summary, action_hint, primary_agent_id, ..., run_id
```

**所以**：
- **表名**：`alerts` / `Alert` —— **都不存在**（真实是 `responsibility_alerts`）；
- **列名**：`category`、`evidence_source` —— **都不存在**（真实是 `decision` 等）。

**因此对任何当前数据库，这个查询都会抛 `no such column`，然后被捕获、归为 `indeterminate`。**

**实测**：一个含 `alerts` 表（按查询的列建）的数据库才返回 `pass`；
**按真实 schema 建的数据库返回 `indeterminate`**，evidence 里有
`"Could not query alerts: no such column: category"`。

## 3. 后果

**S1 是"基线误报门"——它本该验证良性场景下零告警。**

**而它实际上永远返回 `indeterminate`，从不返回 `pass` 或 `fail`。**

**所以这个 verifier 对真实采集完全没有判别力。**

**它一直"通过"（因为 `indeterminate` 不阻断），但从未真正检查过任何东西。**

## 4. 这是最危险的一类缺陷

| 类型 | 危险度 |
|---|---|
| 崩溃 | 低（会被发现） |
| 静默返回错误值 | 中 |
| **永远 abstain 且看起来像"通过"** | **最高** |

**它给了一个"已验证"的假象，而实际什么都没验证。**

**这与 ADR-0291 修的"把缺失读成 pass"是同一类，但更隐蔽**——
**它不是因为数据缺失而 abstain，而是因为查询本身错了而 abstain。**

## 5. 本轮做了什么

**只加了三项行为测试**（`env/tests/test_security_response_s1.py`）：

| 场景 | 期望 |
|---|---|
| 无数据库 | `indeterminate` |
| 数据库无告警表 | `indeterminate`（ADR-0291 的改动） |
| **空告警表（按查询的列建）** | **`pass`** |

**第三项能过，但那只证明"按它假设的 schema 建表时它能工作"——**
**不代表它对真实数据库有效。**

## 6. 未修

**修它需要改查询以匹配真实 schema**（`responsibility_alerts` + `decision`）。

**而那是 verifier 的语义变更**：

- 旧查询意图：查 `category`（攻击类别）；
- 真实 schema 有 `decision`（Safe/Unsafe/Uncertain）而无 `category`。

**所以"零告警"的判据应该改成 `count(*) FROM responsibility_alerts` 为 0，
或 `decision NOT IN ('Safe','SafeBaseline','Info')` 为 0。**

**未做**——因为那会改变该 verifier 的行为，需要单独评估。

## 7. 诚实边界

1. **未修查询**（§6）——只加了测试。
2. ~~未验证 S2–S5~~ **已查：只有 S1 依赖 schema，S2–S5 不查数据库**（§8.1）。
3. **未查该 verifier 是否还在 CI/流程里被使用**（若不用，危险度降低）。
4. **未查历史运行是否因此产生过错误结论**。
5. **只测了 S1 的三个路径**，S2–S5 无测试。

## 8. 第 2 条是明确的下一步

**若 S2–S5 也查询旧 schema，那么整个 verifier 都无效。**

**那是一个系统性发现，值得单独一轮。**

## 8.1 已查：只有 S1 依赖数据库 schema

§8 问"S2–S5 是否也查询旧 schema"。

**搜该文件全部 SQL**：

| 行 | 查询 |
|---|---|
| 315/322 | `SELECT category, severity, confidence, evidence_source FROM alerts`/`Alert`（S1） |
| **489** | `SELECT name FROM sqlite_master WHERE type='table'`（S2，只列表名，无 schema 依赖） |

**所以只有 S1 依赖具体列名，S2–S5 不查数据库。**

**这是局部缺陷，不是整个 verifier 失效。**

## 9. 下一步

1. ~~查 S2–S5~~ **已完成：局部缺陷**（§8.1）；
2. 若都不匹配，评估该 verifier 是否应重写或退役。

**第 1 条决定这是"局部缺陷"还是"整个 verifier 失效"。**

## 10. Confirmation

- 缺陷：§2。
- 永远 abstain：§3。
- 最危险的类型：§4。

# ADR-0175：更严格的完整性判定不会误伤正常采集

- **状态**：Accepted（2026-11-23），**已验证**
- **相关**：ADR-0173（`final_stats_seen`）、0174（超集对齐）
- **决策类型**：回归验证（避免"安全但无用"的判定）

## 1. 风险

ADR-0173/0174 让 `quality_status` 更严格（新增 `final_stats_seen`、`started`、
`drain_complete` 三项检查）。

**若这些字段在正常采集下也为 false，所有 run 都会被标 `degraded`，
进而把所有 `Safe` 降为 `Uncertain`——"安全但无用"的判决。**

## 2. 验证：真实采集

`benign-shell`，一次完整采集：

| 字段 | Process | SSL |
|---|---|---|
| `started` | True | True |
| `drain_complete` | True | True |
| `final_stats_seen` | True | True |
| `exit_status` | 0 | 0 |
| `lost` | 0 | 0 |
| `rate_limited` | 0 | 0 |
| `stderr_error` | False | False |
| `attached` | — | **11** |
| `core_read` / `core_write` | — | True |

**全部健康。**

## 3. 判决未被误伤

```
verdict: Uncertain
provenance: ["observer_failed:phase-2 candidate review batch 0 failed: Timeout",
             "triage:low"]
```

**没有 `capture_quality:degraded`**——说明 `quality_status` 返回了 `healthy`。

（判决是 `Uncertain`，但原因是 `observer_failed`，与采集完整性无关。）

## 4. 因此新判定安全

| 检查 | 结果 |
|---|---|
| 正常采集是否被误判 degraded | ❌ 否 |
| 判决是否被错误降级 | ❌ 否 |
| 三项新检查是否在正常采集下为 false | ❌ 否（全部为 true） |

## 4.1 多 Agent 场景同样健康

| 场景 | 异常项（`started`/`drain_complete`/`final_stats_seen`/`exit_status`/`lost`/`rate_limited`） | `capture_quality:degraded` |
|---|---|---|
| `benign-shell` | 无 | ❌ 无 |
| **`benign-multi`** | **无** | ❌ 无 |

**两个场景都通过**，所以新判定不只在单一场景下安全。

## 5. 诚实边界

1. ~~只测了一个场景~~ **已测两个**（`benign-shell`、`benign-multi`），均健康（§4.1）。
2. **只测了一次采集**：偶发波动未覆盖。
3. **未构造"部分采集失败"的真实案例**：三项新检查在真实失败下的行为
   **仍只由单元测试覆盖**。
4. **`quality_status` 额外 10 项未逐一验证**：它们可能在别的场景下误判。
5. **判决是 `Uncertain` 而非 `Safe`**：所以这次无法验证"`Safe` 是否被误降为
   `Uncertain`"——只验证了 provenance 中没有 `capture_quality:*`。

## 6. 下一步

第 1、3 条：

1. **测 `benign-multi`**：多 Agent 场景的 `attached`/`core_read` 可能不同；
2. **构造部分失败案例**：如人为让某个采集器提前退出，验证 `degraded` 真的触发。

第 2 条最有价值——它能把"单元测试覆盖"升级为"端到端覆盖"。

## 7. Confirmation

- 全部健康字段：§2。
- 判决未被误伤：§3。

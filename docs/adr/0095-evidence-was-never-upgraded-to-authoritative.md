# ADR-0095：evidence 从未升级为 Authoritative——重放一致性检查一直空转

- **状态**：Accepted（2026-11-23），已实现并在新采集上验证
- **相关**：ADR-0094（置信度聚合）、ADR-0044（重放忠实）
- **决策类型**：分层错位（阶段 2 升级了 claims/alerts，漏了 evidence）

## 1. 起因：审计 `confidence` 的下游

ADR-0094 把链置信度从乘积改成最弱环，担心影响下游。审计发现两处消费者：

1. `main.rs` 的样本导出；
2. `replay.rs:1300` 的**持久化一致性检查**（`stored_f32_matches` 用 bit 级比较）。

第 2 处暴露出更大的问题——顺着它查到 `validate()` 的 implementation fingerprint 守卫，
再查到 `evidence_persisted=0`。

## 2. 发现：evidence 全是 Provisional

新采集的 `benign-shell`：

| 表 | Authoritative | Provisional |
|---|---|---|
| `responsibility_claims` | 2 | 4 |
| `responsibility_alerts` | 1 | 2 |
| **`correlation_evidence`** | **0** | **10,000** |

`get_authoritative_evidence` 的 SQL 是：

```sql
WHERE run_id = ?1 AND phase LIKE 'Authoritative%'
```

**它永远返回空。** 因此 replay 的 evidence 一致性检查：

```
evidence_persisted=0
evidence_replayed=30711
evidence_matched=0
```

**检查一直在跑，但什么都没检查。**

## 3. 根因：阶段 2 漏了 evidence 重写

`finalize` 路径（阶段 2）会：

- 重新持久化 claims（带 `Authoritative` phase）；
- 重新持久化 alerts；
- 构建并持久化 tracebacks。

**但没有重写 evidence。** 阶段 1 写入的 `Provisional` 行就一直留着了。

值得说明的是：**writer 早就支持升级**——

```sql
ON CONFLICT(run_id,evidence_id) DO UPDATE SET
  ... phase=excluded.phase
```

所以缺的不是机制，是**调用**。

## 4. 修复与验证

在 finalize 中、traceback 持久化之前，用 authoritative phase 重写 `evidence_snapshot`。

新采集对比：

| | Authoritative | Provisional |
|---|---|---|
| 修复前 | **0** | 10,000 |
| 修复后 | **20,718** | 10,000 |

replay 对比：

| 指标 | 修复前 | 修复后 |
|---|---|---|
| `evidence_persisted` | **0** | **20,718** |
| `evidence_matched` | 0 | **20,704** |
| `alerts_matched` | 1 | 1 |

**匹配率 99.93%**——重放的 evidence 一致性检查现在真正工作了。

## 5. 这个缺陷为什么长期没被发现

1. **检查不报错，只是空转**：`persisted_count=0` 会让 `Comparison` 认为"没有缺口"
   （因为 `has_gap()` 比较的是 persisted vs replayed 的**多集差**，0 对 0 没有差）。
2. **`status=parity_gap` 来自另一个 section**（`causal_links_comparison`），掩盖了
   evidence 的静默失效。
3. **历史语料本来就没有 evidence**（ADR-0051 前），所以"0"看起来正常。

**一个从不失败的检查，比没有检查更危险**——它给出了虚假的信心。

## 6. 诚实边界

1. **只测了一个场景**（`benign-shell`）。
2. **`evidence_matched=20704` 而非 20718**：14 条差异**未诊断**。
3. **重写整个 evidence 快照有性能成本**：20,718 行 upsert。大语料下**未测**。
4. **未审计 `alerts_matched=1` 是否也是同类问题**（样本太小，无法判断）。
5. **`causal_links_comparison` 的 `parity_gap` 仍未解决**：本轮只修了 evidence section。

## 7. 下一步

第 5 条是明确的下一个目标：**`causal_links_comparison` 的 parity gap**。

它现在唯一剩下的 gap section。查清它是"数据问题"还是"另一个分层错位"——
方法与本轮相同：找到写入路径与读取路径，看两者是否一致。

## 8. Confirmation

- `collector/src/responsibility/runtime/runtime.rs`：finalize 中的 evidence 升级。
- `collector/src/responsibility/persistence/reader.rs`：
  `authoritative_evidence_is_readable_after_an_upgrade_write`。
- 新采集对比：`/tmp/rc-conf`（0）vs `/tmp/rc-ev`（20,718）。
- 门禁：`cargo test --lib`（1840）、`scripts/verify.sh`。

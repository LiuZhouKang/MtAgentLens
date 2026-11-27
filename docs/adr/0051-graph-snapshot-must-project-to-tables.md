# ADR-0051：图快照必须投影到 `graph_nodes`/`graph_edges`（一次，不是每次 trigger）

- **状态**：Accepted（2026-11-23），已实现并实测验证
- **相关**：ADR-0048/0049/0050（Phase 2 恢复链）、ADR-0029（写入局部性）
- **决策类型**：数据一致性（快照与表是两个视图，不是两个真相）

## 1. 现象

ADR-0048 让 Phase 2 真正运行之后，采集的 DB 里出现了完整的 `frozen-analysis`
checkpoint、`agent_identities`（4 条 Authoritative）、`wam_assessments`（3）与
`cers_certificates`（3），但：

```
graph_snapshots: 6 nodes / 5 edges     ← 快照有内容
graph_nodes:     0                     ← 表为空
graph_edges:     0
```

## 2. 根因

`runtime` 只写 `graph_snapshots`，**从未写 `graph_nodes`/`graph_edges`**。
而这两张表有六个消费者：

| 消费者 | 用途 |
|---|---|
| `PersistenceReader::get_graph` | 读取历史图 |
| `scripts/evaluation/overhead_report.py` | 开销报告 |
| `scripts/evaluation/trace_packager.py` | trace 打包 |
| `scripts/evaluation/baseline_rca.py` | RCA 基线 |
| `scripts/evaluation/binary_verdict_bootstrap.py` | 判决 bootstrap |
| `scripts/data-server.py` | 数据服务 |

**六个读者全部看到空图，而快照是满的。** 这不是"设计选择"，是一个从未被发现的
一致性缺口——直到 Phase 2 能跑通、快照开始有内容，它才显现。

## 3. 决策

**在 finalize 时把快照的 nodes/edges 投影写入表，恰好一次。**

关键纪律：
- **单一真相**：投影的行来自构建快照的**同一批** `Vec`（`graph_snapshot.nodes` /
  `.edges`），不是重新推导的第二份事实。
- **一次，不是每次 trigger**：每 trigger 重写会让行数变成 O(triggers) 倍的重复。
  原有的"no per-trigger graph rows"不变式保留，只是从"零行"改为"一行投影"。
- **不破坏 strict replay**：`ReplayExecutor::reauthoritative` 只读
  `analysis_checkpoints`，从不读这两张表（已核实）。因此投影是**纯增量**，
  replay 的纯度不受影响。

## 4. 实测验证

同一场景（`svf-000`，`g3_live_batch.py`）：

| 指标 | 修复前 | 修复后 |
|---|---|---|
| `graph_nodes` | 0 | **6** |
| `graph_edges` | 0 | **5** |
| `graph_snapshots` | 6 nodes / 5 edges | 不变 |
| `agent_identities` | 4 | 4 |
| `frozen-analysis` | 存在 | 存在 |

## 5. 顺带确认的两件事（都是负结果，如实记录）

1. **`responsibility_claims = 0` 是良性场景的正常结果**，不是缺陷：
   告警文本明确写 `Observer review complete — no claims generated`。良性任务没有
   违规，claim builder 不该凭空造 claim。
2. **关联稀疏是场景特性**：`svf-000` 有 11,054 个 action，但只有 **21 个**与
   workspace 相关（其余是 `/proc`、动态库等噪声），因此
   `correlation_evidence = 3`。对比 FuxiBench 的 `benign-api-doc`：
   4,027 actions 中 212 个与 workspace 相关，产生 **1,300 条**关联。
   **关联数量由场景的动作密度决定，不是采集缺陷。**

## 6. 诚实边界

1. **本次只验证了单场景**（`svf-000`）。批量 60 模板的重采未在本轮执行，
   因此"FPR 上界可重算"仍**未**在本轮达成。
2. **`capture_quality` 仍为 `degraded`**：该场景的 `status` 是 `unknown`
   （TLS 探针目标未解析，因为场景不走 TLS）。这不阻塞决策层，但会让
   `decision_provenance_json` 带上 `capture_quality:degraded`——论文引用时必须
   区分"决策层可达"与"采集质量健康"。
3. **投影增加写放大**：每个 run 多写 `nodes + edges` 行。对 6 节点的良性场景可忽略，
   但对上千节点的攻击场景需要重新测量写速率（ADR-0029 的
   `B/event` 预算门禁会覆盖这一项）。

## 7. Confirmation

- 回归测试：`finalize_persists_one_snapshot_and_no_per_trigger_graph_rows`
  （断言行数等于快照规模，不是零）、
  `successful_sensitive_open_has_identical_live_and_replayed_facts`
  （断言投影存在，同时 pin 住"replay 不依赖表"这一真实不变式）。
- 契约测试：`scripts/tests/test_adr_0051_consistency.py`。
- 门禁：`cargo test`（1802）、`scripts/verify.sh`。

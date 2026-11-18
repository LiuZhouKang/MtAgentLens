---
status: accepted
date: 2026-11-17
---

# 0029 — 遥测写入局部性：单一 `(run_id, timestamp_ns)` 索引与时间有序 ID

## Context

10M process 合成负载修复每事件全量克隆后，route 达到 184k ev/s，writer 成为
唯一瓶颈：`persistence.dropped_before_writer = 2,853,457`（约 57% 的 action
记录），10M 只写 958MB。量化结果（`docs/research/2026-11-16-realtime-slo.md`
§25）：

- writer 实测 54k 行/s（18.6µs/行）；零丢包对照下 1.005M 行 / 18.7s。
- 同一 DB 副本上再插 100k 行的纯 SQLite 下限（WAL、`synchronous=NORMAL`、
  每 1000 行一个事务）：

| 变体 | µs/行 | 行/s |
|---|---:|---:|
| 现状：3 个二级索引 + 随机 UUID 主键 | 9.88 | 101k |
| 单一 `(run_id, timestamp_ns)` 索引，主键仍随机 | 8.10 | 124k |
| 同上 + UUIDv7 形态主键 | **4.25** | **235k** |
| 同上 + 纯递增主键 | 4.48 | 223k |
| 去掉 `action_id` 唯一索引（INTEGER 主键） | 1.18 | 847k |

两个结构性问题：

1. `actions` 的**唯一读查询**是
   `WHERE run_id = ? ORDER BY timestamp_ns ASC`（`reader.rs::get_actions`），
   但现有三个索引没有一个覆盖它。实测执行计划：
   `SEARCH actions USING INDEX idx_actions_run (run_id=?)` +
   `USE TEMP B-TREE FOR ORDER BY`。也就是说每次读都要排序整个 run。
   同时 `idx_actions_process` 在全部 Rust/前端/脚本代码中**没有任何消费
   者**（`process_start_time_ns` 只出现在 SELECT 列表里），`idx_actions_ts`
   也不被该查询使用。
2. `action_id` 是随机 UUIDv4 文本主键。它是 rowid 表上的一条独立唯一索引，
   每行落在 B-tree 的随机叶子；在 1GB 级 DB 上这一项占约 6µs/行。

## Decision

### 1. `actions` 只保留服务唯一查询的复合索引（schema v8）

- 删除 `idx_actions_run`、`idx_actions_ts`、`idx_actions_process`；
- 新建 `idx_actions_run_ts(run_id, timestamp_ns)`。

理由：一个索引同时满足过滤与排序，插入时对单个活跃 run 近似顺序追加，
读路径不再需要 TEMP B-TREE。3 个索引收敛成 1 个是净简化，不是新增路线。

### 2. 新生成的 ID 使用 UUIDv7（时间有序）

`types/ids.rs` 中 `newtype_id!` 的 `new()` 与 `ClaimId::new()` 改为
`Uuid::now_v7()`；`from()`/`from_key()` 不变。仍然全部是 UUID 文本，
格式、序列化、replay 契约不变；语义上从“无序随机”变为“毫秒时间有序 +
随机后缀”。`ClaimId::from_key` 的确定性构造不受影响。

## Consequences

- 同负载插入成本从 9.88µs/行降到约 4.25µs/行（2.3×），writer 从 101k
  提升到约 235k 行/s，高于 10M process 负载的约 92k action/s，留出余量。
- 读 `get_actions` 从“索引 + 临时 B-tree 排序”变为有序索引扫描。
- DB 页数下降（实测 106,510 → 99,519 页，约 −6.6%）。
- 迁移 v8 只是 DDL：`DROP INDEX IF EXISTS` ×3 + `CREATE INDEX IF NOT EXISTS`。
  重建旧索引即可回退；ID 变更一次性向前，旧行保留原 v4 值（ID 是不透明
  字符串，混合版本不影响任何查询）。
- 不采用 INTEGER 主键 / 去掉 `action_id` 唯一索引（847k 行/s）：那会放弃
  `INSERT OR IGNORE` 的 replay 幂等性，是语义退让，收益不需要。
- 不采用 `cache_size`（+8%）与 `prepare_cached`（mixed-1M −4%），见 §25.5。

## 验证

- schema 测试断言 v8 之后 `actions` 的索引集合恰好是
  `{sqlite_autoindex_actions_1, idx_actions_run_ts}`；
- ID 测试断言新 ID 是 UUIDv7 且跨毫秒单调；
- `get_actions` 顺序测试；
- 10M process 重测 `persistence.dropped_before_writer`。

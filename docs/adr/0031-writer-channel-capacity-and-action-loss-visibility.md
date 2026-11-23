---
status: accepted
date: 2026-11-18
---

# 0031 — Writer 通道容量 32k，并区分 action 丢失与其它记录丢失

## Context

单写 SQLite writer 通过有界 `mpsc` 接收记录；通道满时 `write()` 非阻塞丢弃并
计数 `dropped_before_writer`。10M process 合成负载在
`channel_capacity=8192`、`batch_size=1000` 下实测：

- `dropped_before_writer = 1,717 / 998`（两次）；
- 保留 DB 中 `actions = 4,999,382 / 5,000,000`，即 **618 条 action 行缺失**；
- 计数器无法区分“丢的是 identity 记录还是 action 记录”，因此“持久化完整”
  这一结论依赖人工 `COUNT(*)`，不可直接观测。

## Decision

1. `WriterConfig::default().channel_capacity` 从 4096 改为 **32,768**
   （`batch_size`/`batch_interval_ms` 不变）。生产 `main.rs` 使用
   `..Default::default()`，因此直接生效。
2. `PersistenceWriter` 增加 `lost_action_count`，仅当被丢弃记录是
   `PersistRecord::Action` 时递增；`m0_metrics.persistence` 暴露
   `dropped_actions_before_writer`。`dropped_before_writer` 语义不变（总数）。
3. 不改变写线程模型、不新增第二写者、不改变 schema。

## Consequences

10M process（`taskset 8-15`，单对/多对实测）：

| capacity | wall | route | peak | dropped_total | dropped_actions | DB actions |
|---:|---:|---:|---:|---:|---:|---:|
| 8,192 | 54.05s / 56.04s | 248.6k / 241.3k | 832MB | 1,717 / 998 | 0 | 未逐次核对 |
| 32,768 | 56.05s / 55.53s | 241.6k / 241.7k | 832MB | **0** | **0** | — |

2M 三轮：capacity 8192 出现 1,491 / 1,284 / 956 条丢弃（其中 150 条 action）；
capacity 32768 三轮全部 **0 丢弃**，wall 10.29/9.94/9.99s 与 8192 的
10.03/10.10/10.70s 同一量级（无显著回归）。

10M 保留 DB（capacity 32768）：`actions = 5,000,000 / actions_produced
5,000,000`，DB 1.90GB，`dropped_before_writer=0`。

结论：容量提升消除了 10M/2M 的通道丢弃，且端到端墙钟无回归；action 丢失
从此可直接观测，不需要人工 COUNT 才能发现。

## Confirmation

- `persistence::writer::tests::full_channel_counts_action_drops_separately`
  断言非 action 丢弃不计入 `lost_action_count`；
- `m0_metrics.persistence` 同时给出总数与 action 子集；
- 10M/2M bench 的 `dropped_before_writer` 与保留 DB 行数继续作为验收条件；
- 回退方式：恢复 `channel_capacity` 默认值并删除 action 子集计数器即可，
  无 schema/协议影响。

## Addendum 2026-11-18 — 磁盘满可观测性

`WriteFailureSink` 增加 sticky `storage_exhausted` 标志：SQLite
`DiskFull` / `ReadOnly` / disk I/O error 被分类为“存储不可写”，
`m0_metrics.persistence.storage_exhausted=true` 后不再只是计数，而是显式
health 信号；行级约束错误不置位。测试
`storage_exhaustion_is_sticky_and_classified` 覆盖三种错误码与 sticky 语义。

## Addendum 2026-11-18 (2) — flush 在存储失效时必须报错

真实满盘复现（`docs/research/2026-11-16-realtime-slo.md` §33）发现：`storage_exhausted`
置位后，`flush()` 仍可能因“当前无打开事务”而返回 `Ok(())`，使 finalize 把失败的
持久化报告成“干净 flush”。这与本 ADR 的“可观测、不伪造”目标冲突。

修复：`PersistRecord::Flush` 分支在 `commit_batch` 成功后再检查 sticky
`storage_exhausted`；已置位则返回 `Err`。回归测试
`flush_reports_failure_when_storage_is_exhausted` 与真实 tmpfs 端到端
`collector/tests/live_disk_full.rs` 覆盖。无 schema/协议/第二路径改动。

### 分类修正 2026-11-18 — `CannotOpen` 不属于存储耗尽

原先 `SQLITE_CANTOPEN` 也被归为"存储不可写"。审计后移除：

- 它表示**数据库打不开**（目录缺失、权限不足、文件被替换），发生在
  `Connection::open`，由 `PersistenceWriter::new` 直接返回构造错误，**不会**
  出现在 writer 循环的逐次写入路径上；
- 把它当作"磁盘满"会给出错误的运维指向（去查磁盘空间，而真实原因是配置或
  文件损坏）；
- 回归测试 `cannot_open_is_not_classified_as_storage_exhaustion` 锁定该边界，
  `storage_exhaustion_is_sticky_and_classified` 继续覆盖 DiskFull/ReadOnly。

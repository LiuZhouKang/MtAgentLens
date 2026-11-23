---
status: proposed
date: 2026-11-18
---

# 0032 — 责任库保留边界：按 run 删除，默认 dry-run

## Context

责任库（`responsibility.db`）**没有任何保留策略**：`persistence/` 中不存在
`DELETE FROM`、轮转或保留窗口逻辑；`src/server/retention.rs` 是 **dry-run**，
且只处理 `env/runs` **目录**（文件级），完全不涉及 SQLite 行。

实测增长（默认 glibc、cap=512、mixed 合成负载）：

| 规模 | DB 总大小 |
|---|---:|
| 10M events | 741 MB |
| 20M events | 1467 MB |
| **速率** | **72.6 MB / 1M events** |

按 24h @ 21k ev/s（约 1823M events）推算约 **132 GB**，且无任何清理机制。
ADR-0031 建立了"丢失必须可观测"的原则；保留策略缺失使"磁盘写满"成为
**不可观测的失败模式**——它不会报错，只会让下一次写入变成 `SQLITE_FULL`
（ADR-0031 已把该错误归为存储耗尽）。

### 保留边界应当围绕哪张表

500k mixed 负载保留 DB 后按 `dbstat` 实测（40MB）：

| 对象 | 大小 | 占比 |
|---|---:|---:|
| `actions`（表） | 20.6 MB | 50.3% |
| `sqlite_autoindex_actions_1` | 9.5 MB | 23.2% |
| `idx_actions_run_ts` | 6.2 MB | 15.1% |
| `responsibility_alerts` | 2.7 MB | 6.7% |
| `analysis_checkpoints` | 1.6 MB | 4.0% |
| 其余 7 张非空表 | < 0.3 MB | < 1% |

**`actions` 及其两个索引合计 88.6%**。非空表共 12 张，其余合计不足 1.5%。
因此保留策略的实质是"删旧 actions"，删其它表对体量无意义。

`actions` 同时有 `run_id` 与 `timestamp_ns` 两列，且 `idx_actions_run_ts`
是 `(run_id, timestamp_ns)` 索引——按 run 或按时间删除都有索引可用。

## Decision

本 ADR 只**定义边界与安全条件**，不实现删除。理由：删除是不可逆操作，
且当前无任何生产使用数据支撑"保留多久合适"。

1. **保留单元是 run，不是行**。删除按 `run_id` 整组进行：一个 run 的
   `actions` / `graph_*` / `analysis_checkpoints` / `responsibility_alerts`
   必须一起删，否则外键与重放契约会指向缺失行。按时间戳删单行会撕裂 run。
2. **默认 dry-run，与 `retention.rs` 现有语义一致**。真正的删除必须是
   **显式 opt-in**（环境变量 + 显式确认），且默认关闭。
3. **删除前必须有备份**。沿用 `schema.rs` 已有的 `VACUUM INTO` 备份路径，
   备份成功是删除的前置条件，失败则不删。
4. **删除必须可观测**。至少上报：候选 run 数、候选字节数、实际删除行数、
   删除后 `VACUUM` 前后的文件大小。遵循 ADR-0031 的"丢失必须可见"原则。
5. **保护活跃 run**。当前 `current_run_id` 及其依赖链永不进入候选集。
6. **保留窗口是运行参数，不是编译期常量**。默认建议（待生产数据校准）：
   `max_runs`、`max_age_days`、`max_bytes` 三者取"或"（任一超限即产生候选），
   与 `retention.rs` 的 `RetentionPolicy` 字段保持一致，避免第二套策略语言。

## Consequences

- **不做**：本轮不实现删除，库仍会无界增长。已用门禁守住**速率**
  （`verify.sh` 的 `DB write rate <= 130 B/event`，实测 mixed 107.3），
  因此"行宽变胖"这类回归会被拦；但"总量无限增长"仍未解决。
- **风险**：按 run 整组删除需要维护表间依赖清单。遗漏一张表会产生孤儿行，
  或让重放契约读到不完整 run。实现前必须先列出完整依赖闭包并有测试。
- **风险**：`VACUUM` 需要约等于库大小的临时空间；132GB 库的 VACUUM 不现实。
  因此长期方案可能需要**按 run 分库**或**分区表**，而不是"一个大库 + 删除"。
  这一点必须在实现前用实测确认，不能假设。
- **正面**：把"磁盘写满"从静默失败变成有定义的运维动作，与 ADR-0031 的
  可观测性原则一致。

## Alternatives considered

1. **按时间戳删单行**：被否决。会撕裂 run，重放与 traceback 会读到半个 run。
2. **固定上限 + 自动删最旧**：被否决（本轮）。没有生产数据支撑窗口值，
   自动删除可能在一次事故调查中删掉正需要的证据。
3. **按 run 分库文件**：值得考虑，但属于架构变更，需要单独 ADR 与实测
   （分库后跨 run 查询、备份、迁移都要重新设计）。
4. **只加监控不删除**：短期可行（本轮已做速率门禁），但不解决 132GB/24h。

## 依赖闭包（已用实测回答，2026-11-18）

对 200k mixed 负载保留的 DB（31 张表）实测：

- **30 / 31 张表有 `run_id` 列**；唯一例外是 `schema_version`（元数据表，与 run 无关）；
- **外键共 9 条，只涉及 4 对父子关系**：

| 子表 | 父表 | 列 |
|---|---|---|
| `correlation_evidence` | `actions` | `action_id`, `run_id` |
| `correlation_evidence` | `intents` | `intent_id`, `run_id` |
| `graph_edges` | `graph_nodes` | `source_node_id`/`target_node_id`, `run_id` |
| `responsibility_tracebacks` | `responsibility_claims` | `claim_id`, `run_id` |

**外键是真实生效的**（`PRAGMA foreign_keys=ON` 下单独删 `actions` 会被拒绝：
`FOREIGN KEY constraint failed`），所以删除顺序不是可选项。

**正确顺序（端到端验证通过）**：

```text
1. correlation_evidence        (引用 actions, intents)
2. graph_edges                 (引用 graph_nodes)
3. responsibility_tracebacks   (引用 responsibility_claims)
4. 其余 26 张有 run_id 的表    (无子表引用，顺序无关)
5. runs                        (最后)
```

实测按此顺序删除一个完整 run：**40,254 行，无外键错误**，
删除后 `PRAGMA integrity_check = ok`、`PRAGMA foreign_key_check` 为空、
该 run 剩余行数 0。

## VACUUM 与文件大小（已用实测回答，2026-11-18）

初稿担心"`VACUUM` 在 132GB 库上不现实 → 可能推翻整个方案"。**实测推翻了这个担忧**，
但机制与初稿设想的不同。

### 实测（40MB 库，删除一个完整 run）

| 阶段 | 文件大小 | `freelist_count` |
|---|---:|---:|
| 删除前 | 41.3 MB | 0 |
| 删除 100,552 行后 | **41.3 MB** | **9,976** |
| `VACUUM` 后 | **0.5 MB** | 0 |

即：**SQLite 删行不缩文件**（页进 freelist），这是初稿担忧的来源。但——

### 关键发现：freelist 会被新数据复用

删除后连续写入 5 轮、每轮 3 万行（共 15 万行，超过被删的 10 万行）：

| 轮次 | 文件大小 | freelist |
|---|---:|---:|
| 1 | 41.3 MB | 9,161 |
| 3 | 41.3 MB | 7,497 |
| 5 | 41.3 MB | 5,833 |

**文件始终 41.3 MB，freelist 单调下降** → 新 run 复用被删 run 的页。
继续写到 freelist 耗尽（=0）后，文件才按实际数据量增长（41.3 → 47.1 → 53.8 MB），
这是真实数据占用，不是浪费。

### 结论（修正初稿）

1. **不需要频繁 `VACUUM`**。在"写新 run + 删旧 run"的稳态下，文件大小稳定在
   **历史峰值**，而不是无限增长。这正是保留策略想要的效果。
2. `VACUUM` 变成**可选的峰值回收**：只有在峰值远超当前需要时才做一次。
3. `auto_vacuum` 当前为 `0 (NONE)`，**保持 NONE 即可**——`auto_vacuum=FULL`
   会在每次删除时做页迁移，代价是写放大；`INCREMENTAL` 需要 `VACUUM` 才能
   对已有库生效，且仍需显式 `PRAGMA incremental_vacuum` 调用。
4. **`VACUUM` 的临时空间需求等于库大小**，所以在 132GB 库上确实不可行——
   但既然不需要频繁 VACUUM，这不构成阻塞。若确实需要收缩，应走"新建库 +
   迁移保留 run"而不是原地 VACUUM。

### 仍需注意

- 文件大小 = **历史峰值**。若某次异常产生一个超大 run，峰值会被永久抬高
  （除非 VACUUM）。保留策略无法解决这一点，需要监控峰值。
- 未实测 WAL 模式下的行为差异（本次测试未显式启用 WAL）。

## 并发安全（已用实测回答，2026-11-18）

问题是"删除是否需要停机窗口"。实测答案：**不需要**。

### 测试 1：删除与写入并发

一个连接持续 `INSERT`（`busy_timeout=5000`），另一连接在同一时刻删除一个完整 run：

| 指标 | 结果 |
|---|---|
| 删除行数 | 60,352 |
| 删除错误 | **无** |
| 并发写入行数 | 12,648 |
| 写入错误 | **无** |
| `integrity_check` | **ok** |
| `foreign_key_check` | **空** |
| 被删 run 剩余行 | **0** |

### 测试 2：压力（短超时 + 大事务）

写线程用 `busy_timeout=100ms` 高频写入，删除方用 `BEGIN IMMEDIATE` 包住整个
run 的删除（6.54 秒的大事务）：

| 指标 | 结果 |
|---|---|
| 删除耗时 | 6.54 s |
| 删除行数 | 60,352 |
| 写线程成功 | **22,175** |
| 写线程 busy | **0** |
| 写线程其它错误 | **0** |

即使删除是一个 6.5 秒的长事务，写线程**一次都没遇到 `SQLITE_BUSY`**。

### 为什么可行

生产库是 `journal_mode=WAL`（`schema.rs` 的打开路径设置）。WAL 的读写不互斥：
读事务看到快照，写事务串行化但不阻塞读。删除是一个写事务，与另一个写事务
串行，但**不会阻塞读取**，且 `busy_timeout`（rusqlite 默认 5000ms）会处理
短暂的写锁竞争。

### 结论

**不需要停机窗口**。删除可以按 run 在线执行，前提是：

1. 删除方使用 `busy_timeout`（不要设 0）；
2. 整批删除放在**单个事务**里（要么整 run 删完，要么完全不删）；
3. 删除方**不**执行 `VACUUM`（VACUUM 需要独占，会阻塞写入；见上文结论——
   本来也不需要频繁 VACUUM）。

### 仍需注意

- 未测试"删除期间进程被 SIGKILL"的行为。单事务意味着未提交则回滚，理论上安全，
  但**未实测**；
- 未测试多个删除方并发（当前设计只有一个清理者）；
- 6.54 秒/6 万行的删除耗时随 run 大小线性增长；一个百万行的 run 可能需
  数十秒，期间写事务会排队（虽不阻塞读）。

## 候选集估算能力（2026-11-18 已补齐）

ADR 要求 dry-run 报告"删除这个 run 能释放多少字节"，但该能力此前**不存在**。
现已在 `PersistenceReader::estimate_run_bytes(run_id)` 实现：

- 枚举所有非 `sqlite_%` 表，筛出有 `run_id` 列的表；
- `COUNT(*) WHERE run_id=?` × 该表平均行宽（`dbstat` 总页字节 ÷ 行数）；
- `dbstat` 不可用时返回 `None`，**不返回 0**——0 会被误读为"删除无收益"。

用 `dbstat` 而非 `length(payload_json)`：保留决策关心的是**磁盘释放量**（含索引
页与页内碎片），不是 payload 序列化长度。

**未做**：未加 API 端点（ADR 定义边界，不是接口；删除逻辑实现前暴露"删除候选"
接口会诱导误用）。估算基于平均行宽，对行宽分布极不均的 run 有偏差。

## Dry-run 已对外可见（2026-11-19）

`/api/retention` 端点**已扩展**（未新建接口）追加 `database` 段：
`runs_total` / `total_bytes` / `candidates[]` / `candidate_count` /
`candidate_bytes` / `sizes_known`，`dry_run: true` 且**不删除任何行**。

设计要点：
- 复用 `RetentionPolicy` 的 `max_runs` / `max_age_days` / `max_bytes`，
  **不引入第二套策略语言**；
- 新→旧排序，`max_runs` 从尾部算，最新 run 永不被标为候选；
- `total_bytes` 在 `dbstat` 不可用时为 `null`（配 `sizes_known: false`），
  **不用 0**——0 会被误读为"库是空的"；
- `log_file` 由请求上下文传入，不读环境变量。

这使未决问题 #3（窗口默认值）**变得可回答**：部署后该端点持续输出真实 run
大小分布，运维据此定窗口，而非靠合成负载猜。

## 未决问题（实现前必须回答）

1. ~~完整依赖闭包~~ **已解决**。
2. ~~`VACUUM` 可行性~~ **已解决**（不需要频繁 VACUUM）。
3. 保留窗口的默认值：需真实部署的 run 大小分布。
4. ~~删除与运行中 writer 的并发安全~~ **已解决**（WAL 下无需停机窗口）。
5. ~~候选字节数估算能力~~ **已补齐**（`estimate_run_bytes`）。

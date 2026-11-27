# ADR-0187：per-run 状态在 run 开始时重置——未分类工具名也属于此类

- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0186（未分类工具名记录）
- **决策类型**：run 边界语义

## 1. 问题

ADR-0186 §6.3 记录：

> `UNCLASSIFIED_TOOLS` 是进程级静态。若一个 collector 进程跑多个 run：
> run A 的未分类工具会出现在 run B 的 `capture_quality` 里。
> **这可能是"特性"，也可能是"缺陷"。**

## 2. 证据：`start_run` 的重置清单

`runtime.rs:1105-1130` 在开始新 run 时重置：

```rust
self.observer_cache.clear_task_bound();
self.provenance.clear();
self.captured_request_contexts.clear();
self.review_evidence.clear();
self.evidence_dropped_missing_buffer_intent = 0;
self.claim_evidence_refs_pruned = 0;
...
self.attribution_actor = None;
self.baseline_action_cursor = 0;
```

**注释明确写**：

> No Observer verdict or provenance span may survive into a new run.
> Research plane is per-run: no WAM evidence, certificate or revision may survive
> into the next session.

**所以设计意图是清晰的：每个 run 的状态独立。**

## 3. 因此 `UNCLASSIFIED_TOOLS` 应重置

它不是"部署级配置"（那是环境变量），而是**"这个 run 遇到了哪些未识别工具"**——
**这是 per-run 的观测数据**，与 `provenance`、`review_evidence` 同类。

**已修复**：`start_run` 里调用
`tool_vocabulary::reset_unclassified_tool_names()`。

## 4. 区分：哪些是 per-run，哪些是进程级

| 状态 | 作用域 | 理由 |
|---|---|---|
| `MTAGENTLENS_EXTRA_*` 环境变量 | **进程级** | 部署配置，不随 run 变 |
| `UNCLASSIFIED_TOOLS` | **per-run** | 本次 run 的观测数据 |
| `provenance` / `review_evidence` | per-run | 同上 |
| `CAPTURE_HEALTH` | **进程级** | 采集器健康，跨 run 持续 |

**这个区分之前不清晰**——`UNCLASSIFIED_TOOLS` 是新的静态状态，容易被当成进程级。

## 5. 诚实边界

1. **未端到端验证**：需要"run A 有未分类工具、run B 没有"的场景，
   而当前无法构造（无 agent 活动）。
2. **`start_run` 是否被多次调用未验证**：只从代码看到它能重置状态，
   但**没有实测"同一进程跑两个 run"**。
3. **`CAPTURE_HEALTH` 是进程级**：若它也应按 run 重置，那是另一个问题，
   **未评估**。
4. ~~未审计其他进程级静态~~ **已审计 5 个，全部是进程级配置**（§6.1），
   无同类缺陷。
5. ~~`reset` 的位置可能被 early return 跳过~~ **已查并加测试守护**（§6.2）：
   `init_session` 无 early return，且反证测试有效。

## 6. 第 4 条值得跟进

`tool_vocabulary` 的静态状态是本轮新加的。**但项目里可能还有其他
进程级静态被误当 per-run 使用。**

**方法**：`grep "static .*Mutex\|OnceLock\|AtomicU"` 找出所有静态状态，
逐一判断作用域。

**这是可系统化的工作**，且与本轮同源。

## 6.1 已审计：其余 5 个静态都是进程级配置（正确）

| 静态 | 位置 | 内容 | 作用域 |
|---|---|---|---|
| `PREFIXES` | `runtime.rs:23` | 环境变量解析结果 | ✅ 进程级正确 |
| `WAM_DEBUG` | `runtime.rs:39` | 环境变量开关 | ✅ 进程级正确 |
| `ACCOUNTABILITY_EVIDENCE_CONTRACT` | `accountability_evidence.rs:18` | 常量契约 | ✅ 进程级正确 |
| `START` | `observer/provider.rs:183` | 进程启动时间 | ✅ 进程级正确 |
| `AGENT_COMM_OVERRIDE` | `identity/union_find.rs:51` | 环境变量解析 | ✅ 进程级正确 |
| **`UNCLASSIFIED_TOOLS`** | `tool_vocabulary.rs:194` | **本次 run 的观测数据** | ✅ **已修为 per-run** |

**结论：只有 `UNCLASSIFIED_TOOLS` 是观测数据，其余都是配置/常量——作用域判断全部正确。**

**所以不存在同类的 run 边界缺陷。**

## 6.2 已验证：`init_session` 无 early return，且测试锁定该保证

`init_session`（`runtime.rs:1099`）内**没有 early return**，reset 在函数第 26 行
（`current_run_id` 赋值前）。

新增测试 `init_session_clears_unclassified_tool_names`：

1. 先分类一个未知工具名，确认被记录；
2. 调用 `init_session()`；
3. 断言记录已清空。

**反证有效**：临时移除 reset 后测试失败
（`a new session must not inherit the previous run's unclassified names`）。

**所以这个保证现在有测试守护**——若将来有人在 reset 前插入 early return，测试会红。

## 7. 下一步

第 4 条已完成（§6.1）：5 个静态全部是配置/常量，作用域正确。

**本轮工作到此闭环**——`UNCLASSIFIED_TOOLS` 是唯一的观测型静态，已修正。

## 8. Confirmation

- `start_run` 的重置清单：§2。
- 已修复：§3。
- 作用域区分：§4。

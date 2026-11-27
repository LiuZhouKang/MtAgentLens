# ADR-0329：agent profile 的 executable 匹配必须预编译

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0318/0327/0328（热路径系列）
- **决策类型**：热路径 / CPU

## 1. 问题

`perf record -F 199 -g` 对真实捕获采样后，用户态第一热点是：

```text
2.54%  <ProfileSet>::matches_executable
```

该函数在**每次进程 spawn 判定**时遍历全部 profile × 全部 match rule，并对每个
`exe_basename` 规则执行 `format!("{}-", rule.value)` —— 每次调用都分配字符串。

## 2. 决策

`ProfileSet` 增加惰性编译的 `ExecutableIndex`：

- `basenames`：精确 basename 集合（HashSet，O(1) 命中）；
- `basename_prefixes`：变体前缀集合（`claude-a2` 匹配 `claude` + `-`/`_`）；
- `path_fragments`：`exe_path_contains` 子串集合。

首次调用时从静态 catalog 编译一次，之后零分配、按集合查找。

## 3. 证据

- perf 采样：`matches_executable` 占用户态 2.54%（修复前）；
- `cargo test --lib` 1932 passed（含
  `custom_named_agent_binary_still_matches_the_profile`、
  `custom_named_agent_binary_is_recognized_by_executable_path` 两个变体匹配回归）。

## 4. 本轮排查后未修复的问题（明确标注）

`evidence_done` 仍占 1.4 s。真实捕获（`a1-u4`）数据：

```text
intents = 4    actions = 196,465    evidence = 27,838
单个 Bash intent 的 evidence = 27,744
```

即**一个 intent 与其进程组内几乎所有 action 都建立了关联**。
`max_candidates_per_action` 只限制"每个 action 保留几个候选 intent"，
不限制反方向。

曾尝试加"单 intent evidence 上限 64"，但被现有回归测试
`correlate_batch_bounds_retained_candidates_for_many_pairs` 否决：该测试固化
**每个 action 必须有归属**这一不变量。丢归属换取性能不可接受。

因此正确的方向不是截断 evidence，而是让**每条 evidence 的图操作变便宜**
（`GraphBuilder::handle` 目前每行都新建 IC 边并做 policy 评估）。
该问题留待后续，`capture_quality` 在高 I/O 场景仍为 `degraded`。

## 5. 边界

- 索引是纯派生数据，catalog 校验逻辑不变；
- 容器内 Agent 观测按指令延后。

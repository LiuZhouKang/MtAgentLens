# ADR-0186：未分类的工具名被记录下来——部署者知道该声明什么

- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0185（部署时可扩展）
- **决策类型**：可观测性（把"看不见"变成"可诊断"）

## 1. 遗留问题

ADR-0185 §6.5 记录：

> **仍未解决"默认集不完整"**：若部署者不知道要声明什么，`Unknown` 依旧。

ADR-0185 给了扩展点（`MTAGENTLENS_EXTRA_SIDE_EFFECT_TOOLS`），
但**部署者怎么知道要填什么？**

当前只能看到"有 intent 被忽略"，**看不到是哪个工具**。

## 2. 实现

`tool_vocabulary` 新增：

```rust
static UNCLASSIFIED_TOOLS: Mutex<Option<BTreeSet<String>>>;

pub fn unclassified_tool_names() -> Vec<String>   // 排序、去重、有上限
pub fn reset_unclassified_tool_names()
```

`classify_intent_class` 返回 `Unknown` 时记录该名字：

```rust
} else {
    record_unclassified(tool_name);
    IntentClass::Unknown
}
```

**上限 32 个**——防止恶意或失控的 agent 无界增长内存。

## 3. 接入 `capture_quality`

`runtime.rs` 在构造 `capture_quality` 时加入：

```rust
let unclassified = tool_vocabulary::unclassified_tool_names();
if !unclassified.is_empty() {
    capture_quality["unclassified_tool_names"] = json!(unclassified);
}
```

**只在非空时写入**——正常采集不增加 payload 体积。

## 4. 效果

部署者现在能看到：

```json
"capture_quality": {
  "unclassified_tool_names": ["my_agent_read", "my_agent_write"]
}
```

**然后直接**：

```bash
export MTAGENTLENS_EXTRA_SIDE_EFFECT_TOOLS=my_agent_read,my_agent_write
export MTAGENTLENS_EXTRA_FILE_MUTATING_TOOLS=my_agent_write
```

**从"我的 agent 看不见"变成"声明这两个名字"。**

## 5. 测试

`unclassified_names_are_recorded`：

- 未知工具被记录；
- 已知工具（`Bash`）不被记录；
- 重复名字折叠；
- `reset` 清空。

**测试必须是并行安全的**：其他测试会并发分类未知名字，所以断言的是
**成员关系**而非整个集合。

**这个细节在第一版被我写错了**（断言 `== vec![...]`），
全量测试时因并行污染失败，改为成员断言后通过。

## 6. 诚实边界

1. ~~未在真实采集上验证~~ **尝试过但不可行**（§8.1）：无 agent 活动时
   没有 `frozen-analysis` checkpoint，也就没有分类过程。**端到端仍未验证。**
2. **上限 32 可能截断**：若某 agent 有 50 个工具名，只会看到 32 个。
   **截断时没有提示。**
3. **全局状态跨 run 累积**：`reset` 只在测试里调用，生产代码未在 run 开始时清空。
   **所以一个进程跑多个 run 时会累积。** 这可能是有意的（同一部署的工具集不变），
   也可能是缺陷——**未确认。**
4. **`Mutex` 在热路径**：`classify_intent_class` 每次 `Unknown` 都加锁。
   **未测量**，但 `Unknown` 应该罕见，所以影响小。
5. **未接入前端/API**：只在 `capture_quality` JSON 里，前端是否展示未查。

## 7. 第 3 条是一个真实的未决问题

`UNCLASSIFIED_TOOLS` 是进程级静态。若一个 collector 进程跑多个 run：

- run A 的未分类工具会出现在 run B 的 `capture_quality` 里；
- 反之亦然。

**这可能是"特性"（同一部署的工具集确实相同），也可能是"缺陷"（混淆了 run 边界）。**

**未决定，也未测量影响。**

## 8. 下一步

第 1、3 条：

1. **端到端验证**：造一个带未知工具的采集，确认 `capture_quality` 出现该字段；
2. **决定 run 边界语义**：run 开始时 `reset` 还是保留？

第 1 条是必须的——否则这个改动只是"代码看起来对"。

## 8.1 端到端验证尝试失败（诚实记录）

尝试用 `record -c python --duration-s 25` 造一个采集：

**采集正常**（`drain_complete: true`、`exit_status: 0`、`final_stats_seen: true`、
`lost: 0`、`status: "healthy"`），**但没有 `frozen-analysis` checkpoint**——
因为没有 agent 活动（未运行 scenario）。

**所以 `unclassified_tool_names` 未触发**——没有未知工具被分类。

**这是预期行为，但意味着端到端验证未完成。**

### 要完成验证需要

1. 一个真实 agent 运行；
2. 该 agent 使用表里没有的工具名；
3. 触发 intent 提取与分类。

**三个条件都不满足**，所以本轮只验证到"代码路径正确"（单元测试）层面。

## 9. Confirmation

- 遗留问题：§1。
- 实现：§2、§3。
- 并行安全的测试细节：§5。

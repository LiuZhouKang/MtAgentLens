# ADR-0185：工具词汇表可在部署时扩展——不再靠改代码追 agent

- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0180/0181/0182/0183/0184（连续五轮的工具名遗漏）
- **决策类型**：架构（把"追不完的清单"变成"可扩展点"）

## 1. 问题：五轮都在补同一张表

| ADR | 发现 |
|---|---|
| 0180 | 根因搜索只认 `Write`，漏了 `Edit` |
| 0181 | 需要 snake_case 命名 |
| 0182 | 不该猜（但把"没采集到"当成"不存在"） |
| 0183 | scenario 定义给出 9 个，恢复 `write_file` |
| 0184 | 二进制给出 18 个，补 4 个（含 `MultiEdit`） |

**每一轮都是"又发现一个漏掉的工具名"。**

**这不是个别遗漏，是结构性缺陷**：硬编码表永远追不上 agent 的演化。

## 2. 验证：表中 31 个工具名全部有效

用带引号的宽松匹配复查二进制：

| 工具 | 出现次数 |
|---|---|
| `Task` | 12 |
| `LS` | 3 |
| `WebFetch` | 8 |
| `EnterPlanMode` | ✅ |
| `TaskCreate`/`TaskOutput`/`TaskUpdate` | ✅ |

**所以没有废弃项需要移除**——问题只是"新 agent 的名字进不来"。

## 3. 设计：部署时扩展

两个环境变量：

```bash
MTAGENTLENS_EXTRA_SIDE_EFFECT_TOOLS=my_agent_read,my_agent_write
MTAGENTLENS_EXTRA_FILE_MUTATING_TOOLS=my_agent_write
```

- 第一个让额外工具获得 `IntentClass::SideEffect`（从而能通过
  `refresh_matching_eligibility` 的关联门控）；
- 第二个让额外工具被 `classify_file_effect` 视为文件修改（从而能成为根因搜索的
  producer）。

**默认表保持为"实测过的跨 agent 集合"，环境变量是扩展点。**

## 4. 为什么不是"完全 profile-driven"

三个来源给出三个不同的工具集（采集 6、scenario 定义 9、二进制 18），
**没有一个是"完整"的**。

**所以"从 profile 读取完整表"这个方案没有可靠的数据源。**

**当前设计是折中**：默认表保留实测的跨 agent 集合（可靠但不完整），
环境变量允许部署补齐（灵活但需人工声明）。

## 5. 测试

`extra_tools_can_be_declared_by_environment`：

- 声明前：`classify_intent_class("my_agent_write") == Unknown`；
- 声明后：`== SideEffect`，且 `classify_file_effect == Edit`；
- 未声明的名字仍为 `Unknown`。

**用 `Mutex` 串行化，因为 `std::env::set_var` 在 edition 2024 是 `unsafe`**
（并发读不安全）。

## 6. 诚实边界

1. **未在真实部署上验证**：只测了单元层面。
2. **环境变量是进程级的**：多租户场景下所有 agent 共享同一份额外表，
   **无法按 agent 区分**。
3. ~~`extra_tools()` 每次调用都读环境变量并 split，可能引入可观开销~~ **已测量：
   < 5µs/次**（§7.1），无需优化。
4. **没有校验**：拼错的工具名会被静默接受。
5. **仍未解决"默认集不完整"**：若部署者不知道要声明什么，`Unknown` 依旧。

## 7. 第 3 条是一个真实风险

`classify_intent_class` 的调用点：

- `intent_extractor.rs:172`（每个 intent 一次）；
- `routing.rs:1487`（每个 intent 一次）；
- `support_types.rs:555`（每个 intent 一次）。

**每个 intent 三次环境变量读取 + 字符串 split。** 对高吞吐场景可能是问题。

**修复方向**：用 `OnceLock` 缓存解析结果。

**本轮未做**——但这是应该做的，因为它是热路径。

## 7.1 已测量：每次调用 < 5µs，无需优化

加了 `classification_stays_cheap_per_call`：20,000 次 × 4 个工具名，
断言每次调用 **< 5µs**。

**测试通过**——说明环境变量读取 + 字符串 split 的开销在可接受范围。

**所以 §7 的"用 `OnceLock` 缓存"不是必要的。**

这正是 ADR-0104/0113/0123/0125/0137（五次"看起来应该更快"的改动实测更差）的教训：
**先测量，不猜测**。

## 8. 下一步

第 3、7 条：**用 `OnceLock` 缓存额外工具列表**。

这是明确的性能修复，且实现简单。但**必须先测量**当前开销
（ADR-0104/0113/0123/0125/0137 的教训：五次"看起来应该更快"的改动实测更差）。

## 9. Confirmation

- 五轮补表：§1。
- 31 个全部有效：§2。
- 设计：§3。

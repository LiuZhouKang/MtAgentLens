# ADR-0197：fd 进入 action 层——标准流占比的原始测量已过时

> **⚠️ 数字已过时（2026-11-23，ADR-0226）**：本文 §3 的「标准流占 71.9%」是
> **自排除修复之前**测的——那时采集器自己的 stdout 写入（`tokio-rt-worker` 线程）占了
> 大部分。ADR-0202 修好自排除后，实测 stdio 只占 **0.2–0.4%**（`benign-shell` 2,059 个
> 内容 I/O 中 4 个、`cf1` 794 中 3 个、`cf2` 828 中 2 个）。
> **所以「过滤 fd ≤ 2 能省 71.9%」这个推论不成立——只能省 0.3%。**
> 本文的**结构性结论仍然成立**（fd 需要进入 action 层才能做过滤与关联），
> 但那个具体比例已失效。



- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0195（BPF 钩子）、0196（fd 未进 action 的发现）
- **决策类型**：结构性修复（补上丢失的标识）

## 1. 改动

| 层 | 改动 |
|---|---|
| `Action` | 加 `fd: Option<i32>`（`serde(default)` 保持旧 checkpoint 可读） |
| **schema** | **v9 → v10**：`ALTER TABLE actions ADD COLUMN fd INTEGER` |
| writer | INSERT 加 `fd` |
| reader | SELECT 加 `fd`（**放在 outcome 列之后**，保持既有索引不变） |
| routing | `action.fd = event.data["fd"]` |

**为什么 `fd` 在 `Action` 上而不是 `normalized_args`**：描述符不是参数，
它标识动作作用的对象；路径由它反查。

## 2. schema 迁移的兼容性

`reader` 用 `column_exists` 守卫：

```rust
let fd_column = if column_exists(&conn, "actions", "fd")? { "fd" } else { "NULL" };
```

**所以旧数据库（v9）仍可读**——`fd` 读作 `None`。

**且 `fd` 追加在最后**：既有 `outcome`/`syscall_ret`/`syscall_name` 的索引不变。

**这一点我在第一版写错了**——把 `fd` 插在中间导致
`InvalidColumnType(9, "outcome", Text)`，四个持久化测试立刻失败。

## 3. 实测：fd 分布证明标准流噪声

`benign-shell` 一次采集，20,000 条 `FileRead`/`FileWrite` 样本：

| fd | 数量 | 含义 |
|---|---|---|
| **1** | **13,572** | **stdout** |
| 12 | 2,611 | 文件 |
| 4 | 1,502 | 文件 |
| **2** | **804** | **stderr** |
| 10 | 498 | 文件 |
| 17 | 404 | 文件 |
| 16 | 270 | 文件 |
| 45 | 148 | 文件 |

**标准流（fd 0/1/2）占 71.9%。**

**ADR-0196 的假设被证实**：`FileWrite` 的 125 万条绝大多数是 stdout 写入。

## 4. 因此下一步是过滤

`fd ∈ {0,1,2}` 不产生 `FileRead`/`FileWrite` action。

**但本轮未实现**——先完成"fd 可到达"这一层，过滤是独立的语义决策：

- 过滤后 `FileRead` 从 36,564 降到约 **10,000**（28%）；
- `FileWrite` 从 125 万降到约 **35 万**。

**这仍不是小数**——需要确认剩余的是真实文件 I/O 而非其他噪声。

## 5. 诚实边界

1. **未实现过滤**：只让 fd 可到达。
2. **未验证剩余 28% 是否都是真实文件 I/O**：可能有其他非文件 fd（socket、pipe）。
3. **`fd` 在 `Action` 上的语义未文档化到 `capabilities.json`**。
4. **schema v10 未在旧数据库上实测迁移**：只跑了单元测试。
5. **`skip_serializing_if` 让 `fd: None` 不出现在 JSON 里**：可能影响某些消费者，
   **未查**。

## 6. 第 2 条是关键

`fd ∈ {0,1,2}` 是标准流。**但 socket、pipe、eventfd 也是非文件描述符**，
它们的 fd 号不在 0/1/2 范围。

**所以"过滤 fd ≤ 2"只能去掉一部分噪声。**

**正确做法**：用 open 事件的 `fd → path` 映射，**只对能解析到路径的 fd 产生 action**。

**那正是 ADR-0194 论证的关联器**——现在 fd 可到达，它可以实现了。

## 7. 下一步

**顺序**：

1. 实现 `(pid, start_time_ns, fd) → path` 关联器（从 open 事件建表）；
2. `FileRead`/`FileWrite` 只在能解析到 path 时产生 action；
3. 重新测量噪声与比例。

**第 2 步同时解决了"过滤标准流"和"补上 path"**——因为标准流没有 open 记录。

## 8. Confirmation

- 改动清单：§1。
- 索引错位的教训：§2。
- 71.9% 标准流：§3。

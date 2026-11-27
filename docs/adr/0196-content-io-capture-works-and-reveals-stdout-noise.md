# ADR-0196：内容读采集生效——`FileRead : FileOpen` 从 1:518 变成 64:1，并暴露 stdout 噪声

- **状态**：Accepted（2026-11-23），**缺口已闭合，附带一个新问题**
- **相关**：ADR-0124（缺口）、0195（BPF 钩子）、0193（fd 输出）、0194（无需 close）
- **决策类型**：能力实现验证

## 1. Rust 侧接线

| 改动 | 位置 |
|---|---|
| 路由识别 `FILE_READ` | `routing.rs` 的 `RouteTarget` 判定 |
| 事件 → syscall 映射 | `parse_process_event_to_syscall`：`FILE_READ` → `("read", [])`，`FILE_WRITE` 空 path 时也走 `("write", [])` |

**`action_classifier.rs:62` 早已支持 `read`/`write`**，所以只需路由打通。

**空 path 已被 `args.rs:223` 安全处理**：

> An empty path is not a resource: pushing `Path("")` lets `compare_paths` treat it as a
> containment match against every other path (the empty string is a substring of
> everything), **manufacturing evidence**.

**所以 ADR-0195 §6 担心的"空 path 误判"不会发生**——既有代码已防住。

## 2. 实测：缺口闭合

`benign-shell` 一次采集：

| action 类型 | 修复前（20 个冻结 run 合计） | **本轮单次采集** |
|---|---|---|
| `FileOpen` | 190,328 | 572 |
| **`FileRead`** | **367** | **36,564** |
| **比例** | **1 : 518** | **64 : 1** |

**内容读从"几乎未采集"变成"采集充分"——比例反转了 3 个数量级。**

## 3. 但 `FileWrite` 高达 125 万——暴露 stdout 噪声

`FileWrite` 的 `syscall_name` 全是 `write`，`syscall_ret` 平均 **251 字节**。

**这是 stdout/stderr 写入**——每个进程都在写，量级远超真实文件写入。

**后果**：`FileWrite` 这个 action 类型现在混了两类事实：

| 事实 | 语义 | 例 |
|---|---|---|
| **文件内容写** | 真实的数据落地 | `write(3, buf, 512)` 到 `/tmp/out` |
| **stdout 写** | 进程输出，不是文件 | `write(1, ...)` |

**fd 1/2 是 stdout/stderr**——可以用 fd 区分。

## 4. 同理 `FileRead` 也可能混了 stdin

`read(0, ...)` 是 stdin，不是文件读。

**本轮采集里 `FileRead` 36,564 中可能有 stdin 读。**

## 5. 因此下一步是明确的

**用 fd 过滤标准流**：`fd ∈ {0,1,2}` 不产生 `FileRead`/`FileWrite`。

这与 ADR-0146（自省读过滤）同型：**在 action 产生处过滤已知的非目标流量**。

**但需先测量**：36,564 个 `FileRead` 里有多少是 `fd: 0`。

## 6. 诚实边界

1. **只测了一个场景**（`benign-shell`）。
2. **未测 fd 分布**：不知道 36,564 个 `FileRead` 里 stdin 占多少。
3. ~~未实现 fd→path 关联~~ **根因已定位**（§8.1）：**fd 未进入 action**，
   `normalized_args_json` 是空数组。所以关联、过滤、区分 stdin 全部阻塞于此。
4. **未评估 125 万 `FileWrite` 对判决的影响**：可能引入噪声。
5. **`FileRead` 的 36,564 是否都真实**：未抽样验证。

## 7. 第 3 条是必须马上处理的

**125 万 `FileWrite` action 会污染归因**：

- 存储压力（每个 action 一行）；
- 关联计算量；
- 判决噪声。

**而它们绝大多数是 stdout 写入，不是文件写。**

**这是本轮改动引入的新问题，必须解决。**

## 8. 下一步

**顺序**：

1. **测 fd 分布**（`FileRead`/`FileWrite` 里 fd 0/1/2 占多少）；
2. **过滤标准流**（`fd <= 2` 不产生 action）；
3. **实现 fd→path 关联**（否则归因层仍看不到路径）；
4. 重新测量比例与噪声。

**第 1 步是必须的**——不能凭"应该是 stdout"就过滤。

## 8.1 实测：fd 未进入 action，所以无法过滤也无法关联

查 `/tmp/ci1` 的 `normalized_args_json`：

```
FileRead  -> []
FileRead  -> []
FileWrite -> []
```

**args 是空数组——fd 完全未进入 action 层。**

**原因**：`extract_action_args` 对 `FileRead`/`FileWrite` 只取"第一个参数作为 path"，
而我们在 `parse_process_event_to_syscall` 里传的是**空 `raw_args`**（因为事件无 path）。

**所以 fd 在 `Event.data` 里存在，但在 `Action` 里丢失。**

### 后果

| 目标 | 是否可行 |
|---|---|
| 按 fd 过滤标准流 | ❌ 无 fd |
| fd→path 关联 | ❌ 无 fd |
| 区分 stdin 与文件读 | ❌ 无 fd |

**所以 ADR-0196 §8 的三步（测分布 → 过滤 → 关联）都阻塞在同一件事上：
fd 必须先进入 action。**

### 修复方向

`NormalizedArg` 需要能承载 fd。选项：

1. 加 `NormalizedArg::Fd(i32)` 变体；
2. 用既有的 `PathCaptureIncomplete` 之类的字段承载；
3. 在 `Action` 上加独立字段 `fd: Option<i32>`。

**选项 3 最清晰**——fd 不是"参数"，是动作对象的标识。

**本轮未实现**——它需要改 `Action` 结构，影响面大于一个 ADR。

## 9. Confirmation

- Rust 接线：§1。
- 比例 1:518 → 64:1：§2。
- stdout 噪声：§3。

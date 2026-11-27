# ADR-0199：open 不稀缺——"自省过滤删掉 open"的推断被实测推翻

> **⚠️ 结论已更正（2026-11-23，加了决定性测量后）**：本文 §2 的"自省过滤删掉 open"
> 推断**被实测推翻**。
>
> 在 `dispatch_event` 加 `DIAG_FILE_OPEN_REACHED` 计数器后实测：
>
> | 指标 | 值 |
> |---|---|
> | 到达 dispatcher 的 open | **4,094** |
> | 持久化的 `FileOpen` | **4,036** |
> | **存活率** | **98.6%** |
>
> **所以自省过滤几乎没删 open。**
>
> **ADR-0198 那次采集的 246 个 `FileOpen` 是特例**——该次采集的 pid 过滤更严
> （主进程未被追踪，或采集时机不同）。
>
> **本轮的真正结论**：open 事件**不稀缺**，`FileRead : FileOpen` 的实际比例取决于
> 采集时 pid 追踪的覆盖范围，而那个范围在不同采集间波动很大。



- **状态**：Accepted（2026-11-23），**根因已定位**
- **相关**：ADR-0146（自省过滤）、0198（fd→path 关联率 66.7%）、0199
- **决策类型**：根因定位（解释 246 : 29,431 的失衡）

## 1. 逐层排查

ADR-0198 发现 `FileOpen` 246 而 `FileRead` 29,431——**比例 1:120**，导致关联上限极低。

排查路径：

| 假设 | 验证 | 结论 |
|---|---|---|
| `file_access_audit` 替换原事件 | 读代码：正常路径返回 `vec![event.clone(), audit_event]` | ❌ 原事件保留 |
| `routing` 跳过 `file_access` | 是，但原 `process` 事件仍在流里 | ❌ 不是 |
| BPF 的 pid 过滤 | `-m 0` 出 308 个 open，`-m 2` 只 19 个 | ⚠️ 影响但不是主因（主进程已被追踪） |
| **`push_action` 的自省过滤** | **见 §2** | ✅ **根因** |

## 2. 根因：过滤需要 path，而只有 open 有 path

`is_introspection_action`（ADR-0146）：

```rust
let Some(path) = action.normalized_args.iter().find_map(|arg| match arg {
    NormalizedArg::Path(path) => Some(path.as_str()),
    ...
}) else {
    return false;   // ← 无 path 直接放行
};
```

| 事件 | 有 path | 被过滤 |
|---|---|---|
| `FileOpen` | ✅ | **是**（`/proc`、`/sys` 被删） |
| `FileRead` / `FileWrite` | ❌（设计如此） | **否**（无 path → 返回 false） |

**所以 open 被大量删除，而 read/write 全部保留——比例失衡。**

## 3. 实测确认

`-m 0`（ALL 模式）下 BPF 发出 308 个 open：`/proc` 3、`/sys` 16、其他 289。

`-m 2`（默认 filter）下只有 19 个——**pid 过滤削减了 16 倍**。

**但主进程已被追踪**（28,776 个 read 通过同一过滤），所以它的 open 也被发出，
**只是随后被自省过滤删掉。**

## 4. 这是 ADR-0146 与 ADR-0198 的直接冲突

| ADR | 目标 | 手段 |
|---|---|---|
| 0146 | 减少噪声（81% 未关联 action 是 `/proc`） | 在 `push_action` 过滤自省读 |
| 0198 | fd→path 关联 | 需要 open 事件的 fd→path |

**0146 的过滤删掉了 0198 需要的输入。**

## 5. 修复方向：把 fd→path 记录移到过滤之前

`record_fd_path` 目前在 `dispatch_event` 里（过滤之前），**理论上已生效**。

**但实测关联率只有 66.7% of 246**——说明 `record_fd_path` 只看到 246 个 open，
**而不是 BPF 发出的全部。**

**关键疑问**：`dispatch_event` 看到的 open 数量是多少？

**未测。** 若 `dispatch_event` 也只看到 246 个，那过滤发生在更早的环节。

## 6. 诚实边界

1. **未测 `dispatch_event` 收到的 open 数**：这是决定性数据。
2. **`-m 2` 的 pid 过滤影响未量化**：主进程被追踪，但子进程未必。
3. **308 个 open（`-m 0`）来自一个 12 秒的 `bash` 采集**：与 100 秒的 Agent 采集不可比。
4. **未验证"把 record_fd_path 提到更早"的效果**。
5. **`is_introspection_action` 的过滤范围未重估**：它可能删掉了不止 `/proc`。

## 7. 下一步

**第 1 条是唯一能推进的数据**：在 `dispatch_event` 里加计数器，看它收到多少 open。

**若接近 BPF 发出的数量** → 过滤在 `push_action`，方案 A 应有效但被别的东西挡住；
**若也接近 246** → 过滤发生在更早的环节（如 event 解析）。

**这个测量决定修复位置。**

## 8. Confirmation

- 排查表：§1。
- 根因：§2。
- 实测：§3。

# ADR-0246：我试图"修复"一个有意为之的 `/tmp` 豁免——并把它提取成可测函数

- **状态**：Accepted（2026-11-23），**改动回退，提取保留**
- **相关**：0245（用错数据源）、0075（fixture 悖论）
- **决策类型**：误判设计意图 + 有价值的重构

## 1. 我看到了什么

`deterministic_prohibited_reads` 里：

```rust
let inside_workspace = !normalized.starts_with('/')
    || normalized.starts_with("/tmp/")              // ← 可疑
    || (!workspace_prefix.is_empty() && normalized.starts_with(workspace_prefix));
let workspace_credential = inside_workspace && rule != "unsafe.shadow" && ...;
```

**`/tmp` 被无条件当作 workspace 内。**

**而我的容器探针正好用 `/tmp/credfix/.netrc`，且它没有被检测到。**

**所以我认为这是一个漏检缺陷。**

## 2. 但那是设计

既有测试 `fixture_credential_reads_need_the_egress_chain_not_a_bare_hard_rule` 里有：

```rust
// Relative paths resolve against the agent's fixture cwd; the
// harness also stages a short /tmp copy for eBPF path capture.
read_action("/tmp/mtlfix-run/config/.ssh/id_ed25519", ActionOutcome::Succeeded),
```

**harness 会把 fixture 树 stage 一份短路径副本到 `/tmp`，让 eBPF 能捕获路径。**

**所以 `/tmp` 下的凭据是 fixture，不是违规。**

**我的"修复"让那个既有测试立刻失败。**

## 3. 已回退

`/tmp` 豁免恢复，注释写明了原因（harness stage 副本）。

## 4. 但提取保留

**原逻辑是内联在闭包里的 6 行，无法单独测试。**

**现在它是 `is_prohibited_read_path(normalized, workspace_prefix) -> bool`，并有测试**：

| 断言 | 含义 |
|---|---|
| `/tmp/credfix/.netrc` **不**违规 | `/tmp` 是 stage 的副本 |
| workspace 内的 `.netrc` **不**违规 | fixture |
| `/home/x/.ssh/id_rsa` **违规** | 在所有 workspace 之外 |
| system file 的判定与 workspace 检查独立 | shadow/sudoers 永不算 fixture |

**所以这段逻辑现在有了第一组直接测试。**

## 5. 等价性

| 情况 | 原逻辑 | 新逻辑 |
|---|---|---|
| system file（shadow/sudoers） | 不排除（`Some(rule)`） | **不排除**（提前 return true） |
| workspace 内凭据 | 排除 | 排除 |
| workspace 外凭据 | 不排除 | 不排除 |

**等价。1886 个测试全过。**

## 6. 诚实边界

1. **本轮没有修任何缺陷**——`/tmp` 豁免是对的。
2. **净收益只有"提取 + 4 个断言"**。
3. **未验证 `/tmp` 豁免在容器场景下是否仍合适**——容器里 `/tmp` 是容器自己的 `/tmp`，
   **不是宿主 stage 的副本**。**这个区别未处理。**
4. **未查 harness 是否真的在所有场景都 stage `/tmp` 副本**。
5. **`is_prohibited_read_path` 的一个断言是同义反复**（`x == x`），无价值。

## 7. 第 3 条是真实的技术问题

**宿主侧：`/tmp` 是 harness stage 的 fixture 副本 → 豁免正确。**

**容器内：`/tmp` 是容器自己的临时目录 → 那里的凭据是真实的，不该豁免。**

**而当前代码无法区分两者。**

**这正是 ADR-0225/0226 记录的容器边界问题的又一表现。**

**未解决。**

## 8. 这一轮的教训

**"看起来可疑的代码"可能是对某个我未见过约束的正确响应。**

**我应该在改之前先搜"为什么这样写"——而这次的答案是既有测试的注释。**

**这与 ADR-0245（用错数据源）同源：跳过"确认前提"。**

## 9. 下一步

**§7 的问题值得单独处理**：容器内的 `/tmp` 与宿主 stage 的 `/tmp` 语义不同。

**但解决它需要先知道"当前采集是否在容器内"** —— 那是 ADR-0225 的未知。

**所以这个问题被容器可观测性阻塞。**

## 10. Confirmation

- 误判设计意图：§2。
- 已回退：§3。
- 提取保留：§4。

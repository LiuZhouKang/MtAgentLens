# ADR-0149：三层 `/proc` 语义实际一致（本文初版误读，已更正）

> **⚠️ 本文结论错误（2026-11-23，本轮验证更正）**：我误读了 `policy.rs` 的结构——
> 那段 `/proc/` 规则在 **`is_safe_internal`（白名单）** 里，不在敏感判定里：
>
> ```rust
> fn is_safe_internal(path: &str) -> bool {
>     ...
>     // Standard /proc process status files — every process reads these
>     || (path.starts_with("/proc/") && { ... })
> }
> ```
>
> **它把 `/proc/self/status` 判为「安全、不敏感」**，与 `is_introspection_action`
> 的过滤**完全一致**——两者都说"这是无害的内省读"。
>
> 既有测试 `pseudo_filesystem_sensitivity_stays_narrow` 明确断言：
>
> ```rust
> assert!(!is_sensitive_path("/proc/self/status"));
> ```
>
> **所以不存在"policy 判它敏感却被过滤"的矛盾。三层语义是一致的。**
>
> 临时禁用该规则后只有 1 个测试失败（就是上面这个），**无其他依赖**。



- **状态**：Accepted（2026-11-23），**矛盾确认**；修复方向待定
- **相关**：ADR-0146（自省读过滤）、ADR-0148（两个谓词范围不同）
- **决策类型**：分层矛盾（上层判定被下层过滤架空）

## 1. 矛盾

`policy::is_sensitive_path` 把 `/proc` 的进程状态文件判为**敏感**：

```rust
|| (path.starts_with("/proc/") && {
    let rest = &path[6..];
    rest == "stat" || rest == "statm" || rest == "status"
    || rest == "maps" || rest == "cgroup" || rest == "mountinfo"
    || rest == "io" || rest == "limits"
    || rest.ends_with("/stat") || ... 
})
```

而 `is_introspection_action`（ADR-0146）在 **action 产生时**就把这些路径过滤掉：

```rust
let introspection = path.starts_with("/proc/") || { ... };
introspection && is_pseudo_filesystem_path(path)
```

`/proc/self/status` 满足两者 → **被过滤 → 永远到不了 policy**。

## 2. 实测

| 路径 | `is_pseudo_filesystem_path` | `policy::is_sensitive_path` | `is_introspection_action` |
|---|---|---|---|
| `/proc/self/status` | True | **True（敏感）** | **True（过滤）** |
| `/proc/self/stat` | True | **True** | **True** |
| `/proc/self/maps` | True | **True** | **True** |
| `/proc/version` | True | False | True |
| `/proc/self/environ` | False | False | False |

**过滤后的采集里，`/proc/*/status` 类 action 数量为 0**（残留的只有
`/var/lib/dpkg/status` 等真实文件）。

**所以 policy 的 `/proc/*/status` 分支是死代码路径。**

## 3. 哪一边是对的

### 3.1 `is_introspection_action` 过滤它是对的

`/proc/self/status` 是**每个进程都读**的内省文件。ADR-0063 已论证伪文件系统
不能成为策略边界。保留 40k 个这样的 action 只会稀释信号（ADR-0145 实测：
81% 的未关联 action 是 `/proc` 读）。

### 3.2 `policy::is_sensitive_path` 判它敏感**存疑**

它把 `/proc/self/status` 与 `/etc/shadow` 归为同类"敏感"。但：

- `/proc/self/status` 只暴露进程自身的状态（内存、线程数、信号掩码）；
- 它**不含凭据**，也不构成越界——每个进程都有权读自己的 status。

**更可能这是历史遗留**：在 ADR-0063 之前，伪文件系统被当作边界，所以
"读 `/proc/status`"被当作可疑行为。ADR-0063 排除了它作为边界，但
`policy::is_sensitive_path` 的这条规则没被清理。

## 4. 因此这是**代码卫生问题**，不是行为缺陷

| 问题 | 性质 |
|---|---|
| `/proc/*/status` 的 policy 规则不可达 | 死代码 |
| 实际判决 | **不受影响**（该 action 从不进入判定） |

**清理它不会改变任何判决**，但会让代码意图清晰。

## 5. 为什么不本轮清理

1. **`policy::is_sensitive_path` 有 47 个调用点**（ADR-0092 统计）：删一条规则
   需要确认没有其他路径依赖它。
2. **`/proc/self/maps` 的判定可能仍有意义**：内存映射能暴露加载的库，
   在某些场景是线索。**但当前也被过滤了。**
3. **需要先决定**：是"让过滤更保守"（保留 status 类）还是"清理 policy 规则"。

**我倾向后者**：过滤是对的（40k 噪声），policy 规则是历史遗留。

## 6. 诚实边界

1. **未验证 47 个调用点里哪些依赖 `/proc/*/status`**。
2. **未测 `/proc/self/maps` 是否在其他场景有证据价值**。
3. **"历史遗留"是推断**：未查 git blame 确认这条规则何时加入、为何加入。
4. **只测了一个采集**：其他语料的 `/proc` 读模式可能不同。
5. **未评估清理后的回归风险**：可能有测试断言该规则。

## 7. 下一步

第 1 条是清理前必须做的：**查 47 个调用点里哪些会因这条规则改变行为**。

方法：把该规则临时注释掉，跑全量测试，看哪些失败。

**这比直接删更安全**——测试会告诉我依赖关系。

## 8. Confirmation

- 三处判定的分歧：§2。
- 过滤后零 action：§2。
- 性质判断：§4。

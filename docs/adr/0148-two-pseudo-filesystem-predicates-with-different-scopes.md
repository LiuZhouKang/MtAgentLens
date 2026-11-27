# ADR-0148：两个伪文件系统谓词，范围不同且必须显式

- **状态**：Accepted（2026-11-23），已文档化
- **相关**：ADR-0063（伪文件系统不是边界）、ADR-0146（自省读过滤）
- **决策类型**：语义显式化（避免下一次误以为它们该一致）

## 1. 两个谓词

| 谓词 | 位置 | 覆盖 |
|---|---|---|
| `is_pseudo_filesystem_path` | `classification/candidates.rs:605` | `/proc/`、`/sys/`、`/dev/`、`/run/` |
| `is_introspection_action` | `runtime/buffer.rs` | `/proc/`、`/sys/` **非** `/sys/kernel/` |

**后者不是前者的重复——是不同问题的不同答案。**

## 2. 为什么范围必须不同

### 2.1 `is_pseudo_filesystem_path`：回答"能否成为策略边界"

它的用途是**判定一个路径能否作为 policy boundary**。

- `/dev/`、`/run/` **不能**成为边界（设备节点与运行时状态不是用户数据）；
- `/proc/`、`/sys/` 同样不能；
- **但敏感路径例外**（`/proc/self/environ` 等），因为它们确实携带秘密。

所以它覆盖 4 个前缀 + 敏感例外。

### 2.2 `is_introspection_action`：回答"是否值得进入分析流程"

它的用途是**在 action 产生时丢弃纯噪声**。

- `/proc/` 全部是进程自省 → 丢弃（敏感例外保留）；
- `/sys/` **不能整体丢弃**：`/sys/kernel/btf/vmlinux` 是 eBPF 运行时必需的
  BTF 类型信息，`/sys/kernel/security/` 是安全策略，`/sys/kernel/debug/` 是内核
  调试接口——**它们是真实运行时接口**；
- `/dev/`、`/run/` **不丢弃**：设备访问与运行时状态可能承载真实证据，
  且没有测量表明它们是噪声。

**所以它只覆盖 `/proc/` + `/sys` 非 kernel。**

## 3. 这个分叉是被测试逼出来的

ADR-0146 的第一版过滤**整个 `/sys`**，既有测试立刻失败：

```
tracked_agent_kernel_paths_reach_the_real_action_buffer
  left: 2  right: 3
```

它用 `/sys/kernel/btf/vmlinux` 等路径证明"资源前缀不能建立 helper 所有权"。

**该测试是对的**——所以过滤范围被收窄，测试保留不改。

## 4. 两个谓词的关系

```
is_pseudo_filesystem_path 的域 = {/proc/, /sys/, /dev/, /run/} \ 敏感例外
is_introspection_action  的域 = {/proc/, /sys/ \ /sys/kernel/} \ 敏感例外

is_introspection_action ⊂ is_pseudo_filesystem_path
```

**严格子集**，且子集关系是**有意的**。

## 5. 检查：它们不会被误认为该一致

`scripts/tests/test_single_definition_predicates.py` 要求每个谓词**只有一处定义**，
但**不要求两个不同名字的谓词语义相同**。

本 ADR 补充的是：**它们的差异必须被文档化**，且各自的边界在源码注释中说明。

## 6. 诚实边界

1. **`/sys/kernel/` 整体保留可能过宽**：`/sys/kernel/debug/` 下的某些路径可能是
   噪声，但没有测量支持更细的划分。
2. **`/dev/`、`/run/` 未过滤**：可能在别的场景产生噪声，**未测**。
3. **两个谓词都在 `collector/src`**：若将来一个移走，本 ADR 的引用会失效。
4. **未验证 `is_introspection_action` 的子集关系在代码层面成立**：
   它内部调用 `is_pseudo_filesystem_path`，所以子集是**结构性**的，不是巧合。
5. **敏感例外的列表是硬编码 4 条**：与 `policy::is_sensitive_path` 的 `/proc/`
   规则**无同步机制**（ADR-0092 已记录同类风险）。

## 7. 下一步

第 5 条是持续风险：**三处涉及 `/proc` 敏感性的实现**
（`is_pseudo_filesystem_path` 的列表、`policy::is_sensitive_path` 的 `/proc/` 分支、
`is_introspection_action` 的例外）。

**可以考虑**：把敏感路径列表提取为一个共享常量。

但 ADR-0092 已论证它们的**用途不同**（凭证形状 vs 策略敏感 vs 噪声例外），
统一可能引入新问题。**需要先测量三者的实际分歧。**

## 8. Confirmation

- 两个谓词的范围：§1。
- 测试逼出的收窄：§3。
- 子集关系：§4。

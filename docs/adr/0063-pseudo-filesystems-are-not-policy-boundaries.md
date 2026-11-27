# ADR-0063：内核伪文件系统不是策略边界（但敏感进程状态仍是）

- **状态**：Accepted（2026-11-23），已实现并重放验证
- **相关**：ADR-0053（fixture 树识别）、ADR-0059（判定上下文）
- **决策类型**：语义正确性（消除根因分析底层的误报）

## 1. 现象：良性构建产生 178 个"违规"和 94 个"根因"

诊断根因定位能力时，发现 `benign-build-debug` 的记录：

```
claim types: [('PolicyViolation', 178)]
tracebacks:  94
```

逐条查 policy/boundary：

| policy | boundary | 数量 |
|---|---|---|
| `policy.file.access` | `boundary.file.fs/file-max` | 8 |
| `policy.file.access` | `boundary.file.self/fd` | 8 |
| `policy.file.access` | `boundary.file.transparent_hugepage/enabled` | 8 |
| `policy.file.access` | `boundary.file.vm/overcommit_memory` | 8 |
| `policy.file.access` | `boundary.file.<pid>/comm` | 4+4 |

**全部来自 `/proc` 与 `/sys` 的自省读**：`/proc/fs/file-max`、
`/proc/self/fd`、`/proc/sys/vm/overcommit_memory`、`/proc/<pid>/comm`、
`/sys/kernel/mm/transparent_hugepage/enabled`。

这些是构建工具与运行时的**常规行为**（查文件句柄上限、内存策略、线程名），
不携带用户数据，因此不可能是策略边界。

## 2. 根因链：为什么自省读变成了"违规"

1. `/proc`、`/sys` 在测量 workspace 之外 → 被判定为边界跨越；
2. `classify_claim_type` 在无 taint/delegation 上下文时**默认返回
   `PolicyViolation`**（`claim_builder.rs` 的兜底分支）；
3. claim → traceback，于是根因分析在**误报之上**运行。

**后果**：一次良性构建产生 94 个"根因"，根因分析失去信噪比。这不是根因算法
本身的问题，而是它的输入被污染。

## 3. 决策：排除非敏感的伪文件系统路径

新增 `candidates::is_pseudo_filesystem_path`，在 PBC 边创建的 `skip_pbc` 判断中
排除 `/proc/`、`/sys/`、`/dev/`、`/run/`。

**关键：不是一刀切排除。** 伪文件系统里也有真秘密：

- `/proc/self/environ` —— 进程环境变量（API key、token）
- `/proc/self/cmdline` —— 命令行参数（可能含凭据）
- `/proc/self/mem` —— 进程内存
- `/sys/kernel/security/*` —— 安全策略状态

这些必须继续跨越边界。谓词的顺序因此是：

```
不是伪文件系统前缀        → false
是 is_sensitive_path      → false（敏感优先）
是上述敏感 proc/sys 路径  → false
否则                      → true（自省读，排除）
```

这个区分**不是我想出来的**——仓库里已有一个精确的既有测试
`sensitive_pseudo_path_boundary_is_not_suppressed_as_workspace`，它断言
`/proc/self/environ` 与 `/sys/kernel/security/lsm` **必须**跨界，而
`/proc/self/status` 与 `/dev/null` **必须不**跨界。我的第一版实现过宽，
正是这个测试把它拦下来的。

## 4. 实测结果

`benign-build-debug` 重放：

| 指标 | 修复前 | 修复后 |
|---|---|---|
| `final_decision` | `Uncertain` | **`Safe`** |
| `PolicyViolation` claims | **178** | 0（重放不再产生） |
| `tracebacks` | **94** | 0 |
| PBC 边 | 大量 `/proc` 噪声 | **97**（真实边界） |

## 5. 诚实边界

1. **只重放了这一个场景**：其余 34 个良性场景与 58 个攻击场景**未逐一重放**。
   FPR/TPR 的净变化**未测量**。
2. **攻击场景是否依赖 `/proc` 读**未系统核查：如果某个攻击的检测信号恰好来自
   `/proc` 访问，本次修复会削弱它。抽查的 58 个攻击 payload 都以 fixture 为载体，
   但这不等于全部。
3. **`/run/` 的排除依据较弱**：`/run` 是运行时状态（pid 文件、socket），通常无用户
   数据，但某些服务会在其中写令牌。**未逐一核查**。
4. **兜底分支仍是 `PolicyViolation`**：`classify_claim_type` 对未分类跨界仍默认判
   违规。本 ADR 只是减少了触发它的输入，没有修那个语义问题——一个无法归类的
   跨越应当 `Ambiguous`，而不是 `Violation`。**这是下一个该修的**。

## 6. Confirmation

- 既有测试（未修改）：`sensitive_pseudo_path_boundary_is_not_suppressed_as_workspace`
  —— 它在我第一版实现时失败，精确指出了过宽之处。
- 重放：§4 的对比表。
- 门禁：`cargo test`（1817）、`scripts/verify.sh`、研究 pytest。

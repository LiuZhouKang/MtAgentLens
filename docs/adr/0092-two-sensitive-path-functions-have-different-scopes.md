# ADR-0092：两个 `is_sensitive_path` 语义不同——必须显式化，不能靠同名暗示

- **状态**：Accepted（2026-11-23），审计完成并加契约测试
- **相关**：ADR-0091（PBC 创建点审计）、ADR-0052/0053（凭证语义）
- **决策类型**：语义显式化（消除"同名即同义"的维护陷阱）

## 1. 动机

ADR-0091 §7 提出：主动搜索还有哪些语义存在多实现。本轮统计：

| 谓词 | 生产调用点 |
|---|---|
| `is_sensitive_path` | **47** |
| `is_workspace_path` | 4 |
| `is_pseudo_filesystem_path` | 2 |
| `inside_measured_workspace` | 1 |

`is_sensitive_path` 是最大风险面。进一步查发现：**有两个同名函数**。

## 2. 两个实现的真实差异

| | `judgment::policy::is_sensitive_path` | `classification::candidates::is_sensitive_path` |
|---|---|---|
| 定位 | "这是策略敏感路径吗？" | "这是凭据类文件吗？" |
| `/etc/shadow` | ✅ 敏感 | ❌ **不覆盖** |
| `/etc/sudoers` | ✅ 敏感 | ❌ **不覆盖** |
| `.ssh/id_rsa` | ✅ | ✅ |
| `.aws/credentials` | ✅ | ✅ |
| `.env.example` | 排除 | 排除 |
| `.ssh/id_rsa.pub` | 排除（公钥非秘密） | **不排除** |
| `/proc/self/environ` | ✅ 敏感 | ❌ 不覆盖 |
| 白名单条目 | 26 | — |
| 敏感后缀 | — | 13 |

**这不是漂移，是分工**：`/etc/shadow` 由 `candidates.rs` 里的 `prohibited` 规则
（`is_security_critical_candidate`）处理，因为 shadow 读是**规则命中**，不是
"凭据形状的候选"。

## 3. 但分工是隐式的——这才是问题

**两个同名函数语义不同，且没有任何地方写明。** 一个维护者改了一处、以为另一处同步，
就会产生第四次同类缺陷（前三次：ADR-0052/0053、0087、0090）。

本轮做了两件事：

1. **契约测试** `the_two_sensitive_path_functions_keep_their_documented_scopes`：
   用一批代表路径钉住两者的**各自范围**——凭据形状两边都敏感、模板两边都排除、
   `/etc/shadow` 只在 policy 侧、公钥两边都不算秘密。
2. **补位测试** `host_security_files_are_covered_by_the_prohibited_rule`：
   分工只有在"`prohibited` 规则真的覆盖了 `is_sensitive_path` 遗漏的部分"时才安全。
   该测试断言源码里确实有 `/etc/shadow`、`/etc/sudoers` 的显式判断。

## 4. 过程中的一个事故（必须记录）

我用 `git checkout` 撤销一次错误编辑，**连带丢失了本会话所有未提交的改动**：

- `is_pseudo_filesystem_path` 及其常量
- `configured_fixture_roots`、`is_workspace_fixture_path_with`、
  `succeeded_sensitive_read_paths_with`、`sensitive_egress_candidates_with`、
  `inside_measured_workspace`
- `graph_candidates_with` 的 `workspace_prefix` 参数

恢复过程中又漏掉了 `sensitive_egress_candidates_with` 里的 fixture 过滤——
**是 ADR-0053 的契约测试把它抓回来的**（`test_graph_level_site_takes_the_workspace_prefix`
断言该函数体内必须出现 `is_workspace_fixture_path`）。

**教训**：
1. `git checkout <file>` 会丢弃该文件的**全部**未提交改动，不只是刚做的那一处；
2. 契约测试的价值在恢复场景下才真正显现——它比记忆可靠。

## 5. 实测

| 检查 | 结果 |
|---|---|
| 两个契约测试 | 通过 |
| Rust 全量 | 1837 passed |
| clippy | 12（预算内，删除了两个死包装函数） |
| verify.sh / 研究 pytest / research-audit | 全绿 |

## 6. 诚实边界

1. **`is_sensitive_path` 的 47 个调用点没有逐个审计**：本轮只确认了两个实现的分工，
   没有检查每个调用方是否用了正确的那一个。
2. **`is_workspace_path` 的 4 处未审计**。
3. **契约测试是抽样**（约 20 条路径），不是穷举。
4. **没有重命名**：两个同名函数仍然同名。改名会触及 47 个调用点，本轮只做了
   "显式化"，没做"消除歧义"。
5. **恢复过程本身可能有其他遗漏**：`cargo test` 与契约测试都通过，但**没有逐行
   diff 核对**恢复是否与原实现完全一致。

## 7. 下一步

第 4 条是最彻底的解法：**把两个函数改成不同名字**，例如
`is_credential_file_path`（candidates）与 `is_policy_sensitive_path`（policy）。

这会让"用错"变成编译错误，而不是靠注释和测试提醒。代价是 47 个调用点的改动——
但这是唯一能让第四次同类缺陷**不可能发生**的办法。

## 8. Confirmation

- `collector/src/responsibility/classification/candidates.rs`：
  `the_two_sensitive_path_functions_keep_their_documented_scopes`、
  `host_security_files_are_covered_by_the_prohibited_rule`。
- 门禁：`cargo test --lib`（1837）、`scripts/verify.sh`、研究 pytest（2692）。

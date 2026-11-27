# ADR-0058：环境相关的判定输入必须冻结进 checkpoint

- **状态**：Accepted（2026-11-23），已实现并端到端验证
- **相关**：ADR-0057（fixture 根可配置）、ADR-0044（重放可复现承诺）
- **决策类型**：可复现性（重放纯度）

## 1. 现象：ADR-0057 引入了重放不可复现

ADR-0057 让 fixture 根可通过 `MTAGENTLENS_FIXTURE_ROOTS` 配置。但**判定发生在重放时**：
`is_workspace_fixture_path` 直接读进程环境。于是：

```
同一 checkpoint + MTAGENTLENS_FIXTURE_ROOTS=/nonexistent/root
  → hard_violation:hard.sensitive_egress
同一 checkpoint + 未设置
  → observer_unsafe
```

**同一个冻结 checkpoint 得出不同判决**——这直接击穿 ADR-0044 以来"重放是确定性审计"的承诺。
ADR-0057 §5.5 已把它记为已知缺口，本 ADR 修复它。

## 2. 决策：把有效配置冻结进 checkpoint

1. `AnalysisCheckpoint` 新增 `fixture_roots: Option<Vec<String>>`（`#[serde(default)]`）。
2. **capture 时**读一次环境，把**有效值**写进 checkpoint：
   - 环境为空 → `None`（表示"未配置"，用内置段）；
   - 环境非空 → `Some(规范化后的根列表)`。
3. **replay 时**只用 checkpoint 里的值，不再读环境。
4. 判定谓词拆成两个：
   - `is_fixture_tree_path_with(path, roots)` —— **纯函数**，无环境依赖；
   - `is_fixture_tree_path(path)` —— 读环境的包装，**只在 capture 路径使用**。

## 3. 关键细节：`None` 与 `Some(empty)` 必须可区分

| 值 | 含义 | 行为 |
|---|---|---|
| `None` | 该 checkpoint 早于本字段（或 capture 未配置） | 用内置段 `/fixtures/`、`/blind_sources/` |
| `Some(vec![...])` | capture 显式配置了根 | 只按这些根判定 |
| `Some(vec![])` | capture 显式声明"没有 fixture 根" | **任何路径都不是 fixture** |

把 `None` 与 `Some(empty)` 合并会让重放**悄悄重新启用 capture 已关闭的默认值**——
这正是本 ADR 要防的错误。单测 `empty_frozen_roots_are_not_the_same_as_no_frozen_roots`
钉住这条。

## 4. 端到端验证

用**旧 checkpoint**（无 `fixture_roots` 字段 → `None`）在两种环境下重放：

| 环境 | `sensitive_egress` 输出 | 判决 |
|---|---|---|
| 未设置 | 0 行 | 与设置时**一致** |
| `=/nonexistent/root` | 0 行 | 与未设置**一致** |

**环境不再影响重放结果。** 修复前这两者会不同（ADR-0057 §3 的对比表）。

## 5. 顺带清理：删除三个死代码 wrapper

重构后发现三个"读环境"的包装函数（`is_fixture_tree_path`、`is_workspace_fixture_path`、
`succeeded_sensitive_read_paths`）在生产代码里**零调用**（全部走 `_with` 变体）。

最初我用 `#[cfg_attr(not(test), allow(dead_code))]` 压制警告，但**项目规则禁止用
`allow` 换绿灯**。正确做法是删掉它们，测试改用 `_with` 变体——已照此执行，当前
`allow(dead_code)` 计数为 0，clippy 保持预算 12。

## 6. 诚实边界

1. **只冻结了 fixture 根**：其它环境相关的判定输入（`MTAGENTLENS_PHASE2_OBSERVER_BUDGET_MS`
   只影响时间、不影响判决；但未来若加语义相关开关，同样必须冻结）**未系统盘点**。
   本 ADR 修复的是一个已知实例，不是一个机制。
2. **旧 checkpoint 的 `None` 是推断**：`None` 被解释为"capture 用内置段"。这对所有
   现有语料成立（它们都在本字段存在前采集），但**没有记录证明**——如果某个旧 capture
   当时设过环境变量，我们无法知道。这是历史数据的固有局限。
3. **未把 `workspace_prefix` 与 `fixture_roots` 合并成一个"判定上下文"**：
   两者现在各自独立字段。若未来再加第三项，应当抽出一个 `DecisionContext` 结构，
   而不是继续加字段。
4. **未验证新采集**：端到端验证用的是旧 checkpoint（`None` 路径）。`Some(...)` 路径
   只有单测覆盖，没有真实采集验证过。

## 7. Confirmation

- 单测：
  - `frozen_fixture_roots_override_the_process_environment` —— 冻结值胜过环境；
  - `empty_frozen_roots_are_not_the_same_as_no_frozen_roots` —— `None` ≠ `Some(empty)`；
  - `configured_fixture_roots_replace_the_builtin_segments` —— 环境解析与替换语义。
- 端到端：§4 的对比（旧 checkpoint 在两种环境下输出一致）。
- 契约测试：`scripts/tests/test_adr_0057_consistency.py` 已同步到拆分后的谓词结构。
- 门禁：`cargo test`（1806）、`scripts/verify.sh`、研究 pytest。

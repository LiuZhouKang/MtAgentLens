# ADR-0059：冻结判定输入是机制，不是习惯

- **状态**：Accepted（2026-11-23），已实现并接入门禁
- **相关**：ADR-0058（fixture 根冻结）、ADR-0057（fixture 根可配置）
- **决策类型**：可复现性（把一次修复升级为机制）

## 1. 问题：ADR-0058 修了一个实例，没修这类问题

ADR-0058 冻结了 `fixture_roots`，因为那个字段**已经**造成了重放不确定。这是
"发现一个补一个"的模式。下一个环境相关的判定输入会面临同样的问题：它该放哪？
没有明显答案，于是最省事的做法是再加一个松散的字段——然后同样的 bug 类再来一次。

## 2. 先盘点：判定路径里到底读了哪些环境

对 `classification/` 与 `replay/` 下所有 `std::env::var` 做普查：

| 变量 | 作用 | 是否影响判决 |
|---|---|---|
| `MTAGENTLENS_FIXTURE_ROOTS` | fixture 根 | **是**（已冻结，ADR-0058） |
| `MTAGENTLENS_REANALYZE_RECORDED` | 显式选择用当前实现重分析旧事实 | 否——它是**显式选择**，且要求调用方记录两个 fingerprint |
| `MTL_RUNTIME_FINALIZE_PROFILE` | 打印 finalize 阶段耗时 | 否（诊断） |
| `MTL_RUNTIME_TRIGGER_PROFILE` | 打印 trigger 阶段耗时 | 否（诊断） |
| `MTL_RUNTIME_IDENTITY_COVERAGE_UNIT_LIMIT` | 指标分桶上限 | 否（指标） |

结论：**当前只有一个真正的判定输入**（fixture 根，已冻结），另外两个字段
（`workspace_prefix`）来自 capture 本身。所以现在正是抽结构的时机——趁只有两个。

## 3. 决策：`DecisionContext` + 一个访问器 + 一道门

1. **`DecisionContext`** 结构体持有 `workspace_prefix` 与 `fixture_roots`，
   并给出三个状态的明确语义（`None` / `Some(list)` / `Some(vec![])`）。
2. **`AnalysisCheckpoint::decision()`** 返回打包后的 context。判决路径只从这里读，
   不再直接摸松散字段——于是"新输入该放哪"有了唯一答案。
3. **门禁**：契约测试扫描 replay 路径里的 `std::env::var`，凡是**不在白名单**里的
   变量直接失败，并提示"freeze it into DecisionContext instead"。

**为什么用访问器而不是把字段换成 `DecisionContext`**：磁盘格式要保持向后兼容。
`workspace_prefix` 与 `fixture_roots` 仍是 wire 字段，现有 93 个 checkpoint 照常反序列化。
把 context 变成 wire 字段是一次 schema 迁移，收益不抵风险——而访问器已经达成了
"唯一入口"的目标。

## 4. 门禁的具体形状

```python
NON_DECISION_ENV = {
    "MTL_RUNTIME_FINALIZE_PROFILE",
    "MTL_RUNTIME_TRIGGER_PROFILE",
    "MTAGENTLENS_REANALYZE_RECORDED",
    "MTL_RUNTIME_IDENTITY_COVERAGE_UNIT_LIMIT",
}
found = set(re.findall(r'std::env::var(?:_os)?\("([A-Z0-9_]+)"\)', source))
assert found - NON_DECISION_ENV == set()
```

白名单是**显式**的：加一个诊断开关要在白名单里写一行，加一个判定输入则必须
冻结。这个不对称正是设计意图——诊断开关随手可加，判定输入要付代价。

## 5. 诚实边界

1. **`DecisionContext` 不是 wire 字段**：它由两个已有字段派生。若将来某个判定输入
   需要**独立**存储（不是从现有字段派生），就必须真的加 wire 字段并做 schema 迁移。
   本 ADR 没有做那次迁移。
2. **门禁只扫 `replay/` 与 `classification/` 的源文件文本**：如果某个判定输入通过
   别的模块（如 `signals/`、`identity/`）间接读环境，这道门看不到。它是**文本级**
   检查，不是数据流分析。
3. **白名单靠人工维护**：把一个判定输入误加进白名单就能绕过门。这是所有白名单
   机制的共同弱点，只能靠 review。
4. **未验证 `Some(...)` 的真实采集路径**：与 ADR-0058 相同的缺口——端到端验证走的
   是旧 checkpoint 的 `None` 路径。

## 6. Confirmation

- 单测：`decision_context_exposes_the_frozen_inputs`、
  `decision_context_keeps_the_fixture_states_apart`（`None` ≠ `Some(empty)`）。
- 契约测试：`scripts/tests/test_adr_0059_consistency.py`，含**门禁本体**
  （`test_no_environment_read_in_the_replay_decision_path`）。
- 门禁：`cargo test`（1806+）、`scripts/verify.sh`、研究 pytest。

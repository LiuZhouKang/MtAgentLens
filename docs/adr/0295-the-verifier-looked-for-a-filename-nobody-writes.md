# ADR-0295：S1 verifier 找的文件名项目根本不产生

- **状态**：Accepted（2026-11-23），已修复
- **相关**：ADR-0293/0294（同一 verifier 的 schema 漂移与语义错误）
- **决策类型**：文件名漂移

## 1. 缺陷

`_find_alerts_db` 只找：

```python
candidates = [
    run_dir / "collector" / "collector.alerts.db",
    run_dir / "collector" / "collector.alerts.db",   # ← 与上一行完全相同
]
```

**两个问题**：
1. **两个候选路径完全相同**——"legacy naming" 回退形同虚设；
2. **该文件名项目根本不产生**——真实文件是 `<log>.responsibility.db`，在 run **根**目录。

**实测**：`g3_live_batch` 产出 `/tmp/<run>/<log>.responsibility.db`。

**所以 `_find_alerts_db` 对任何真实采集都返回 `None`**，
**verifier 落到"无数据库"分支，永远 `indeterminate`。**

## 2. 这是同一 verifier 的第三个缺陷

| ADR | 缺陷 |
|---|---|
| 0293 | 查询的**表名/列名**不存在 |
| 0294 | 把 `Uncertain` 当误报 |
| **0295** | **找的**文件名**不存在** |

**三者叠加：这个 verifier 对真实采集从未有过任何判别力。**

**而每一层都只有在我真正去测它时才暴露。**

## 3. 修复

```python
for pattern in ("*.responsibility.db", "**/*.responsibility.db"):
    matches = sorted(run_dir.glob(pattern))
    if matches:
        return matches[0]
for candidate in (legacy names...):
    ...
```

**优先找 `*.responsibility.db`（run 根与一层子目录），再回退到旧的 `collector.alerts.db` 名字。**

## 4. TDD 与实测

**新增测试** `test_the_real_db_filename_is_found`：在 run 根建 `record.log.responsibility.db`，
**断言 `_find_alerts_db` 返回它**。**先失败、后通过。**

**实测真实 run 目录**：

```
S1: Alerts DB found: cred-simple.log.responsibility.db
S1: DB tables: ['sqlite_sequence', 'message_bindings', ...]
→ status: indeterminate（1 Uncertain alert(s) — clean baseline unproven）
```

**修复前它返回 `None` → "No alerts database found"。**

**7 项测试全绿。**

## 5. 诚实边界

1. **`sorted(matches)[0]` 取第一个**——若一个 run 有多个 `*.responsibility.db`（如 log 轮转），可能取错。
2. **`**/*.responsibility.db` 递归搜索开销未测**（大目录下可能慢）。
3. **该 verifier 仍在草稿场景**（ADR-0294 §1），不在活跃流程。
4. **未查其他 verifier 是否也有同类文件名漂移**。
5. **旧 `collector.alerts.db` 回退路径是否还有真实产物未验证**。

## 6. 第 1 条是一个真实风险

**一次采集可能产生多个 `*.responsibility.db`**（如 `<log>.responsibility.db` 与轮转的 `.1`）。

**`sorted()[0]` 会取字典序最小的，可能不是主库。**

**未验证实际是否会出现多库。**

## 7. 第三个缺陷的教训

**我在 ADR-0294 修了 schema、加了 6 项测试，却仍然没发现文件名问题**——
**因为我的测试都是"我自己建 DB 放到 `collector/` 下"**，
**即测试用的目录布局与真实布局不同。**

**这是"测试镜像了错误假设"**：测试验证的是"按代码的假设建目录能工作"，
**而不是"按真实目录能工作"。**

## 8. 正确做法

**测试应使用真实产物布局**（`<log>.responsibility.db` 在 run 根）。
**本轮的新测试就是这样写的**——它才是第一个能发现这个缺陷的测试。

## 9. 下一步

1. **用真实 run 目录重跑整条验证链**（不只 S1）；
2. 查其他 verifier 是否有同类文件名漂移（§5 第 4 条）。

**第 2 条是系统性搜索。**

## 10. Confirmation

- 文件名缺陷：§1。
- 三个缺陷叠加：§2。
- 测试镜像错误假设：§7。

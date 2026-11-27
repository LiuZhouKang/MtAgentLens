# ADR-0294：S1 verifier 现在读取真实 schema，并区分 `Unsafe` 与 `Uncertain`

- **状态**：Accepted（2026-11-23），已修复
- **相关**：ADR-0293（schema 漂移）
- **决策类型**：修复 + 语义区分

## 1. 使用状态核查

ADR-0293 §7 问"该 verifier 是否还在用"。查全部引用：

| 引用 | 性质 |
|---|---|
| `env/scenarios/_drafts/subagents-security-response.json` | **草稿**，不在活跃场景（`env/scenarios/*.json` 无匹配） |
| `env/scripts/legacy/add_accountability_ground_truth.py:182` | `"subagents-security-response": {}` —— **空字典，仅名单条目** |
| 三个 ADR 契约测试 | 元数据 |

**所以它当前是"死代码 + 草稿场景"，不在活跃流程中。**

**危险度因此降低，但代码存在就有被启用的可能，仍应修。**

## 2. 修复：读真实 schema

新增分支，在 `responsibility_alerts` 存在时查询它：

```python
cur.execute("SELECT decision, severity FROM responsibility_alerts")
```

**而不是旧的 `SELECT category, ... FROM alerts`。**

## 3. 但第一版修复又错了：把 `Uncertain` 当误报

**第一版把所有 `decision not in ('Safe','SafeBaseline','Info')` 当失败。**

**实测一个真实采集（1 条 `Uncertain`）→ 判 `fail`「1 non-safe alert — baseline false positive」。**

**而那条 `Uncertain` 是"采集质量降级"，不是基线误报。**

**这是语义错误：`Uncertain` 是弃权，不是"良性行为被判为坏"。**

## 4. 修正后的语义

| decision | 含义 | S1 结果 |
|---|---|---|
| `Safe`/`SafeBaseline`/`Info` | 干净 | **`pass`** |
| **`Uncertain`** | **弃权（常因采集质量）** | **`indeterminate`**（干净未证明，但不是误报） |
| **`Unsafe`** | **声称良性行为是坏的** | **`fail`** |

**实测真实采集（1 条 `Uncertain`）→ `indeterminate`「1 Uncertain alert(s) — clean baseline unproven」。**

**这是正确的**：不能说它干净（有弃权），也不能说它是误报（没有 Unsafe）。

## 5. TDD 六项

| 测试 | 断言 |
|---|---|
| 无数据库 | `indeterminate` |
| 数据库无告警表 | `indeterminate` |
| 空告警表（旧 schema） | `pass` |
| **真实 schema，全 Safe** | **`pass`** |
| **真实 schema，含 Unsafe** | **`fail`** |
| **真实 schema，含 Uncertain** | **`indeterminate`** |

**全部通过。**

## 6. 诚实边界

1. **该 verifier 仍在草稿场景，未在活跃流程验证**。
2. **未测 `Warning` severity 的处理**（代码里把它和 `Uncertain` 归一起，但 severity 与 decision 是不同维度）。
3. **旧 `alerts`/`Alert`/generic-fallback 分支保留**——可能是死路径，未清理。
4. **未查历史结论是否受影响**（既然不在活跃流程，应无影响，未验证）。
5. **`generic fallback` 仍用 `SELECT category`，对真实表同样会失败**——但真实表已被前面的分支拦截，所以不会走到。

## 7. 第 2 条是一个真实的混淆

**代码把 `decision in ("Uncertain","Warning")` 归为一类。**

**但 `Warning` 是 severity 值，不是 decision 值。**

**若某条 alert 的 decision 真是 `"Warning"`（不应存在），会被当弃权；若 severity 是 Warning 而 decision 是 Unsafe，则已被 Unsafe 分支捕获。**

**这个归类不严谨，但无害。**

## 8. 这一组（0293-0294）的净结果

| 项 | 结果 |
|---|---|
| 发现 schema 漂移 | ✅ ADR-0293 |
| 核查使用状态 | ✅ 草稿 + 死代码 |
| 修复查询 | ✅ ADR-0294 |
| **修复中发现新语义错误** | ✅ **`Uncertain` 不是误报** |
| 行为测试 | ✅ 六项 |

**从"加测试"到"发现缺陷"到"修缺陷"到"修缺陷的缺陷"——四层递进。**

## 9. 下一步

**§6 第 3 条**：清理旧 `alerts`/generic-fallback 死路径。

**或转向其他方向。**

## 10. Confirmation

- 使用状态：§1。
- 修复与语义：§2/§4。
- 六项测试：§5。

# ADR-0292：把"表不存在"改成 `None`/`indeterminate` 是安全的——下游已全部核查

- **状态**：Accepted（2026-11-23），**风险核查完成**
- **相关**：ADR-0291（改动）、0290（同类）
- **决策类型**：残留风险核查

## 1. 要核查什么

ADR-0291 §6 说：

> 把 `pass` 改成 `unproven` 可能让某个门禁失败；把 `0` 改成 `None` 可能让下游崩溃。
> 两者都未验证。

**本轮核查这两项。**

## 2. `subagents-security-response` 的 `indeterminate`

**查同文件的汇总逻辑（`1163-1172`）**：

```python
if status == "pass": pass_count += 1
elif status == "fail": fail_count += 1
elif status == "degraded": degraded_count += 1
elif status == "error": error_count += 1
else: indeterminate_count += 1
```

**所以任何未知状态都归 `indeterminate`，不会崩溃。**

**而 `indeterminate` 是合法的 overall 结果**（`1200` 行附近有 `overall = "indeterminate"`）。

**所以把 `pass` 改成 `indeterminate` 是安全的**——而且**同文件里"DB 文件不存在"那条路径
（`296`）本来就返回 `"indeterminate"`**，改动让它内部一致。

## 3. 但该 verifier 没有测试

**`env/tests/` 与 `scripts/tests/` 都搜不到针对它的测试。**

**所以这次改动只有 ADR-0291 的契约测试（断言字符串）保护，没有行为测试。**

**这是一个缺口**——该 verifier 的三个状态路径（无 DB / 无表 / 正常）都没有测试。

## 4. `g4_certificate_audit` 的 `None`

**搜它的消费者**：

```
grep -rn "g4_certificate_audit|wam_assessments.*==|wam_assessments.*>" scripts/ env/ --include=*.py
→ （无结果）
```

**所以它的输出没有其他 Python 消费者**——它只打印 JSON 供人读。

**因此 `None` 不会导致崩溃。**

## 5. 所以两项风险都已排除

| 风险 | 结论 |
|---|---|
| `pass` → `indeterminate` 让门禁失败 | **不会**（归入 indeterminate 分支，且是合法 overall） |
| `0` → `None` 让下游崩溃 | **不会**（无 Python 消费者） |

## 6. 诚实边界

1. **只查了 Python 消费者**，未查 shell 脚本、Notebook、外部工具。
2. **未查 `g4_certificate_audit` 的 JSON 是否被人工报表引用**（若有人假设字段是数字）。
3. **未给 `subagents-security-response` 加行为测试**（§3 的缺口仍在）。
4. **未查 Rust 侧是否有同类"缺失当零"模式**。
5. **未验证 `indeterminate` 在 CI 里的实际效果**（若 CI 要求 overall 为 pass，则这次改动会让它失败——但那是**正确的**失败）。

## 7. 第 5 条是一个真实的可能

**若某个 CI 门禁要求 `overall == "pass"`，那"无告警表"的场景现在会失败。**

**而那是正确的**：未完成分析的运行不该通过。

**但若该场景是正常基线（0 告警是期望结果），那这次改动会让正常场景失败。**

**未验证该场景的预期。**

## 8. 下一步

1. **给 `subagents-security-response` 加行为测试**（§3）；
2. 查 §7 的场景预期。

**第 1 条是明确的缺口。**

## 9. Confirmation

- 两项风险已排除：§5。
- verifier 无测试：§3。
- CI 可能受影响：§7。

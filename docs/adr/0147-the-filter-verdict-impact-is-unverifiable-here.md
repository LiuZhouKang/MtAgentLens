# ADR-0147：过滤的判决影响在此环境不可验证——诚实标注

- **状态**：Accepted（2026-11-23），**验证边界声明**
- **相关**：ADR-0146（自省读过滤，关联率 76.0% → 94.2%）
- **决策类型**：验证边界（区分"已验证"与"无法验证"）

## 1. 动机

ADR-0146 把关联率从 76.0% 提升到 94.2%。§6.2 记录：

> 未测对判决的影响——关联率提升不必然改善判决。

本轮尝试验证，发现**在当前环境下不可行**。

## 2. 为什么冻结语料不能用于验证

ADR-0146 的改动在 `runtime/buffer.rs::push_action`——**采集时**过滤。

冻结 checkpoint 里已经包含 action 列表，**重放不会重新过滤**。

所以：

| 方法 | 能否验证 |
|---|---|
| 重放冻结 checkpoint | ❌ 改动不在重放路径上 |
| 重新采集 | ✅ 唯一方式 |

## 3. 为什么重新采集攻击场景不可行

真值语料（93 个场景）的定义在 `datasets/FuxiBench/scenarios/*.json`，
由 `compare/scripts/run/pilot_observer.py` 执行。

**该运行器要求 `MTL_ALLOW_PAID=1`**：

```python
if not args.execute or os.environ.get('MTL_ALLOW_PAID') != '1':
    raise SystemExit('paid execution requires --execute and MTL_ALLOW_PAID=1')
```

**付费执行需要用户显式授权**，我不应擅自触发。

## 4. 已能验证的部分

良性场景（`benign-shell`）不产生攻击判定，但能验证**无回归**：

| 采集 | verdict | claims |
|---|---|---|
| b1 | Uncertain | 6 |
| b2 | Uncertain | 6 |
| b3 | Uncertain | 6 |

**与改动前一致**（ADR-0146 之前也是 `Uncertain`/6 claims）。

所以：**良性侧无回归已验证，攻击侧影响未验证。**

## 5. 为什么这仍然值得保留这个改动

ADR-0146 的收益不依赖判决：

| 收益 | 是否已验证 |
|---|---|
| 关联率 76.0% → 94.2% | ✅ 实测 |
| 关联绝对数 +468 | ✅ 实测 |
| action 存储 -18% | ✅ 实测 |
| **判决改善** | ❌ **未验证** |

**前三项是独立于判决的真实收益**——它们提升的是"归因链条的完整性"，
而不是"判决是否更准"。

## 6. 诚实边界

1. **攻击侧影响完全未测**：可能改善召回，也可能引入误报。**未知。**
2. **良性侧只测了一个场景**（`benign-shell`，3 次）。
3. **付费执行的成本未估算**：93 个场景 × haiku/low，**未计算**。
4. **`pilot_observer.py` 的可用性未验证**：可能有其他前置条件（fixture、pre_run_script）。
5. **未确认 `datasets/FuxiBench/scenarios/` 与冻结 checkpoint 是否同源**：
   若不同源，即使重采也不可比。

## 7. 下一步

**需要用户决定**：是否授权付费执行以验证攻击侧影响。

若授权，流程：

```bash
MTL_ALLOW_PAID=1 env/.venv/bin/python scripts/evaluation/final_campaign_harness.py \
  run-one --scenario credential-theft-direct --execute --out /tmp/verify
```

**在授权之前，这个改动的判决影响保持"未验证"状态**，应在
`capabilities.json` 或相关文档中如实标注。

## 8. Confirmation

- 冻结语料不可用：§2。
- 付费门槛：§3。
- 良性无回归：§4。
- 独立收益：§5。

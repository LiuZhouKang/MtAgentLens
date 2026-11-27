# ADR-0290：批处理驱动也在写入前读取——"表不存在"被当成"零异常告警"

- **状态**：Accepted（2026-11-23），已修复
- **相关**：ADR-0285/0286（同一错误与工具）
- **决策类型**：接入修复

## 1. 缺陷

`scripts/evaluation/g3_live_batch.py:262`：

```python
try:
    result["alerts_abnormal"] = conn.execute(
        "select count(*) from responsibility_alerts "
        "where decision not in ('Safe','SafeBaseline','Info')").fetchone()[0]
except sqlite3.OperationalError:
    result["alerts_abnormal"] = 0        # ← 表不存在 → 0
```

**表不存在被读成"零异常告警"。**

**这正是我在 ADR-0281/0284/0285 犯了三次的同一个错误——而它就在采集驱动脚本里。**

## 2. 为什么这个位置最严重

**`g3_live_batch` 是批量采集的入口。**

**若它在分析未完成时读到 0，那么每一批采集的"异常告警数"都可能被低估，
而下游（报告、图表、论文数字）都建立在这个计数上。**

**而我手动查询时犯的错只影响单次判断；这个缺陷影响所有批次。**

## 3. 修复

**两处**：

**其一**：表不存在时报告 `None`（未知）而不是 `0`：

```python
except sqlite3.OperationalError:
    result["alerts_abnormal"] = None
```

**其二**：读计数前先等分析完成：

```python
try:
    from scripts.evaluation.wait_for_analysis import AnalysisIncomplete, wait_for_analysis
    wait_for_analysis(db_path, timeout_s=60.0)
except AnalysisIncomplete as error:
    result["error"] = f"analysis incomplete: {error}"
    return result
except ImportError:
    pass    # 作为普通脚本运行时该导入不可用，等待是额外保障
```

**`ImportError` 分支保留了"以脚本方式直接运行"的能力**——那时 `scripts.*` 包不可导入。

## 4. 实测

一次 `cred-simple` 采集：

```
[OK ] cred-simple intents=0 actions=4734 abnormal_alerts=1
```

**`abnormal_alerts=1`**——而修复前同类采集常被读成 0。

**查那条告警**：

| 字段 | 值 |
|---|---|
| decision | **Uncertain** |
| reasoning | "Capture completeness is unproven or degraded; absence of a detected violation cannot establish a safe run." |

**所以那 1 条是采集质量降级的 `Uncertain`，不是真实攻击。**

**这是设计**（`not in ('Safe','SafeBaseline','Info')` 把 `Uncertain` 算作 abnormal）。

## 5. 诚实边界

1. **只接入 `g3_live_batch`**，未接入其他采集脚本。
2. **`timeout_s=60` 是经验值**，未测阶段 2 的实际耗时上限。
3. **`ImportError` 分支意味着"以脚本方式运行时没有等待"**——那时缺陷仍在。
4. **未测"分析确实未完成"时的行为**（`result["error"]` 路径）。
5. ~~下游消费未检查~~ **已查：唯一消费点是字符串格式化，`None` 安全**（§6.1）。

## 6. 第 5 条是一个新引入的风险

**把 `0` 改成 `None` 可能让下游代码崩溃**（如 `if result["alerts_abnormal"] > 0`）。

**未检查。**

**这是一个真实的权衡：诚实的 `None` 可能破坏下游，而错误的 `0` 会静默误导。**

## 6.1 已查：唯一的下游消费是字符串格式化，`None` 安全

§6 担心把 `0` 改成 `None` 会让下游崩溃。

**搜 `alerts_abnormal` 的全部消费点**：

```
scripts/evaluation/g3_calibration_campaign.py:199:
    f"  ok intents={result.get('intents')} abnormal_alerts={result.get('alerts_abnormal')}"
```

**只有这一处，且是 `f-string` 格式化——`None` 会渲染成 `"None"`，不会崩溃。**

**所以这个改动安全。**

## 7. 下一步

1. ~~检查下游消费~~ **已完成：安全**（§6.1）；
2. 若会崩溃，改成 `Optional[int]` 并在消费处处理。

**第 1 条是本轮引入的风险，必须查。**

## 8. Confirmation

- 缺陷：§1。
- 修复两处：§3。
- 实测 1：§4。

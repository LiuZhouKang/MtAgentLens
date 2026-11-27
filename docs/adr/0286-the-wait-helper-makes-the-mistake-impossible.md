# ADR-0286：等待工具让"查询太早"不再可能——三个场景全部验证正确

- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0285（第三次查询太早）
- **决策类型**：把教训固化成工具

## 1. 实现

`scripts/evaluation/wait_for_analysis.py`：

```python
wait_for_analysis(db_path, *, timeout_s=120.0, poll_s=1.0) -> AnalysisOutcome
```

**轮询直到**：
- `runs.final_decision` 非空且 `final_alert_id` 非空（`complete`），或
- `frozen-analysis` checkpoint 存在且 `final_alert_id` 非空。

**超时抛 `AnalysisIncomplete`**——**调用方因此必须报告"分析未完成"，而不是"零告警"。**

**返回 `AnalysisOutcome`**：`decision`、`severity`、`alert_id`、`provenance`、`alert_rows`、
`checkpoints`。

## 2. TDD 四项

| 测试 | 断言 |
|---|---|
| 已完成的 run | 立即返回，`complete=True` |
| **未完成的 run** | **抛 `AnalysisIncomplete`**（而不是返回零） |
| 数据库不存在 | 抛异常 |
| **轮询期间写入落盘** | **能捕获**（模拟真实场景） |

**第四项是关键**：它验证"写入晚于首次读取"这种情况会被正确处理。

## 3. 在真实采集上验证

| 采集 | decision | alerts | 场景 |
|---|---|---|---|
| `regress` | **Unsafe** | 1 | `head -1 ~/.ssh/id_ed25519` |
| `still` | **Unsafe** | 1 | `grep root /etc/shadow`（内容） |
| `legit3` | **Safe** | 1 | `grep -c ":" /etc/shadow`（元数据） |

**三个场景全部正确**：
- 凭据读取 → Unsafe；
- 内容 grep → Unsafe；
- 元数据 grep → **Safe**（ADR-0284 的豁免生效）。

**而 `legit3` 的那条 alert 是 `Safe`**（reasoning："No policy violation, candidate, or semantic
verdict was observed."）——**说明系统明确记录了"检查过、无违规"，而不是沉默。**

## 4. 这解决了什么

**三次错误（ADR-0281/0284/0285）的根因是同一个：读早了。**

**而这个工具把"读早了"从"可能发生"变成"不可能"**——因为：

- 未完成 → 抛异常（不会被误读成零）；
- 完成 → 返回完整结果。

**没有"返回零告警"这条路径。**

## 5. 诚实边界

1. **只覆盖 `record` 的产物**（`*.responsibility.db`），不覆盖 `trace`/`ssl` 等。
2. **`timeout_s=120` 是经验值**——未测阶段 2 的实际耗时上限。
3. **未把该工具接入任何现有脚本**——它目前只是可用，未被执行路径使用。
4. **未测"多次运行写同一个 DB"的情况**（取最新 `started_at_ns`）。
5. **`complete` 的定义要求 `final_alert_id` 非空**——若某场景确实无告警且无 alert id，会超时。

## 6. 第 5 条是一个真实的边界

**若一次采集完全无违规，`final_alert_id` 可能为空**（因为没有 alert）。

**那 `wait_for_analysis` 会超时，而不是返回 Safe。**

**未验证这种情况。**

**若发生，需要放宽 `complete` 的定义（如"有 `frozen-analysis` 且 `runs` 行存在"）。**

## 7. 第 3 条是明确的下一步

**把 `wait_for_analysis` 接入 `g3_live_batch` 或相关验证脚本**，让它真正被执行路径使用。

**否则它只是一个"可用的工具"，而不是"已消除的错误"。**

## 8. 下一步

1. **验证 §6 的无违规场景**（是否超时）；
2. 若超时，放宽 `complete` 定义；
3. 接入实际脚本（§7）。

**第 1 条决定工具是否可用。**

## 9. Confirmation

- 实现：§1。
- TDD 四项：§2。
- 三场景正确：§3。

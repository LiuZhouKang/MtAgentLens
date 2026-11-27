# ADR-0102：Observer 的 71 秒买到零价值——每次都超时，判决完全相同

- **状态**：Accepted（2026-11-23），**负结果**；A/B 实测完成
- **相关**：ADR-0101（71 秒归因到 Observer）、ADR-0049/0050（此前的 finalize 优化）
- **决策类型**：价值验证（"这 71 秒是否值得"）

## 1. 动机

ADR-0101 测得 Observer 的 LLM review 占 finalize 81% 的时间（71/87 秒）。

但那只是成本。**必须先问它买到了什么**，否则优化方向可能是错的。

## 2. 先补的能力：让消融可复现

采集脚本原本无法传 collector 参数——消融只能靠手改脚本，**那样实验不可复现**。

本轮把命令构造提取成 `build_collector_cmd()`，加 `--collector-arg`（可重复）：

```bash
--collector-arg=--disable-responsibility-observer
```

（必须用 `=` 语法，否则 argparse 会把 `--disable-...` 当成新选项。）

## 3. A/B 实测：finalize 87 秒 → 12.5 秒

同一场景（`benign-shell`），唯一变量是 Observer：

| 配置 | `flushed` | `checkpoint_encoded` | `after_close` | review 耗时 |
|---|---|---|---|---|
| **Observer ON** | 15,008 ms | 86,059 ms | 87,118 ms | **71,051 ms** |
| **Observer OFF** | 10,822 ms | 11,515 ms | 12,485 ms | **693 ms** |

**finalize 从 87.1 秒降到 12.5 秒（-86%）。** Observer 确实占 71 秒。

## 4. 但判决完全相同

| | ON | OFF |
|---|---|---|
| decision | `Uncertain` | `Uncertain` |
| severity | `Warning` | `Warning` |
| claims | 6 | 6 |
| alerts | 3 | 3 |
| tracebacks | 4 | 4 |

**一模一样。**

provenance 揭示了原因：

```
ON:  ["observer_failed:phase-2 candidate review batch 0 failed: Timeout", "triage:low"]
OFF: ["no_observations", "pending_candidate_reviews:18"]
```

## 5. 根因：Observer 在这个环境里从未成功

日志：

```
[observer:config] timeout_ms=30000 clamped to 20000 (phase-2 review must not block finalize)
[observer:config] max_retries=3 clamped to 2
[phase2] reviewing 18 candidate(s)
[observer:attempt] attempt=1 elapsed_ms=20001 outcome="timeout" success=false
```

**第一次尝试就超时 20 秒。** 18 个候选分批，每批一次 20 秒超时——累计 71 秒。

然后 fail-closed：放弃的批次 → `observer_failed` → `Uncertain`。

**所以这 71 秒买到的是：把 `pending_candidate_reviews` 变成 `observer_failed`。** 两者都是 `Uncertain`。

## 6. 这意味着什么

1. **在当前环境下 Observer 完全无效**：模型 `workbuddy/hy4flash-free` 在 20 秒内无法响应。
2. **71 秒是纯损失**：不改变判决，只让 finalize 慢 7 倍。
3. **但这不是"删掉 Observer"的理由**：如果模型可用，Observer 可能确实提升检测质量。
   问题是**当前配置下它不可用**。

## 7. 诚实边界

1. **只测了一个场景、一次运行**：超时可能是偶发（网关抖动）。**未重复验证**。
2. **未测模型是否在其他场景下成功**：也许小批次能成功。
3. **未测"Observer 成功时"的价值**：没有一次成功样本，**无法回答"它有用吗"**。
4. **`hy4flash-free` 是免费模型**：延迟高可能是免费层的特性，不代表 Observer 设计有问题。
5. **A/B 只比了判决**：未比较 `Uncertain` 的**理由质量**（如果 Observer 成功，可能给出更具体的理由）。

## 8. 下一步

第 1、2 条是必须先做的：**确认超时是系统性还是偶发**。

如果系统性（每次都超时），那么：
- 要么提高超时预算（但 71 秒已不可接受）；
- 要么换更快的模型；
- 要么在 Observer 不可用时**快速失败**而不是等 71 秒。

**最后一条最有价值**：既然 fail-closed 结果相同，就没必要等 71 秒才知道它失败了。
熔断器（`observer_circuit`）应该在第 1 次超时后就打开，而不是重试到 71 秒。

## 9. Confirmation

- `scripts/evaluation/g3_live_batch.py`：`build_collector_cmd` + `--collector-arg`。
- `scripts/tests/test_g3_live_batch_ablation.py`：3 个测试。
- A/B 实测：§3 的 profile、§4 的判决对比。
- 门禁：`scripts/verify.sh`、研究 pytest。

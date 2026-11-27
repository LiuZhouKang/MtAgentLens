# ADR-0049：Phase-2 的 Observer 评审必须有硬上限（否则 finalize 被外部模型阻塞）

- **状态**：Accepted（2026-11-23），已实现并实测验证
- **相关**：ADR-0048（record 自持关闭期限）、ADR-0025（WAM/CERS 研究平面）
- **决策类型**：架构级韧性（finalize 不得依赖外部模型可用性）

## 1. 现象与定位过程（逐层排除，不猜）

ADR-0048 修复了"Phase 2 从不运行"之后，finalize 开始运行但**极慢**。逐阶段计时
（`MTL_RUNTIME_FINALIZE_PROFILE=1`）得到：

```
start                    0 ms
identity                 7 ms
batch_correlation       22 ms
flushed                 17 ms
checkpoint_written  90,639 ms   ← +90.6 s
evaluated           90,646 ms
after_close         90,673 ms
```

**90.6 秒全部落在 `flushed → checkpoint_written` 之间**，即 phase-2 的
"评审 phase 1 未呈现的候选"（`reviewing N candidate(s)`）。

进一步查 Observer 调用记录（`[observer:attempt]`）：

| 观测 | 值 |
|---|---|
| 单次 attempt `elapsed_ms` | **30,001 ms**（配置写的是 15,000） |
| attempt 数 | 8（跨 5 个独立 `request_id`） |
| `env/config/observer.toml` 实际内容 | `timeout_ms = 30000`、`max_retries = 3` |

**根因有两层**：

1. **配置与代码默认值不一致**：`from_env()` 里写死 `timeout_ms = 15000`、
   `max_retries = 1`，但运行时不走 `from_env()`——它先失败再回退到
   `load_from_paths(["env/config/observer.toml"])`，而该文件是 `30000 / 3`。
   于是 3 × 30 s = **90 s**，与实测完全吻合。
2. **`tokio::time::timeout` 无法中断 hyper 的连接/TLS 阶段**：即使外层超时到期，
   底层连接仍在推进，所以"15 s 超时"实际耗时 30 s。这意味着**只靠外层超时不能
   给 phase-2 设上限**。

同时发现 phase-1 流式分类也在调 Observer（4 次，全部 `Timeout — falling back to
heuristic`），说明外部模型当时对该路径不可用；但 phase-1 的失败是 fail-closed 的
（降级到启发式），不阻塞 finalize。**真正的问题是 phase-2 把 enrichment 放在了
finalize 的必经路径上。**

## 2. 决策

1. **配置上限（load 时 clamp，并打印）**：`from_config_file` 对
   `timeout_ms` 施加 `MAX_CALL_TIMEOUT_MS = 20_000`、对 `max_retries` 施加
   `MAX_RETRIES_CEILING = 2`。clamp 会 `eprintln!` 告知操作者其值未被采纳——
   静默改写配置是不可接受的。
2. **phase 级预算（`MTAGENTLENS_PHASE2_OBSERVER_BUDGET_MS`，默认 60 s）**：
   - batch 之间检查；
   - 用 `tokio::time::timeout_at` 包住**进行中的**评审 future，使预算能打断
     单次 attempt（虽然 hyper 的底层连接不可取消，但 future 会被丢弃，不再等待）。
3. **超时即 fail-closed**：预算耗尽时记录 `ObserverFailed` 并把剩余候选留在
   pending（→ `Uncertain`），**绝不假定它们安全**。

## 3. 实测验证

- clamp 生效（实测 stderr）：
  ```
  [observer:config] env/config/observer.toml: timeout_ms=30000 clamped to 20000
  [observer:config] env/config/observer.toml: max_retries=3 clamped to 2
  ```
- 单次 attempt 从 **30,001 ms → 20,001 ms**（与 clamp 值精确一致）。
- **Rust 1795 passed**；契约测试见 §6。

## 4. 诚实边界（未闭合，必须公开）

1. **最终端到端仍未在"预算内完成 finalize"上闭合**：实测的采集里
   `checkpoint_written` 依然出现在预算之后。原因已定位：**单个 batch 内部**仍会
   串行执行 `attempt × max_retries`，而 hyper 的不可取消连接使每次 attempt 吃满
   20 s；一个 batch 就能超过 60 s 预算，而预算只能在 batch 边界与 future 层生效。
   真正的收敛需要把评审移出 finalize 的关键路径（见 §5），本次未做。
2. **外部模型不可用是本轮实测的环境事实**：phase-1 的 4 次 Observer 调用全部
   `Timeout`。因此本文所有耗时数字都包含"网关不响应"这一环境成分，**不能**据此
   推断正常网关下的 finalize 成本。
3. **未测量正常网关下的 finalize 基线**：缺这一项，"90 s 是异常还是常态"无法回答。

## 5. 建议的下一步（未实施）

把 phase-2 的候选评审从 `finalize` 的同步路径移到**独立任务**：finalize 立即以
当前观察集合冻结证书并写 checkpoint，评审结果作为后续 refinement 追加。这样
finalize 的耗时与外部模型完全解耦，同时保留"评审后可能升级"的语义。

## 6. Confirmation

- 回归测试：`scripts/tests/test_adr_0049_consistency.py` 钉住
  （a）配置 clamp 存在且有上限常量、（b）clamp 会打印而非静默、
  （c）预算默认 60 s 且 `0` 可禁用、（d）预算耗尽走 `ObserverFailed` 而非假定安全。
- 实测：clamp 与 attempt 时长已在真实采集上验证（§3）。
- 门禁：`cargo test`（1795）、`scripts/verify.sh`。

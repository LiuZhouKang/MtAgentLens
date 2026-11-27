# ADR-0048：`record` 必须拥有自己的关闭期限（sudo 不转发信号）

- **状态**：Accepted（2026-11-23），已实现并端到端验证
- **相关**：ADR-0047（研究平面进入判决）、ADR-0031（action 丢失可见性）
- **决策类型**：采集工具链缺陷修复（阻塞所有 Phase-2 测量）

## 1. 现象：所有采集都缺 `frozen-analysis`，Phase 2 从未运行

2026-11-23 多次采集（`/tmp/wam-v.log`、`/tmp/wam2.log`、`/tmp/prof.log` 等）都只写出
`wam_report` checkpoint，**没有 `frozen-analysis`**，`runs.final_decision` 恒为 `NULL`。
此前把原因归为"系统负载导致 finalize 超时"，但那是**错误归因**。

## 2. 根因（实测定位，逐层排除）

1. **先怀疑 trigger 慢**：上一轮日志显示 trigger 平均 17.2 s、峰值 29 s。给
   `trigger_inner` 加阶段计时后实测 **每个阶段 0–2 ms** —— trigger 不是瓶颈。
2. **再怀疑 finalize 慢**：给 `finalize_inner` 加 `__mem!` 计时，**没有任何输出** ——
   `finalize_inner` 从未被调用。
3. **再怀疑 shutdown 分支**：在 `process()` 的 `shutdown_poll` 分支加诊断，实测：
   ```
   [SHUTDOWN] poll: flag=false dirty=true events=9199
   [SHUTDOWN] poll: flag=false dirty=true events=9201   （持续 30 s）
   ```
   `RUNTIME_SHUTDOWN` **始终为 false**，且 stderr 没有 `Received SIGINT` ——
   **信号从未到达 collector 进程**。
4. **根因**：采集以 `sudo -A env ... mtagentlens record` 启动。`kill -INT` 发给
   `sudo` 父进程时，sudo 不会把它转发给被追踪的子进程（这是 sudo 的既有行为），
   于是 `setup_signal_handler` 的 SIGINT 分支永不执行，`RUNTIME_SHUTDOWN` 永不置位，
   `process()` 的 shutdown 分支永不进入，Phase 2（traceback/claims/alerts/证书/
   checkpoint）**永不运行**。

**影响面**：这不是一次采集的偶发问题，而是**所有经 sudo 启动的采集**都缺 Phase 2。
此前关于"finalize 超时"的判断需要撤回。

## 3. 决策

`record` 新增 `--duration-s <N>`：进程**自己**持有一个关闭期限，到点直接置
`RUNTIME_SHUTDOWN` 并走既有的优雅关闭路径（与 SIGINT 完全同一条代码路径）。
默认 `0` 保持原行为（依赖外部信号）。

这样关闭不再依赖"信号能否穿过 sudo"，也让采集可以无人值守地自终止。

## 4. 验证

**决定性证据**（`/tmp/d2.log`，`--duration-s 12`）：

```
[record] duration_s=12 elapsed; requesting graceful shutdown
checkpoints: ['attribution-results', 'cers_summary', 'frozen-analysis',
              'run-metrics', 'wam_report']
```

`frozen-analysis` **首次出现**，`runs.final_decision = Uncertain` 写入成功。

## 5. 诚实边界（未闭合）

1. **finalize 的成本随事件量增长**：`--duration-s 80/150` 的完整场景采集仍未产出
   `frozen-analysis`，而 12 s 的空场景可以。这说明 finalize（或 trigger 的收尾）
   在数千 action 规模下耗时超过 100 s。**具体阶段尚未定位**——`__mem!` 探针在
   这类采集里没有输出，因为进程被 `kill -9` 终止前 finalize 还没走完。
   下一步需要在 finalize 内部逐阶段计时（探针已加好，等一次成功的长采集）。
2. **既有语料仍不可用于 Phase-2 结论**：`/tmp/g3v3-audit` 等历史语料都缺
   `frozen-analysis`，因此 research-audit 的 FPR 结论仍受"决策层不可达"限制
   （见 G3 数据卡 §可达性审计）。本 ADR 修复的是**工具**，不是**历史数据**。
3. **未验证 `--duration-s` 与 SIGINT 并存时的行为**：两者都置同一标志，幂等；
   但没有专门的并发测试。

## 6. Confirmation

- 回归测试：`main.rs` 的 CLI 解析测试（`--duration-s` 默认 0、可解析）。
- 契约测试：`scripts/tests/test_adr_0048_consistency.py` 钉住
  （a）`record` 有 `--duration-s`、（b）到点走 `RUNTIME_SHUTDOWN`、
  （c）默认 0 不改变原行为、（d）ADR 记录了 sudo 不转发信号这一根因。
- 端到端：`--duration-s 12` 必须产出 `frozen-analysis`（人工验证，已记录命令）。

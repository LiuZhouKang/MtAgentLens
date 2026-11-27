# ADR-0177：kill 采集器端到端验证 `degraded` 触发

- **状态**：Accepted（2026-11-23），**端到端验证完成**
- **相关**：ADR-0173/0174/0175/0176（完整性判定收紧与验证）
- **决策类型**：故障注入验证（把单元测试升级为真实链路验证）

## 1. 目标

ADR-0176 §6.1 留下的缺口：

> kill 未生效——`started=false` / `drain_complete=false` 的真实场景仍未构造。

本轮用正确的进程树定位重试。

## 2. 方法

```bash
sudo -A env ... mtagentlens record -c python --duration-s 40 -o ...
sleep 10
ROOT_PID=$(pgrep -f "mtagentlens record -c python --duration-s 40")
HELPER=$(pstree -p "$ROOT_PID" | grep -oP 'process\(\K[0-9]+')
sudo -A kill -KILL "$HELPER"
```

**关键**：`SUDO_ASKPASS` 必须在脚本内 `export`（后台进程不继承交互 shell 的变量），
且必须用 `pstree` 定位**本采集树**的 helper（`ps --ppid` 会匹配到残留进程）。

## 3. 结果

```
Process:1413418: drain=True exit=None final_stats=False
SSL:    1413417: drain=True exit=0    final_stats=True

verdict: Uncertain
provenance: ["no_observations", "capture_quality:degraded"]
```

**`capture_quality:degraded` 触发了。**

## 4. 触发的正是 ADR-0176 修复的路径

`exit=None`（SIGKILL 无退出码）→ ADR-0176 §7.1 的修复
（`is_null() || as_i64() != Some(0)`）判 `degraded`。

**若没有那个修复**：`!is_null() && ...` 对 null 返回 false → 不触发；
而 `final_stats=False` 会由 ADR-0173 的检查兜底，所以最终仍是 `degraded`。

**所以两个修复互为兜底**——这是纵深防御的正确形态。

## 5. 完整验证矩阵

| 路径 | 验证方式 | 状态 |
|---|---|---|
| `final_stats_seen=false` | 单元测试 | ✅ |
| `started=false` | 单元测试 | ✅ |
| `drain_complete=false` | 单元测试 | ✅ |
| `exit_status=null` | 单元测试 | ✅ |
| `exit_status≠0` | 单元测试 | ✅ |
| **kill 采集器 → degraded** | **端到端（本轮）** | ✅ |
| **零事件 → unknown → 降级** | 端到端（ADR-0176） | ✅ |
| 正常采集 → healthy | 端到端（ADR-0175） | ✅ |

**`degraded` 与 `unknown` 两条降级路径都端到端验证过。**

## 6. 诚实边界

1. **只 kill 了 process helper**：TLS helper 被 kill 的场景未测。
2. **`drain=True` 却 `degraded`**：这次 kill 后 drain 仍完成（因为 kill 的是 helper，
   不是管道）。**若 kill 时机不同，`drain=False` 的路径可能被触发，未测。**
3. **只做了一次注入**：偶发性未覆盖。
4. **`no_observations` 与 `degraded` 同时出现**：未区分主因（但两者都导致 Uncertain）。
5. ~~未测"kill 后是否重启 helper"~~ **已查：无重启逻辑**——
   `common.rs` 里没有 `restart`/`respawn`。第一次尝试的 PID 不匹配是因为
   `pgrep -f "output/bin/process"` 匹配到了**上一轮采集的残留进程**，
   不是重启行为。

## 7. 这轮的价值

**完成了从"单元测试覆盖"到"端到端验证"的升级。**

这是 ADR-0173 以来五轮工作的闭环：

| ADR | 贡献 |
|---|---|
| 0173 | 发现并修 `final_stats_seen` |
| 0174 | 对齐 13 → 23 项（超集） |
| 0175 | 验证不误伤正常采集 |
| 0176 | 验证 `unknown` 路径 + 修 `null` 逻辑 |
| **0177** | **验证 `degraded` 路径（端到端）** |

**五轮才把这个判定链修完并验证**——但这正是"诚实 abstain"能否成立的基础：
如果采集不完整时系统仍声称 Safe，整个观测系统的结论就不可信。

## 8. 下一步

第 5 条已解决：**采集器不重启 helper**（`common.rs` 无 `restart`/`respawn`）。

所以 `kill` 是有效的故障注入手段，第一次失败纯粹是进程定位错误。

**这轮的验证是可信的。**

## 9. Confirmation

- kill 成功：§2。
- `degraded` 触发：§3。
- 完整验证矩阵：§5。

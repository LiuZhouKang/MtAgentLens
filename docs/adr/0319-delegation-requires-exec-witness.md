# ADR-0319：delegation 必须有 EXEC/spawn 见证

- **状态**：Accepted（2026-11-26）
- **相关**：ADR-0316（同进程 subagent）、ADR-0318（process 热路径）
- **决策类型**：归因证据 / 边界

## 1. 实测

真实跨进程捕获：`claude-a1` → `bash -c` → `claude-a2` 写文件。

```text
agent_identities = 2
delegation_records = 0
```

检查 events artifact：

- `claude-a2` 有 `FILE_READ/WRITE/CLOSE` 事件；
- **没有 `EXEC` 事件**（也没有 PROCESS_SNAPSHOT 条目）；
- 因此 `DelegationTracker` 收不到 spawn，祖先链解析也无法生效。

## 2. 决策

1. **delegation 只能由 EXEC/spawn 事实产生**；禁止从“子进程文件事件”反推父子关系，
   那会把共享 fd/线程/继承关系误判成 delegation。
2. process probe 必须在 FILTER 模式新跟踪一个进程时，保证有且仅有一个 spawn/EXEC
   事实（或等价的 PROCESS_SNAPSHOT 记录），否则 delegation 表保持空并显式诊断。
3. 在补发事实落地前，`delegation_records=0` 是**已知限制**，不能通过放宽
   `try_delegation` 或伪造 parent 来“修复”。

## 3. 证据

- `/tmp/a1-real-spawn6/` 的 `capture.log*`：`claude-a2` 只有 file 事件；
- 同一捕获 `agent_identities=2`，说明身份识别工作，缺的是 spawn 见证。

## 4. 下一步

- 在 process probe 的 FILTER 模式中，为“因 file 事件被加入 tracker”的进程补发
  spawn 事实（pid/ppid/start_time/comm/exe）；
- 或用 PROCESS_SNAPSHOT 的 parent 关系生成 spawn 事实，并标注 basis；
- 复测 `delegation_records` 与 `delegation_parent_unresolved`。

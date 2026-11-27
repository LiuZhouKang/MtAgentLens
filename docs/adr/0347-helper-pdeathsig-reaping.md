# ADR-0347：helper 子探针用 PR_SET_PDEATHSIG 随父回收

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0346（关停宽限）
- **决策类型**：资源回收 / 运维正确性

## 1. 问题

`record` 被 SIGKILL（例如 finalize 卡死时人工强杀）时，它派生的 helper 探针
（`process` / `tls_capture`）会被 init 收养、**成为孤儿**并继续运行。实测
2026-11-27：两台 `tls_capture` 孤儿存活 3–5 小时，持续占用 uprobe 与 CPU，
让之后每一次捕获都可能被判 `capture_quality: degraded`（ADR-0346）。

`kill_on_drop(true)` 只在父进程**正常 Drop** 时生效；SIGKILL 不会触发 Drop，
所以无法防止这一类孤儿。

## 2. 决策

在 spawn helper 时于子进程 `exec` 前设置内核级 **`PR_SET_PDEATHSIG = SIGTERM`**
（通过 `pre_exec` + raw `prctl` FFI）。父进程以任何方式死亡时，内核都会向子进程
投递 SIGTERM，子探针随即退出。

`pre_exec` 闭包只做一次 async-signal-safe 的 `prctl` 系统调用，无分配/无锁，
并附精确 `SAFETY:` 注释；返回值忽略（设置失败不应阻止探针启动）。

## 3. 证据（真实行为验证）

用新 release 二进制启动 `record`，得到：
```
mtagentlens=2809259  → tls_capture=2809294, process=2809295
```
`kill -9 2809259`（父）后 6 秒：
```
2809294 GONE
2809295 GONE
pgrep '/tmp/.*/(process|tls_capture)' → (空)
```
即子探针随父被内核回收，无遗留。

> 注：首次验证失败是因为只 `cargo build`（debug）而 `record` 用的是 release 旧
> 二进制；`cargo build --release` 后行为正确。

## 4. 边界

- 该机制覆盖 SIGKILL/SIGSEGV/OOM 等一切父进程死亡；正常的 SIGINT/SIGTERM 仍
  走既有 `request_helper_shutdown` 的优雅关停（宽限见 ADR-0346）；
- PDEATHSIG 在子进程 setuid 后会被内核清除；本仓库的 helper 由同权限父进程
  spawn，不涉及 setuid；
- 容器内 Agent 观测按指令延后。

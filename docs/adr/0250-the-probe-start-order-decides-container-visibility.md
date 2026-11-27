# ADR-0250：探针启动顺序决定容器内可见性——不是容器限制

- **状态**：Accepted（2026-11-23），**根因定位：启动顺序**
- **相关**：ADR-0249（tee 定位到探针侧）、0225（容器未知）
- **决策类型**：竞态根因

## 1. 假设与验证

ADR-0249 发现 collector 采集时探针**没发出**容器内 `cat`，而手动直采时看到了。

**假设：探针启动时机决定追踪是否建立。**

**验证**：先手动起 `process -c python`，**等 4 秒/8 秒**，再跑 collector 场景。

| 先起探针 | `credfix` 事件 | `cat` 事件 |
|---|---|---|
| 4 秒 | **7** | **58** |
| 8 秒 | **6** | **58** |

**两次都完整看到了 `sh → cat → FILE_OPEN /tmp/credfix/.netrc`。**

**而 collector 自己起探针（`sleep 4` 后起 Agent）时是 0。**

## 2. 所以不是时长，是"谁先 attach"

**4 秒已足够。** 差异在**探针 attach 与容器运行时启动的先后**。

## 3. comm 对比给出了关键线索

| 采集 | `EXEC` 的 comm 集合 |
|---|---|
| **collector 采集**（`tee1`） | `python`, `sudo`, `tls_capture`, `process`, `uname`, `nvidia-smi`, `rpm`, `dpkg-query`, `netavark`, `bash`, `dpkg`, `sh`, **`crun`** |
| **手动直采**（`pre4`） | `aardvark-dns`, `bash`, **`cat`**, `chown`, **`conmon`**, `crun`, `dpkg`, `dpkg-query`, `env`, `grep`, `kill`, `ldconfig` |

**关键差异**：

- collector 采集有 **`crun`**（容器运行时）但**没有 `conmon`**；
- 手动直采**两者都有**。

**`conmon` 是容器监视器，它 fork/exec 出容器内的 `cat`。**

**若 `conmon` 未被追踪，它的子进程也不会被追踪**（`should_track_process` 依赖父进程）。

## 4. 因此根因是

**`conmon` 在探针 attach 之前就已启动**（容器运行时预热/常驻）。

**它的 EXEC 事件从未被探针看到 → 它不在追踪表 → 它的子进程（`cat`）也不被追踪。**

**而手动直采时，探针先于容器启动，所以 `conmon` 的 EXEC 被捕获。**

## 5. 这是可修的设计问题

**不是"容器内不可观测"，而是"容器运行时在探针之前启动时，其子进程不可追踪"。**

**三个可能的修复方向**：

| 方向 | 说明 |
|---|---|
| **A. `PROCESS_SNAPSHOT` 覆盖容器运行时** | 探针启动时快照已有进程，把 `conmon`/`crun` 加入追踪表 |
| **B. 按 cgroup 追踪** | 容器内所有进程共享 cgroup，按 cgroup id 放行 |
| **C. comm 白名单** | 把 `conmon`/`crun`/`podman` 加入默认追踪 |

**A 最符合既有机制**——`PROCESS_SNAPSHOT` 已经存在（ADR-0168），
**但可能只快照 Agent 自己的进程，未覆盖容器运行时。**

**未查。**

## 6. 诚实边界

1. ~~未验证快照是否包含 `conmon`~~ **已定位：快照包含它，但 `is_root` 拒绝它**（§8.1）。
2. **`conmon` 与 `cat` 的父子关系是推断**（从 comm 差异推），**未直接验证**。
3. **只测了 podman 一种容器运行时**。
4. **未测"探针先起"在生产部署下是否可行**（Agent 可能已在运行）。
5. **未评估方向 A/B/C 的代价**。

## 7. 第 1 条是明确的下一步

**若 `PROCESS_SNAPSHOT` 已包含 `conmon`，那问题在别处（如快照的 pid 未被加入追踪表）。**

**若未包含，方向 A 是清晰的修复。**

**查它需要读 `PROCESS_SNAPSHOT` 的实现与追踪表的交互。**

## 8. 下一步

1. ~~查快照是否加追踪~~ **已完成：加，但 `is_root` 判据过窄**（§8.1）；
2. 若未，实现之（方向 A）；
3. 验证容器内 `cat` 是否变为可见。

**第 1 条决定方向 A 是否可行，且成本低。**

## 8.1 已定位到具体代码：`process_snapshot_is_root` 只认 comm 与 target_pid

§7 要查"`PROCESS_SNAPSHOT` 是否把快照中的 pid 加入追踪表"。

**它确实会 seed**（`process.c:1244` → `seed_process_snapshot`），
**但每个 pid 都要通过 `process_snapshot_is_root`**（`process_snapshot.h:98`）：

```c
static inline bool process_snapshot_is_root(struct pid_tracker *tracker, const struct event *ev)
{
    if (tracker->filter_mode == FILTER_MODE_ALL || tracker->filter_mode == FILTER_MODE_PROC)
        return true;
    if (tracker->target_pid > 0 && ev->pid == tracker->target_pid)
        return true;
    return tracker->command_filter_count > 0 &&
           command_matches_any_filter(ev->comm, tracker->command_filters, tracker->command_filter_count);
}
```

**在默认 `-m 2`（FILTER）模式下，只有三种 pid 能进追踪表**：

1. `target_pid`（`-p` 指定）；
2. comm 匹配 `-c` 过滤器；
3. 无（其他一律 false）。

**`conmon` 的 comm 不是 `python`，也不是 `target_pid` → 不被 seed → 不入追踪表。**

**而 `cat` 是 `conmon` 的子孙 → 父未被追踪 → `should_track_process` 拒绝。**

### 这解释了全部观察

| 场景 | `conmon` 是否已在运行 | 结果 |
|---|---|---|
| 探针先起 | 否（探针启动时容器还没起） | `conmon` 的 EXEC 被捕获 → 追踪 → `cat` 可见 |
| collector 起探针 | **是**（容器运行时预热） | `conmon` 快照被 `is_root` 拒绝 → `cat` 不可见 |

**所以根因是快照的 root 判据过窄，不是容器边界。**

## 9. 下一步

- 先起探针则可见：§1。
- 4 秒足够：§2。
- `conmon` 差异：§3。

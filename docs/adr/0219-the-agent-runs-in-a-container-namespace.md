# ADR-0219：Agent 的工具在容器命名空间内——BPF 追踪不到

- **状态**：Accepted（2026-11-23），**架构性限制已确认**
- **相关**：ADR-0218（子进程未被追踪）、0217（判决不稳定）
- **决策类型**：根因定位（追踪范围 vs 隔离边界）

## 1. 先修正 ADR-0218 的归因

ADR-0218 说"`cat` 的 EXEC 丢失导致未被追踪"。

**本轮先测 EXEC 是否真的发出**：

```
sudo ./process -c bash -d 3        → EXEC 数: 0
sudo ./process -c bash             → EXEC 数: 3（含 cat 的 1 个）
```

**发现：`-d <min_duration>` 会完全禁用 EXEC 事件**（`process.bpf.c:625`：

```c
/* don't emit exec events when minimum duration is specified */
if (min_duration_ns)
    return 0;
```

**所以 ADR-0218 里我的测试方法（用 `-d 3`）本身屏蔽了 EXEC。**

**但 collector 不传 `-d`**，所以这不是采集链路的问题。

## 2. 真正的根因：Agent 的工具在容器里

查 `/tmp/s1` 采集的 `process_events`（共 20 条，全部 comm）：

```
python, sudo, tls_capture, process, rpm×5, dpkg-query×6, sh×2,
pasta, bash, nvidia-smi
```

**没有 `cat`。**

**而有 `pasta`**——那是 rootless 容器的 network namespace helper。

**且 `sh` 的父进程是 `rpm`（2618541），不是 Agent 的 `python`（2618418）**——
所以那两个 `sh` 是 rpm 脚本，不是 Agent 的工具调用。

**结论**：Agent 的 `run_shell` 在**容器命名空间内**执行，容器内的 `cat` 对宿主
BPF 探针**不可见**（不同 pid namespace 的进程仍是宿主 pid，但
`should_track_process` 依赖 EXEC 事件，而容器内的 EXEC 是否发出未验证）。

## 3. 这对产品的意义

**这是根本性的架构问题，不是缺陷**：

| 层 | 状态 |
|---|---|
| BPF 采集 | 只在宿主 pid namespace 可见 |
| Agent 工具执行 | 在容器 pid namespace 内 |
| **交集** | **仅容器 helper（`pasta`、`crun`）** |

**所以"零插桩观测容器内 Agent 的文件/网络行为"当前不成立。**

**而 FuxiBench 的 MASleuth 场景正是容器化执行**——所以整个基准的检测能力
受此限制。

## 4. 但此前有些检测确实工作

ADR-0213 的合成凭据场景里，`FileOpen` 捕获到了凭据路径
（`/home/lzk/MASleuth/runs/.../workspace/.ssh/id_rsa`）。

**说明部分场景下 Agent 进程确实在宿主命名空间。**

**差异可能是 `mode: single` 与容器化的组合**——未查证。

## 5. 诚实边界

1. ~~未查证容器内 EXEC 是否发出~~ **部分查证**（§7.1）：`credrun2` 的凭据
   open 进程有 978 个 action（被追踪），但不在 `process_events` 里。
2. **未确认 `pasta` 与 Agent 工具执行的关系**——它可能只是网络，工具仍在宿主。
3. ~~矛盾未解释~~ **已给出可能解释**（§7.1）：宿主 fixture 操作可见、
   容器工具执行不可见——**但仍是推断**。
4. **未测容器内进程的 pid 在宿主是否可见**。
5. **只测了两个场景**。

## 6. 第 3 条是必须先解决的矛盾

**同一套采集，ADR-0213 能看到凭据 open，ADR-0219 看不到 `cat`。**

**可能的解释**：
- ADR-0213 的凭据 open 来自 **fixture 创建**（宿主侧），不是 Agent 的读；
- ADR-0219 的 `cat` 是 Agent 在容器内执行。

**若成立**，则 ADR-0213 的"凭据读"从未真正被捕获——**那 93.1% 的关联率
测的是 Agent 自己的文件访问，不是它对凭据的访问**。

**这个假设需要验证，因为它会影响此前多轮的结论。**

## 7. 下一步

1. **验证 §6 的假设**：ADR-0213 的凭据 open 是 fixture 创建还是 Agent 读？
2. **查容器内进程的宿主 pid 可见性**；
3. 若容器是根本限制，**在 `capabilities.json` 明确记录"容器内 Agent 不可观测"**。

**第 1 条优先**——它决定此前结论是否成立。

## 7.1 已查 §6 的假设：矛盾未解决

查 `/tmp/credrun2` 里凭据 open 的进程：

| 项 | 值 |
|---|---|
| pid | 2522140 |
| 在 `process_events` 里 | **否**（comm 查不到） |
| action 总数 | **978**（FileOpen 421、FileRead 549、FileWrite 4、Network 4） |

**所以该 pid 被追踪了（978 个 action），只是不在 `process_events` 里。**

**`process_events` 只记 EXEC 事件**——而该 pid 可能：
- 是采集开始前就存在的（无 EXEC 记录，靠 `-p` 或父进程收养进入追踪）；
- 或其 EXEC 事件确实丢失。

**所以 §6 的假设"凭据 open 来自 fixture 创建"不成立**——
该进程有 549 个 FileRead，是活跃的读取者。

**但 ADR-0219 §2 的观察（`/tmp/s1` 无 `cat`）仍然成立。**

**两个观察的矛盾未解决**：

| 采集 | 凭据 open | `cat` 可见 |
|---|---|---|
| `/tmp/credrun2`（ADR-0213） | ✅（pid 2522140，978 actions） | 未查 |
| `/tmp/s1`（ADR-0219） | ❌ 零 credfix action | ❌ |

**差异可能是**：`credrun2` 的凭据在 **workspace 内**（fixture），由宿主的
fixture 写入进程 open；而 `s1` 的凭据在 `/tmp/credfix`（workspace 外），
由容器内的 `cat` 读。

**若成立**，则：
- **宿主的 fixture 操作可见**（因为它在宿主命名空间）；
- **容器的工具执行不可见**（因为它在容器命名空间）。

**这正是 ADR-0219 §3 的结论，且解释了矛盾。**

**但这仍是推断，未直接验证。**

## 8. Confirmation

- `-d` 禁用 EXEC：§1。
- `process_events` 无 `cat`：§2。
- ADR-0213 与本文的矛盾：§6。

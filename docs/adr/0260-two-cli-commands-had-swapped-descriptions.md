# ADR-0260：两个 CLI 命令的描述串了——`serve` 说自己是 `doctor`

- **状态**：Accepted（2026-11-23），已修复
- **相关**：`docs/architecture.md` 的 CLI 说明
- **决策类型**：文档串行（用户可见）

## 1. 现象

`mtagentlens --help` 原本输出：

```
serve    Check that this host can run MtAgentLens (kernel, privileges, probes, agents)
         Read-only web server over existing runs (no eBPF, no sudo)
doctor   （空）
```

**两处错误**：

1. **`serve` 的第一句描述的是 `doctor`**（"Check that this host can run…"）；
2. **`doctor` 完全没有描述**——它的 `///` 注释缺失，所以 clap 显示空。

**结果**：用户看 `--help` 会以为 `serve` 是自检命令，而 `doctor` 不知是什么。

## 2. 根因

`Serve` 变体的文档注释第一行被误写成 `doctor` 的职责：

```rust
/// Check that this host can run MtAgentLens (kernel, privileges, probes, agents)   ← 错
/// Read-only web server over existing runs (no eBPF, no sudo).                     ← 对
///
/// Serves `CWD/env/runs` plus the given log file's telemetry projection …
Serve { … },
Doctor { … },   ← 没有文档注释
```

**看起来是一次复制粘贴：把 `doctor` 的描述粘到了 `serve` 上，而 `doctor` 的注释被删。**

## 3. 修复

| 改动 | 内容 |
|---|---|
| `Serve` | 删掉误置的第一行，保留"Read-only web server…" |
| `Doctor` | 补上描述："Check that this host can run MtAgentLens: kernel version, required privileges, probe loadability and detected agent binaries. Read-only — it loads nothing and starts no server." |

**实测 `--help`**：

```
serve    Read-only web server over existing runs (no eBPF, no sudo)
doctor   Check that this host can run MtAgentLens: kernel version, required privileges, …
```

**两条各自准确。**

## 4. 为什么这值得修

**`--help` 是用户与 CLI 的第一次接触。**

**若 `serve` 自称自检、`doctor` 空白，用户会：**
- 用 `serve` 期待自检输出（实际启动服务器）；
- 不知道 `doctor` 存在或能做什么。

**而 `doctor` 恰恰是部署前最该跑的命令**（ADR-0014 提到离线验证）。

## 5. 诚实边界

1. **只修了这两个命令**——其他命令的描述未逐条核对准确性。
2. **未加门禁**——`--help` 的文本无法用契约测试稳定断言（clap 格式可能变）。
3. **未查是否还有类似的复制粘贴错位**。
4. **`record` 的描述过长**（含完整命令行示例），可能是同类问题的另一形态。
5. **未做端到端验证**（未实际运行 `serve`/`doctor` 确认行为与描述一致）。

## 6. 第 4 条值得看

`record` 的 `--help` 描述是：

> Record agent activity with optimized filters and settings **Equivalent to: trace -c claude
> --http-filter "request.path_prefix=/v1/rgstr | response.status_code=202 | request.method=HEAD"
> --ssl-filter "data=0\r\n\r\n" -q --server-port 7395 --server -o record.log**

**一句话里塞了完整命令行** —— 可读性差，但**内容是对的**（它确实等价于那条 trace）。

**未改**——那是风格问题，不是错误。

## 7. 下一步

1. **逐条核对剩余命令的描述与行为是否一致**（§5.1）；
2. 若 `--help` 需要门禁，可在 `--help` 输出上断言"每个命令都有非空描述"——那是可测的。

**第 2 条成本低且能防复发。**

## 8. Confirmation

- 串行现象：§1。
- 根因：§2。
- 修复后实测：§3。

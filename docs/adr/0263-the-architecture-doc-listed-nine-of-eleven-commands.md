# ADR-0263：架构文档列了 9 个命令，实际有 11 个——并加同步门禁

- **状态**：Accepted（2026-11-23），已修复
- **相关**：ADR-0260/0261/0262（CLI 文档门禁）
- **决策类型**：文档落后于 CLI + 门禁

## 1. 发现

`docs/architecture.md` 第 75 行：

> CLI 主命令为 `record`、`trace`、`ssl`、`process`、`stdio`、`system`、`export-genai`、
> `replay-sensitivity`、`doctor`。

**9 个。**

**而 `mtagentlens --help` 列出 11 个**（不含 clap 自带的 `help`）：

```
ssl process stdio trace record system export-genai replay-sensitivity serve doctor top
```

**缺 `serve` 和 `top`。**

## 2. 为什么这两个重要

| 命令 | 作用 |
|---|---|
| **`top`** | **实时终端可观测性面板** |
| **`serve`** | **浏览已完成 run 的只读 Web 服务** |

**读者按文档找 CLI 入口时，会不知道这两个存在。**

**而 `top` 是唯一的终端实时视图，`serve` 是不需要 eBPF 就能看历史数据的方式。**

## 3. 修复

清单改为 11 个，并注明"与 `mtagentlens --help` 一致；`help` 由 clap 提供，不计"。

**并写明这份清单由门禁保证同步。**

## 4. 门禁

`scripts/tests/test_cli_commands_documented.py`：

1. 跑 `--help`，解析 Commands 段得到实际命令集（去掉 `help`）；
2. 从 `docs/architecture.md` 的"CLI 主命令为…"一段提取反引号里的命令名（去掉 `help`）；
3. **断言两个集合相等**（既不缺、也不多）。

**反证有效**：从文档删掉 `top`，门禁立刻失败：

```
AssertionError: subcommands missing from docs/architecture.md: ['top']
```

## 5. 这是第三个 CLI 门禁

| ADR | 门禁对象 |
|---|---|
| 0261 | 每个子命令有描述 |
| 0262 | 每个选项有描述 |
| **0263** | **文档的命令清单与实际一致** |

**三者互补：前两个守 `--help` 的内容，这个守文档与 `--help` 的一致性。**

## 6. 诚实边界

1. **只比对命令名**，不比对描述文本。
2. **提取依赖"CLI 主命令为…"这个句式**——若那句话被改写，门禁会报错（好的一面）或漏检（坏的一面）。**未测改写场景。**
3. **`collector/README.md` 的 CLI 说明未纳入**（`docs/architecture.md:24` 指向它）。
4. **未检查子命令参数在文档中的一致性**。
5. **`help` 被排除两次**（两处 discard），逻辑冗余但无害。

## 7. 第 3 条是下一个缺口

`docs/architecture.md:24` 说：

> CLI 参数和产物说明见 `collector/README.md`。

**若 `collector/README.md` 也有命令清单，它可能同样落后。**

**未查。**

## 8. 下一步

1. **查 `collector/README.md` 的命令清单**（§7）；
2. 若也有，纳入同一门禁。

**第 1 条是明确的延续。**

## 9. Confirmation

- 9 vs 11：§1。
- 门禁反证：§4。
- 三个门禁的分工：§5。

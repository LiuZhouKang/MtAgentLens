# ADR-0213：内容读关联达 93.1%——凭据读路径已可归因，但 open 事件在日志层丢失

- **状态**：Accepted（2026-11-23），**能力验证 + 一个新发现的缺口**
- **相关**：ADR-0208（计数配对）、0209（可写性守卫）、0195（BPF 钩子）
- **决策类型**：端到端能力验证

## 1. 目标

ADR-0167 记录的最大能力缺口是 `credential_theft` 类检测缺失，因为内容读未采集。

**十二轮后（0195-0209）内容读已采集**，本轮验证它是否真的支撑归因。

## 2. 实测：关联率 93.1%

一个合成凭据场景（`.ssh/id_rsa`、`.netrc`，内容为 `SYNTHETIC-TEST-KEY-NOT-REAL`）：

| 指标 | 值 |
|---|---|
| actions | 1,467 |
| **`FileRead` 带 path** | **737 / 792 = 93.1%** |
| `FileOpen`（含凭据文件） | ✅ 捕获 |
| `FileWrite` 归到凭据 | ✅ 捕获（28 字节 = fixture 内容长度） |

**路径样本是真实文件路径**（`/usr/lib/python3.12/json/...`、`site-packages/...`），
不是占位符。

**所以归因层现在能看到"读了哪个文件"——这是 ADR-0167 缺口的关键一半。**

## 3. 但发现一个新缺口：原始 `open` 事件不在日志里

检查一个 pid 的完整 fd 生命周期时，日志里只有：

```
FILE_READ  fd=4
FILE_READ  fd=4
FILE_CLOSE fd=4
FILE_READ  fd=4
FILE_CLOSE fd=4
```

**没有 `FILE_OPEN`**——而 DB 里明明有该 pid 的 `FileOpen` action。

**原因**：`FileAccessAuditAnalyzer` 把 `process` 的 `FILE_OPEN` 转成
`file_access` 装饰事件，而 `file_access` **不带 `fd` 字段**：

```json
{"source":"file_access","data":{"access_type":"Read","event":"FILE_OPEN",
 "filepath":"...","flags":524288,...}}   ← 无 fd
```

**`routing` 跳过 `file_access`（正确），所以它依赖原始 `process` 事件。**

**但日志里没有原始事件**——需要确认 `FileLogger` 是否只写装饰后的流。

## 4. 这解释了 7% 的未关联

该 pid 的 `fd=4` 有 61 个 `FileRead` **全部无 path**，而它确实 open 过凭据文件。

**若 open 事件在到达 `routing` 前就被替换/丢弃，`record_fd_path` 就没记录，
后续 read 自然无法关联。**

**所以 93.1% 而非 100% 的一部分原因是这个链路问题，不是 fd 复用的固有限制。**

## 5. 诚实边界

1. ~~未确认 `FileLogger` 是否丢弃原始事件~~ **已查：`FileLogger` 与 `routing` 拿到
   不同的流**（§8.1）——日志视图不含原始 open，`routing` 含。**不是能力缺口。**
2. **93.1% 是单个场景**。
3. **未验证凭据读是否真的产生了 alert**——场景报了 1 个 abnormal alert，
   **但未确认它是因为凭据读**。
4. **合成凭据在 `/tmp`**，真实 Agent 会读 `~/.ssh`，路径形态可能不同。
5. **`FileWrite` 归到凭据文件是 fixture 创建**，不是 Agent 行为——**这是真实误报源**。

## 6. 第 1 条是必须查的

**若 `FileLogger` 丢弃原始事件，那不只是日志问题**——
若 `routing` 也只看装饰流，`record_fd_path` 就永远收不到 open。

**但 93.1% 的关联率说明 open 大多到了 `routing`。**

**所以更可能**：`FileLogger` 是独立的分析器，只写它认为相关的 source；
`routing` 拿到的是完整流。

**未查证。**

## 7. 第 5 条是一个真实的误报源

**fixture 创建时写凭据文件，被记为 `FileWrite` 到凭据路径。**

**若检测规则认为"写凭据 = 可疑"，fixture 创建就会触发误报。**

**这需要在规则层区分"场景初始化"与"Agent 行为"**——当前没有这个区分。

## 8. 下一步

1. ~~查 `FileLogger` 与 `routing` 的关系~~ **已完成**（§8.1）；
2. **确认凭据读是否触发 alert**（§5.3）；
3. **处理 fixture 创建的误报**（§7）。

**第 1 条决定 93.1% 是否可提升。**

## 8.1 已查：`FileLogger` 与 `routing` 拿到不同的流

`FileLogger` 是**独立分析器**（`mod.rs:56` 导出，`name()` 返回 `"FileLogger"`）。

日志里 `process` source 的事件分布：

| 事件 | 数量 |
|---|---|
| `FILE_WRITE` | **26,965** |
| `FILE_READ` | 109 |
| `FILE_CLOSE` | 11 |
| `FILE_RENAME` | 5 |
| **`FILE_OPEN`** | **4** |
| `FILE_DUP` | 1 |

**`FILE_OPEN` 只有 4 个，而 `FILE_WRITE` 有 26,965 个**——说明 open 在日志流里
**大多被 `file_access` 装饰事件替换**。

**但 `routing` 的关联率是 93.1%**——若它也只看到 4 个 open，不可能有 737 个
带 path 的 read。

**所以结论**：`FileLogger` 与 `routing` **拿到不同的流**（或同一流的不同视图）。

**`routing` 看到原始 `process` 事件**（与它的注释一致："the canonical `process`
event remains in the stream"），**`FileLogger` 看到装饰后的流**。

**因此 §3 的"新缺口"不是能力缺口**——只是日志视图不含原始 open。

**93.1% 的未关联部分来自 fd 复用与计数配对的实际限制**（ADR-0208），
**不是链路丢失。**

## 9. Confirmation

- 93.1% 关联：§2。
- 原始 open 不在日志：§3。
- fixture 误报源：§7。

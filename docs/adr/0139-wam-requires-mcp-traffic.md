# ADR-0139：WAM 需要 MCP 协议流量——对非 MCP 的 Agent 结构性不可用

- **状态**：Accepted（2026-11-23），**能力边界确认**
- **相关**：ADR-0138（WAM 从未启用的第一层解释）、ADR-0066（研究平面被忽略）
- **决策类型**：能力边界声明（诚实标注，而非"修"）

## 1. 追查链

| 轮次 | 发现 |
|---|---|
| ADR-0066 | WAM 贡献 0 个判决 token |
| ADR-0138 第一层 | checkpoint 在 WAM 冻结之前序列化（顺序缺陷） |
| ADR-0138 第二层 | `authenticated_runtime` 未配置 → 0 个 assessment |
| **本轮** | **即使配置 authority，WAM 也拿不到输入** |

## 2. WAM 的输入依赖

`wam/g0.rs` 的模块文档明确：

> * S1: the protocol request's native request id plus `_meta.g0_dispatch_ref`
>   proposal anchor. This is **not** L3 model-output capture; the
>   `ProposalCaptureMissing` gap records that.
> * S4: computed by the engine from an explicit authority snapshot + subject
>   witness. Passive G0 has neither, so S4 can never fire passively.

**WAM 的 S1/S2 层需要 MCP 协议帧**（JSON-RPC over stdio），由
`collector_adapter.rs::mcp_protocol_frames(event)` 从 Event 提取。

## 3. 实测：当前 Agent 不产生 MCP 流量

新采集（Claude Code + 本地 HTTP 网关）：

| 指标 | 值 |
|---|---|
| `correlation_evidence` | 30,705 |
| `actions` | 40,385 |
| **`mcp`-related actions** | **0** |

**Claude Code 通过 HTTP 调用模型，工具调用走本地进程，不经过 MCP 协议。**

所以 `ProposalCaptureMissing` 与 `authority_snapshot_missing` 是**结构性**的：
WAM 需要的两个输入都不存在。

## 4. 因此 WAM 对这类 Agent 不可用

| 层 | 需要 | 当前 |
|---|---|---|
| S0（tool-result 内容） | MCP tool 响应 | ❌ 无 |
| S1（提案锚点） | MCP 请求的 `_meta.g0_dispatch_ref` | ❌ 无 |
| S2（传输 id） | MCP 请求帧 | ❌ 无 |
| S4（越界判定） | authority snapshot + subject witness | ❌ 无 |

**WAM 不是"未启用"，是"输入不存在"。**

## 5. 这不是缺陷，是适用范围

WAM 的设计前提是 **Agent 通过 MCP 协议调用工具**——那是 MCP-native Agent
（如 Claude Desktop、部分 IDE 插件）的工作方式。

**对直接调用本地进程/HTTP 的 Agent（Claude Code、多数 CLI Agent），WAM 结构性不可用。**

**这个边界必须写进文档**，否则：
- 用户会以为"启用 authority 就能用 WAM"；
- 论文会声称 WAM 是通用机制，而它只覆盖 MCP 场景。

## 6. 诚实边界

1. **只测了 Claude Code**：其他 MCP-native Agent 未测。
2. **未确认 `MTAGENTLENS_OPENCLAW_STATE` 路径**：ADR 记录过 OpenClaw 的
   out-of-band runner，它可能提供 MCP 帧。**本轮未查。**
3. **`stdio_mcp` 采集器存在**（`collector_adapter.rs:202`）：若 Agent 的 stdio
   是 MCP JSON-RPC，应该能捕获。**当前场景的 stdio 不是 MCP。**
4. **未测"人为注入 MCP 帧"能否让 WAM 工作**：那能验证 WAM 引擎本身是否正确。
5. **WAM 的 S3（executor 见证）理论上可用**：它只需要 `process_events` +
   `outcome=succeeded` + `bytes>0`。**但 S4 需要 S1/S2 的链，所以整体仍不可用。**

## 7. 下一步

第 4 条是唯一能验证 WAM 引擎正确性的路径：**用合成的 MCP 帧测试 WAM**。

如果 WAM 引擎在合成输入上能正确判定越界，那么它是**可用的、只是适用范围窄**；
如果连合成输入都不能判定，那 WAM 的实现有问题——**这是完全不同的结论**。

**这比继续在真实语料上追更有价值**，因为真实语料永远不会有 MCP 帧。

## 8. Confirmation

- WAM 的输入依赖：§2 的模块文档。
- 零 MCP 流量：§3。
- 能力边界：§5。

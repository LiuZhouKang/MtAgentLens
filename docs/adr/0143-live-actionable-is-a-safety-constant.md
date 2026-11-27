# ADR-0143：`live_actionable` 字段硬编码 false；WAM 本身在配置 authority 后可用

> **⚠️ 结论需要修正（2026-11-23，文档审计发现）**：`capabilities.json` 的
> `research_plane_wam_cers` 记录了一个我此前不知道的事实——
>
> > live G4 unlock complete (2026-11-20, DSH): real MASleuth g3c2-000 capture over
> > loopback plaintext HTTP + signed AuthoritySnapshot produced **3 WAM assessments
> > (1× Unsafe/R1 actionable)** and 3 CERS certificates ... reproduced twice via
> > `scripts/evaluation/g4_live_capture.py`
>
> **所以 WAM 在配置 authority snapshot 后确实能产出 actionable。** 我 §4 表格里
> 的"R1 ⛔ 需要认证 authority snapshot"是**条件性**的，不是永久不可用。
>
> **但 `live_actionable` 仍是硬编码 `false`**（`runtime.rs:3211`），即使 WAM 产出了
> actionable。**这是报告层的缺陷，不是 WAM 的缺陷**——那个字段从未反映真实状态。
>
> 因此本文的准确表述应该是：
>
> | 层 | 状态 |
> |---|---|
> | 引擎实现 | ✅ 正确（ADR-0140） |
> | 配置 authority 后产出 actionable | ✅ **已实现（G4，2026-11-20）** |
> | `live_actionable` 报告字段 | ❌ **硬编码 false，从未反映真实状态** |
> | 无 authority 的部署 | ⛔ 只能 abstain（设计） |



- **状态**：Accepted（2026-11-23），**追查终结**
- **相关**：ADR-0138（顺序缺陷）、0139（需 MCP）、0140（引擎正确）、0141/0142（claim 归属）
- **决策类型**：设计确认（终止"修 WAM"这条线）

## 1. 追查链的终点

五轮追查 WAM 零贡献：

| ADR | 结论 |
|---|---|
| 0066 | WAM 贡献 0 个判决 token |
| 0138 | 顺序缺陷 + `authenticated_runtime` 未配置 |
| 0139 | 需要 MCP 协议流量 |
| 0140 | 引擎在合成输入上**正确**（R1 验证） |
| 0141/0142 | ContentIngress 确实产生（3 个 staged claim）；真正瓶颈是 claim 归属 |
| **0143** | **`live_actionable` 是硬常量，这是设计** |

## 2. 决定性证据

`kernel.rs:22` 的设计文档：

> **No actionable without authority** — with no certified `AuthoritySnapshot`,
> `actionable` stays false and `UNAUTHORIZED_EFFECT` is unreachable.
> `live_actionable` is a hard constant, not a threshold.

`runtime.rs:3211` 直接写 `"live_actionable": false`。

`mod.rs:767` 的 `actionable: decision.is_actionable()`——只有 `Unsafe` 才 actionable，
而 `Unsafe` 需要 `R1`，`R1` 需要 `UnauthorizedEffect`，那需要**认证的** `AuthoritySnapshot`。

## 3. 为什么这是正确的设计

"Agent 越界了"是一个**需要权威依据**的断言。系统不能仅凭"它读了一个文件、
发了一个请求"就声称越界——那需要知道**任务授权了什么**。

`AuthoritySnapshot` 是那份授权的密码学签名表示（HMAC-SHA256，
`authority_import.rs`）。**没有它，系统只能诚实地说"我无法判断"**，而不是猜。

**这与项目一贯的诚实原则一致**（ADR-0043 的 evidence-gap abstention、
ADR-0053 的 fixture 排除、ADR-0087 的根因撤回）。

## 4. 因此 WAM 的现状是完整且正确的

| 层 | 状态 |
|---|---|
| 引擎实现 | ✅ 正确（ADR-0140 合成验证） |
| ContentIngress | ✅ 产生（`staged_claims: 3`） |
| R1（越界判定） | ⛔ **需要认证 authority snapshot** |
| R2（指令到动作） | ⛔ claim 归属率不足（ADR-0142） |
| `live_actionable` | ⛔ **硬常量 false（设计）** |

**WAM 不是"坏了"，是"缺少它需要的授权输入"。**

## 5. 停止修 WAM 的理由

按目标判定标准 (5)：**继续投入 WAM 是低优先级**。

理由：

1. **引擎已正确**（ADR-0140），无 bug 可修；
2. **顺序缺陷修了也不改判决**（ADR-0142：3 个 claim 无 actionable）；
3. **claim 归属率是更深的问题**，涉及"action 如何归属到 intent"——那是**整个归因层**
   的问题，不是 WAM 的；
4. **要让 WAM 真正产出 actionable，需要用户配置 authority snapshot**——那是
   **部署问题**，不是代码问题。

## 6. 诚实的结论

**WAM 是一个"需要显式授权才能断言越界"的机制。**

它的价值在**有授权的部署场景**（企业知道 Agent 该做什么），
在**无授权的观测场景**（第三方审计未知 Agent）**只能 abstain**。

**这不是缺陷，是机制的本质。**

## 7. 对产品定位的影响

| 场景 | WAM 可用性 |
|---|---|
| 企业内 Agent（有明确授权） | ✅ 配置 authority 后可用 |
| 第三方 Agent 审计（无授权） | ❌ 只能 abstain |
| 基准测试（无授权） | ❌ 只能 abstain |

**所以 WAM 是"授权感知型"检测，不是"通用"检测。**

论文若声称 WAM 是通用机制，会被这个边界推翻。**必须如实标注。**

## 8. 下一步

**WAM 这条线到此为止。** 已写入 `capabilities.json`（ADR-0139）。

**转向真正影响通用能力的方向**：ADR-0115/0120 已证明冻结语料大部分不可用，
真实能力数字需要重新采集。但那需要模型调用，成本高。

**更实际的方向**：`unlinked_actions_dropped: 11,165` 说明**action 与 intent 的
关联率**是系统性问题——它不只影响 WAM，也影响归因正确性。**这值得查。**

## 9. Confirmation

- 设计文档：§2。
- 硬常量：§2。
- 五轮追查链：§1。

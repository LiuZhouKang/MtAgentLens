# ADR-0150：`live_actionable` 必须反映真实状态，不能是常量

- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0143（我误判它是"安全设计"）、ADR-0140（引擎已验证）
- **决策类型**：报告层缺陷修复

## 1. 发现路径：文档审计

本轮审计 `docs/capabilities.json`，发现 `research_plane_wam_cers` 记录了一个
我此前不知道的事实：

> live G4 unlock complete (2026-11-20, DSH): real MASleuth g3c2-000 capture over
> loopback plaintext HTTP + signed AuthoritySnapshot produced **3 WAM assessments
> (1× Unsafe/R1 actionable)** and 3 CERS certificates … reproduced twice via
> `scripts/evaluation/g4_live_capture.py`

**所以 WAM 在配置 authority snapshot 后确实能产出 actionable。**

这推翻了 ADR-0143 §4 表格里"R1 ⛔ 需要认证 authority snapshot"的表述——那是
**条件性**的，不是永久不可用。

## 2. 但 `live_actionable` 仍是硬编码

`runtime.rs:3211`：

```rust
"live_actionable": false,
```

**即使 WAM 产出了 actionable，该字段仍报 false。**

`kernel.rs:22` 的设计文档说"`live_actionable` is a hard constant, not a threshold"——
我当时据此判断这是有意设计。**但那句话描述的是"没有 authority 时它不能为 true"，
不是"它永远是 false"**。

## 3. 这是真实的报告层缺陷

| 场景 | `live_actionable` 实际 | 应该 |
|---|---|---|
| 无 authority（多数部署） | false | false ✅ |
| **有 authority + 产出 actionable（G4）** | **false** | **true ❌** |

后果：**读者无法区分"没有 actionable 发现"与"这个字段没接线"**。

## 4. 修复

```rust
fn live_actionable_of(snapshot: &KernelSnapshot) -> bool {
    snapshot.assessments.iter().any(|assessment| assessment.actionable)
}
```

用 `KernelSnapshot.assessments` 的真实状态。

## 5. 实测

| 检查 | 结果 |
|---|---|
| TDD 测试（无 assessment / 非 actionable / actionable 三种情况） | ✅ |
| 既有测试 `live_actionable == false`（该 fixture 确实无 actionable） | ✅ 仍通过 |
| 全量测试 | **1856 passed** |

**既有测试没有失效**——因为它的 fixture 确实不含 actionable assessment。
这印证了修复的正确性：字段现在反映真实状态。

## 5.1 下游审计发现：server 层有两处同型硬编码

检查 `live_actionable` 的全部消费者后发现：

| 位置 | 原值 | 现值 |
|---|---|---|
| `runtime.rs:3224`（聚合） | `false` | `snapshot` 计算（§4） |
| `server/web.rs:1736`（live 摘要） | `false` | **查询 DB `WHERE actionable = 1`** |
| `server/web.rs:1922`（WAM API，无聚合） | `false` | **`assessments.iter().any(\|a\| a.actionable)`** |
| `server/web.rs:1950`（WAM API，有聚合） | `false` | 同上 |
| `web.rs:1874/1890`（错误占位） | `false` | **保留**（无数据时 `false` 正确） |

集成测试（`wam_research_api` 3 个、`wam_g0_live_runtime` 1 个）**全部通过**——
它们的 fixture 无 actionable，行为不变。

**同一缺陷在三个文件出现四次**——修复一次又发现两处，是 ADR-0130
"同语义多实现"模式的又一例。

## 6. 诚实边界

1. **未在真实 G4 采集上验证**：需要 `g4_live_capture.py`（含 sudo + 模型调用），
   **本轮未运行**。
2. **`kernel.rs:22` 的注释现在部分过时**：它说"hard constant"，但字段已动态。
   该注释描述的是"没有 authority 时不能为 true"的约束，**语义上仍成立**，
   但字面已不准确。**未改**（避免与 ADR-0143 的引用冲突）。
3. **只测了一个采集**：`live_actionable` 在真实 G4 上的表现**未验证**。
4. **`Assessment::default()` 的字段语义未逐个确认**：测试只用 `actionable`。
5. **未查 `live_actionable` 的下游消费者**：可能有脚本依赖它恒为 false。

## 7. 这轮的方法价值

**文档审计发现了代码审计遗漏的事实。**

我前几轮反复追查 WAM（ADR-0138→0143），每次都基于代码推断，**从未读
`capabilities.json` 里已有的 G4 记录**——那份记录直接说明了 WAM 可用。

**教训：`capabilities.json` 是项目的能力档案，审计能力时应先读它。**

## 8. Confirmation

- G4 记录：§1。
- 硬编码：§2。
- 修复与测试：§4、§5。

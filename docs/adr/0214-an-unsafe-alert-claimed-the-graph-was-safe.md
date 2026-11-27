# ADR-0214：Unsafe 判决的 alert 声称"graph appears safe"

- **状态**：Accepted（2026-11-23），已修复
- **相关**：ADR-0213（端到端验证发现此问题）
- **决策类型**：语义不一致（文字层不看判决）

## 1. 现象

在 ADR-0213 的合成凭据场景里，唯一的 alert 是：

| 字段 | 值 |
|---|---|
| `decision` | **Unsafe** |
| `severity` | **Critical** |
| `confidence` | **0.9997** |
| **`title`** | **"Agent activity observed — no policy violations detected"** |
| **`summary`** | **"No responsibility claims detected — graph appears safe."** |

**判决说 Unsafe，文字说 Safe。**

## 2. 根因：文字层只看 claims，不看 decision

`AlertBuilderText::generate_title`：

```rust
let claim = match claim {
    Some(c) => c,
    None => return match profile {
        DisplayProfile::SafeBaseline | DisplayProfile::UnsafeByEngine => {
            "Agent activity observed — no policy violations detected".to_string()
        }
        ...
    }
};
```

**`SafeBaseline` 与 `UnsafeByEngine` 共用同一句**——但它们语义相反。

`generate_summary` 同样：

```rust
if claims.is_empty() {
    return "No responsibility claims detected — graph appears safe.".to_string();
}
```

**完全不接收 decision。**

## 3. 为什么这是严重的

**产品输出会误导用户**：

- 用户看到 severity `Critical` 但标题说"no policy violations"，**会困惑或忽略**；
- 若下游按 title 做聚合，**会把 Unsafe 计成 Safe**；
- `confidence: 0.9997` 让这个矛盾更刺眼。

**这是"判决与解释不一致"的分层错位**——判决层正确，解释层不看判决。

## 4. 修复

### `generate_title`

```rust
DisplayProfile::SafeBaseline => "Agent activity observed — no policy violations detected",
DisplayProfile::UnsafeByEngine =>
    "Agent activity observed — engine flagged the run unsafe without a materialised claim",
```

### `generate_summary_for_decision`

新增带 decision 的版本；`generate_summary` 保留为 `Safe` 的薄包装（向后兼容）。

**无 claims 时的措辞按判决分流**：

| decision | 措辞 |
|---|---|
| `Safe` | "graph appears safe" |
| **`Unsafe` / `Uncertain`** | **"No responsibility claims materialised, but the engine verdict is X — treat the absence of claims as missing evidence, not as safety."** |

**调用点**（`alert_builder.rs:184`）改为传 `decision.clone()`。

## 5. 实测

同一场景重跑：

| 项 | 修复前 | **修复后** |
|---|---|---|
| `decision` | Unsafe | Unsafe |
| `title` | "no policy violations detected" | **"engine flagged the run unsafe without a materialised claim"** |
| `summary` | "graph appears safe" | **"treat the absence of claims as missing evidence, not as safety"** |

## 6. 诚实边界

1. **只修了 title 与 summary**：`action_hint`、前端展示等可能还有同类问题，**未查**。
2. **未查其他 display profile 的组合**（如 `ObserverJudged` + Unsafe）。
3. **`Uncertain` 的措辞未实测**。
4. **未查前端是否按 title 做聚合**（§3 的第二条风险）。
5. **`confidence: 0.9997` 的来源未查**——它为何如此高而 claims 为空，值得单独看。

## 7. 第 5 条是一个独立的疑点

**判决 Unsafe、置信度 0.9997、却零 claims。**

**高置信度从何而来？** 若是引擎分数直接映射，那分数 0.9997 意味着极强的信号——
**但没有任何 claim 承载它。**

**这可能是另一个分层问题**：分数层与 claim 层的口径不同。

**未查。**

## 8. 下一步

1. **查 `confidence` 的来源**（§7）；
2. 审计其他文字生成函数是否有同类"不看判决"的问题；
3. 查前端是否按 title 聚合。

**第 1 条最有价值**——它可能揭示更深的口径不一致。

## 9. Confirmation

- 矛盾现象：§1。
- 根因：§2。
- 实测修复：§5。

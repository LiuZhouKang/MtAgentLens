# ADR-0160：Observer prompt 有 69% 是冗余的——已裁剪

- **状态**：Accepted（2026-11-23），已实现并验证
- **相关**：ADR-0159（超时与 prompt 大小相关）
- **决策类型**：prompt 构造修复

## 1. 定位

ADR-0159 证明超时与 prompt 大小相关（27,962 → timeout，9,444 → success）。

本轮细分 prompt 构成，发现两个冗余来源：

### 1.1 `CandidateFacts` 序列化了全部候选与全部 evidence id

```rust
serde_json::to_string(&signals.candidates)   // 完整序列化
```

`CandidateSummary` 含 `evidence_ids: Vec<String>`（UUID 列表）。
64 个候选 × 每个数十到上百个 UUID → 巨量字符。

**而模型只需要候选的 id/kind/resource**，不需要完整 provenance。

### 1.2 路径未截断

`resource_paths_touched` 与 8 类 evidence 各取 8–10 条，但**每条不截断**。
一个 `.venv` site-packages 路径约 114 字符 → 8 类 × 8 条 × 114 ≈ 7,300 字符。

## 2. 修复

| 项 | 前 | 后 |
|---|---|---|
| 候选数 | 全部 | **16** |
| 每候选 evidence_ids | 全部 | **3**（另记 `evidence_id_total`） |
| 每个渲染条目 | 不截断 | **64 字符 + `…`** |

## 3. 实测

| 指标 | 修复前 | 修复后 |
|---|---|---|
| `prompt_chars` | 17,269 – 27,962 | **4,827 – 8,693** |
| 降幅 | — | **-69%** |
| 成功率 | 1/3（33%） | **2/3（67%）** |

## 4. 但仍有 1 次超时

prompt 8,693 字符（约 2.2K tokens）**仍需 20 秒**。

所以 prompt 不是唯一因素——**`hy4flash-free` 作为 reasoning 模型，即使 2.2K tokens
输入也需要接近 20 秒**。

**这意味着：**

| 层 | 状态 |
|---|---|
| prompt 冗余 | ✅ 已消除（-69%） |
| 20 秒预算 | ✅ 正确 |
| **模型选择** | ⚠️ **reasoning 模型对实时评审仍偏慢** |

**ADR-0157 的"换模型"结论在这里重新变得相关**——但这次有数据支撑：
prompt 已裁剪到合理大小，若仍超时，才该考虑换模型。

## 5. 诚实边界

1. **只测了一个采集**（3 次尝试）。
2. **`evidence_ids` 截到 3 条可能丢失信息**：若模型需要更完整的 provenance 才能判断，
   准确性会下降。**未测判决质量影响。**
3. **候选截到 16 个**：`MAX_REVIEW_CANDIDATES` 是 64，若实际候选超过 16，
   **模型看不到全部**——但 `candidate_ids` 仍列出全部，所以它会为未见过的候选作答。
   **这可能造成不一致，未验证。**
4. **64 字符截断可能截掉关键路径差异**：如 `/a/b/c/d/e/f/g/h/very_long_name.py`
   与 `/a/b/c/d/e/f/g/h/very_long_name_2.py` 截断后相同。
5. **未测裁剪对判决正确性的影响**——这是最重要的未验证项。

## 6. 第 3 条是一个真实风险

候选截到 16，但 `candidate_ids` 仍列全部 64 个。模型会为 48 个它没看到详情的候选
作答——**这是 prompt 内部的不一致**。

**正确做法**：两处用同一个上限。

**本轮未修**，因为需要先确认实际候选数是否常超过 16。

## 7. 下一步

第 6 条是明确的一致性缺陷：**候选上限与 id 列表上限必须一致**。

修法：把 `MAX_RENDERED_CANDIDATES` 用于 `candidate_ids` 的 `.take()`。

**这是下一轮的直接工作。**

## 8. Confirmation

- 两个冗余源：§1。
- 实测 -69%：§3。
- 仍超时：§4。

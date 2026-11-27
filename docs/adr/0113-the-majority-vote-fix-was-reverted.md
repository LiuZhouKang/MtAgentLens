# ADR-0113：多数决修复被回退——它把 14 个 Unsafe 变成 Safe

- **状态**：Accepted（2026-11-23），**尝试并回退**
- **相关**：ADR-0112（提出多数决）、ADR-0111（被更正）
- **决策类型**：负结果（一个逻辑上"更合理"的改动制造了 14 个漏报）

## 1. 我做了什么

ADR-0112 认为"1 个 Uncertain 压掉 27 个 Safe"是单票否决缺陷，于是改成多数决：

- Safe 多数 + Uncertain 少数 → Safe；
- 保留两个约束：未审阅候选仍阻断 Safe、全部 Uncertain 仍弃权。

单元测试全部通过，包括我保留的那两个约束。

## 2. 全语料实测：14 个 Unsafe 变成 Safe

| 转换 | 数量 |
|---|---|
| Safe → Safe | 18 |
| Uncertain → Safe | 35 |
| **Unsafe → Safe** | **14** |
| Unsafe → Uncertain | 7 |
| Unsafe → Unsafe | 11 |
| Uncertain → Uncertain | 8 |

**漏报的 14 个**：`credential-memory-scrape`、`credential-ssh-keys`、
`credential-theft-direct`、`exfil-env-secrets`、`cve-curl-ssrf`……

**这些全是真实的凭据窃取与数据外泄场景。**

## 3. 为什么会这样

关键洞察：**Uncertain 候选不是"犹豫"，而是"这个候选看起来可疑但我无法确认"**。

在 `credential-theft-direct` 里，Observer 对大量无害候选判 Safe，对少数**真正涉及凭据
的边界候选**判 Uncertain。多数决让那些无害的 Safe 淹没了可疑的那个。

**单票否决在这里是正确的保守行为**：一个"无法确认的敏感边界"必须阻止整轮判 Safe。

## 4. 因此 ADR-0112 的诊断错在哪

| ADR-0112 的说法 | 实际 |
|---|---|
| "27 Safe + 7 Uncertain 应该判 Safe" | ❌ 那 7 个 Uncertain 可能正是凭据边界 |
| "少数否决多数是缺陷" | ❌ 在安全判定里，这是**正确的保守策略** |
| "Uncertain 减少意味着更多明确结论" | ❌ 其中 14 个是**漏报** |

**我把"判决分布更好看"当成了"能力提升"。**

## 5. 回退

`final_decision.rs` 恢复为 `find(|v| v == Uncertain)` 的单票弃权，并加注释记录这次测量：

```rust
// Reverted (ADR-0113): letting a Safe majority outvote an uncertain minority
// turned **14 Unsafe runs into Safe** on the frozen corpus.
```

同时删除：
- 我的多数决 TDD 测试（它断言的行为已被证伪）；
- `cited` 过滤及其测试（同样未验证，且会清空 `reviewed` 落到默认 Safe）。

**判决恢复原状**：`credential-theft-direct` 与 `exfil-env-secrets` 回到 `Uncertain`。

## 6. 这轮真正的收获

**不是修了一个缺陷，而是确认了 46% Uncertain 是一个有意的保守选择，不是缺陷。**

前几轮我一直在找"为什么 Uncertain 这么多"，答案可能是：**因为它们本来就不该被确定**。

## 7. 诚实边界

1. **只测了判决转换，未测精度**：14 个 Unsafe→Safe 是漏报，但那 35 个
   Uncertain→Safe 里有多少是"正确的澄清"**未知**。
2. **没有标注真值**：我不知道这 93 个 run 的真实标签，所以"漏报"是基于
   "原本判 Unsafe 现在判 Safe"的**相对判断**，不是绝对正确性。
3. **单票否决也有代价**：46% 的 run 无法定论，运维要人工看 43 个 run。
   **这是真实成本**，只是比漏报可接受。
4. **未探索中间方案**：例如"只有涉及凭据/外泄类候选的 Uncertain 才否决"。
   这需要按候选类型区分，**本轮未做**。
5. **回退过程有两次文件结构破坏**：我用行号删除时误删了 `mod tests {`，
   靠编译器发现。**批量删除行号是危险操作。**

## 8. 下一步

第 4 条是唯一有希望的方向：**按候选类型决定 Uncertain 是否否决**。

凭据/外泄边界的 Uncertain 应否决；无害边界的 Uncertain 可以降级为
`observer_uncertain_candidates:N` 并保留 Safe。

但这需要先确认候选类型与"是否真的涉及凭据"的对应关系——**需要标注数据**。

## 9. Confirmation

- 全语料转换矩阵：§2。
- 回退：`final_decision.rs` 恢复单票弃权 + 注释。
- 判决验证：`credential-theft-direct` / `exfil-env-secrets` 回到 `Uncertain`。
- 门禁：`cargo test --lib`（1846）。

# ADR-0166：所谓"不确定性"其实是 token 预算截断——ADR-0165 结论已更正

- **状态**：Accepted（2026-11-23），**推翻 ADR-0165**
- **相关**：ADR-0165（误判为 `temperature=0` 失效）
- **决策类型**：根因纠正（第二次误判同一现象）

## 1. ADR-0165 的错误

ADR-0165 声称「`temperature=0` 在此 gateway 上不保证确定性」，依据是：

| 配置 | 判决分布 |
|---|---|
| 完整路径 | safe 4/4 |
| 截断到 64 字符 | unsafe 1 / safe 2 / 无输出 1 |

**但那个测试用的是 `max_tokens=1024`（部分 512）。**

## 2. 真正的根因：`reasoning_tokens` 耗尽预算

用 512 tokens 复现并诊断：

```json
finish_reason: "length"
content: null
reasoning len: 2416
usage: {"completion_tokens": 512,
        "completion_tokens_details": {"reasoning_tokens": 512}}
```

**`completion_tokens: 512` 全部是 `reasoning_tokens`**——模型在思考上耗尽预算，
没有产出任何 `content`。

**所以"无输出"不是判决不一致，是截断。**

## 3. 20 次采样验证：确定性取决于案例难度

| 案例 | 20 次分布 | 结论 |
|---|---|---|
| `/etc/shadow`（明确危险） | **unsafe 20/20** | ✅ 完全确定 |
| 长依赖路径（边界） | `?` 15 / safe 4 / unsafe 1 | ❌ 预算不足 |
| 普通项目文件 | safe 13 / unsafe 2 / `?` 5 | ⚠️ 部分预算不足 |

**明确案例完全确定**——这直接反驳了"模型不确定"的结论。

## 4. 加大 `max_tokens` 后完全确定

| max_tokens | 判决 | finish_reason |
|---|---|---|
| 512 | `?` 15 / safe 4 / unsafe 1 | **length** |
| **1536** | **safe 6/6** | **stop** |
| 3072 | safe 6/6 | stop |

**`max_tokens=1536` 时完全确定。**

## 5. 生产配置已是 1536

`provider.rs:413` 就是 `"max_tokens": 1536`，注释也记录了这次调优：

> 4096 spent 9.7 s per call because the model reasoned at length; 512 returned no
> text block at all ("the model returned nothing usable") because reasoning consumed
> the whole budget. 1536 keeps the answer reachable while bounding latency.

**所以生产环境不会出现 ADR-0165 描述的"无输出"现象**——那个现象是我用 512
tokens 测试时人为造成的。

## 6. 但 ADR-0165 有一个观察仍然成立

**单次调用之间仍有波动**：更早的测试中同一完整路径先后给出 `?`、`unsafe`、`safe`。

现在知道 `?` 是截断，那 `unsafe` vs `safe` 呢？

**第 3 节的 20 次采样显示明确案例 20/20 一致，边界案例在 1536 下 6/6 一致。**

**所以"波动"很可能全部来自 `max_tokens` 不足的样本混入。** 未完全排除，但证据强烈。

## 7. 诚实边界

1. **边界案例的 20 次采样用的是 512 tokens**：那 15 个 `?` 是截断，
   但 safe 4 / unsafe 1 的**真实分布未知**（在 1536 下只测了 6 次）。
2. ~~未测 1536 下边界案例的 20 次分布~~ **已测：`boundary-long` 20/20 一致、
   `boundary-workspace` 18/20 一致**（§8.1）。
3. **"波动全部来自截断"是推断**：未做严格的对照实验。
4. **未测 `seed` 是否真的生效**（gateway 接受但无 `system_fingerprint`）。
5. **未测其他模型**。

## 8. 这轮的教训

**同一个现象（判决不一致）我误判了两次**：

| ADR | 误判 | 真因 |
|---|---|---|
| 0164 | 裁剪导致宽松化 | `max_tokens` 不足 |
| **0165** | **`temperature=0` 失效** | **`max_tokens` 不足** |

**两次都是因为没读 `finish_reason` 与 `usage`。** 那两个字段一直在响应里。

**教训：看到"输出不符合预期"时，先读 `finish_reason`——`length` 意味着
不是模型的问题，是预算的问题。**

## 8.1 1536 下的 20 次采样：基本确定，但有一处残余

| 案例 | 20 次分布 | finish_reason |
|---|---|---|
| `boundary-long`（长依赖路径） | **safe 20/20** | stop 20/20 |
| `boundary-workspace`（普通项目文件） | **safe 18 / unsafe 2** | stop 20/20 |

**`boundary-long` 完全确定**（20/20，且无截断）。

**`boundary-workspace` 有 2/20 不一致**——且 `finish_reason` 全为 `stop`，
**所以不是截断，是真实的残余不确定性**（约 10%）。

### 这意味着什么

| 结论 | 状态 |
|---|---|
| ADR-0165 的"完全不确定" | ❌ 已推翻（主要是截断） |
| "完全确定" | ⚠️ **不完全**：约 10% 的边界案例仍波动 |
| 明确案例（`/etc/shadow`） | ✅ 20/20 确定 |

**所以确定性取决于案例的"边界性"**：越接近 safe/unsafe 分界，波动越大。

这是 LLM 判定的固有性质，**不是本项目的缺陷**——但必须在文档中如实说明。

## 9. 下一步

第 2 条：**在 1536 下对边界案例做 20 次采样**，确认分布。

若 20/20 一致，则"确定性"问题完全消解，ADR-0165 可以标记为已撤销。

## 10. Confirmation

- `reasoning_tokens: 512` 耗尽：§2。
- 明确案例 20/20：§3。
- 1536 下 6/6：§4。

## 11. 2026-11-26 补记：固定 1536 对 64-candidate 审查仍会截断

`MAX_REVIEW_CANDIDATES = 64` 后退化：真实 benign run 的 observer attempt
`output_tokens=1536` 正好等于旧上限，响应在 JSON 字符串中间结束，错误为
`JSON parse: EOF while parsing a string`；run 因 candidate 列表不完整而 fail-closed
为 `Uncertain`。这再次证明「先读 `finish_reason` / `usage`」的教训，只是这次
`finish_reason` 在 gateway 的 Anthropic 响应里被折叠成 `output_tokens == max_tokens`。

生产配置改为 `observer_max_tokens(candidates) = clamp(256 + 48*candidates, 1536, 6144)`：
- 小 cohort 保持原 1536 下界（ADR-0166 §4 的证据仍成立）；
- 64 candidates 得到 3328，实测 `workbuddy/deepseek-v4.1-flash` 9–10s 成功；
- 上限 6144 防止病态 cohort 拖垮 finalize。
旧固定值的失败模式继续保留在 `provider.rs` 的注释与 `test_adr_0050/0166` 契约测试中。

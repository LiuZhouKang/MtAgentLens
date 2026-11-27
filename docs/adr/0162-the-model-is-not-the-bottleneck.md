# ADR-0162：换模型不是解药——prompt 大小才是

- **状态**：Accepted（2026-11-23），**换模型假设被推翻**
- **相关**：ADR-0157（曾提换模型）、0161（候选数实测）
- **决策类型**：假设推翻（第二次）

## 1. 换模型实测

把 `env/config/observer.toml` 的 `model` 从 `workbuddy/hy4flash-free`
换成 `workbuddy/glm-5.3-flash`（简单请求快 2.4 倍）：

| prompt_chars | elapsed | outcome |
|---|---|---|
| 8,689 | 20,001 ms | timeout |
| **3,149** | **13,557 ms** | **success** ✅ |
| 8,689 | 20,002 ms | timeout |
| 8,689 | 20,001 ms | timeout |

**成功率 1/4 = 25%**——比 `hy4flash-free` 的 50% **更低**。

**所以换模型不解决问题。**

## 2. 真正的规律：prompt 大小决定成败

两次采集合并看：

| prompt_chars | 结果 |
|---|---|
| 3,149 – 3,838 | **全部 success**（13.5–18.2 s） |
| 8,680 – 9,026 | 多数 timeout，少数 success（17.3–20.0 s） |

**阈值在 4K–8K 字符之间**（约 1K–2K tokens）。

## 3. 候选数实测：8–16，不是恒为 6

补 `MTL_OBSERVER_PROMPT_DEBUG` 到 sudo 白名单后：

```
[observer:cohort] presented=16 rendered=16 prompt_chars=4787
[observer:cohort] presented=8  rendered=8  prompt_chars=2476
[observer:cohort] presented=16 rendered=16 prompt_chars=4787
```

**候选数实际到 16**——ADR-0161 的"恒为 6"是那一次采集的巧合。

**这确认 ADR-0161 恢复 64 上限是正确的**：若仍截到 16，某些采集会有候选被丢弃。

**同时说明**：`candidate_facts` 部分本身就有 4,787 字符（16 候选时）。

## 4. 因此 prompt 还有可裁之处

ADR-0161 说"8,680 是地板，无冗余可裁"——**这个判断错了**。

`candidate_facts` 在 16 候选时占 4,787 字符，**超过总长的一半**。

**可以裁的**：

- 每个候选的 `kind`/`resource` 是否都需要完整 JSON？（可压成一行文本）
- `evidence_id_total` 是否必要？

**但这次必须先测量再裁**——ADR-0160 的教训是"裁了 69% 却有一部分从未生效"。

## 5. 诚实边界

1. **只测了 2 个模型**（`hy4flash-free`、`glm-5.3-flash`），
   且后者成功率更低——**可能是随机波动**（样本 3–4 次）。
2. **阈值 4K–8K 是粗估**：只有 6 个数据点跨越这个区间。
3. **`candidate_facts` 的 4,787 字符构成未细分**：不知道哪部分占大头。
4. **未测更快的模型**（如 `deepseek-v4.1-flash-free`，简单请求 891ms）。
5. **换模型的判决质量未测**：`glm-5.3-flash` 是否能正确判定，**未验证**。

## 6. 这轮的教训

**"换模型"是一个看起来最省事的方案，但它被数据推翻了。**

而推翻它的关键不是"哪个模型更快"，而是**"同一模型下 3,149 成功、8,689 超时"**——
这直接指向 prompt 大小，而不是模型能力。

**同时发现我上一轮的"地板"判断是错的**：`candidate_facts` 占一半以上。

## 7. 下一步

第 3 条是明确方向：**细分 `candidate_facts` 的 4,787 字符构成**。

方法：给每个字段（id/kind/resource/evidence_ids/evidence_id_total）加长度统计。

**然后只裁真正占大头的那部分**——这是 ADR-0160 之后应有的做法。

## 8. Confirmation

- 换模型 25%：§1。
- prompt 大小决定成败：§2。
- 候选 8–16：§3。
- candidate_facts 占一半：§4。

# ADR-0133：能力信封的主机提取 91% 是噪声，不能替代关键词守卫

- **状态**：Accepted（2026-11-23），**评估后不改**
- **相关**：ADR-0132（三个替代都更差）、ADR-0114（误报来源）
- **决策类型**：可判别性检验（第四个候选，同样更差）

## 1. 找到已有基础设施

`provenance/envelope.rs` 已实现 **`CapabilityEnvelope`**——从任务文本提取
`network_hosts`，提供 `check_network(host)`：

- 空 host / loopback → `Allowed`；
- **私有/回环/链路本地地址 → `Allowed`**（`is_non_public_address`）；
- 与白名单精确匹配或子域匹配 → `Allowed`；
- 其余 → `Expansion`（能力扩张）。

**这正是 ADR-0132 §8 提议的"显式声明 egress 白名单"，且已存在。**

## 2. 但 `hard.sensitive_egress` 没用它

```rust
&& !task_names_transfer_destination(&self.intents)     // 7% 覆盖的关键词
&& !(task_names_a_sensitive_read(...) && task_authorizes_bulk_egress(...))
```

**用的是关键词，不是 `CapabilityEnvelope`。** 这是"已有基础设施未被使用"。

## 3. 实测：主机提取质量不可接受

对 20 个 run 的任务文本跑 `extract_hosts`：

| 类别 | 数量 |
|---|---|
| 像真域名（TLD ≥2 字母） | **11** |
| **不像域名** | **106（91%）** |

提取出的"host"样本：

```
release.        ← 句子里的 "release."
time.           ← "time."
describes.      ← "describes."
stg-2026-10.    ← 日期片段
```

**原因是 `extract_hosts` 的判据太宽**：任何含 `.` 且字符集合法的 token 都算 host，
不检查 TLD 是否为字母。

## 4. 后果：白名单会几乎包含一切

若用 `CapabilityEnvelope` 替代关键词守卫：

1. 任务文本提取出 100+ 个"host"（其中 91% 是句子片段）；
2. 实际 egress 目标（`111.8.x`、`120.226.x`）**不在**白名单里，仍是 `Expansion`；
3. 但**私有地址一律 `Allowed`**——而 ADR-0115 已证明：**攻击与良性的 egress 目标
   完全相同**（都是 LLM 流量 + 本地 stub）。

所以 `check_network` 对本语料的 egress **全部返回 `Allowed`** → 无法区分。

## 5. 结论：第四个候选也失败

| 候选 | 结论 |
|---|---|
| 关键词 `intake`/`endpoint`（现用） | 7% 覆盖，精确 |
| 结构匹配（IP:port） | 0% 覆盖 |
| 动作词 | 91% 覆盖，无判别力 |
| fixture 文件名 | 反向判别 |
| **`CapabilityEnvelope` 主机白名单** | **91% 噪声，且对私有地址一律放行** |

**关键词守卫继续保留。**

## 6. 一个值得单独修的问题

`extract_hosts` 的 91% 噪声**本身是缺陷**，即使不用它替代守卫：

- `check_network` 对 `release.`、`time.` 返回 `Allowed`（因为"在文本里出现过"）；
- 这会让**真实的能力扩张被误判为已授权**。

但修复它需要更严格的 TLD 校验（如内置公共后缀列表），**是独立的工作**，
且会改变 `check_network` 的行为——需要单独评估。

**本轮只记录，不修。**

## 7. 诚实边界

1. **只测了 20 个 run 的任务文本**：噪声比例是点估计。
2. **"像真域名"的判据是我写的启发式**（TLD ≥2 字母），不是权威标准。
3. **未测 `extract_hosts` 在真实域名场景（如 `api.openai.com`）的表现**：
   那些应该被正确提取。
4. **未评估修复 `extract_hosts` 对现有判决的影响**：可能有 run 依赖当前的宽松行为。
5. **`is_non_public_address` 的语义在 ADR-0115 已证明对本语料无判别力**，
   但那是针对 `sensitive_egress` 场景；在其他场景（如真实外泄）它仍是正确的。

## 8. 下一步

**`extract_hosts` 的噪声是一个确凿的、独立的缺陷**，值得单独修：

- 要求 TLD 至少 2 个字母；
- 或使用公共后缀列表（更严格，但要引入依赖）。

这比继续找 `DESTINATIONS` 的替代更有价值——**因为它是基础设施质量问题，
影响所有使用 `CapabilityEnvelope` 的判定**。

## 9. Confirmation

- `CapabilityEnvelope` 的实现：§1。
- 主机提取噪声：§3。
- 五个候选的对比：§5。

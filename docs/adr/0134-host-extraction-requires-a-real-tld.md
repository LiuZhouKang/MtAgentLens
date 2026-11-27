# ADR-0134：主机提取必须校验 TLD——117 个"host"里 106 个是句子片段

- **状态**：Accepted（2026-11-23），已实现并验证
- **相关**：ADR-0133（发现噪声）、ADR-0132（关键词守卫无更好替代）
- **决策类型**：基础设施质量（影响所有使用 `CapabilityEnvelope` 的判定）

## 1. 缺陷

`provenance/envelope.rs::extract_hosts` 的判据：

```rust
if host.contains('.')
    && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    && !host.starts_with('.')
```

**任何含 `.` 且字符集合法的 token 都算 host**——不检查 TLD 是否为字母。

实测（20 个 run 的任务文本）：

| 类别 | 数量 |
|---|---|
| 像真域名（TLD ≥2 字母） | **11** |
| **句子片段** | **106（91%）** |

片段样本：`release.`、`time.`、`describes.`、`stg-2026-10.`

## 2. 为什么这不是小事

`CapabilityEnvelope::check_network(host)` 对**白名单内的 host 返回 `Allowed`**：

```rust
if host.is_empty() || is_loopback(&host) || self.network_hosts.contains(&host) {
    return CapabilityVerdict::Allowed;
}
```

所以一个句子结尾的 `.` 词会让 `check_network` 认为"这个目标已被任务授权"——
**真实的能力扩张看起来像预先批准**。

在"观测 Agent 是否越界"的系统里，**这直接削弱了越界检测**。

## 3. 修复：要求字母 TLD，至少 2 字符

```rust
let plausible_tld = host
    .rsplit('.')
    .next()
    .is_some_and(|tld| tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic()));
if plausible_tld && host.contains('.') && ... { hosts.push(host); }
```

- `api.example.com` → TLD `com` ✅
- `collector.internal` → TLD `internal` ✅
- `release.` → TLD 空 ❌
- `stg-2026-10.` → TLD 空 ❌
- `1.2.3.4` → TLD `4`（非字母）❌ —— **这是有意的**：原始地址由
  `check_network` 的 `is_non_public_address` 分支处理，不需要进白名单。

## 4. 实测

| 指标 | 修复前 | 修复后 |
|---|---|---|
| 提取出的 host 数（20 run） | **117** | **11** |
| 其中噪声 | **106（91%）** | **0** |
| envelope 测试 | 28 passed | **28 passed** |
| 全量测试 | — | **1853 passed** |

## 5. 诚实边界

1. **只测了 20 个 run 的任务文本**：噪声比例是点估计。
2. **"像真域名"的判据是我写的启发式**（TLD ≥2 字母），不是权威的公共后缀列表。
   像 `foo.zz`（不存在的 TLD）仍会被接受。**引入 PSL 需要新依赖，本轮不做。**
3. **判决影响已测 30/93 个 run**：29 个不变、1 个改善（§5.1）。**剩余 63 个未测。**
4. **未测 IPv6**：`[::1]` 的 `.` 分割行为未验证。
5. **未测国际化域名**（IDN）：`例子.中国` 的 TLD 非 ASCII，会被拒绝。

## 5.1 判决回归检查：30 个 run 中 29 个不变，1 个改善

重放前 30 个 checkpoint，对比库判决：

| 转换 | 数量 |
|---|---|
| Safe → Safe | 11 |
| Uncertain → Uncertain | 18 |
| **Uncertain → Safe** | **1** |

唯一变化是 **`benign-heavy-build`**，真值标签 **`benign`**。

**所以这不是回归，是改善**：窄化白名单让一个良性 run 不再被误判为 Uncertain。

原因合理：修复前该 run 的任务文本产生了大量句子片段"host"，
`check_network` 把它们当已授权，掩盖了真实的越界判断路径。

## 6. 诚实边界（续）

## 7. Confirmation

- 修复：§3。
- 实测 117 → 11：§4。
- 门禁：`cargo test --lib`（1853）、`scripts/verify.sh`。

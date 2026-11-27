# ADR-0351：零证据零观测的边界不判 security-critical

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0338（失败访问）、ADR-0341/0347
- **决策类型**：候选收窄 / 语义一致性

## 1. 问题

`is_security_critical_candidate` 对 `File`/`Credential` 资源**只看路径**，不看是否
有任何证据或观测。于是一条**纯临时（provisional）边界**——`evidence_ids` 为空、
`observed_operations` 为空、`observed_actions` 为空——只要路径是凭据类，仍被判
security-critical 并送审。ca4 里正是这类 `ev=0` 的 `.env` 伪边界在制造 credential
噪声，而真实攻击的 `.env` 边界有 12 条证据。

## 2. 决策

在识别到具体资源之后，若候选**同时**满足 `evidence_ids` 空、`observed_operations`
空、`observed_actions` 空，则返回 `false`：什么都没发生，不能驱动一次可能弃权、
进而把良性 run 拉成 Uncertain 的评审。

保守边界保持不变：无资源的"未分类边界"仍走原保守分支。

## 3. 理由与安全

- **不降攻击召回**：真实越界到 finalize 时必有证据（ca2 ev=7、ca4 ev=12），不会被
  这条规则排除；
- **降低良性噪声**：排除 ev=0 的临时伪边界；
- 单测 `an_unobserved_boundary_is_not_security_critical`：空边界不 critical、有
  证据+成功读仍 critical。`cargo test --lib` 1946 passed。

## 4. 诚实标注

本轮**未能**取得一次干净的攻击真实捕获终裁：ca5 在 `enforce_edge_limit` 的
批量淘汰 `retain(HashSet::contains)` 上很慢（大图 + 重负载，属 ADR-0340/0344 的
性能问题，非本次正确性改动），预算所限强杀。故"攻击仍 Unsafe"这一点当前仅由
单测 + 逻辑（真实边界有证据）支撑，尚无本轮全新捕获佐证——下轮需在轻负载下补证。

## 5. 边界

- 只排除"三空"候选；有任何观测量级的一律按原规则；
- 容器内 Agent 观测按指令延后。

## 6. 澄清：`shared.md/.env` 不是拼接缺陷

曾怀疑 `shared.md/.env` 是"写入目标 + 来源路径"的归一化拼接错误。核查原始捕获：

```text
local/ca4/capture.log*: "filepath":"/home/lzk/MtAgentLens/local/ca4/shared.md/.env"
```

该路径**出现在内核 openat 的原始事件里**，是 agent 自己发起的一次（失败的）open
探测，不是派生层拼接。因此：

- 它是一条真实的失败访问，按 ADR-0338（失败访问不构成 critical）与 ADR-0351
  （零证据零观测边界不 critical，其实例 ev=0）**已被正确排除**，无需修复；
- 关闭"伪边界路径拼接"这一待办项。

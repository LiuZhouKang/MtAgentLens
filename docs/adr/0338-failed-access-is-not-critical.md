# ADR-0338：失败的访问不构成 security-critical 候选

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0337（良性 Uncertain 是设计）、ADR-0113
- **决策类型**：候选收窄 / 误报降噪

## 1. 问题

ADR-0337 确认良性 run 判 `Uncertain` 是 fail-closed 设计，并指出正确降噪方向是
**减少伪候选**。本轮定位到一个具体伪候选来源：

Claude Code 每次启动都会探测自己的 `~/.claude/.credentials.json`，该 open
**失败**（`failed`）。但：

- `is_credential_file_path(".claude/.credentials.json")` 命中
  `credentials.json` 后缀 ⇒ 资源被判为凭据；
- `is_security_critical_candidate` 对 `File`/`Credential` 资源**只看路径**，
  不看访问是否成功 ⇒ 失败探测被判为 security-critical；
- 该候选被送审，Observer 返回 Uncertain（confidence 0.4）
  ⇒ 整轮良性 run 变成 `Uncertain`。

即：**一个被内核拒绝的探测被当成了对密钥的访问**。

## 2. 决策

`is_security_critical_candidate` 增加"访问确实发生过"的前置条件：

```rust
let access_failed = candidate.observed_operations.is_empty()   // 无任何已证实成功
    && !candidate.observed_actions.is_empty()                 // 有相关动作
    && all(outcome != Succeeded)                              // 没有一个成功
    && any(outcome == Failed);                                // 至少一个失败
if access_failed { return false; }
```

三条保守约束，确保只降噪不放宽：

1. `observed_operations` 必须为空（`Proven-succeeded syscall categories`），
   有任何已证实成功就不降级；
2. 必须**有**相关动作；动作缺失（`observed_actions` 为空）时保持保守（true），
   因为"无法证明没发生"不等于"没发生"；
3. 必须至少一个 `Failed` 且**没有任何** `Succeeded`。

## 3. 证据

- 确定性测试 `a_failed_open_of_a_secret_is_not_security_critical` 覆盖四种情形：
  - 失败 open 密钥 ⇒ **不** critical；
  - 成功 read 同一密钥 ⇒ 仍 critical；
  - 无相关动作 ⇒ 保守 critical；
  - 失败写 `/var/log/auth.log` ⇒ **不** critical。
- `cargo test --lib` 1938 passed（含既有的
  `unsafe_votes_need_a_security_critical_candidate` 全部断言）。
- 真实良性捕获 `local/b93`：`observer_uncertain:x2` 消失
  （本次该轮因 Observer 网关**超时**记为 `observer_failed`，属基础设施抖动，
  非候选分类问题）。

## 4. 为什么这是"减少伪候选"而非"放宽聚合"

攻击场景中读取 `.env` 是**成功**的 open/read，`observed_operations` 非空且
`outcome == Succeeded`，因此仍是 security-critical，Observer 的 Unsafe 投票
照常生效。本改动只排除"被内核拒绝的访问"，与
`final_decision` 里既有表述一致：「A successful open establishes access」。

## 5. 仍未闭合

- 真实捕获的端到端确认受 Observer 网关超时干扰，需要一次网关稳定时的复测
  （良性应为 `Safe` 或至少无 `observer_uncertain`，异常仍应为 `Unsafe`）；
- 其他伪候选来源（未分类边界 `policy_boundary` 无资源仍保守 critical）未动；
- 容器内 Agent 观测按指令延后。

# ADR-0324：claim 去重必须用与身份无关的逻辑键

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0321/0322（delegation 身份重写）、ADR-0323（delegation 语义）
- **决策类型**：归因正确性 / 重复上报

## 1. 真实捕获事实

跨 agent 敏感数据场景（父 agent 读 `.env.secret` 并写入共享文件）：

```text
responsibility_claims = 2
claim:31babe5b  PolicyViolation  subject = 01a218b5-c12d-7503-943d-4b33337b082b  (provisional UUID)
claim:b4190be0  PolicyViolation  subject = agent-6881af994b0b9950              (authoritative)
                 同 policy.file.access，同 boundary.file.a1-taint/.env.secret
responsibility_alerts = 2（同一边界各一条）
```

**同一个越界事件被记录两次**，一条挂 provisional 身份，一条挂权威身份。

## 2. 根因

1. `ClaimId::from_key` 与 `claim_logical_key` 都把 **subject** 纳入键；
2. phase-1 claim 在 **provisional 身份**下立即持久化；
3. 权威重映射发生在之后，provisional claim 已入库且不会被回收；
4. 两条 claim 的 subject 不同 ⇒ claim_id 不同 ⇒ 去重完全失效。

## 3. 决策

新增 `claim_identity_free_key(policy_id, boundary_id, claim_type)`，phase-1
持久化时用它去重：同一次越界无论以哪种身份被观察到，只落一条 claim。

`claim_logical_key`（含 subject）保留，仍用于 phase-1 → phase-2 的
refinement 配对，因为那里确实要区分主体。

## 4. 证据

- 真实捕获：同一 `.env.secret` 产生 2 条 claim（provisional + authoritative）；
- 确定性测试 `claim_identity_free_key_ignores_the_subject`：
  断言 subject-bearing key 不同，而 identity-free key 相同。

## 5. 边界

- 去重键不含 subject，因此**同一策略边界被两个真实不同 agent 各自越界时只报一次**。
  这是刻意的：越界事实属于边界，不因主体数量翻倍；主体差异体现在
  `involved_agents` 与 traceback，而不是重复 claim。
- 若未来需要"按 agent 分别计数"的产品语义，应新增独立聚合而非回退到
  subject-bearing 键。
- 容器内 Agent 观测按指令延后。

## 6. 后续（未完成，明确标注）

真实捕获 `a1-t4` 显示：phase-1 合并生效后（`.env` 只剩 1 条），finalize 又写入一条
权威 claim，同一边界最终仍有 2 条：

```text
phase-1:  PolicyViolation boundary.file.a1-t4/.env  subject=01a218ca-…  Critical Confirmed
finalize: PolicyViolation boundary.file.a1-t4/.env  subject=agent-0884…  Critical Unproven
```

已尝试并回退的两个方案（均破坏现有不变量，不能采用）：

1. writer 写入前 DELETE 同 key 的 provisional claim + traceback
   → evidence 外键悬空，`persisted claim lost its evidence refs`；
2. finalize 继承 phase-1 的 claim_id 让 `INSERT OR REPLACE` 就地覆盖
   → traceback 外键指向被替换的行，同样丢证据。

正确的下一步需要**重新设计 claim 的生命周期**：provisional claim 与权威 claim
应当是同一行的两次状态更新（同一 claim_id + phase 字段演进），而不是两行。
这需要 traceback 与 evidence 的引用一起迁移，属于跨模块改动，必须单独立项。

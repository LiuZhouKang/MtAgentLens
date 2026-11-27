# ADR-0325：claim 生命周期以"越界事实"为身份，不以主体为身份

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0324（identity-free 去重键）
- **决策类型**：数据模型 / 归因正确性

## 1. 问题

ADR-0324 在 phase-1 内做了 identity-free 去重，但真实捕获仍出现同一越界两条记录：

```text
phase-1:  PolicyViolation boundary.file.a1-t4/.env  subject=01a218ca-…(provisional)
finalize: PolicyViolation boundary.file.a1-t4/.env  subject=agent-0884…(authoritative)
```

根因在**数据模型**：`ClaimId::from_key` 把 `subject` 纳入哈希，于是同一
(policy, boundary, type) 在 provisional 与权威身份下得到两个 claim_id，
`INSERT OR REPLACE` 无法把它们当作同一行。

前两轮尝试的补丁都破坏了不变量：

| 方案 | 失败原因 |
|---|---|
| writer 写入前 DELETE 同 key 的 provisional claim + traceback | evidence 外键悬空 |
| finalize 继承 phase-1 的 claim_id | traceback 外键指向被替换行，evidence 丢失 |

## 2. 决策

1. **claim_id 只由 (policy_id, boundary_id, claim_type) 决定**，与 subject 无关。
   一次越界就是一个 claim，主体是它的**可变属性**，随权威解析更新。
2. 因为同一 claim_id 会被写两次（phase-1 provisional、finalize 权威），
   writer 在 `INSERT OR REPLACE` 之前读取既有行，并：
   - **合并** evidence_refs（新写为空时保留旧值，否则取并集）；
   - **保留** 已有的 `traceback_ref`（新写未携带时沿用旧值）。
3. `coalesce_claims_across_identities`（ADR-0324）保留为防御层：即使上游
   产生了两个 subject 的同 key claim，也会合并并把另一主体记入
   `competing_explanations`。

## 3. 证据

真实捕获对比（同一 `.env` 读取场景）：

| 捕获 | 修复前 | 修复后 |
|---|---|---|
| `a1-t4` | `PolicyViolation boundary.file.a1-t4/.env` × **2** | — |
| `a1-t5` | — | `PolicyViolation boundary.file.a1-t5/.env` × **1** |

确定性测试：
- `claim_id_is_independent_of_the_subject`
- `claim_replace_keeps_earlier_citations`
- `same_boundary_under_two_identities_yields_one_claim`

## 4. 发现的遗留缺陷（未修复，明确标注）

同一次捕获出现 `boundary.file.a1-t5/.env;`（**尾部多一个分号**），与
`boundary.file.a1-t5/.env` 并存，导致同一文件被当作两个边界：

```text
claim:0f8d4a72  PolicyViolation      boundary.file.a1-t5/.env    Critical Confirmed
claim:474128bf  ResponsibilityAnomaly boundary.file.a1-t5/.env;  Info     Unproven
```

这是**资源路径归一化**缺陷（shell 命令文本里的 `;` 被并入路径），属于
`resource_summary` / `NormalizedResource::File` 上游问题，不在 claim 层修。

## 5. 边界

- claim_id 不再区分主体，因此"两个真实不同 agent 各自越界同一边界"只产一条
  claim；主体差异由 `competing_explanations` 与 `involved_agents` 承载。
- 容器内 Agent 观测按指令延后。

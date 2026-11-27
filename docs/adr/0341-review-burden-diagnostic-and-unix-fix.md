# ADR-0341：评审负担诊断 + unix 套接字不算远程外联

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0337/0338/0339
- **决策类型**：可观测性 + 资源分类正确性

## 1. 新增有界评审负担诊断

`candidate_burden_bucket(candidate) -> &'static str` 把每个送审候选归入
**无路径**的粗桶（`pattern` / `no_resource` / `network_local` / `network_remote` /
`credential` / `file_credential` / `file_system` / `file_other` / `other`）。
运行期在 phase-1 与 phase-2 两个送审点累计 `review_candidates_presented` /
`review_candidates_sent` / `review_candidate_buckets`，写入 `[diagnostics:json]`。
桶里**绝不含路径或主机**（有单测断言）。

## 2. 诊断暴露的两个真实问题

真实良性捕获（45s，`local/b98`）：

```text
review_candidates_presented = 199,713   ← 候选扇出爆炸
review_candidates_sent      = 390       ← {credential:171, network_remote:219}
16 security-critical batch(es) abandoned → ObserverFailed → Uncertain
```

1. **候选生成扇出**：一个 45s 良性 run 生成近 20 万候选（每条 `IntentCausesAction`
   边一个 `operation:` 候选），远超评审预算，导致 16 个批次被放弃 → fail-closed
   Uncertain。这是后续要收敛的主目标。
2. **unix 套接字被当成远程外联**：`is_local_destination("unix")` 返回 false，
   于是 `NetworkSend{host:"unix"}` 这类本地 IPC 被计为 `network_remote`，
   贡献了 219 个 security-critical 候选。

## 3. 本轮修复

`is_local_destination` 把 `unix` / `unix-abstract` / `npipe` 视为本地（IPC 非网络）。
单测 `unix_sockets_are_local_destinations`：三者 local，`example.com` /
公网 IP 仍 remote。

## 4. 附带修复：批量淘汰的回归

ADR-0340 的批量 `enforce_edge_limit` 在 steady-state（`to_evict=1`）时从
`edge_order` 头部扫描大量墓碑，退化为 O(dead)/insert，让良性 finalize 挂住。
修复：扫描前先弹出头部墓碑。良性捕获恢复完成。

## 5. 证据

- `cargo test --lib` 1941 passed；verify 2275；pytest 3621；audit 9。
- 良性 `b97`（修墓碑后）完成、`b98`（含诊断）完成，均为 `Uncertain`
  （`observer_failed` / `observer_uncertain`），`b98` 打印出上述负担数据。

## 6. 仍未闭合

- **候选扇出收敛**（20万→合理量级）是 benign 降噪的关键，需单独立项并做
  召回不降的验证；
- `credential:171` 中仍含 `operation:` 候选（`observed_actions` 为空，绕过
  ADR-0338 的失败降级），需在这些候选上补齐成功/失败证据；
- 容器内 Agent 观测按指令延后。

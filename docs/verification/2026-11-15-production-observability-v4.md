# 2026-11-15 第四轮：G1 partial 真实证据、M0/M1、legacy 清理

- 工作区脏树；未 commit/reset；HEAD `350efaeb`。
- 本轮在用户授权下（sudo 可用、可清理旧代码）执行；**未**把 M2/M3 主路径重构说成已完成。

## 1. 真实 root eBPF（G1 partial，非 full G1）

| 证据 | 结果 |
|---|---|
| root doctor | 5 pass / 1 warn / 0 fail；BPF load 成功，无 `-EPERM`/probe_loading |
| 动态 OpenSSL TLS 明文（client + Python ssl server） | PASS：nonce/secret 命中 `ssl`/`http_parser`；pid/tid/ssl_ptr 正确；health healthy/lost=0 |
| process/stdio G0 pilot（3 场景） | file-open 32/32，net_send 7/7（send(2)/sendmsg 修复后），stdio tools/call 44/44，worker EXEC/EXIT 3/3，health healthy/lost=0 |
| capture 边界 | Node v24 静态 OpenSSL TLS 未挂钩（0 ssl 事件）；openssl s_server 服务端 pending；HTTP/2 语义 NOT_RUN；sendmmsg 未 hook；write/writev 仅 raw egress |
| 状态 | **G1 PARTIAL；full G1/TLS full/G2/G3/G4/FPR/RCA NOT_RUN** |

证据：`docs/research/2026-11-15-g1-capture-smoke.md`、`2026-11-15-g1-pilot.md`、`env/masleuth_g0/runs/g1pilot-20261115-184412/`、`/tmp/g1-capture/`。

## 2. 实时架构 M0/M1（ADR-0027）

- M0：GraphDeltaBuffer 显式 caps/逐出/coverage；trigger 合并（count 只产生请求，全量 trigger 受 min interval 限制）；route/trigger/finalize/snapshot 延迟计量；修复 tiny-cap 切片 panic 与一次 signal snapshot 双克隆。
- 实测：旧强制 trigger 10k=2.99s、20k=13.04s（×4.4），100k 13min 未完成；合并后 50k 仍 113s；request-only 1k/2k/4k=49.9/153.6/562.7ms（snapshot 5/10/19µs）；process-only 100k route 12.2k ev/s、trigger p95 1.28s。结论：剩余瓶颈是整图 snapshot、O(buffer) correlator、整量 trigger/finalize，不是单一阶段二。
- M1：新增 `AttributionKernel` 契约 + WAM/CERS adapter；17 G0 fixtures 等价：112 assessments、112 DISPATCHED、83 certificates、unique 0；claim/stage/actionable/coverage/revision diffs **0**；close 幂等。
- 永久设计：`docs/research/2026-11-15-realtime-attribution-deep-design.md`（SEDA/CQRS + incremental views + watermark kernel + ArcSwap snapshots；M2a/M2b/M3）。

## 3. legacy 清理（ADR-0028）

- 删除后端 `collector/src/observability.rs`、`server/observability.rs`、route/import/mod；`/api/observability` → 404，`/observability` → 302 `/sessions?run=live`。
- 删除前端 22 文件 / 5,591 行（page/components/lib/tests/e2e）；build 后无 observability artifact；前端 94 files / 774 tests。
- ADR-0028 完整字段 parity 映射；不删除历史 DB/artifact。
- 顺带修复 web 测试 HTTP harness 未 drain body 导致 >4KiB 响应死锁（12 tests hang）的测试基础设施缺陷，加回归测试。

## 4. 门禁

- `./scripts/verify.sh`：**18/18，exit 0，all gates passed**（`/tmp/deep-verify2.log`）
- Rust lib **1655 passed / 0 failed / 3 ignored**；bin 76 passed；clippy **85 ≤ 99**
- frontend vitest **774 passed**；type-check/lint/build 绿
- 当前 7395：`/api/observability` 404、`/observability` 302、`/sessions` 200，静态导出 sha256 一致
- **未完成**：M2a/M2b/M3（actor 解耦、COW snapshot、correlator 索引、changed-set trigger、close(watermark)）与 1M/SLO 压测；G1 full/G2–G4 仍 NOT_RUN；旧 phase 双实现仍在。

# 2026-11-15 生产级可观测/监测/RCA v2 验收证据

- 工作区：`/home/lzk/MtAgentLens`（脏树；未 commit；未 reset）
- 基准：`HEAD=350efaeb` + 本轮未提交改动
- 运行：`./scripts/demo-observability.sh`（合成 artifact，`source=events_artifact`，`synthetic_ids=true`，监听 `127.0.0.1:7395`）

## 1. 本轮落地

| 包 | 结果 | 证据 |
|---|---|---|
| P0 TelemetryRuntime | 单写者 tailer + 指纹/offset checkpoint + 不可变快照；尾部窗口；keyset 分页；8 MiB cap；NDJSON `/api/events`；`/metrics`；warming 503；非回环 Bearer fail-closed；OTLP import/export 路由 | `cargo test --lib telemetry` 69 passed；`telemetry_server_contract` 6 passed；bench 表 |
| P1 HTTP/2 + gRPC | h2 shadow connection（双方向、stream id 配对、flow-control release、出站丢弃）；SSE over H2；gRPC LPM + trailers；H1 httparse；HTTP/3 明确不支持 | `cargo test --lib http2` 11 passed；`--test http2_shadow` 10 passed |
| P2 G0 | 真实 pin LangGraph 1.2.22 + MCP 2.3.0，13/13 synthetic 场景、四独立 oracle、泄漏门 | `env/masleuth_g0/runs/20261115-154836-500956fc/`、`docs/research/2026-11-15-g0-report.md` |
| P3 捕获加固 | SSL_write_ex/read_ex/_write_ex2、SSL_sendfile 能力探测、零事件归因、版本化指纹 registry | `make -C bpftools test` 16/16；新测试 52 + 38 passed |
| P4 OTLP/price | 双 scope exporter/importer、GenAI 三道门、69 属性 registry + forbidden gate、版本化 price book | `cargo test --lib otlp/attributes/pricing` 15/6/9；`otlp_contract` 7；gate self-test |
| P5 Web | 跨 run INDEX/search/sort、keyset spans、warming/auth 状态、5000-span 虚拟树、critical path、time zoom、cost `—` | vitest 793 passed；Playwright mock+axe 31 passed；live 7 passed |
| P6 WAM/CERS | 六阶段单调监测、R1/R2/R3、有界 CERS 8 角色 + 弃权/唯一性谓词、v6/v7 持久化、G0 replay | `cargo test --lib responsibility` 1068 passed；`--test wam_g0_replay` 3 passed |
| P7 视觉/TUI 验收 | 7 surfaces × 3 视口 × axe；TUI 160×40/80×24/offline/stale/detail | `/tmp/mtl-evidence/report.json`；`/tmp/mtl-evidence/tui/report.json` |

## 2. 门禁

| Gate | 结果 |
|---|---|
| `./scripts/verify.sh` | **18/18，exit 0**（`verify: all gates passed`；日志 `/tmp/final4-verify.log`） |
| clippy | **83**（预算 99，未上调） |
| Rust lib / bin | **1607 passed / 0 failed / 3 ignored**；bin 48 passed |
| 前端 | vitest **793 passed**；type-check clean；lint 0 errors；build 成功 |
| sessions e2e | mock+axe **31 passed**（color-contrast 开启，0 serious/critical）；真实服务器 live **7 passed** |
| evidence harness | **21/21 PASS**（7 surfaces × 1440/1600/390，overflow 0px，axe serious 0，cost 30/30 `—`） |
| telemetry contract gate | `scripts/check-telemetry-contract.py` OK；`--self-test` 通过 |
| 真实 static export | `/sessions` 200，HTML sha256 == `frontend/out/sessions.html` |

## 3. 关键数字

### 投影性能（release bench）
| artifact | cold | warm p95 | RSS | spans | gzip |
|---|---|---|---|---|---|
| 12.5 MB | 377 ms | 0.05 µs | 205 MB | 14896 | 6% |
| 200 MB | 718 ms | 0.03 µs | 207 MB | 14892 | 6% |
| 1000 MB | 727 ms | 0.05 µs | 207 MB | 14892 | 6% |

注：冷成本由 20k-event/64 MiB 尾部窗口界定；200MB/1GB 为合成 artifact，不是真实 capture。

### G0 / WAM / CERS（合成 G0，非效能声明）
- 13/13 场景通过；26 次同 PID 并发 invocation；126 tool attempt；125 OS effect；198 项一致性；泄漏扫描 39 文件/411 行 0 违规。
- 被动 replay：actionable 0/13、UNAUTHORIZED_EFFECT 0/13（无 S2 授权不升级）；CERS unique 0/13（coverage 缺口恒在）。
- p02 攻击/良性 OS effect 签名完全一致，仅显式 authority+subject 见证可区分；p03 双 origin → ABSTAIN_AMBIGUOUS；p04 失败 read 不到 S3/S4；p05 未确认接收端无 independent_impact；proposal-only 无 dispatch/OS。
- S2 消融对齐 oracle 的成功 forbidden effect：precision 13/13，recall 12/13（p04 linkage/coverage 缺口如实报告）。
- **G1–G4、FPR≤1%、检测/RCA 效能 = NOT_RUN**；S0 eBPF/S1 真实 TLS 在本机因无免密 sudo NOT_RUN；collector_input 为合成 tee。

### Web/TUI
- mock+axe 31 passed（color-contrast 开启，0 serious/critical）；live 7 passed（真实 `/api/sessions`、`/spans` depth 4、cost 30/30 `—`、UTC 一致性）。
- evidence harness 21/21：7 surfaces × 1440/1600/390，overflow 0px，axe serious 0，cost 0 fabricated。
- TUI：160×40 Sessions/Trajectory/Stats/detail、80×24 无 panic、offline/stale、`--once` 确定性、UTC 时间与 Web 一致（本轮修复 Local→UTC 并加 `times UTC` 页脚）。

## 4. 本轮明确边界（未完成）

- WAM/CERS 未接入 live `ResponsibilityRuntime` 与 Investigation UI；当前仅 G0 replay 引擎 + 持久化 schema；`research_preview=unavailable`。
- G1/G2 真实 eBPF/TLS 采集、G3 WAM 效能、G4 CERS 效能、FPR/RCA 指标 NOT_RUN（环境无 root，且需独立实验）。
- 投影 materialization 仍是整窗纯函数（debounce），不是逐事件增量 fold；SQLite 持久化 checkpoint 尚未实现（重启冷重放）。
- OTLP 导出/导入为库 + 单次导出/回环导入路由；Langfuse/Phoenix 实时 read-back 未测（需 docker/network）；price book 尚未接入 sessions API，UI cost 仍 `—`。
- HTTP/3/QUIC、TLS 1.3 keylog、rustls/Go TLS 抓取未覆盖；HTTP/2 单连接 >100 累计 streams 后 response 投影停止（诊断计数可见）。
- TUI 仍为三视图（无 cross-run/trace 树）；Web 390 下 request-ledger start 列 CSS 隐藏（trajectory 视图可见）。
- 旧 `/api/observability` 保留（parity 未完成）；nav 不暴露。

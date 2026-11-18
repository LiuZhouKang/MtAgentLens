# 2026-11-15 第三轮集成验收：WAM/CERS live、list-price、TUI 跨 run、H2 加固

- 工作区脏树；未 commit/reset；HEAD `350efaeb`。
- 服务：`http://127.0.0.1:7395/sessions?run=live`（`./scripts/demo-observability.sh`，合成 artifact，`source=events_artifact`，`synthetic_ids=true`）。
- 本文件只记录**当前轮可复核**的结果；未执行的能力仍标 NOT_RUN。

## 1. 新增能力

| 包 | 结果 | 证据 |
|---|---|---|
| WAM/CERS live hookup | `ResponsibilityRuntime` 阶段 1 将新的 Intent/Action/correlation 转换为 typed WamFact（proposal/dispatch/OS_ACCEPTED 逐级 gate）；阶段 2 trigger/finalize 评估 WAM + 有界 CERS，持久化到同一 SQLite；无 AuthoritySnapshot 时 `live_actionable` 恒 false，coverage gaps 如实记录；legacy classification/alerts 不变 | `cargo test --lib responsibility` 1072 passed；`cargo test --test wam_research_api` 3 passed；`cargo test --test wam_g0_replay` 3 passed |
| Research-plane API | `GET /api/runs/:run/wam` (`mtagentlens.wam/v1`) / `/cers` (`mtagentlens.cers/v1`)；缺 DB => 200 `research_preview=unavailable` + reason，不伪造 0 | 真实 7395：200，`reason=no_responsibility_db`，`live_actionable=false` |
| Investigation UI | `/investigations` 新增 Research plane：六阶段 rail、witnesses、rules、authority、coverage gaps、CERS certificate/roles/alternatives/missing evidence；banner 明示 G0 synthetic / G1–G4 NOT_RUN / live actionable disabled；证据链接仅在真实 telemetry id 时生成 | `frontend` vitest 96 files/809；Playwright 37；axe 0 serious |
| list-price cost | `cost_kind=list_price_estimate`；model+witnessed usage+price 才出值，未知为 null/`—`；cache 按 usage_type 计价、input 不重复计；`cost_priced_requests` 覆盖分母；版本化 price book，非账单 | 真实 7395：`cost_micros=89150`（`$0.09 est.`），`priced 3/3`；逐 request 45000/3200/40950 micros |
| TUI 跨 run | RUNS rail（live + archived）、`[`/`]` 切换、`a` 跨 run INDEX（`/api/sessions` 单页 500 + clip 标记）、lazy detail、`/` 搜索、`s` 排序；warming 503/401 面板；trajectory keyset 跟随（≤10×1000）、inspector 有界；research 指示器；80×24/offline/stale/`--once` 保持 | `cargo test --bin` 66 passed；PTY 160×40/80×24；`--once` 确定性 |
| HTTP/2 长连接 | 拆分并发 dummy 流 map（128，有界淘汰+诊断）与生命周期预开上限（8192，诊断）；peer RST/完成响应释放槽位；130 顺序请求/含 reset 长连接仍配对 | `--lib http2` 15 passed；`--test http2_shadow` 12 passed |
| G0 扩展 | 17/17 场景（7 配对 + 3 控制），34 invocations、154 attempts、153 OS effects、258 一致性；Rust collector 离线 replay 17/17；passive actionable 0/17、UNAUTHORIZED_EFFECT 0/17、CERS 全弃权 | `env/masleuth_g0/runs/20261115-171324-72ce18c4/`；`scripts/g0_collector_replay.sh` |
| 生产运维文档 | systemd unit/env 模板/部署 runbook（auth fail-closed、/ready、/metrics、保留、升级、边界） | `deploy/`、`docs/operations/deployment.md` |

## 2. 门禁

| Gate | 结果 |
|---|---|
| `./scripts/verify.sh` | **18/18，exit 0，all gates passed**（最终 `/tmp/round3-final-verify.log`） |
| Rust lib | **1623 passed / 0 failed / 3 ignored**；bin 66 passed |
| clippy | **83**（预算 99，未上调；P8–P14 新增 0） |
| frontend | vitest **809 passed**；type-check clean；lint 0 errors（1 既有 vendored warning）；build 成功 |
| sessions e2e | mock+axe **37 passed**（28 mock + 9 axe，color-contrast 开启，0 serious/critical）；真实服务器 live **7 passed** |
| evidence harness | **24/24 PASS**（8 surfaces × 1440/1600/390，incl. investigations research plane）；overflow 0px；cost 与 API 一致；axe serious 0 |
| visual regression | 仅 `investigations-chromium-linux.png` 有意更新（legacy alert queue → Research plane + no-DB 状态）；连续三次无 update 通过 |
| TUI | 160×40/80×24、cross-run、warming/auth、research unavailable、detail Enter/Esc、`--once` 确定性；UTC 与 Web/API 同一 instant（`09:31:53.549`） |

## 3. 证据路径

- Web：`/tmp/mtl-evidence/round3-final2/`（report.json + 24 harness axe + 8 surfaces × 3 视口；服务热启动后重拍，避免 splash）与 `/tmp/mtl-evidence/round3/`（g0_only mock、成本 crop、snapshot diff、TUI）。
- TUI：`/tmp/mtl-evidence/round3/tui/` + `/tmp/final3-tui-*.png`（本机最终 UTC + 跨 run 截图；masthead 时钟含 `UTC`，修复 80/160 截断）。
- G0：`env/masleuth_g0/runs/20261115-171324-72ce18c4/`、`collector_replay/replay_summary.json`、`docs/research/2026-11-15-g0-report.md`。
- 协议：`docs/research/2026-11-15-g1-g4-protocol.md`（冻结 sha256 `9dc0be91…`）。

## 4. 明确未完成（NOT_RUN / 边界）

1. **真实 G1/G2**：S0 eBPF / S1 真实 TLS 采集在本机无免密 sudo、无可用 user namespace/docker，NOT_RUN；当前 live WAM 的 authority/subject witness 路径未认证，故 R1/UNAUTHORIZED_EFFECT 在 live 不可达（review-only）。
2. **G3/G4、FPR≤1%、检测/RCA 效能、ECE/κ 等**：NOT_RUN；G0 synthetic 数字不得外推。
3. g0_only 研究面板目前只能由 fixtures/mock 复现；真实 demo 为 capture-only 无 responsibility DB，显式 unavailable。
4. 投影 materialization 仍是整窗纯函数（debounce），不是逐事件增量 fold；SQLite 持久化 checkpoint 未实现；轮转前历史不进入实时窗口。
5. OTLP 外部系统（Langfuse/Phoenix）实时 read-back 未运行；price book 为 illustrative data（USD、标准/批处理 tier 未见证），不是账单。
6. HTTP/3/QUIC、TLS 1.3 keylog、rustls/Go TLS 抓取未覆盖；HTTP/2 清晰边界：100 并发 tracked、128 并发 dummy（淘汰诊断）、8192 生命周期预开。
7. 旧 `/api/observability` 仍在 parity 窗口；未删除。
8. TUI 的 footer 长诊断在 80×24 会截断；UTC 已移到 masthead 时钟，保证可见。成本 KPI foot 在 1440 仍可能 ellipsis（EST. 标签与 tooltip 保留语义）。

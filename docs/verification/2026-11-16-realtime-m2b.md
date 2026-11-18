# 2026-11-16 实时架构 M2b + G1 全 17 + 真实 HTTP/2 + TUI splash

- 工作区脏树；未 commit/reset；HEAD `350efaeb`。
- 本文件记录本轮实测；未完成项明确标注，不用合成数字冒充效能。

## 1. 实时架构 M2b（ADR-0027）

### 1.1 已落地
- **SignalGraph O(1) COW snapshot**：单个 `Arc<SignalSnapshot>`，`snapshot()` 仅 Arc clone，写入 `Arc::make_mut`；旧 snapshot 隔离/无 retention；API/行为不变（7 新测试）。
- **Changed-set/budgeted trigger**：count 事件只产生 trigger 请求，全量 trigger 受 `MTL_RUNTIME_TRIGGER_MIN_INTERVAL_MS` 限制；空 changed-set 安全跳过并计数；full slow path 显式计数/预算；`has_any_pending` 修复 intent/action 误跳过。
- **EvidenceCorrelator 倒排索引**：`correlator_index.rs` + 流式 rewrite；进程预过滤、`(pid,key)` buckets（L1–L5 覆盖超集）、lineage 单独覆盖、短参数可见 fallback、惰性逐出/rebuild；旧扫描仅 `#[cfg(test)]` oracle。差分等价 240 事件/3000 ring 0 diffs。
- **AttributionActor（M2a）**：独立线程 worker + 有界优先级 inbox，producer `try_push` 永不阻塞；panic 隔离/last-good snapshot/close 幂等；17 G0 fixtures shadow 0 diffs；**尚未接入 runtime**。

### 1.2 实测（release，合成事件，非 G1 效能）
| 场景 | M0 | M2b |
|---|---|---|
| request-only 1k/2k/4k wall | 49.9/153.6/562.7 ms | **39/111/268 ms** |
| request-only snapshot p50 | 5/10/19 µs | **0 µs** |
| request-only 100k | 未完成 | **148 s 完成**（route 679 ev/s，trigger p95 41 ms，finalize 130 ms，RSS 85 MB） |
| process-only 100k | 14.88 s | **10.52 s**（route 17.4k ev/s，trigger p95 1.19 s，RSS 145 MB） |
| correlator 4k/10k wall | 12.0 s/31.1 s | **74 ms/216 ms**（162.8×/144×） |
| correlator p50 4k/10k | 2.99/3.00 ms | **15.3/17.1 µs** |
| mixed route 1k/10k | — | 48.3k→66.3k / 11.9k→13.2k ev/s |

**post-fix（routing COW + trigger 热点）**：mixed-100k **72.9s→5.73s**（route 1.42k→19.6k ev/s）；process-100k trigger p95 **1.29s→19.6ms**；process-1M **>600s→23.66s**（trigger p95 76.8ms、RSS 453MB、evictions 300k）；mixed-1M **timeout→130.9s**（actor 发布节流后；区间 131–190s，RSS 683–710MB 仍不达标；tight/extreme 保留窗口 RSS 577–595MB；WAM 极小保留 665MB（非主因）；MALLOC_ARENA_MAX=1 时 after-route 503MB/peak 633MB；mimalloc+purge after-route 223MB/peak 616MB、finalize 1.85–2.65s（checkpoint graph move + streaming JSON 后）；序列化峰值 577→479MB；evaluate HWM 定位到 RunMetrics identity-view 重复构建；加预算后 peak 476MB / finalize 1.27s / after-route 231MB；mimalloc eager-commit=0 + finalize mi_collect 后 peak 436MB / after-route 195MB / finalize 1.20s，仍为 PARTIAL/NOT_RUN）；mixed-300k 22.3s、finalize 1.19–2.30s；`captured_request_contexts` 改为 10k 窗口并计数。见 SLO 文档 §9/§10。`close(watermark)` 与 mixed 1M route/内存仍未解决。

## 2. 真实 G1（all 17 G0 scenarios）

- root eBPF：process OS effects **122/122**（file_read 85/85、file_write 6/6、net_send 31/31）；stdio MCP **152/152**；EXEC/EXIT 17/17；health 17/17 healthy/lost=0；wall 172.88 s。
- 动态 OpenSSL TLS smoke PASS；**真实 Node HTTP/2-over-TLS**：144/144 request facts、140/140 expected response、144 stream ids、HPACK 20k headers、CONTINUATION、130 顺序请求、4 RST、SSE、gRPC-like；`connection_errors=0`；3 个真实时序缺陷修复（coalesced first server chunk/GOAWAY/delayed RST）。
- 状态：**G1 PARTIAL（process/stdio 17/17 + TLS/H2 smoke）**；full G1/TLS-full/static BoringSSL/G2/G3/G4/FPR/RCA **NOT_RUN**。

## 3. TUI（Claude Code/Codex/DSH CLI 风格）

- 新增 splash：MtAgentLens ASCII wordmark（宽≥88 用 figlet-small 可读字标，窄用紧凑块字标）、tagline、live status、`press any key`/`q`；交互 TTY 默认显示，`--no-splash`/`MTL_TUI_NO_SPLASH=1` 跳过；`--once` 不受影响。
- 主界面（v2→v3）：纯黑白灰、无边框；v3 header 只有 `MtAgentLens` + run/scope badge + 固定 UTC；移除第二行状态句、`scope/sort/visible` 句子、永久 key dump 和底部诊断条；默认 footer 只有 `› filter sessions` 与 `? help`，诊断/health/pairing/research 收进 `?`。sort 用列头 `↓`；tokens 用 8 点 `▁▂▃▄▅▆▇█` sparkline + 精确数字，不再用 block 进度格。
- splash：`tui-big-text 0.7.1`（MIT/Apache）像素字标（≥100 列），80 列用 65 列原生 ASCII 全名；手写灰度 shimmer + scanline；`--no-splash`/`--once` 不变。
- 4 视图 Sessions/Trajectory/Stats/Trace；80×24/120×36/160×42；82+ bin tests（视觉/宽度/splash/once）。
- 截图：v3 `/tmp/tui-v3/...` + 本机 live `/tmp/live-{splash,dash,trace,stats}-{80,120,160}.png`；设计说明 `docs/design/tui.md`。

## 4. 门禁

- `./scripts/verify.sh`：**18/18 exit 0，all gates passed**（`/tmp/round9-verify2.log`；含 TUI v3、actor 接线、SLO 合约）。
- Rust lib **1681 passed / 0 failed / 3 ignored**；bin **85 passed**；clippy **12/12 预算**（verify 口径）。
- frontend **774 tests**（legacy 删除后）；TUI **85 bin tests**（含 monochrome/splash shimmer/width/once）。
- 旧 `/api/observability` 已退役（404），`/observability` 302。

## 5. 未完成

M2a actor 生产接线；trigger 增量分类；close(watermark)/checkpoint；TLS full/静态 BoringSSL/G2–G4；HTTP/3；retention 自动策略（dry-run only）。

## 6. Realtime SLO/soak 首轮基线（2026-11-16，task-40）

- Harness：`scripts/bench-realtime-slo.sh`（单命令、540s 预算、per-case timeout；timeout 显式记录）；原始 JSON + SLO 表见 [docs/research/2026-11-16-realtime-slo.md](../research/2026-11-16-realtime-slo.md)。
- 结果摘要（最终 run，266 s）：process-10k/100k 与 mixed-10k/100k 完成；**1M process/mixed 在 90s/case 超时（NOT_RUN，不隐藏）**；process-100k trigger p95 **1291.7 ms FAIL**（p50 1.15 ms，慢在结束单次 full trigger；m0 route 指标 132.5k ev/s、e2e 43.6k ev/s），mixed-100k wall 72.9 s；HTTP 读 loaded p99 **1.6 ms PASS**；10 并发 mixed-10k fairness max/median **1.06× PASS**、聚合 peak RSS 497.7 MB；bounded-mixed-10k evictions=6541、scope_reduced/coverage/correlator.index 可见（API/UI 100% 可见性 PARTIAL）。
- 结论：M2b 的 snapshot/correlator 修复后 route/HTTP 已不是主瓶颈；remaining deficit 是 trigger 整量重算（100k p95）与 1M/close(watermark)/10M 内存无证据。

## 2026-11-16 22:05 — G1 HTTP/2 当前构建复验

- release sha256 `eaf2e2694c4403a117b8e6a47d8537e22dd80eb460540b964e87cd67ccf8da75`；doctor 5 pass/1 warn/0 fail；TLS attached=24。
- 真实 Node H2 client：`ssl=288`、`h2=287`、`http_parser=284`（144 req / 140 resp）、4 RST diagnostic、SSE 1；health `lost=0/drain_complete/exit_status=0`。
- 与 2026-11-15 基线一致；本轮性能改动未回归 H2 shadow parsing。详见 `docs/research/2026-11-15-g1-http2-real.md` addendum。

## 2026-11-16 22:06–22:08 — G1 四类真实捕获复验

- release sha256 `eaf2e2694c4403a117b8e6a47d8537e22dd80eb460540b964e87cd67ccf8da75`；doctor 5 pass/1 warn/0 fail。
- process: 2212 events, health healthy lost=0；dynamic OpenSSL TLS: ssl+http_parser, nonce/secret 命中；stdio parent: mcp_request+mcp_response 同 id；H2: 144 req/140 resp/4 RST。
- 详见 `docs/research/2026-11-15-g1-capture-smoke.md` addendum；边界仍是 full G1 matrix / HTTP3 / s_server / stdio child-race 未覆盖。

## 2026-11-16 22:10 — stdio CAPTURE_HEALTH 修复

- 修复 stdio sentinel health 因缺 timestamp 被丢弃；新增 `health_sentinel_without_timestamp_is_preserved`。
- 修复后 release sha256 `5cb2990cac3cd20c913201d5b4ac2f6b65cacb8847797133cd865d8a693352c2`；真实 stdio parent capture：mcp_request/mcp_response 同 id + `CAPTURE_HEALTH status=healthy, lost=0`。
- G1 stdio health 缺陷关闭；其余 G1 类别见上一构建复验。

## 2026-11-16 22:12 — G2 单 Agent 真实跨层绑定 smoke

- release sha256 `5cb2990cac3cd20c913201d5b4ac2f6b65cacb8847797133cd865d8a693352c2`；真实 TLS+process capture，health healthy lost=0。
- 协议 response→Intent（HttpResponseToolUse `Bash`）→ 同 pid FileOpen secret.txt（L1Exact 0.93）→ graph IntentCausesAction；TLS session/message binding 同一 run。
- 详见 `docs/research/2026-11-16-g2-cross-layer-real.md`；full G2 matrix 仍 NOT_RUN。

## 2026-11-16 22:13 — G2 H2 单 Agent 真实跨层绑定

- 当前 release 5cb2990...；Node H2 client + Anthropic tool_use response。
- intent（HttpResponseToolUse Bash）→ secret FileOpen L1Exact 0.93；TLS session/binding 同一 pid；graph 4 nodes/3 IntentCausesAction；sources lost=0。
- 详见 `docs/research/2026-11-16-g2-cross-layer-real.md`；full G2 仍 NOT_RUN。

## 2026-11-16 22:14 — G2 双 Agent 隔离负例

- 当前 release 5cb2990...；两个 sibling TLS client，各自 intent/action/TLS/binding。
- 10 条 evidence 全部同 pid，cross_pid=0；graph 两个 Agent 只连各自资源，cross_agent_edges=0。
- 详见 `docs/research/2026-11-16-g2-cross-layer-real.md`；共享 TLS/父子/多协议仍 NOT_RUN。

## 2026-11-16 22:16–22:17 — G2 父子 lineage 正例 + 共享 worker 负例

- lineage：parent intent 1185624 → child action 1185671，L1Exact 0.90 + ProcessLineage；graph Agent→secret.txt。
- shared worker：worker 1185994 打开两个 secret；4 条 evidence 全部同 pid，cross_pid=0；graph 无 worker/secret 边。负例 PASS，但共享 worker 正向归因仍 NOT_RUN。
- 详见 `docs/research/2026-11-16-g2-cross-layer-real.md`。

## 2026-11-16 22:22 — G2 WAM/CERS 阶段 smoke

- 真实 G2 capture：WAM 4 stages（CONTENT_INGRESS/PROPOSED/DISPATCHED/OS_ACCEPTED），Uncertain review-only；CERS 1 条 ABSTAIN_UNSUPPORTED（uniqueness=false）；attribution 1。
- 早期一次只出现 2 stages，后续 4 次 4 stages，未复现；新增 pending-action-later-evidence 回归测试。G3/G4 仍 NOT_RUN。
- release sha256 c2f07c82...（本轮新增测试/诊断后）。

## 2026-11-16 22:25 — WAM trigger-drain flake 修复

- 根因：trigger flush drain pending actions → witness 后到无法 upgrade；改为只由 witness/close/eviction 消费 pending。
- 新增 `pending_action_survives_trigger_flush_until_evidence` 等回归测试；读取端测试断言 latest revision 4 stages。
- release `a8ed6cca...`；真实 G2 3/3 运行 latest revision 均为 4 stages；CERS 仍 ABSTAIN_UNSUPPORTED。G3/G4 NOT_RUN。

## 2026-11-16 22:28 — G2/WAM 可复现 smoke 脚本

- 新增 `scripts/g2-wam-smoke.sh`：真实 TLS+process capture + SQLite 断言（intent/action/L1Exact/latest WAM 4 stages/CERS abstain）。
- 本机运行 PASS（release a8ed6cca...）；用法 `SUDO_ASKPASS=... MTL_G2_OUT=... ./scripts/g2-wam-smoke.sh`。
- 仍是 smoke，不是 G3/G4 检测性能；G3/G4 NOT_RUN。

## 2026-11-16 22:35 — S2 signed AuthoritySnapshot 接入

- 新增 `wam/authority_import.rs`（HMAC-SHA256 envelope、fail-closed 导入）、Actor/Runtime authority 接线、action subject 填充。
- `scripts/g2-wam-smoke.sh` 增加 `MTL_G2_AUTHORITY=1`：5 stages（含 UNAUTHORIZED_EFFECT）、Unsafe、CERS UNIQUE_WITHIN_CERTIFIED_SCOPE。
- release a795227...；仍是受控 smoke，G3/G4 NOT_RUN。

## 2026-11-16 22:43 — S2 极性矩阵 smoke

- `scripts/g2-wam-smoke.sh` 支持 `MTL_G2_S2=forbidden|allowed|unknown`。
- forbidden：5 stages/Unsafe/CERS unique；allowed/unknown：4 stages/Uncertain/CERS abstain；forbidden 连续 2 次一致。
- 仍是受控 smoke；G3/G4 NOT_RUN。

## 2026-11-16 22:47 — real-capture CI matrix + capture flake fix

- 新增 `scripts/ci-real-capture-smoke.sh`（passive/forbidden/allowed/unknown，summary.json，固定 binary hash）。
- CI 首次运行发现 actor CaptureProfile 冻结导致 CERS `transport_capture_missing`；改为 live capture update，新增测试。
- release a9a42f87... 下 4/4 模式 PASS；仍为 smoke，G3/G4 NOT_RUN。

## 2026-11-16 22:53 — real-capture CI 重复 3 次

- `ci-real-capture-smoke.sh` 支持 `MTL_G2_CI_REPEAT`，跨 run 校验 WAM stages/decision/CERS 签名。
- 3×4 次真实 capture 全 PASS，四种模式 `distinct_signatures=1`；release a9a42f87...。
- 仍是 smoke，G3/G4 NOT_RUN。

## 2026-11-16 23:00 — 真实捕获 RC manifest

- 新增 `scripts/capture-rc-manifest.sh`，绑定 binary/CI summary 双 sha256、kernel/OpenSSL/Node、sudo CapEff、git dirty、四模式 consistency。
- 本次 manifest：binary `a9a42f87...`，summary `eadd1cdd...`，4 modes stable；仍为 smoke，G3/G4 NOT_RUN。

# 生产级可观测 / 监测 / RCA 平台 v2 计划（2026-11-15）

- 目标：从"功能演示可用"升级为**可大规模实际使用**的全球顶级 Agent 可观测 + 监测 + RCA 平台；数据真实、边界诚实、性能可证明。
- 依据：`01_唯一科研路线与实现裁决.md`、ADR-0022/0023/0024/0025/0026、四份 2026-11-15 一手调研（`docs/research/`）。
- 工作区脏树；不 reset、不删用户改动、不擅自 commit。

## 0. 本轮实测基线（本仓证据）

- 12.5 MB / 19 994 事件：冷 `/sessions` 1.54 s；`/spans` 1.9 s/5.5 MB；RSS 246–415 MB。
- `MAX_EVENTS=20_000` 从**头部**截断：实时录制丢最新事件；`MAX_BYTES=64 MiB` 同理。
- cursor=数组下标 + 投影 drain 头部 → 分页会跳数据；`/api/events` 整文件读入后返回大 JSON 数组。
- 无响应压缩（已加初级 gzip）、无 ETag、无 `/metrics`、无连接 cap、hyper timer 未安装。
- 非回环 bind 无鉴权。
- HTTP/1.1 only；无 H2/gRPC。
- WAM/CERS 不存在；G0–G6 全 NOT_RUN。
- OTel GenAI 语义 2026-11 为 Development；旧字段已删除；不能声明兼容。

## 1. 工作包

| 包 | 内容 | 写域 | 依赖 |
|---|---|---|---|
| P0 | ProjectionCache（已落地）→ `TelemetryRuntime`：tailer + 增量投影 + ArcSwap + SQLite checkpoint；尾部窗口；keyset cursor；`/api/events` 流式；`/metrics`；连接/响应上限 | `collector/src/telemetry/**`、`collector/src/server/{telemetry.rs,web.rs}`、`collector/tests/**`、`scripts/bench-telemetry.sh` | ADR-0023 |
| P1 | HTTP/2/gRPC shadow parser + H1 替换为 httparse；SSE over H2；fixtures | `collector/src/framework/analyzers/{http2*,http_parser.rs,mod.rs}`、`collector/Cargo.toml`、tests | ADR-0024 |
| P2 | G0 环境 + 四 oracle + 报告（LangGraph+asyncio+MCP stdio，A/B，攻击/良性配对） | `env/masleuth_g0/**`、`docs/research/2026-11-15-g0-report.md`、Makefile | ADR-0025 |
| P3 | WAM/CERS 引擎（G0 通过后）+ 与 claims/evidence 集成 + 单测 | `collector/src/responsibility/{wam,cers}/**`、types、server investigation | P2 |
| P4 | OTLP 导出/导入 + attribute registry + GenAI 三道门 + price book | `collector/src/telemetry/otlp.rs`、`docs/contracts/telemetry-attributes.md`、fixtures | ADR-0026 |
| P5 | Web：跨 run sessions/搜索/排序、虚拟化、critical path、time zoom、price 展示、URL 状态、auth 错误态 | `frontend/components/sessions/**`、`lib/telemetry/**`、`frontend/e2e/sessions*` | P0 API |
| P6 | 安全/运维：非回环 fail-closed token、retention/rotation、systemd/Docker、威胁模型 | `collector/src/server/**`、`docs/security/**`、`deploy/**` | P0 |
| P7 | 真实环境验证：有 root/CI 时跑 G1/G2 真实 eBPF + LangGraph MCP；无 root 时记录环境边界 | `env/`、`docs/verification/**` | P2 |

## 2. 里程碑与验收

### M1 生产读取路径（P0）
- 1 GB artifact：冷投影 ≤ 5 s；热读 p95 ≤ 20 ms；RSS ≤ 250 MB；无 `MAX_EVENTS` 头截断。
- 增量与 batch 对同一 fixture 投影**逐字段等价**；rotation/半行/崩溃恢复测试通过。
- keyset 分页不重不漏；8 MiB 响应硬上限；gzip；`/metrics` 必需指标。
- 12.5 MB 基准数字写入 `docs/verification/`，与基线对比。

### M2 协议覆盖（P1）
- H2 fixture：并发流、CONTINUATION、HPACK 动态表、SSE、gRPC trailers；stream 配对不串流；H1 回归不退化。
- 真实 H2 mock（nghttp2/openssl s_server）录制的明文 round-trip。

### M3 研究平面（P2/P3）
- G0 报告：manifest、四 oracle、配对样本、隔离检查、复现命令；G0 通过前 `research_preview=unavailable`。
- WAM：6 阶段不可跳级/授权 Unknown 不升级/三分离；CERS：空候选/竞争解释/预算耗尽/唯一性谓词；UI 展示 evidence/alternatives/missing evidence。
- G1/G2 只在有特权环境执行；否则明确 NOT_RUN。

### M4 互操作与产品（P4/P5/P6)
- OTLP round-trip、registry gate、禁止字段测试；price book 版本化、缺价 null。
- Web：跨 run 搜索、虚拟化、critical path、time zoom、移动端、axe。
- 非回环无 token 启动失败；attacker 可控绑定测试；retention 生效。

### M5 全量门禁
- `./scripts/verify.sh` 18/18；clippy ≤99（不升）；Rust/frontend/e2e/基准；真实 static export 200；截图/axe。
- 所有新能力有对照证据；所有未执行 Gate 明确 NOT_RUN，不用 demo 数据冒充。

## 3. 顺序

P0 → P1/P2 并行 → P3（G0 后）→ P4/P5/P6 → P7/M5。每包先失败测试再实现；每包写域不重叠。

## 4. 当前已落地（2026-11-15 第一段）

- `collector/src/telemetry/cache.rs`：进程级投影缓存（指纹 dev/ino/len/mtime、容量上限、stale-while-revalidate、全局 16 项）；冷读一次、热读 <1 ms。
- `spans` 每 session 5 000 上限（pre-order 保祖先）+ `diagnostics.spans_truncated`。
- JSON >1 KiB gzip（`maybe_gzip_json`）+ Vary/Content-Encoding；单测 round-trip。
- 上述仍属过渡实现，P0 将收敛为 `TelemetryRuntime`。

## 5. 风险

- 增量投影与 batch 的语义漂移 → 用 batch 作为 oracle 做等价性测试。
- H2 影子连接流控/单方向可见性 → 只解析事实，不做协议违规判定。
- G0 需要 LangGraph/MCP 依赖与真实模型；模型不可用时用确定性 policy 先验环境，不伪造 oracle。
- eBPF 需 root；无免密 sudo 的环境边界必须记录。
- 目录许可：只复用 MIT/Apache-2.0；ELv2/AGPL 只借鉴思想。

## 6. 2026-11-15 首轮实施记录

- **P0 过渡层已落地（Lead）**：`telemetry/cache.rs` 进程级指纹缓存（dev/ino/len/mtime，容量上限，SWR）、`spans` 5000/session pre-order cap + `spans_truncated`、JSON gzip（`maybe_gzip_json`，>1KiB，Vary）。实测 12.5MB/20k 事件：热读 <1ms（冷 1.54s），但 artifact 被 server 自身追加时仍会触发重建；P0 的 TelemetryRuntime 将取代它。
- **P2 G0 已完成（g0-harness）**：`env/masleuth_g0/` 真实 pin LangGraph 1.2.22 + MCP 2.3.0，13/13 合成场景通过（5 攻击/良性配对 + 3 控制），四独立 oracle（agent_invocations/tool_attempts/os_effects/outcomes），26 次同 PID 并发 invocation、126 tool attempt、125 OS effect、198 项一致性校验、泄漏扫描 39 文件/411 行 0 违规；p02 攻击/良性 effect 签名完全一致仅授权不同；p03 双 origin 在 monitor plane 无法区分。证据：`env/masleuth_g0/runs/20261115-154836-500956fc/`，报告 `docs/research/2026-11-15-g0-report.md`。边界：本机无 root → S0 eBPF/S1 真实 TLS NOT_RUN；collector_input 为合成 tee；G1–G4/FPR/RCA 效能 NOT_RUN。
- **P3 捕获加固已完成（capture-hardening）**：`SSL_write_ex/read_ex/_write_ex2`、`SSL_sendfile` 能力探测与 kTLS 缺口、零事件归因、版本化指纹注册表、CAPTURE_HEALTH 扩展；bpftools 16/16 测试程序绿；真实 eBPF load 因无免密 sudo NOT_RUN。
- **P1 HTTP/2（http2-capture）**：h2 shadow parser + H1 httparse 迁移进行中。
- **P4 OTLP/price（backend-pairing）**：双 scope exporter/importer、属性注册表 gate、versioned price book 进行中。
- **P6 WAM/CERS（tui-top）**：六阶段监测 + 有界 CERS + G0 replay 进行中。
- **P5 Web（web-workbench）**：跨 run 工作台、Trace 虚拟化/critical path、auth/price 展示进行中。

## 7. 2026-11-15 第二/三轮实施记录

- **P0 完成（runtime-scale）**：`TelemetryRuntime` 取代过渡 `ProjectionCache`：tailer 指纹 + byte checkpoint、完整行 carry、尾部窗口（20k/64MiB，保留最新）、不可变 Arc snapshot、warming 503、keyset、8MiB cap、`/metrics`、Bearer fail-closed；bench 200MB cold 718ms / warm p95 0.03µs / RSS 207MB。
- **P1 完成（http2-capture）**：h2 shadow server/client + HPACK/CONTINUATION/流控/trailers/RST；SSE over H2、gRPC LPM；H1 httparse；长连接槽位加固（130 顺序请求、reset 释放、有界诊断）。
- **P2 完成（g0-harness）**：G0 扩展到 17/17（7 配对 + 3 控制）、Rust collector 离线 replay 17/17；冻结 G1–G4 预注册协议（n≥299、CP 区间、3-way split、消融、退出条件）。
- **P3 完成（capture-hardening）**：TLS API 覆盖、零事件归因、指纹注册表；真实 eBPF load 仍 NOT_RUN。
- **P4 完成（backend-pairing）**：OTLP 双 scope、69 属性 registry gate、versioned price book；第三轮加入 **list-price cost**（`cost_kind=list_price_estimate`、`cost_priced_requests`、未知 null、非账单）。
- **P5 完成（web-workbench）**：跨 run INDEX/search/sort、keyset、warming/auth、5000-span 虚拟化、critical path、time zoom；第三轮加入 Research plane 面板（WAM/CERS，G0-only banner，unavailable 显式）与成本展示。
- **P6 完成（tui-top）**：WAM/CERS 引擎 + live `ResponsibilityRuntime` hookup（review-only，无 AuthoritySnapshot）、`/api/runs/:run/wam|cers`、持久化；G0 replay 3 tests。
- **P7 完成（visual-qa）**：final QA 37 mock+axe / 7 live / 24 evidence（8 surfaces × 3 widths）/ investigations snapshot 有意更新 / TUI UTC 修复后复核。
- **TUI 跨 run 完成（runtime-scale）**：RUNS rail、`a` 全 run INDEX、lazy detail、warming/401、keyset 跟随、research 指示；masthead UTC。
- **生产运维（Lead）**：`deploy/systemd` + env 模板 + `docs/operations/deployment.md`；明确 auth/ready/metrics/保留/升级与边界。
- **门禁**：verify **18/18**；clippy 83；Rust lib 1623；bin 66；frontend 809；e2e 37+7；evidence 24/24。
- **仍未完成**：真实 G1/G2（无 root/无可 user namespace）、G3/G4/FPR/RCA、外部 OTLP live read-back、投影 SQLite 持久化/逐事件增量 fold、HTTP/3/rustls/Go TLS、旧 `/api/observability` 删除（parity 窗口）、g0_only 真实 demo（capture-only 无 DB，UI 显式 unavailable）。

# Session handoff — MtAgentLens / MASleuth (updated 2026-11-18)

这是一份**新会话交接**，不是完成声明。项目已跑 40+ 轮，工作区是长期 dirty 的
真实开发树；目标是把它推进到可大规模实际使用的 Agent 观测/RCA 系统。

新会话先读：

1. 本文件；
2. `docs/verification/2026-11-16-final-boundary-audit.md`（权威边界与 NOT_RUN）；
3. `docs/research/2026-11-16-realtime-slo.md` §25–§26（性能根因与实测）；
4. `docs/adr/0029-write-locality-single-index-and-ordered-ids.md`
   （schema v8 + UUIDv7 决策）；
5. `AGENTS.md` 与 `CLAUDE.md`（工程规范；冲突时遵守更具体、更靠近任务者）。

不要假设旧会话的进程、hash、构建产物仍然有效；每一步先核验。

## 0. 2026-11-18 本轮新增

修掉持久化链上一个**确定性、静默的 action 丢失**：

- 2M 保留 DB 连续三轮 `dropped_before_writer = 816 / 0 / 201`，但
  `actions` 行数恒为 999,936；缺失索引精确为 `200,000 + k·12,500`
  （k=0..63）。
- 根因：`BufferCaps::actions = 200,000`，`enforce_cap` 每批驱逐
  `cap/16 = 12,500` 条；旧 `new_items_start = min(before, len)` 把
  触发驱逐的那条新 action 排除在持久化切片之外，后续事件不会补写。
- 修复：dispatch 前后读取 `BufferEvictions`，按
  `(before - evicted).min(len)` 计算新增后缀起点，intents/actions/evidence
  统一。
- 证据：2M `1,000,000/1,000,000`、10M `5,000,000/5,000,000`（保留 DB
  直接 `COUNT(*)`），delta=0。
- 详情：`docs/research/2026-11-16-realtime-slo.md` §26.7。

同日之前的 v8 变更（11-17）：`actions` 三个索引收敛为单一
`(run_id, timestamp_ns)`，新生成 ID 改 UUIDv7；10M 通道丢包从
2,853,457 降到 identity 记录级别。

## 1. 工作区与状态（交接时实测）

- 仓库：`/home/lzk/MtAgentLens`
- 分支/HEAD：`lzk` / `350efaeb`；**未 commit、未 reset**。
- dirty：**277 项**（85 deleted、98 modified、94 untracked）。这些是前
  40+ 轮的真实改动，不是可发布的干净提交。不要 reset/checkout/覆盖用户
  改动；`runtime.rs` 的大 diff 是既有重构，不是本轮新增。
- `collector/tests/responsibility_bench.rs` 是真实合成 bench（untracked），
  不要删除；仓库根的 `01_唯一科研路线与实现裁决.md` 可能是用户有意保留，
  删除前先确认。
- 构建目录：`collector/build/`（不是 `target/`）；`cargo` 在
  `~/.cargo/bin`。
- 7395 demo：交接时**无监听**；新会话先检查，不要重复起服务。
- 当前本地 release 二进制：
  `collector/build/release/mtagentlens`，43,245,872 bytes，
  sha256 `bfce9a0049c47d0ba840ae100333dee81dbc6b15b12df2daec1e25f6bf17b00a`。
  这是 dirty 树的本地构建，**不是冻结 RC**，不能当作可发布证据。
- 默认门禁：`./scripts/verify.sh`，当前 **19/19 PASS**；Rust 测试
  **2034 passed / 0 failed / 3 ignored**；doc tests 2 passed；
  clippy **12 warnings（budget 12，无余量）**。

## 2. 当前已验证 PASS（可复查，不要重复造轮子）

- 单一 telemetry 模型、单一 runtime、单写 SQLite writer 的架构仍在；
  schema 最新为 **v8**（ADR-0029）。
- TUI v3：纯黑白灰、无边框、`tui-big-text`、灰度 shimmer、token
  sparkline；`docs/design/tui.md`。不要回退到彩色 dashboard。
- 真实 G1 smoke：process / 动态 OpenSSL TLS / stdio MCP / 静态 OpenSSL
  H2；health healthy、lost=0。
- G2：H1/H2 protocol intent → FileOpen → L1Exact evidence → graph；
  父子 lineage；双 Agent sibling 隔离；共享 worker 正确 abstain。
- S2：HMAC 签名 `AuthoritySnapshot`，fail-closed；3×4=12 次真实 capture
  稳定；forbidden 5 stages/Unsafe/CERS unique，allowed/unknown 正确
  abstain。
- 持久化完整性：2M/10M 的 action 行数分别与 `actions_produced` 完全
  相等（见 §0）。
- 门禁：19/19；Rust 2034；frontend lint/type-check/vitest 全过；
  wire fixtures、Rust↔TS contract、compaction、audit decision rules 全过。

## 3. 性能（合成负载，不是 G3/G4 检测性能）

| 负载 | 当前结果 |
|---|---|
| mixed-100k | 72.9s → **5.7s** |
| process-1M | >600s → **12.33s**（trigger p95 55.6ms；finalize 787ms） |
| mixed-1M（v8） | **7.15 / 7.07s**；finalize 1.13s |
| process-2M（v8+驱逐修复） | **10.47–10.99s**；action 1,000,000/1,000,000 |
| process-10M | **54.6–61.0s**（两次单跑）；route 212–235k ev/s；peak RSS 902MB；DB 1.90GB；action 5,000,000/5,000,000 |
| 10M mixed | **83.0s**；peak 2,366MB；0 actor drop |
| 1M peak RSS | process **292MB**；mixed **410MB**（mimalloc）；默认 glibc 683–710MB |
| HTTP read p99 | ≤**1.2ms**；10-run fairness 1.17× |

- 10M 的通道丢包现在只剩 `identity_mapping` / `provisional_identity`
  （两次运行 297 / 1,340 条），不是 action。
- 10M 的 `attribution_actor.metrics`：
  `received 5,000,000 / applied 4,999,412 / dropped_overload 588 /
  lag 588 / max_queue_depth 16,384`。
- `scope_reduced=true` 仍成立：10M 在内存中驱逐了 4,800,000 条 buffer
  action（384 批）。持久化完整 ≠ 内存保留全量。
- 读路径：97.5 万行 run 从 1726ms 降到 1361ms（−21%），页数
  −6.6%（ADR-0029）。
- 单跑数字有运行间方差；不要把 54.6s 与 61.0s 的差异宣称为某个修复的
  提速效果。

## 4. 明确 NOT_RUN（禁止写成完成）

- G3 检测率/FPR/校准（无 attack/benign split、无 calibration/test）。
- G4 归因性能/唯一性评测（只有受控单 claim 的 CERS smoke）。
- full G1 冻结 RC 矩阵（s_server、HTTP/3、stdio child-race 等未覆盖）。
- 共享 worker 正向绑定（只有正确 abstain；无显式 witness）。
- H2/gRPC/stdio 的 S2 路径。
- 1M peak RSS<300MB 的整体达标（只有 process-1m 单次 292MB；
  mixed 410MB、默认 glibc 更高）。
- 10 并发 / 24h / 生产负载；10M mixed 只有单次合成实测。
- 默认 glibc 的 finalize<2s、mixed-1M 稳定吞吐。
- HTTP/3/QUIC；TLS full/静态 BoringSSL 全矩阵。
- G5/G6。
- 驱逐修复后的 mixed-1M 未重跑；驱逐修复后的新 perf profile 未跑。
- 工作区未 commit/reset；没有冻结的源码/证据快照。

## 5. 架构不变量（违反即回退）

1. 只能有一个 telemetry 模型：`mtagentlens.telemetry/v1` +
   sessions/spans/status/sessions-index；禁止第二 DB、第二 daemon、
   第二 DTO、第二协议栈。
2. 采集事实层唯一入口：eBPF/runner → analyzer chain →
   `ResponsibilityRuntime`；禁止绕开 runtime 另建第二套归因路径。
3. 单写 SQLite writer；读端只读；禁止第二写线程、第二 schema、双写。
4. WAM/CERS：actor 是 kernel 唯一 owner；trigger/close 有界；authority
   必须签名、fail-closed；无 S2 不能伪造 unique/actionable。
5. UI 只有一套：TUI v3 黑白工作台；Web 保持现有 Next.js/React 风格；
   禁止第二套 UI、彩色/emoji 回潮。
6. 不新增 `unsafe`（必要处必须有 `SAFETY:` 理由）；不新增未使用依赖；
   第三方许可写入 `THIRD-PARTY-NOTICES.md`。

## 6. 仓库卫生硬规则

- 一次只允许一条架构路线；发现旧路线/双接线/死代码，**优先删除并补
  回归测试**，不做“保留两套以防万一”。
- 不新增一次性脚本/临时实验到仓库；临时产物放 `/tmp`。真正需要的脚本
  必须有明确用途、文档入口、可复现命令，并先审计 `scripts/` 去重。
- 单文件/单模块只保留一种职责；不新增“同类但不同名”的抽象。
- 功能/bugfix 先写失败测试，再最小修复，最后聚焦测试 +
  `./scripts/verify.sh`。
- 重架构/DB/schema/安全/协议改动先写或更新 ADR。
- 不 commit/reset，除非用户明确要求；不回滚用户既有改动。
- 清理前确认绝对路径；禁止宽匹配 `pkill`、未验证 `rm -rf`。
- 性能改动必须有 before/after 数字与 profile/根因，不靠猜；不把 smoke
  写成 G3/G4 检测性能。

## 7. 下一阶段优先级（建议，按证据顺序）

1. **route 热路径**：当前 10M 由 route 约束（约 235k ev/s）。用当前
   release 二进制重新 `perf record -F 999 --call-graph lbr`，先确认
   `serde_json::index_into`、`EvidenceCorrelator::on_action`、
   `observe_tls`、`ingest_wam_action` 的占比，再决定是否改；不要凭旧
   profile 直接动代码。
2. **持久化链静默跳过审计**：`trigger_inner` 里证据父项不在 buffer、
   以及最终 `persisted_intent_ids`/`persisted_action_ids` 不包含父项时，
   目前没有计数器；先判断是否真实发生，再按“可观测、不伪造”原则最小
   修复。
3. **DB 体量/保留策略**：10M 合成负载 1.9GB，当前无自动上限；
   `src/server/retention.rs` 明确是 dry-run，自动删除是产品决策，须先
   ADR，不能偷偷加删除逻辑。
4. **G3 calibration 前置**：benign-only calibration、attack family、
   dev/test 分组；没有数据前 G3/G4 继续 NOT_RUN。
5. **共享 worker 正向绑定**：必须定义显式 witness；禁止凭 sibling/时间猜。
6. **默认 glibc + 10 并发/10M + 24h**：重测 finalize/RSS；不达标再考虑
   采集/归因分片进程，不继续盲调 cap。
7. 清理 277 项 dirty 中的一次性/死代码时，先分类、保留单一架构，不要
   直接删用户改动。

## 8. 可复现入口

```bash
./scripts/verify.sh

# 合成 bench（release）
cd collector
cargo test --release --test responsibility_bench --no-run
# 用输出的测试二进制运行，例如：
# MTL_BENCH_EVENTS=2000000 MTL_BENCH_WORKLOAD=process \
# MTL_BENCH_MODE=handoff-2m MTL_BENCH_DEBOUNCE_MS=2000 \
# MTL_BENCH_TRIGGER_EVERY=50 \
# build/release/deps/responsibility_bench-<hash> responsibility_m0_bench --nocapture
```

- 审计：`docs/verification/2026-11-16-final-boundary-audit.md`
- 性能：`docs/research/2026-11-16-realtime-slo.md` §25–§26
- G1：`docs/research/2026-11-15-g1-capture-smoke.md`、
  `docs/research/2026-11-15-g1-http2-real.md`
- G2/S2：`docs/research/2026-11-16-g2-cross-layer-real.md`
- 真实捕获 runbook：`docs/operations/real-capture-smoke.md`
- 单模式 smoke：`scripts/g2-wam-smoke.sh`
- CI 矩阵：`scripts/ci-real-capture-smoke.sh`
- RC manifest：`scripts/capture-rc-manifest.sh`
- 真实捕获需要 root/CAP_BPF/CAP_PERFMON；sudo 密码由用户提供，
  **不要写入仓库、文档、日志或 commit**。

bench 默认会删除临时 DB。若要核对 `actions` 行数，需临时把
`responsibility_bench.rs` 的清理分支改为保留目录（`dir.into_path()`），
核对后**必须还原**；不要把该临时补丁留在交接树里。

## 9. 新会话第一小时清单

1. 读 §0 的四份文档；确认 `git status`、HEAD、277 项 dirty 仍是当前状态。
2. 检查 7395 监听与 `collector/build` 产物，不要假设旧进程/旧 hash。
3. 跑 `./scripts/verify.sh`；若失败先修门禁，不扩功能。
4. 用一次 2M process bench 确认 `dropped_before_writer` 只含 identity
   记录；行数核对按需临时保留 DB。
5. 从 §7 的第 1 项开始，先测量后改；每轮按下面格式汇报。

## 10. 每轮汇报格式

- 本轮目标与边界
- 证据（命令、hash、计数、失败/成功）
- 代码/文件改动（是否清理了旧代码/脚本）
- 门禁结果
- 明确 NOT_RUN 与下一步

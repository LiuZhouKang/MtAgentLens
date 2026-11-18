# 2026-11-16 最终边界审计（40 轮 checkpoint）

**目标状态：ACTIVE / 未完成。** 本文件不是“已完成”声明，而是把 40 轮内可复现的
证据、仍为 NOT_RUN 的边界、以及工作区状态固定下来，供下一阶段交接。

- 目标 id：`goal-58b60838-1427-405e-9f61-18b69a3f69d0`
- 本阶段轮次：40/40
- 工作区：`/home/lzk/MtAgentLens`（dirty；未 commit / 未 reset）
- 日期：2026-11-16

## 1. 已验证 PASS（有命令与 artifact）

### 1.1 门禁与构建

- `./scripts/verify.sh` → **19/19 PASS**（最近一次 Rust 源码变更后的完整运行；
  log `/tmp/round40-verify.log`）
- clippy 预算 **12/12**
- Rust lib **1690 passed / 0 failed / 3 ignored**；bin **85**；TUI **85**；frontend **774**
- `./scripts/verify.sh` 新增 `cargo check --features mimalloc` gate
- 2026-11-17 final tree（SQL cache 已回退）：`./scripts/verify.sh` → all gates
  passed，Rust/文档测试 2018 passed / 0 failed / 3 ignored
  （log `/tmp/verify-final-tree.log`）

### 1.2 TUI v3（黑白工作台）

- 纯黑白灰（逐 cell 断言）、无边框、无彩色/emoji；
- `tui-big-text 0.7.1` splash + 灰度 shimmer/scanline；
- header 仅品牌 + scope badge + UTC；footer 仅 `› filter sessions` / `? help`；
- token 数字 + 8 点 sparkline；
- 截图/设计：`/tmp/tui-v3/`、`/tmp/live-*.png`、`docs/design/tui.md`。

### 1.3 真实 G1（eBPF）

当前构建复验（artifact 本地产物，见对应报告）：

| 类别 | 结果 | 关键证据 |
|---|---|---|
| process | PASS | 2,212 process 事件；FILE_OPEN 1935 / EXEC 136 / EXIT 138；health healthy lost=0 |
| 动态 OpenSSL TLS | PASS | ssl + http_parser；nonce/secret 命中；health healthy |
| stdio MCP parent+all-fds | PASS | mcp_request + mcp_response 同 rpc id；CAPTURE_HEALTH healthy lost=0（timestamp 缺陷已修） |
| 静态 OpenSSL H2（Node 24） | PASS | 144 req / 140 resp / 4 RST / 287 h2；TLS attached=24；lost=0 |

- G1 报告：`docs/research/2026-11-15-g1-capture-smoke.md`
  （2026-11-16 addendum）、`docs/research/2026-11-15-g1-http2-real.md`。
- 注意：G1 四类复验使用的 release 是 `eaf2e269...` / `5cb2990c...`；**当前最新
  release 未重跑完整 G1 四类**。

### 1.4 G2 跨层绑定（真实 capture + SQLite）

| 场景 | 结果 | 证据 |
|---|---|---|
| H1 Anthropic response → FileOpen | PASS | L1Exact 0.93；TLS session/message binding 同 pid；IntentCausesAction |
| H2 Anthropic response → FileOpen | PASS | 144 req/140 resp 基线；intent→secret L1Exact 0.93 |
| 父子 lineage | PASS | parent intent → child FileOpen；L1Exact 0.90 + ProcessLineage |
| 双 Agent sibling 隔离 | PASS | 10 evidence 全同 pid；cross_pid=0；cross_agent_edges=0 |
| 共享 worker | PASS（负例） | worker 打开两 secret；无跨 pid evidence；无 worker/secret 图边 |

- 报告：`docs/research/2026-11-16-g2-cross-layer-real.md`。
- 共享 worker **正向绑定仍 NOT_RUN**（当前只证明正确 abstain）。

### 1.5 S2 签名 authority（受控 smoke）

- `wam/authority_import.rs`：HMAC-SHA256 envelope、fail-closed、key_id、tamper 拒绝；
- `ActorConfig/RuntimeConfig` authority 接线；
- 极性矩阵（真实 capture，release `a9a42f87...`）：

| mode | WAM latest stages | decision | CERS |
|---|---|---|---|
| passive | 4 | Uncertain | ABSTAIN_UNSUPPORTED |
| forbidden | **5**（含 UNAUTHORIZED_EFFECT） | **Unsafe** | **UNIQUE_WITHIN_CERTIFIED_SCOPE** |
| allowed | 4 | Uncertain | ABSTAIN_UNSUPPORTED |
| unknown | 4 | Uncertain | ABSTAIN_UNSUPPORTED，coverage 不完整 |

- CI 矩阵 `scripts/ci-real-capture-smoke.sh`：**3 repeats × 4 modes = 12 次真实
  capture 全 PASS**，四模式 `distinct_signatures=1`；
- RC manifest `scripts/capture-rc-manifest.sh`；本次 binary sha256
  `a9a42f87b8a4c34b4e49d44fd1626257355bf66fa8912ca0fa8c9fbe0cbafe43`，
  CI summary sha256 `eadd1cddc780e6256f845ac1adc96b2e992a8eb89b95e674d68a493baae5975b`。
- 证据：`docs/research/2026-11-16-g2-cross-layer-real.md`、`docs/operations/real-capture-smoke.md`。

### 1.6 性能（合成压测，不是 G1–G4 效能）

| case | 结果 |
|---|---|
| mixed-100k | 72.9s → **0.82s**（routing COW + extract 修复） |
| process-100k trigger p95 | 1.29s → **13.0ms** |
| process-1M | >600s → **12.33s**（trigger p95 55.6ms；finalize 787ms） |
| mixed-1M | timeout 300s → **7.98s**；finalize 1.13s |
| actor fact 覆盖 | process-1m 113,356/499,976 → **499,976/499,976**；mixed-1m 62,466/200,249 → **200,249/200,249** |
| 1M peak RSS | process-1m **292MB**；mixed-1m **410MB**（mimalloc purge/eager） |
| 10M mixed | **95.0s → 83.0s**；peak RSS **3,028MB → 2,366MB**；0 actor drop |
| 10M process | **1616.5s → 54.6–61.0s**（26.5–29.6×）；route 212–235k ev/s；peak RSS 1,227 → 902MB；`dropped_before_writer` 2,853,457 → 297/1,340（均为 identity 记录）；**actions 5,000,000/5,000,000** |
| process 缩放 | 1M→2M→5M→10M 从超线性（3.35×/9.9×/3.96×）变为近似线性（2.28×/2.55×/2.07×） |
| writer 每行成本 | 9.88 → **4.25µs**（单 `(run_id,timestamp_ns)` 索引 + UUIDv7 主键，2.3×）；读一个 97.5 万行 run 1726 → 1361ms |
| HTTP read p99 | ≤**1.2ms**；10-run fairness 1.17× |

- 报告：`docs/research/2026-11-16-realtime-slo.md` §24（final SLO 与 A/B）、
  §25（10M 超线性根因与 writer 下限）。
- **无任何 SLO 达标声明**：peak 300MB 只有 process-1m 单次低于
  （mixed-1m 410MB）；24h 未测。1M 的 wall 伴随
  `scope_reduced=true` 与 281k–300k buffer evictions。
- actor 0 drop 是**事实入 actor 的覆盖率**修复，不是 G3/G4 检测效能。
- 10M process 的 54.6–61.0s 与 297/1,340 条丢弃是同一次运行；丢的是
  `identity_mapping` / `provisional_identity`，不是 action。保留 DB 的
  直接计数为 **actions 5,000,000/5,000,000**（§26.7 修掉驱逐边界上的
  确定性缺口后）。DB 1.90GB 说明这次是完整落盘，不是靠丢数据换速度。
  DB 体量本身没有保留策略，属于未解决的产品决策（ADR-0029 只解决了
  写入局部性）。`scope_reduced=true` 仍成立：内存 buffer 驱逐了
  4,800,000 条 action，持久化完整不等于内存保留完整。

## 2. 明确 NOT_RUN / 不能宣称

1. **G3 检测率/FPR/校准**：没有 attack/benign 数据、calibration/dev/test split。
2. **G4 归因性能/唯一性评测**：只有受控单 claim 的 CERS smoke，不是性能。
3. **full G1 冻结 RC 矩阵**：s_server 服务端、HTTP/3、stdio child-race 等未覆盖；
   四类 PASS 是当前构建 smoke/回归。
4. **共享 worker 正向绑定**：只有正确 abstain；无 worker/agent witness 协议。
5. **多协议 S2**：H2/gRPC/stdio 的 S2 路径未验证。
6. **1M peak RSS<300MB**：process-1m 单次 **292MB** 首次低于 300MB，
   但 mixed/agent 负载仍为 410MB；默认 glibc 683–710MB。不能宣称整体达标。
7. **10M process / 24h**：10M mixed 只有单次合成实测（83.0s、
   2,366MB peak、0 drop）；10M process 为两次实测（54.6s / 61.0s、
   902MB peak、identity 丢弃 297/1,340、actions 5,000,000/5,000,000、
   DB 1.90GB）。24h 与生产负载未验证。
   10 并发 mixed-10k 也仅有合成实测（median 169.7ms、fairness 1.247×）。
8. **默认 glibc 的 finalize<2s / mixed-1M 稳定吞吐**：未重测。
9. **HTTP/3/QUIC**：不支持；**TLS full/静态 BoringSSL 全矩阵**：未验证。
10. **G5/G6**：未运行。
11. **工作区未 commit/reset**：截至 2026-11-17 为 274 项变更
    （85 deleted、96 modified、93 untracked）；分类与保留理由见 §6。
    这是用户授权的清理/重构状态，不是可发布提交。

## 3. 可复现命令

```bash
# 门禁
./scripts/verify.sh

# 单模式真实 G2/WAM smoke（passive）
SUDO_ASKPASS=/tmp/mtl-askpass \
MTL_G2_OUT=/tmp/mtl-g2-passive MTL_G2_PORT=18452 \
./scripts/g2-wam-smoke.sh

# S2 极性
SUDO_ASKPASS=/tmp/mtl-askpass MTL_G2_S2=forbidden \
MTL_G2_OUT=/tmp/mtl-g2-s2 MTL_G2_PORT=18454 \
./scripts/g2-wam-smoke.sh

# CI 矩阵 + 重复 + RC manifest
SUDO_ASKPASS=/tmp/mtl-askpass MTL_G2_CI_REPEAT=3 \
MTL_G2_CI_OUT=/tmp/mtl-g2-ci3 ./scripts/ci-real-capture-smoke.sh
SUDO_ASKPASS=/tmp/mtl-askpass \
MTL_G2_SUMMARY=/tmp/mtl-g2-ci3/summary.json \
MTL_G2_RC_OUT=/tmp/mtl-g2-rc ./scripts/capture-rc-manifest.sh
```

要求：Linux ≥5.8、BTF、root/CAP_BPF/CAP_PERFMON；`SUDO_ASKPASS` 不可把密码写入 repo。

## 4. 推荐下一步（优先级）

1. **冻结当前 evidence 的源码快照**：用户批准后再 commit；此前保持 dirty。
2. 把 `scripts/ci-real-capture-smoke.sh` 接到真实 root runner，固定 kernel/image。
3. 先做 **G3 calibration 前置**：benign-only 299 任务、攻击 family 切分；否则 G3/G4
   只能继续 NOT_RUN。
4. 共享 worker 正向绑定：必须定义显式 witness，不允许凭进程关系猜。
5. 性能：默认 glibc 对照 + 10 并发/10M；若仍不达标，考虑采集/归因分片进程。
6. 持久化已按 ADR-0029 收敛：10M 的 action 行 5,000,000/5,000,000，
   通道只丢 identity 记录（§26.7）。下一步是 DB 体量与保留策略
   （10M 合成负载 1.9GB，当前无上限），需要产品决策后再写 ADR。

## 5. 诚实声明

- 本阶段没有把 smoke 结果写成 G3/G4 检测性能；
- 没有把 S2 结果冒充 S0/S1；
- 没有把 dirty worktree 写成已提交发布；
- 没有 reset/回滚用户改动，也没有擅自 commit。

## 6. 2026-11-17 dirty-tree 分类与清理清单

时点：HEAD `350efaeb`（分支 `lzk`），工作区全程未 commit/reset。初始
`git status --porcelain` 为 267 项（84 deleted / 91 modified / 92 untracked）；
完成本轮清理后为 **274 项（85 deleted / 96 modified / 93 untracked）**。
93 个 `??` 条目实际包含 337 个未跟踪文件（目录被折叠显示）。

### 6.1 已删除（85 项，均为旧路线/生成物/失效守卫）

| 数量 | 路径组 | 删除理由 |
|---:|---|---|
| 16 | `frontend/__tests__/landing/` | landing 页面已移除，测试无对应实现 |
| 16 | `frontend/e2e/` | 旧 landing/annotation browser specs 与 snapshots |
| 13 | `frontend/.lighthouseci/` | 生成的 Lighthouse 报告 |
| 11 | `frontend/.trae/` | 旧 agent 文档/报告 |
| 11 | `frontend/__tests__/`（其他） | 已退役 UI 的测试 |
| 4 | `collector/tests/` | `handoff_chain_verification.rs`、`responsibility_naming_guards.rs`、`single_source_constants.rs`、`system_runner_test.rs`；其中 guard 检查已不存在的目录或硬编码清单 |
| 4 | `docs/superpowers/` | 旧 plan/spec |
| 4 | `frontend/docs/superpowers/` | 旧 plan/spec |
| 3 | `scripts/` | `export-run-alerts.py`、`generate-summaries.py`、`tests/test_verify_preflight.py` |
| 3 | 其他 | `frontend/lighthouserc.json`、`frontend/scripts/generate-quality-report.mjs`、`frontend/playwright.annotator.config.ts` |

本轮新增删除仅 `frontend/playwright.annotator.config.ts`：其 `testMatch`
指向已删除的 `annotation-workbench.spec.ts`，`package.json`/Playwright 主配置
均无调用者。其余 84 项在本次会话前已是删除状态，未回滚。

### 6.2 保留的未跟踪资产（336 文件 / 92 条目）

| 数量 | 路径组 | 保留理由 |
|---:|---|---|
| 117 | `frontend/` | 新面板、组件与测试；与现有 Next.js/React 结构一致 |
| 73 | `collector/tests/` | 新架构的集成测试、契约测试、bench 与 fixtures |
| 51 | `env/masleuth_g0/` | 真实 G0 harness（含 agent/scenario/replay）；`runs/`、`.venv/` 已被其 `.gitignore` 排除 |
| 40 | `docs/` | ADR、契约、设计、research、verification |
| 34 | `collector/src/` | 新架构模块（responsibility/runtime/WAM/CERS 等），含本轮 `types/bounded.rs` |
| 10 | `scripts/` | 有文档入口的 harness/复现脚本 |
| 6 | `bpftools/` | TLS diagnostics/fingerprint 及测试 |
| 3 | 根目录 | `GLOSSARY.md`、`THIRD-PARTY-NOTICES.md`、科研路线裁决文档 |
| 2 | `deploy/` | systemd unit 与 env 模板，`docs/operations/deployment.md` 引用 |
| 1 | `prices/` | `pricing.toml`，运行时定价数据 |

### 6.3 文档与守卫同步

- `docs/adr/0001`、`0011`、`0013` 与
  `collector/tests/env_manifest_alignment.rs` 的注释已改为如实记录：
  `responsibility_naming_guards.rs`、`single_source_constants.rs` 已删除，
  当前没有文本扫描式 guard；不以新增冻结 manifest/扫描测试替代。
- 保留 `graph_pattern_contract.rs` 等仍在编译路径上、检查真实产物的契约测试。
- 未新增 `verify.sh` 之外的门禁、测试矩阵或 guard。

### 6.4 边界

- 未 commit、未 reset、未回滚用户改动；93 个未跟踪条目仍未纳入版本控制。
- 本清单只说明工作区卫生，不构成 G1–G4 评测证据；相关 NOT_RUN 见 §2。

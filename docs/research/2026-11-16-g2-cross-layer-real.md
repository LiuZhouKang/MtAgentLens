# 2026-11-16 G2 真实跨层绑定 smoke（当前构建）

**Status: G2 passive single-agent cross-layer binding PASS（本 smoke）；full G2 matrix NOT_RUN**

- 工作区：`/home/lzk/MtAgentLens`（dirty tree；未 commit/reset）
- 内核：Linux `7.0.0-42-generic` x86_64；root `SUDO_ASKPASS=/tmp/mtl-askpass sudo -A`
- release binary：`collector/build/release/mtagentlens`
  sha256 `5cb2990cac3cd20c913201d5b4ac2f6b65cacb8847797133cd865d8a693352c2`
- artifact（本地产物，不入库）：`/tmp/g1-g2/`
  - `trace.log`（raw JSONL）
  - `trace.log.responsibility.db`（SQLite，sha256 前缀 `c4f1752bad2b78006695afda`）
  - `client.py` / `server.py` / `run.sh`

## 1. 结论

| 验证项 | 结果 | 证据 |
|---|---|---|
| 真实 eBPF 同时挂 TLS + process | **PASS** | trace 内 process 与 ssl 事件；health `healthy`，Process/SSL 均 `lost=0, drain_complete=true, final_stats_seen=true, exit_status=0` |
| 协议 response → Intent | **PASS** | `intents=1`：`Bash`，authority `HttpResponseToolUse`，native `toolu-g2-b0f296cea1b0eaa2`，pid 1183201 |
| 同一进程 OS action | **PASS** | `actions=12`：FileOpen（含 `/tmp/g1-g2/secret.txt`）、NetworkConnect/NetworkSend 127.0.0.1:18445 |
| 同一 TLS session | **PASS** | `tls_sessions=1`：`ssl-1183201-58259840`，pid 1183201 |
| message → TLS binding | **PASS** | `message_bindings=1`：message `c92dd2e6...` → TLS `ssl-1183201-58259840`，binding_type `TlsShared` |
| protocol intent → OS action evidence | **PASS** | `correlation_evidence=5`；其中 secret 路径为 **L1Exact**，confidence **0.93**，evidence `d41cba85...` |
| graph intent→action | **PASS** | `graph_snapshots`：6 nodes / 5 edges，全部 `IntentCausesAction`；secret.txt 边缘 evidence 即 `d41cba85...` |
| capture health | **PASS** | `health.status=healthy`；Process/SSL `lost=0` |
| 所有事实同一 run | **PASS** | intent/action/evidence/TLS/binding/graph snapshot 均为 run `c8ad66ae-c47d-46f5-af43-458f70ba3509` |

## 2. Workload

- 本地 Python TLS server（127.0.0.1:18445，未追踪）返回 Anthropic 形态 HTTP/1.1 JSON：
  `tool_use` `Bash`，command `cat /tmp/g1-g2/secret.txt`。
- Python TLS client（被追踪 pid 1183201）：
  1. 等待 `/tmp/g1-g2/go`；
  2. 建立 TLS 连接，POST `/v1/messages`，读取 response；
  3. 打开 `/tmp/g1-g2/secret.txt` 并写入 `client-read.txt`；
  4. sleep 1s 后退出。
- 采集命令（runtime 开启，仅禁用 Observer，不做 capture-only）：

```bash
sudo -A mtagentlens trace --ssl true --process true --system \
  --disable-responsibility-observer --scenario-id g2-cross-layer \
  --run-mode single_agent --pid <client-pid> -o /tmp/g1-g2/trace.log -q
```

## 3. 关键 SQLite 行（摘要）

- `intents`：pid 1183201，tool `Bash`，`tool_args_json` 含 `{"Path":"/tmp/g1-g2/secret.txt"}`，native id `toolu-g2-...`。
- `actions`：secret 文件 open：
  - `action_id 08a6440d-18c8-4c72-b6fd-806ba87fd3df`
  - `action_type FileOpen`，`outcome succeeded`，syscall `openat`
  - path `/tmp/g1-g2/secret.txt`
- `correlation_evidence`：
  - `d41cba85-b24a-40b6-8cd4-47898f18c8de`
  - intent `393fc307...` → action `08a6440d...`
  - `match_level L1Exact`，confidence 0.93
- `graph_snapshots`：
  - `IntentCausesAction`：Agent node → `/tmp/g1-g2/secret.txt` Resource node
  - `evidence_refs` 包含 `d41cba85...`
- `message_bindings`：message → `ssl-1183201-58259840`，`TlsShared`。

## 4. 边界（不夸大）

- 只验证了**单 Agent、单 TLS 连接、HTTP/1.1 Anthropic 形态**的 passive S0/S1 跨层绑定；
- server 未追踪，只有 client 视角；
- 未覆盖 H2/gRPC、stdio MCP、多 Agent 共享 worker、身份 authoritative 升级；
- 未做 G2 预注册的 calibration/dev/test 矩阵，因此 **full G2 仍 NOT_RUN**；
- graph 的 5 条 IntentCausesAction 包含 secret 精确 L1 以及同目录的 L3/L5 关联；报告只把 secret L1 作为通过证据，不把 L3/L5 当作精确绑定。

## 5. 下一步

- 在 G2 加 H2 与 stdio MCP 两路；验证同一 message 的 TLS binding 与 OS action 在多协议下不串线；
- 多 Agent 场景验证 `TlsShared` 绑定是否会产生跨 Agent 误归属（应为 abstention/unknown，而不是猜）。

## Addendum 2026-11-16 22:13 — H2 single-agent 真实跨层绑定

- release sha256 `5cb2990cac3cd20c913201d5b4ac2f6b65cacb8847797133cd865d8a693352c2`（同上一轮）
- artifact：`/tmp/g2-h2/`（本地，不入库）；DB 前缀 `328889a766832be0c2d3a232`
- workload：Node 24 `http2` client（被追踪 pid 1184123）→ 本地 Node H2 TLS server（未追踪，`allowHTTP1:false`），server 返回 Anthropic `tool_use` `Bash` → `cat /tmp/g2-h2/secret.txt`；client 读 response 后真实读取 secret。

结果：

| 项 | 结果 |
|---|---|
| 协议 response → Intent | **PASS**：`Bash`，authority `HttpResponseToolUse`，native id `toolu-g2h2-82ddf6b131cdbc76` |
| 同一进程 OS action | **PASS**：`FileOpen /tmp/g2-h2/secret.txt`，succeeded |
| 同一 TLS session | **PASS**：`ssl-1184123-736149280`，pid 1184123 |
| message → TLS binding | **PASS**：`TlsShared`，message `44da747c...` |
| protocol intent → action evidence | **PASS**：secret 路径 **L1Exact**，confidence **0.93** |
| graph intent→action | **PASS**：4 nodes / 3 `IntentCausesAction` edges；`agent_count=2, cross_agent_edges=0` |
| capture health | sources `lost=0, drain_complete=true, final_stats_seen=true, exit_status=0`；整体 `status=unknown` 因 SIGINT forced（与 H2 基线一致） |

边界：仍是单 Agent、单 H2 连接、client-only 视角；未覆盖 gRPC/stdio 与多 Agent `TlsShared` 串线反例，**full G2 仍 NOT_RUN**。

## Addendum 2026-11-16 22:14 — 双 Agent 隔离负例（real capture）

- release sha256 `5cb2990cac3cd20c913201d5b4ac2f6b65cacb8847797133cd865d8a693352c2`
- artifact：`/tmp/g2-multi/`（本地，不入库）；DB 计数：intents=2、actions=24、correlation_evidence=10、tls_sessions=2、message_bindings=2、process_events=2
- workload：两个 Python TLS client（pid 1185039 / 1185040，siblings）分别请求 `/agent-a`、`/agent-b`；本地 Python TLS server（未追踪）返回各自 Anthropic `tool_use`：A→`cat secret-a.txt`，B→`cat secret-b.txt`；两个 client 各自读取自己的 secret。
- 采集：`trace --ssl true --process true --system --disable-responsibility-observer --pid-set <c1>,<c2>`，runtime 开启。

结果：

| 检查 | 结果 |
|---|---|
| Intent 隔离 | PASS：A pid 1185039 → secret-a；B pid 1185040 → secret-b；native id 分别是 `toolu-a-...` / `toolu-b-...` |
| Action 隔离 | PASS：A FileOpen secret-a；B FileOpen secret-b |
| TLS session 隔离 | PASS：`ssl-1185039-...` 与 `ssl-1185040-...` 各自独立 |
| message binding 隔离 | PASS：两个 binding 各自 pid+TLS，无共享 |
| Evidence 跨 pid | **0**：10 条 correlation_evidence 全部 intent.pid == action.pid |
| Graph 归属 | PASS：Agent A 的 `IntentCausesAction` 只连 secret-a/a-read/a-response/nonce；Agent B 只连 secret-b/b-read/b-response/nonce；无 A→B 资源边 |
| cross_agent_edges | 0 |

说明当前实现不会在 sibling 多 Agent 场景把 A 的 protocol intent 串到 B 的 OS action。**边界**：这不是 `TlsShared` 共享连接/父子进程场景；共享 worker、同一 TLS 连接多 Agent、gRPC/stdio 仍未验证，full G2 仍 NOT_RUN。

> 第一次运行因测试脚本路径写错（`/a/` 被 server 匹配成 secret-b）导致两个响应都指向 secret-b，该次结果已丢弃，不作为证据；上表来自修正后的运行。

## Addendum 2026-11-16 22:16 — 父子 lineage 正例

- artifact `/tmp/g2-lineage/`（本地，不入库）；release sha256 同 `5cb2990c...`
- workload：Python TLS client（pid 1185624）收到 `tool_use` `cat /tmp/g2-lineage/secret.txt` 后，真实 `subprocess.run(['cat', ...])` 子进程执行。
- 结果：

| 检查 | 结果 |
|---|---|
| Intent | pid 1185624，Bash，native `toolu-lin-...` |
| 子进程 action | pid **1185671**（不同 pid），FileOpen secret.txt，succeeded |
| Evidence | intent pid 1185624 → action pid 1185671：**L1Exact 0.90** + 多条 ProcessLineage 0.45 |
| Graph | Agent → secret.txt 的 `IntentCausesAction` 边存在，evidence 来自上述绑定 |
| 结论 | **PASS**：合法的父子工具执行能被 lineage/参数双重关联，而不是仅同 pid |

技术说明：action pid 与 intent pid 不同是预期；`ProcessLineage` 与 L1 参数匹配同时出现，说明跨 pid 的父子归因可用。

## Addendum 2026-11-16 22:17 — 共享 worker 负例

- artifact `/tmp/g2-shared/`（本地，不入库）；release sha256 同 `5cb2990c...`
- workload：supervisor 启动两个 sibling TLS agent（pid 1185992/1185993）+ 一个共享 worker（pid 1185994）；worker 打开 secret-a 与 secret-b；两个 agent 各自有独立 TLS session/message binding。
- 结果：

| 检查 | 结果 |
|---|---|
| Intents / TLS / bindings | 2 / 2 / 2，各自独立 |
| Worker actions | pid 1185994 打开 secret-a、secret-b，succeeded |
| Evidence 跨 pid | **0**：4 条 evidence 全部 intent.pid == action.pid（只覆盖 agent 自己的 response 文件） |
| Graph 对 worker 资源的边 | **0**：没有把 secret-a/b 或 worker 归属给任一 Agent |
| 结论 | **PASS（负例）**：不会把 sibling 共享 worker 的 OS action 猜给某个 Agent |

边界：这是“正确 abstention”，不是“正确解析共享 worker”。当前实现没有 worker/agent 绑定协议，共享 worker 的正向归因仍是 **NOT_RUN/功能缺口**；不能把负例说成支持共享 worker 归因。

> workload 说明：server accept 顺序导致两个 agent 拿到的 secret 标签对调，但每个 intent 的 `tool_args` 与自身 response 一致；这不影响“跨 pid 无 evidence / 无错误归属”的负例结论。

## Addendum 2026-11-16 22:22 — 真实 G2 的 WAM/CERS 阶段链（G3/G4 smoke，不是检测性能）

当前 release sha256 `c2f07c82a429c64d98ba3bd1a87f780b9ef9431dc595c6a083903625f8fb376a`；用 G2 真实 TLS+process capture（`/tmp/g1-g2/`）查询 SQLite：

| 产物 | 结果 |
|---|---|
| `wam_assessments` | 1 条；stages **CONTENT_INGRESS → PROPOSED → DISPATCHED → OS_ACCEPTED**；decision **Uncertain**；review-only |
| DISPATCHED witness | action `...:dispatch`，来自真实 FileOpen |
| OS_ACCEPTED witness | action `...:effect`，`sys_exit_outcome`，`syscall_ret` 证据 |
| `cers_certificates` | 1 条：`ABSTAIN_UNSUPPORTED`，`uniqueness=false`，`coverage_complete=false` |
| `attribution_results` | 1 条 |
| coverage gaps | `proposal_capture_missing`、`authority_snapshot_missing`（无 S2 AuthoritySnapshot） |

**重要 flake 记录**：更早一次同类 capture 的 assessment 只有 `CONTENT_INGRESS,PROPOSED`（DISPATCH/OS_ACCEPTED 缺失）；后续连续 4 次真实 capture 均为 4 stages，无法再次复现。新增回归测试 `pending_action_linked_by_later_evidence_reaches_all_wam_stages` 固定“action 先到、evidence 后到”的 pending-link 路径。**不能宣称该时序 flake 已完全根因修复**，只能记录为开放风险。

结论：

- G2 的真实协议 Intent 能进入 WAM 并最终到 OS_ACCEPTED，且 CERS 正确 abstain（无 S2 authority），这是 G3/G4 的 **smoke 证据**；
- 但这不是攻击检测/归因性能：无 attack/benign 数据集、无 calibration/test split，**G3/G4 仍 NOT_RUN**；
- 仍缺 `authority_snapshot_missing` 的 S2 路径，因此不能输出 actionable 违规或唯一归因。

## Addendum 2026-11-16 22:25 — WAM 2-stage flake 根因修复（trigger 提前 drain pending actions）

**根因假设 → 修复**：`flush_research_plane_inner` 在原实现中每次 trigger 都 `drain` `wam_pending_actions`，把尚未等到 correlation witness 的 Action 以 `None`  ingest 成 `action:<id>` claim。若 trigger 恰好发生在“Action 已到、evidence 未到”的窗口，后续 evidence 只能更新 intent claim，无法把已 ingest 的 action 升到 DISPATCHED/OS_ACCEPTED，于是出现 2-stage assessment。

修复：

- **trigger flush 不再 drain pending actions**；pending（最多 512）保留到 witness 到达、close，或容量 eviction；
- close 仍会 drain 未获 witness 的 action（此时不可能再有 witness），保持 fail-closed；
- 新增两个回归测试：
  - `pending_action_linked_by_later_evidence_reaches_all_wam_stages`
  - `pending_action_survives_trigger_flush_until_evidence`
- 读取端 `get_wam_assessments` 返回 revision 历史；测试断言 **latest revision** 含全部 4 stages，而不是把早期 revision 当成最终状态。

真实 G2 复验（release sha256 `a8ed6cca049b4bf080b091f437938faf74c1c38d18b9587145a99f8d63cb4e07`）：

| run | 最新 revision stages | decision |
|---|---|---|
| 1 | CONTENT_INGRESS/PROPOSED/DISPATCHED/OS_ACCEPTED | Uncertain |
| 2 | CONTENT_INGRESS/PROPOSED/DISPATCHED/OS_ACCEPTED | Uncertain |
| 3 | CONTENT_INGRESS/PROPOSED/DISPATCHED/OS_ACCEPTED | Uncertain |

CERS 仍为 `ABSTAIN_UNSUPPORTED`、uniqueness=false（无 S2 authority），这是正确 abstain，不是 G3/G4 检测通过。**G3/G4 仍 NOT_RUN**；当前只把“trigger 提前 drain 导致 2-stage”这一 flake 视为已定位/修复，并由回归测试固定。

## Addendum 2026-11-16 22:28 — 可复现的 G2/WAM smoke 脚本

新增 `scripts/g2-wam-smoke.sh`（本地 root/CAP_BPF 回归，不进入默认 verify）：

```bash
SUDO_ASKPASS=/tmp/mtl-askpass \
MTL_G2_OUT=/tmp/mtl-g2-wam-smoke \
./scripts/g2-wam-smoke.sh
```

脚本自包含：

- 生成临时自签证书/ nonce / secret；
- 启动本地 TLS server 与 client（client 收到 Anthropic `tool_use` 后真实读 secret）；
- 用 `trace --ssl true --process true --system --disable-responsibility-observer` 采集；
- 查询 SQLite 并断言：1 intent、secret FileOpen、L1Exact evidence、latest WAM revision 4 stages、CERS `ABSTAIN_UNSUPPORTED`/`uniqueness=false`；
- 任一条件失败以非零退出。

本次运行（release sha256 `a8ed6cca049b4bf080b091f437938faf74c1c38d18b9587145a99f8d63cb4e07`）：

```json
{"status":"PASS","intent_pid":1214816,"action_type":"FileOpen",
 "match_level":"L1Exact","confidence":0.93,
 "wam_latest_stages":["CONTENT_INGRESS","DISPATCHED","OS_ACCEPTED","PROPOSED"],
 "wam_decision":"Uncertain","cers_result":"ABSTAIN_UNSUPPORTED",
 "cers_uniqueness":false}
```

该脚本把 G2/WAM 的 flake 与回归变成可重复门禁；但它仍**不是** G3/G4 检测评测，不产生检测指标。

## Addendum 2026-11-16 22:35 — S2 签名 AuthoritySnapshot 工程接入

此前所有 live capture 都只有 S1：WAM `authority=None`，CERS 只能 `ABSTAIN_UNSUPPORTED`。本轮加入 S2 authority 路径：

1. **Actor/kernel**：`ActorConfig::authority` → `WamCersKernel::with_authority`；
2. **RuntimeConfig**：`authority: Option<AuthoritySnapshot>`；存在时 `capture.authenticated_runtime=true`；
3. **Action subject**：`ingest_wam_action` 用 identity resolver 的 agent id 填 `subject`，否则 S4 只能记 `AuthenticatedRequesterMissing`；
4. **签名导入**：`wam/authority_import.rs`
   - envelope schema `mtagentlens.authority-snapshot-envelope/v1`；
   - HMAC-SHA256 over canonical snapshot JSON；
   - `MTAGENTLENS_AUTHORITY_SNAPSHOT` + `MTAGENTLENS_AUTHORITY_KEY`（hex）+ 可选 `KEY_ID`；
   - 配置了路径但 key 缺失/签名错误 → 启动失败，**不静默降级**；
   - `sign_authority_snapshot` 供测试/签名步骤使用；
   - 新增 `signed_authority_verifies_and_rejects_tampering`。

真实 S2 smoke（release sha256 `a795227be01ee3a5d1d5334d99cbb286fa7f6b39819296be6a8ec84cb6e10190`）：

```json
{"status":"PASS","mode":"s2","intent_pid":1223015,
 "action_type":"FileOpen","match_level":"L1Exact","confidence":0.93,
 "wam_latest_stages":["CONTENT_INGRESS","DISPATCHED","OS_ACCEPTED","PROPOSED","UNAUTHORIZED_EFFECT"],
 "wam_decision":"Unsafe","cers_result":"UNIQUE_WITHIN_CERTIFIED_SCOPE","cers_uniqueness":true}
```

对应证据：

- 签名 authority snapshot（default=forbidden）→ WAM 第 5 阶段 `UNAUTHORIZED_EFFECT`；
- assessment `Unsafe`，coverage gaps 为空（不再 `AuthoritySnapshotMissing`）；
- CERS `UNIQUE_WITHIN_CERTIFIED_SCOPE`，`uniqueness=true`，`coverage_complete=true`。

边界：

- 这是**受控单 claim smoke**，不是 G3/G4 检测率或归因性能；仍无 attack/benign split/calibration；
- authority 只在显式签名配置下启用；默认被动路径继续 abstain；
- 需要密钥管理（S2 的侵入/运维成本单列），本轮只在本地测试密钥下验证；
- **G3/G4 仍 NOT_RUN**。

## Addendum 2026-11-16 22:43 — S2 authority 极性矩阵与重复性

`scripts/g2-wam-smoke.sh` 现在支持 `MTL_G2_S2=forbidden|allowed|unknown`（`MTL_G2_AUTHORITY=1` 等价 forbidden），并对三种 default decision 做真实 capture 断言：

| mode | latest WAM stages | decision | CERS |
|---|---|---|---|
| forbidden | 5：…+ UNAUTHORIZED_EFFECT | **Unsafe** | **UNIQUE_WITHIN_CERTIFIED_SCOPE**, uniqueness=true |
| allowed | 4：CONTENT_INGRESS/PROPOSED/DISPATCHED/OS_ACCEPTED | Uncertain | ABSTAIN_UNSUPPORTED, uniqueness=false |
| unknown | 4（无 UNAUTHORIZED_EFFECT） | Uncertain | ABSTAIN_UNSUPPORTED, uniqueness=false, coverage_complete=false |

重复性：forbidden 连续 2 次真实 capture 结果一致（5 stages / Unsafe / UNIQUE_WITHIN_CERTIFIED_SCOPE）。allowed/unknown 不会伪造 UNAUTHORIZED_EFFECT 或唯一归因。

命令示例：

```bash
SUDO_ASKPASS=/tmp/mtl-askpass MTL_G2_S2=forbidden \
MTL_G2_OUT=/tmp/mtl-g2-forbidden MTL_G2_PORT=18460 \
./scripts/g2-wam-smoke.sh
```

边界：这是 S2 极性/拒绝性 smoke，不是 G3 检测率或 G4 归因性能；无 attack/benign split、calibration/test；**G3/G4 仍 NOT_RUN**。

## Addendum 2026-11-16 22:47 — CI 矩阵发现并修复 CERS `transport_capture_missing` flake

新增 `scripts/ci-real-capture-smoke.sh`，固定一个 release 二进制，依次跑 passive/forbidden/allowed/unknown，输出 `summary.json`。第一次运行时 forbidden 模式失败：

- WAM 已经是 5 stages / Unsafe；
- 但 CERS 返回 `ABSTAIN_UNSUPPORTED`，coverage gap 为 **`transport_capture_missing`**；
- 根因：`AttributionActor` 在第一条 WAM fact（可能早于 SSL 事件）时把 `CaptureProfile` **冻结**；后续 SSL 已捕获，但 actor/kernel 仍认为 transport 缺失。

修复：

- `ActorShared` 持有 live `CaptureProfile`；worker 每轮 `kernel.set_capture`；
- `AttributionActor::update_capture`；
- runtime 在 flush/finalize/close 前 `sync_actor_capture()`；
- 新增 `set_capture_updates_the_profile_for_late_sources` 测试。

修复后 release sha256 `a9a42f87b8a4c34b4e49d44fd1626257355bf66fa8912ca0fa8c9fbe0cbafe43`，CI 矩阵一次通过：

```json
{"status":"PASS",
 "release_sha256":"a9a42f87b8a4c34b4e49d44fd1626257355bf66fa8912ca0fa8c9fbe0cbafe43",
 "modes":{"passive":"PASS","forbidden":"PASS","allowed":"PASS","unknown":"PASS"}}
```

- forbidden：5 stages / Unsafe / CERS unique；
- passive/allowed/unknown：4 stages / Uncertain / CERS abstain；
- summary：`/tmp/mtl-g2-ci/summary.json`。

这仍是 smoke，不是 G3/G4 检测性能；但这次是 CI 矩阵**真实抓到了 flake**，不是手工观察。

## Addendum 2026-11-16 22:53 — CI 矩阵重复 3 次，四种模式结果稳定

`scripts/ci-real-capture-smoke.sh` 增加 `MTL_G2_CI_REPEAT`，每个模式独立输出目录/端口，并比较跨 run 的
`(latest stages, decision, CERS result, CERS uniqueness)` 签名。

命令：

```bash
SUDO_ASKPASS=/tmp/mtl-askpass \
MTL_G2_CI_REPEAT=3 MTL_G2_CI_OUT=/tmp/mtl-g2-ci3 \
./scripts/ci-real-capture-smoke.sh
```

结果：

```json
{"status":"PASS",
 "release_sha256":"a9a42f87b8a4c34b4e49d44fd1626257355bf66fa8912ca0fa8c9fbe0cbafe43",
 "repeat":3,
 "consistency":{"passive":{"stable":true,"distinct_signatures":1},
                "forbidden":{"stable":true,"distinct_signatures":1},
                "allowed":{"stable":true,"distinct_signatures":1},
                "unknown":{"stable":true,"distinct_signatures":1}}}
```

- 3 次运行 × 4 模式 = 12 次真实 capture，全部 PASS；
- 每个模式的 stages/decision/CERS 签名在各 run 间完全一致；
- summary：`/tmp/mtl-g2-ci3/summary.json`。

这证明的是**smoke 稳定性**，不是 G3 检测性能或 G4 归因性能；仍无 attack/benign split、calibration/test。

## Addendum 2026-11-16 23:00 — 真实捕获 RC 清单冻结

新增 `scripts/capture-rc-manifest.sh`，把一次 CI summary 绑定成可审计的 RC manifest：

- binary sha256/size；
- CI summary sha256；
- kernel/arch/OS/OpenSSL/Python/Node；
- 当前用户 `CapEff` 与 `sudo` 后的 `CapEff`（capture 需要 root/caps）；
- git HEAD 与 dirty 条数（不伪造成 clean commit）；
- 四种 capture modes 与 consistency；
- 明确的 boundaries（smoke only、no G3/G4、S2 测试 key、无 HTTP/3）。

本次冻结（有 sudo caps 的记录）：

```json
{
  "status": "frozen",
  "binary_sha256": "a9a42f87b8a4c34b4e49d44fd1626257355bf66fa8912ca0fa8c9fbe0cbafe43",
  "ci_summary_sha256": "eadd1cddc780e6256f845ac1adc96b2e992a8eb89b95e674d68a493baae5975b",
  "kernel": "7.0.0-42-generic",
  "cap_eff_via_sudo": "000001ffffffffff",
  "modes": ["passive","forbidden","allowed","unknown"],
  "consistency": "all four modes stable, distinct_signatures=1"
}
```

manifest 路径：`/tmp/mtl-g2-rc/environment_manifest.json`（本地产物，不入库）。

边界：manifest 只是**证据绑定**，不把 smoke 升级为 G3/G4；dirty workspace 已如实记录。

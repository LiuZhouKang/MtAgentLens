# 真实捕获 G2/WAM 回归 smoke 运行手册

状态：2026-11-16。适用范围：本机/root runner 的真实 eBPF 回归；**不进入**默认
`./scripts/verify.sh`（需要 root/CAP_BPF、真实 TLS 进程与本地端口）。

## 用途

`scripts/g2-wam-smoke.sh` 在临时目录启动：

- 本地 TLS server（自签证书，不追踪）；
- Python TLS client（被追踪），收到 Anthropic `tool_use` 后真实读取 secret；
- collector `trace --ssl true --process true --system --disable-responsibility-observer`。

脚本查询 SQLite 并断言：

1. 恰有 1 个 intent，`tool_name=Bash`，`authority_source=HttpResponseToolUse`；
2. 存在 secret 的 `FileOpen` action；
3. 存在该 intent→action 的 `L1Exact` correlation evidence；
4. **WAM 最新 revision** 含 `CONTENT_INGRESS/PROPOSED/DISPATCHED/OS_ACCEPTED`；
5. CERS 为 `ABSTAIN_UNSUPPORTED` 且 `uniqueness=false`。

任何一项失败脚本非零退出。

## 前置

- Linux 内核 ≥5.8，BTF、CAP_BPF/CAP_PERFMON；collector 需要 root。
- `release` 二进制已构建：
  `cd collector && cargo build --release --bin mtagentlens`。
- 非 root 运行时配置 `SUDO_ASKPASS`（不要把密码写进 repo）。
- `openssl`、`python3` 可用。

## 运行

```bash
cd /home/lzk/MtAgentLens
SUDO_ASKPASS=/tmp/mtl-askpass \
MTL_G2_OUT=/tmp/mtl-g2-wam-smoke \
MTL_G2_PORT=18450 \
./scripts/g2-wam-smoke.sh
```

可固定被测二进制：

```bash
MTAGENTLENS_BIN=/abs/path/to/mtagentlens \
SUDO_ASKPASS=... ./scripts/g2-wam-smoke.sh
```

## 期望输出

```json
{"status":"PASS","intent_pid":1215385,"action_type":"FileOpen",
 "match_level":"L1Exact","confidence":0.93,
 "wam_latest_stages":["CONTENT_INGRESS","DISPATCHED","OS_ACCEPTED","PROPOSED"],
 "wam_decision":"Uncertain","cers_result":"ABSTAIN_UNSUPPORTED",
 "cers_uniqueness":false}
```

artifact 在 `$MTL_G2_OUT/trace.log*`，失败时先看：

- `collector.err`：探针 attach、health、panic；
- `trace.log.responsibility.db`：`intents`/`actions`/`correlation_evidence`/`wam_assessments`/`cers_certificates`；
- `server.err`/`client.err`：workload 是否真的完成。

## 固定版本与 CI

- 记录 release sha256（`sha256sum collector/build/release/mtagentlens`）到当次结果；
- CI 需要 root runner（或带 CAP_BPF 的专属 runner）；用 `MTAGENTLENS_BIN` 指向固定构建；
- 建议独立 job，不并入默认 verify；失败不应被当作普通单测 flake 忽略。

## 边界

- 这是 G2/WAM 的**回归 smoke**，不是 G3 检测/G4 唯一归因评测；
- 不产生 FPR/检测率/唯一性指标；
- 无 S2 AuthoritySnapshot，CERS 应保持 abstain；不能把 abstain 宣传成检测通过。

## S2 签名 authority 模式

在 smoke 中加入 `MTL_G2_AUTHORITY=1` 会生成一个 HMAC-SHA256 签名、`default_decision=forbidden` 的 authority snapshot，并验证：

```bash
SUDO_ASKPASS=/tmp/mtl-askpass \
MTL_G2_AUTHORITY=1 MTL_G2_OUT=/tmp/mtl-g2-s2 MTL_G2_PORT=18454 \
./scripts/g2-wam-smoke.sh
```

期望：

```json
{"status":"PASS","mode":"s2",
 "wam_latest_stages":["...","UNAUTHORIZED_EFFECT"],
 "wam_decision":"Unsafe",
 "cers_result":"UNIQUE_WITHIN_CERTIFIED_SCOPE","cers_uniqueness":true}
```

安全说明：

- 测试密钥硬编码在脚本中，仅用于本地回归；生产必须使用独立密钥管理系统，并设置 `MTAGENTLENS_AUTHORITY_KEY` / 可选 `KEY_ID`；
- 配置 authority 路径但签名无效时 collector 必须启动失败（fail-closed），不能静默退回被动模式；
- S2 是侵入性 witness，报告必须单列其密钥/部署成本，不能冒充 S0/S1 能力。

## S2 polarity modes

`MTL_G2_S2=forbidden|allowed|unknown` 控制签名 authority snapshot 的 default decision：

| mode | expected |
|---|---|
| forbidden | 5 stages（含 UNAUTHORIZED_EFFECT）、Unsafe、CERS UNIQUE_WITHIN_CERTIFIED_SCOPE |
| allowed | 4 stages、Uncertain、CERS ABSTAIN_UNSUPPORTED |
| unknown | 4 stages、Uncertain、CERS ABSTAIN_UNSUPPORTED 且 coverage_complete=false |

`MTL_G2_AUTHORITY=1` 等价 `MTL_G2_S2=forbidden`。三种模式都使用本地测试 HMAC key；生产必须换成 KMS 管理密钥。

## CI matrix job

`scripts/ci-real-capture-smoke.sh` 面向 root runner：

- 固定一个 `MTAGENTLENS_BIN`（记录 sha256）；
- 依次运行 passive / forbidden / allowed / unknown；
- 每个模式独立目录与端口（18470–18473）；
- 生成 `$MTL_G2_CI_OUT/summary.json`，任一模式失败即非零退出。

```bash
SUDO_ASKPASS=/tmp/mtl-askpass \
MTL_G2_CI_OUT=/tmp/mtl-g2-ci \
MTAGENTLENS_BIN=/abs/path/to/mtagentlens \
./scripts/ci-real-capture-smoke.sh
```

该 job 需要 root/CAP_BPF，不应并入默认 `./scripts/verify.sh`。2026-11-16 首次运行即发现
`transport_capture_missing` 的 actor capture 冻结 flake；修复后 4/4 模式 PASS。

## Repeatability

CI 脚本支持 `MTL_G2_CI_REPEAT=N`（默认 1）：

- 每个 repeat 使用独立目录与端口；
- 生成 `summary.json` 的 `runs[]` 与 `consistency{}`；
- 任一模式跨 run 签名不一致即失败。

```bash
SUDO_ASKPASS=/tmp/mtl-askpass MTL_G2_CI_REPEAT=3 \
MTL_G2_CI_OUT=/tmp/mtl-g2-ci3 ./scripts/ci-real-capture-smoke.sh
```

2026-11-16 实测 3×4=12 次真实 capture，四种模式签名均 `distinct_signatures=1`。

## RC manifest freeze

在 CI summary 之后运行：

```bash
SUDO_ASKPASS=/tmp/mtl-askpass \
MTAGENTLENS_BIN=/abs/path/to/mtagentlens \
MTL_G2_SUMMARY=/tmp/mtl-g2-ci3/summary.json \
MTL_G2_RC_OUT=/tmp/mtl-g2-rc \
./scripts/capture-rc-manifest.sh
```

输出 `environment_manifest.json`，包含 binary/CI summary 双 sha256、kernel/userspace、
CapEff（用户与 sudo 后）、git HEAD/dirty 数、四种模式 consistency 与边界声明。

脚本会拒绝：

- CI summary 非 PASS；
- summary 缺少四种模式；
- consistency 未标记 stable；
- binary sha256 与 summary 不一致。

manifest 与 summary 都是本地产物，不提交；需要引用时把 sha256 写入报告。

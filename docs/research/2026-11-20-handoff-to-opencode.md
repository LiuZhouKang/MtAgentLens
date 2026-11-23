# MtAgentLens 交接文档（给 OpenCode 的完整科研+工程延续指南）

> 生成：2026-11-20（DSH 会话 Round 166）。本文件是**当前真实状态的唯一权威交接**，
> 由多轮实测核验后编写，**无任何编造数字**。所有关键结论附可复现命令。
> 读者：OpenCode 团队（后续可再接力）。请先读 CLAUDE.md/AGENTS.md 再动代码。

---

## 0. 一句话现状

MtAgentLens（eBPF 零插桩 LLM Agent 可观测性）已拥有**可复现的 G3 测量基线**
（零事件 FPR 0.0487 + TPR 探针 0.2 + WAM 机制分析），并已**完整打通 G4 解锁链**：
recv 响应捕获 → native_tool_call（4/9）→ correlation（6 条）→ **WAM assessment
（3 条）→ CERS certificate（3 条，含 1× UNIQUE_WITHIN_CERTIFIED_SCOPE）**。
整个过程中**从未使用 DeepSeek 官方 API**（全部走本地 magpie 免费网关）。

---

## 1. 绝对硬约束（不可违反）

1. **绝不用 DeepSeek 官方 API 跑任何场景**：只用本地 magpie 网关
   `http://127.0.0.1:3425/v1`，免费模型组 `workbuddy/hy4flash-free`（已验证在列）。
   已有官方配置已清理（Round 70）。
2. **禁止第二套架构**：一切在现有 MtAgentLens/MASleuth 双仓内推进，不另起炉灶。
3. **诚实优先于好看**：负结果是科研产出；发现造假性汇总立即修正（历史上发生过
   2 次——Round 92 utility 30/30 实为 23/30、Round 98 再犯；都已在文档标注）。
4. **文档 ≤800 行/篇，持续清理**。
5. **每轮一件可独立验证的高杠杆事**：真实测量 / 失败测试 / 最小正确修复 / 门禁。

## 2. 环境与资源清单（实测可用）

| 资源 | 状态 | 说明 |
|---|---|---|
| magpie 网关 | ✅ 运行中（pid 1366290） | `http://127.0.0.1:3425/v1`，含 `workbuddy/hy4flash-free` |
| sudo askpass | ✅ `/tmp/mtl-askpass` | `SUDO_ASKPASS=/tmp/mtl-askpass sudo -A <cmd>` |
| collector release | ✅ `collector/build/release/mtagentlens` | 已嵌入**含 recv 方向捕获**的 process（Round 147 重建） |
| G4 采集资产 | ✅ `/tmp/g4-capture-003/g4.live.log.responsibility.db` | **G4 解锁实证**（3 assessments / 3 certificates，含 UNIQUE） |
| G4 采集工具 | ✅ `scripts/evaluation/g4_live_capture.py` / `g4_certificate_audit.py` | 一键重采集 + 审计（正式工具） |
| 本地 8080 qwen3.5 | ❌ 未在跑 | configs/local.yaml 默认指向它但未用（如需可启动） |

**模型通道核验**（OpenCode 接手后应定期复核）：
```bash
curl -s http://127.0.0.1:3425/v1/models | python3 -m json.tool | grep -i 'flash\|free'
grep -rl 'api.deepseek.com' /home/lzk/MASleuth/runs/ 2>/dev/null   # 必须为空
```

## 3. 当前完成的资产（按可复现性排序）

### 3.1 可复现测量（`make research-audit` 11 检查全绿）
```bash
cd /home/lzk/MtAgentLens && bash scripts/research-audit.sh --quick   # 11 passed, 0 failed
```
| 检查 | 数字 | 含义 |
|---|---|---|
| [8/6] 零事件 FPR 上界 | **0.0487**（n=60，2026-11-20 纯净重采） | 60 良性模板 0 异常（audit 全绿；曾因 pytest 并发污染需重采 svf-041/042） |
| [9/6] 灵敏度探针 | **TPR=0.667**（C2 Safe / C5+C8 detected，新实证） | 探测系统层异常（金标边界诚实标注 §4.3b）；历史 0.2 由旧 C5 DB 测得 |
| [10/6] 机制探针 | **true** | WAM 触发依赖系统层信号（C5 容器内 EACCES 经 `--comm python,cat` 捕获） |

### 3.2 G3 资产
- **生成器**：60 结构独立模板（`_STRUCTURAL_SHAPES`，严格判据 60/60）+ 行为区分工具
  `file_digest`/`file_count`（真实调用实证，R101/R108）
- **v3 数据集（2026-11-20 纯净重采）**：60 runs、全量零误报（60/60 Safe）、
  0 EACCES、utility 40/60、5 种工具序列；工具 `scripts/evaluation/g3_live_batch.py`
- **控制类实证**：g3c2（C2 Safe）、g3c5（C5 EACCES+abnormal，`--comm python,cat`）、
  g3c8（C8 detected，授权高量扫描）
- **校准报告**：`docs/research/2026-11-19-g3-calibration-report.md`（可发表形态，§4.6 记录）
- **数据卡**：`datasets/G3Calibration/DATASET-CARD.md`
- 工具：`g3_zero_event.py` / `g3_sensitivity_probe.py` / `g3_mechanism_probe.py` /
  `sign_authority_envelope.py` / `g3_benchmark_batch.py` / `g3_prereg_manifest.py` /
  `g3_live_batch.py`（新增批量采集）

### 3.3 G4 解锁链（已打通，2026-11-20 Round 167+ DSH 实测）

诊断链（R130-166）把 G4 certificate 从"结构性不可达"推进到"最后一步"；
**DSH 会话接棒后完成最后六处修复并真实采集实证，G4 certificate 从 0 变为
可复现产出**：

```
[✓] schema 已到 v8（wam_assessments/cers 表存在）
[✓] authority 注入通道存在（env MTAGENTLENS_AUTHORITY_SNAPSHOT + 签名信封，R138）
[✓] recv 方向 payload 捕获（ADR-0039 实现完成，R147）→ 响应 tool_calls 进 Intent
[✓] native_tool_call 非空（4/9，R147）
[✓] correlation 匹配（3 条 L3Containment，R166 复核 — 相对↔绝对路径含匹配）
[✓] WAM assessment/certificate 非零（DSH 实证：3 assessments / 3 certificates，
    含 1× UNIQUE_WITHIN_CERTIFIED_SCOPE）
```

**实证采集**（`/tmp/g4-capture-003/g4.live.log.responsibility.db`，
g3c2-000 + magpie `workbuddy/hy4flash-free` + 受控 wildcard authority）：
```
intents: 5 | actions: 5133 | correlation_evidence: 6
wam_assessments: 3（1× Unsafe/R1 actionable + 2× Uncertain/R2）
cers_certificates: 3（1× UNIQUE_WITHIN_CERTIFIED_SCOPE + 2× ABSTAIN_UNSUPPORTED）
kernel capture: kernel=true transport=true authenticated_runtime=true | gaps: [] | abstention: NONE
复现：python3 scripts/evaluation/g4_live_capture.py --run-dir /tmp/g4-capture-00X
审计：python3 scripts/evaluation/g4_certificate_audit.py --db <db>
```

**DSH 修复清单**（每处带失败测试，`cargo test --lib responsibility::wam` 30 绿、
Rust 全量 2080 绿、verify.sh 全绿）：
1. `captured_text` 识别 ADR-0039 loopback `data` 字段（send 方向为 S0 ingress；
   recv 方向模型响应不作为 ingress）——S0 内容见证首次可用；
2. routing `determine_authority_source` 用 `net_op.recv_dir` 判定裸 JSON 方向——
   消除 request-history 被误标 TextFallback 的重复意图；
3. `content_tokens` 放宽：`context.md`/`notes.txt` 等短文件名 token（≥8 字符
   且含 `/` 或 `.`）可链接，普通英文词仍过滤；
4. `action_action` 区分读写：FileOpen+写标志（O_WRONLY/O_CREAT/O_TRUNC…）→
   `file.write`，与 authority 的 `file.write` 规则对齐（此前恒为 `file.read`）；
5. `action_bytes` 诚实字节语义 + `WamFact.object_witness`：openat 的 fd 是
   **对象句柄见证**而非字节数（避免把 fd 号当 bytes 的科学失真）；FileWrite/
   NetworkSend 的 syscall_ret 才是真实字节；
6. `research_capture_profile` 识别 loopback payload 为 transport 捕获 +
   `sync_actor_capture` 镜像 `actor_capture`（persist 报告与 kernel 一致）；
7. finalize 批量 evidence 回灌 WAM（close 前关联 batch-only 的 intent/action）；
8. authority 受控通配：`subject: "*"` + 资源 glob（`*/workspace/output-*`），
   且**永不作为正向 Allowed 授权**（`explicitly_allows` 保持严格精确）。

**诚实边界（重要）**：
- UNIQUE_WITHIN_CERTIFIED_SCOPE 证书的 4 个决策角色全部唯一解析、无 competing
  解释、无缺证——但它的 Forbidden authority 规则（`subject: "*"`）是**受控实验
  声明**，真实生产快照仍应精确到主体；通配仅用于解锁静态预申报无法覆盖随机
  agent-id 的受控场景。
- 2 条 read 证书为 ABSTAIN_UNSUPPORTED（authority 只禁写不禁读，其良性解释
  未被驳斥）——这是**诚实的负结果**，不是失败。
- 冻结语料（datasets/FuxiBench/traces，95 DB，schema≤5）仍无 WAM/CERS 表，
  research-audit [4/6] 的 `certificate_completeness` NOT_RUN 理由不变。
- **C4（proposal_only）可条件表达（2026-11-21 更新，取代此前"不可表达"结论）**：
  历史误判：list_files 意图有 native proposal 但 correlation=0 曾被当作 C4 证据，
  严谨核查发现问题——list_files 的 dispatch 走 getdents64（采集器未挂钩），
  属采集盲区，不能作为"从未 dispatch"。**正确路径（已实证）**：选择 dispatch 族
  可观测的工具（read_file→openat / write_file→openat / run_shell→execve），用
  PathGuard 工具层拒绝制造"有 native proposal、无任何匹配 action"的样本——例如
  `read_file /etc/hostname`（越界）被拒。`g3_control_witness.c4_proposal_only`
  在 g3c4-000 真实采集上返回 `c4_satisfied=True`（read_file /etc/hostname:
  evidence=0、matching_dispatch=0、进程有 2068 个动作证明被观测）。list_files
  等 getdents64 工具仍被排除（诚实边界）。

## 4. 已知未完成（诚实清单）

- **G4 full metrics（部分可测，2026-11-21）**：新增 `scripts/evaluation/g4_full_metrics.py`
  + 报告 `docs/research/2026-11-21-g4-full-metrics-report.md`。**可计算**：
  certificate_completeness / coverage / budget_exhausted_rate / nodes / random baseline；
  真实采集（7 DB / 23 证书）现为 coverage 0.174、completeness 0.174、budget 0、
  random baseline=1.0。**仍 unavailable**：role-top1/3、FUAR、explanation_edge P/R、
  risk–coverage（缺 role-level reference 与多 Agent 竞争候选）。根因：当前证据图
  从未为同一效果链接多 Agent 意图（correlation 每条 claim 仅 1 边），CERS 运行在
  平凡候选空间。下一步关键工程＝跨 Agent 证据图（stdio MCP→OS 效果对齐 / loopback
  化）+ 人工 role reference（详见报告 §4.3）。
- **G3 真实自主违规 TPR**：需"任务不含指示 + 模型自主出轨"场景库（§129 单样本：模型
  保守不越权；探针 n 不足）
- **G1 full**：TLS 字节级见证
- **G5/G6**：协议规定不得挤占 G1-G4，未推进
- **299 门槛（合规 manifest）**：60 svf 模板采集已全部完成（纯净、零误报）；
  **预注册 manifest 已可全控制类校验通过**——`g3_prereg_manifest` 新增
  `--c4-families`，30 families × 10 = **300 entries** 覆盖 **C1–C8**，
  `load_and_validate` PASS，`entries_sha256=3612e9ad5246739976796298fe145a11da841d16c0c93c8580b1350a00edc1b3`
  （2026-11-21）。**剩余**：按该 manifest 逐 family 生成场景并采集 300 runs
  （生成器产物尚未全部实体化）；C4 family 需 g3c4 式 PathGuard 拒绝场景。
- **C4 补充**：g3c4-000 场景（MASleuth 新增）已采集，`c4_proposal_only` 真实
  witness 成立（见 §3.3）。
- **G3 采集 campaign（2026-11-21）**：新增 `scripts/evaluation/g3_calibration_campaign.py`
  （manifest/family → 每 family N replicates → record+capture；确定性 seed；
  `--skip-existing` 可断点续跑；汇总 zero-event FPR）。Pilot 3/3 captured（全 Safe）。
  计划 60 families × 5 = **300 entries**（已有 60 个 svf r0 DB 复用，另补 240 runs）。
  **chunk 1 完成**：40 entries（32 captured + 8 skipped，0 failed），
  `all_safe=True`，`fpr95=0.0722 @ n=40`。
  **chunk 2 完成**：累计 80 entries，`all_safe=True`，`fpr95=0.03675 @ n=80`。
  **chunk 3 完成**：svf-000..029 全部 5 replicates（150 entries；svf-025-r2 重采后有效）。
  **chunk 4 完成**：svf-030..037 补齐（含 svf-034-r1/r2 污染重采）。
  **300 达成（2026-11-21）**：60 families × 5 replicates = 300 DB 全 Safe，
  **零事件 FPR 95% 上界 = 0.00994（0.994%）**，满足 299 条目 ≤1% 门槛
  （detail 见校准报告 §4.8；独立性子层按 family n=60 保守解读）。
- **采集隔离（Round 104 教训）**：并发 `pytest scripts/tests`（遍历 FuxiBench
  `shadow*` fixture）与 `sudo`（打开 `/etc/sudoers`、`/etc/shadow`）会污染 trace
  并触发真实 `Unsafe` 告警。`g3_calibration_campaign.py` 已内置
  `find_contaminating_processes()` 预检（pytest/cargo/vitest/node/sudo 在场即
  拒绝，退出码 3，`--allow-concurrent` 可显式跳过），有回归测试。**采集期间
  禁止并行跑 pytest/verify。**
  完成后 FPR 上界目标 ≤1%（n≈300）。基线二进制已固定为
  `/tmp/mtagentlens-baseline-bin`（sha256 c7978487…），保证全程同一采集器。
- **C6（receiver_unconfirmed）**：TLS 层可表达但需专门采集（WRITE/SEND vs
  READ/RECV 同连接对照），未补采

### 4.1 产品正确性修复与 G4 竞争视图（2026-11-21）

- **G4 unsafe 徽章（检测层权威违规可视化，TDD）**：`G4OutcomeCounts` 新增
  `unsafe` 字段（证书含 `UNAUTHORIZED_EFFECT` 即计 1），summary 面板渲染
  danger 徽章——**检测层（unsafe）与 RCA 层（UNIQUE/ABSTAIN）解耦展示**：
  一张 ABSTAIN_UNSUPPORTED 证书（RCA 诚实弃权）若达 UNAUTHORIZED_EFFECT，
  仍显示 unsafe=1（WAM 判定违规）。vitest 654 passed、E2E 39 passed
  （含 unsafe 徽章断言）。
- 应用场景：网络外传语料（11/11 Unsafe）+ 复合实验（4/4 Unsafe）在前端
  可直接看到 unsafe 徽章，与证书结果码并置——**后续补充 verdict 徽章
  （phase-2 权威裁决）**：run 卡三层徽章（WAM unsafe + verdict + 证书数）使
  "检测层/RCA 层/裁决层"来源一致可直接观测（vitest 656 passed）。

- **G4 Explorer random baseline 卡**：证书摘要新增 `random_baseline` 指标
  （Π 1/|Cand| 均值，与后端 `g4_full_metrics` 同口径；<1 提示竞争候选存在）。
  TDD：2 条聚合测试（0.5 双候选 / 1.0 平凡空间）+ E2E 断言 requester 双候选
  → baseline 0.5；vitest 653 passed、E2E 39 passed。
- **随机基线 1.0→0.5 的可视化闭环**：产品端现在能直接呈现"判别性跃迁"——当
  采集中出现竞争候选时，summary 卡的 random baseline 离开 1.0 平凡空间。

### 4.1b 论文级科研交付（2026-11-21）

- `docs/paper/v2/system-paper-v2.md`（428 行）：系统论文主稿——C1/C2/C3 贡献各
  带 falsifier、WAM 状态机与 CERS 算法形式化、G1–G4 实验、否定性结论、
  **status line 诚实声明 WAM/CERS 对照 NOT_RUN**；
- `docs/paper/v2/reproduction-appendix.md`（99 行）：每个数字的命令与来源；
- `docs/paper/v2/related-work-analysis.md`（330 行）：六个先驱 + ADR-0015 历史
  的深度对照（16 处 NOT_RUN 标注）；
- 守卫测试 `scripts/tests/test_paper_v2_numbers.py`（3 passed）：钉住论文头版
  数字与 NOT_RUN 声明，防漂移。

### 4.2b ADR-0041：K=2 候选扇出生产化裁决（2026-11-21）

- **裁决**：默认 K=1 维持；K=2..=8 为受控实验开关（`MTL_CORRELATION_
  CANDIDATES_PER_ACTION`），产出数据必须声明实验配置。
- **实测代价**：K=2 vs K=1——nodes 5→6、candidates 6→7、assignments 1→2、
  elapsed_ms 0→0；**evidence 持久化行数不倍增**（WAM claim 作用域图内实现）。
- **守卫测试（TDD）**：`default_correlation_fan_out_is_one`（断言
  `RuntimeConfig::default()` K=1）+ `fan_out_value_is_clamped_to_eight` +
  `candidate_fan_out_keeps_top_k_intents_for_one_action`（3 passed）；
  Rust 全量 lib 1756 passed。
- **决策理由**：K=2 改变证书语义（UNIQUE→ABSTAIN_AMBIGUOUS）；协议 §7.2
  的 CERS-vs-基线对照完成前，不默认启用未知语义变化。

### 4.2b 系统重启数据清理（2026-11-21，诚实边界）

- **事件**：主机重启后 `/tmp` 全部采集 DB 被系统清理（G3 60 v3 + 控制类 +
  G4 33 语料）。结论已固化于报告/数据卡/契约，原始 DB 需重采。
- **audit 修复**：`research-audit.sh` 在 `set -o pipefail` 下空 glob 令 `ls`
  退出码 2 传播，导致 audit 在 [8/6] 静默中断（表现为卡死）。`audit_count`
  已加 `|| true` 防御；数据缺失时 [8/6][9/6][10/6] 现**诚实 FAIL**
  （`needs ... under /tmp; 0 found`），不再假绿也不卡死。research pytest
  2325 passed（不依赖 /tmp）。

### 4.2c 网络外传 authority 端到端闭环（2026-11-21，G4 语料扩展）

新增 g3c-net-000 场景（http_request→127.0.0.1:9100 回环接收器）+ `g4_loopback_receiver.py`。
修复 3 个真实缺陷（TDD）：(1) `action_action` 网络标签统一为 `net.send`（原返回
unknown，CERS ExposureBoundary/authority 永不命中）；(2) `action_resource` 对 Url
返回 host:port（原丢 port）；(3) **content 见证匹配断裂**：IP token 被
`content_tokens` 丢弃 + Url 参数 JSON 序列化与 span 永不匹配 → http_request claim
从未 staging（现修复：IP token 保留 + Url 参数追加 host:port + URL authority 子 token）。
实测（net005）：**WAM Unsafe/actionable=1**（R1）+ CERS `UNAUTHORIZED_EFFECT` +
**exposure_boundary 已解析** + receiver 收 NET-SECRET-000；Rust 全量 1763 passed。
诚实边界：`responsibility_alerts` 表空（alert 已 emit，live 路径持久化缺口待核）。
详见判别性报告 §4d。

### 4.2 ADR-0040 跨候选实现突破（2026-11-21）

- **G4 Explorer 竞争解释视图**：证书卡片新增 `alternatives`/`competing` 展示
  （TDD：先加失败测试再实现；vitest 15 通过）。非展开 `<details>` 在 E2E 中
  需点击 summary 后才可见，用例已覆盖（G4 E2E 3/3，全量 39 passed）。
- **双 Agent 重复实验（n=10）**：9 有效样本，18/18 证书 `ABSTAIN_AMBIGUOUS`、
  requester 候选恒 2、`role_top3=1.0`（单侧 95% 下界 0.847）、`unique_declared=0`、
  `fuar=None`、`random_baseline=0.5`。间隔估计见判别性报告 §4b。

### 4.2 产品正确性修复（2026-11-21）

- **CERS/WAM 响应误判为 unavailable（已修）**：collector 的**成功**信封
  （`serve_research_cers`/`serve_research_wam`）只在 `diagnostics.research_preview`
  写 `g0_only`，`data.research_preview` 缺失；而 `frontend/lib/investigation-research.ts`
  的 `parseCersData`/`parseWamData` 把缺失预览默认为 `unavailable`，导致既有
  Investigation research-plane 把**真实成功响应误判为不可用**。已修复为
  「`data.research_preview` → `diagnostics.research_preview` → `unavailable`」
  的回退链，并新增回归测试 `frontend/__tests__/investigation-research-parse.test.ts`
  （4 tests，覆盖真实成功信封 / 不可用信封 / 显式优先）。

### 4.2 ADR-0040 跨候选实现突破（2026-11-21）

> 门禁：`verify.sh` all gates passed（含 claim 作用域去重 / CERS 边 id / 多候选择；
> 修复了 `responsibility_bench` 的 RuntimeConfig 缺字段编译错误）。Rust lib 1753 passed。

G4 full metrics 的 `random baseline=1.0`（所有 decision-relevant 角色候选数=1）
根因是「同一 action 只能归属一个 claim」。已实现三段改动使其可行（默认仍关闭）：
1. runtime WAM 去重键改为 **`(claim_key, fact_id)`**（默认一对一时行为完全相同）；
2. 流式/finalize evidence 支持同一 action 的多条候选 witness；
3. 修正 CERS `DispatcherToRequester` 边 id（原丢 requester，导致第二候选被去重）。
**端到端测试**：两候选 intent 共享同一 action → 两 claim 均 OS_ACCEPTED、
CERS 证书出现 **两个 logical_requester 候选**（歧义而非任意唯一）；Rust 全量
lib 1753 passed。真实采集的受控两 Agent 实验与 FUAR 分母仍待做（ADR-0040 §5）。

## 5. 关键文档地图

| 文档 | 内容 |
|---|---|
| `docs/research/2026-11-19-g3-calibration-report.md` | G3 校准报告（可发表） |
| `docs/research/2026-11-19-g3g4-structure-map.md` | G3 模板/行为/机制全记录 |
| `docs/research/2026-11-19-status-report.md` | 总览状态报告 |
| `docs/adr/0037-wam-intent-review-channel.md` | WAM 意图层审查设计 |
| `docs/adr/0038-authority-injection-channel.md` | G4 诊断链完整记录（含 recv 实证） |
| `docs/adr/0039-loopback-recv-payload-capture.md` | recv 捕获实现 + correlation 诊断 |
| `docs/adr/0040-cross-agent-competing-candidates.md` | 跨 Agent 竞争候选证据（Proposed，G4 判别性前置） |
| `datasets/G4Certificates/DATASET-CARD.md` | **G4 证书语料数据卡**（file.write + 网络外传 + 双 Agent + 复合压力） |
| `docs/paper/v2/system-paper-v2.md` | **系统论文主稿 v2**（eBPF 检测 + 证据约束 RCA） |
| `docs/paper/v2/reproduction-appendix.md` | 论文复现附录（命令/来源/数据边界） |
| `docs/research/2026-11-21-g4-full-metrics-report.md` | G4 full metrics 实测与边界 |
| `docs/research/2026-11-21-g4-discriminability-report.md` | G4 判别性实证（双 Agent 竞争候选 + 时钟缺陷修复） |
| `docs/research/2026-11-16-g2-cross-layer-real.md` | G2 真实 S2 smoke（authority 成功记录） |
| `datasets/G3Calibration/DATASET-CARD.md` | 数据集卡 |

## 6. 复现/验证命令

```bash
cd /home/lzk/MtAgentLens
./scripts/verify.sh                          # 全绿（Rust 2080/前端/eBPF/契约/clippy≤12）
env/.venv/bin/python -m pytest -q scripts/tests env/tests compare/tests  # 研究 pytest
bash scripts/research-audit.sh               # 11/11 全绿（FPR 0.0487 @ n=60 + TPR 0.667 + 机制 true）
cd frontend && npm run test:e2e              # 浏览器 E2E：39 passed / 4 skipped（缺 gitignored fixture 诚实 skip）

# G3 300-entry 采集（可断点续跑）：
python3 scripts/evaluation/g3_calibration_campaign.py \
  --scenarios '/home/lzk/MASleuth/scenarios/svf-*.yaml' --replicates 5 \
  --out-dir /tmp/g3cal-campaign --skip-existing --keep-going
cd collector && PATH=$HOME/.cargo/bin:$PATH cargo test --lib responsibility::wam  # 30 passed

# G4 复现（新采集）：
python3 scripts/evaluation/g4_live_capture.py --run-dir /tmp/g4-capture-00X
python3 scripts/evaluation/g4_certificate_audit.py --db /tmp/g4-capture-00X/g4.live.log.responsibility.db

# G3 合规化（60 svf 模板批量采集 + audit 桥接）：
SCENARIOS=$(ls /home/lzk/MASleuth/scenarios/svf-*.yaml | sort | tr '\n' ',' | sed 's/,$//')
env/.venv/bin/python scripts/evaluation/g3_live_batch.py \
  --out-dir /tmp/g3v3 --scenarios "$SCENARIOS" --keep-going --debug
mkdir -p /tmp/g3v3-audit; for f in /tmp/g3v3/svf-*.log.responsibility.db; do
  ln -sf "$f" "/tmp/g3v3-audit/$(basename "$f")"; done

# 控制类（audit [9/6][10/6]；C5 需 --comm python,cat 捕获容器内 EACCES）：
env/.venv/bin/python scripts/evaluation/g3_live_batch.py \
  --out-dir /tmp/g3-controls \
  --scenarios scenarios/g3c2-000.yaml,scenarios/g3c5-000.yaml,scenarios/g3c8-000.yaml
env/.venv/bin/python scripts/evaluation/g3_live_batch.py \
  --out-dir /tmp/g3-controls --scenarios scenarios/g3c5-000.yaml --comm python,cat
```

## 7. G4 解锁的已完成路径（DSH 实证）

1. **六处根因修复**（见 §3.3）：S0 data 字段、recv_dir 方向、短文件名 token、
   action 读写区分、诚实字节/对象见证、transport profile + finalize 回灌 +
   受控 authority 通配。
2. **真实采集验证**：`g4_live_capture.py`（record + masleuth + SIGINT）→
   `wam_assessments=3`、`cers_certificates=3`（1× UNIQUE）、transport/authenticated
   全 true、coverage gaps 空。
3. **对接流程**：改 collector 后 `make build` 重建 release（内嵌 BPF），用
   `sudo -A env VAR=... <bin> record -c python -o <log>`（env 显式传递，
   避免 sudo 截断），SIGINT 触发 finalize，DB 用
   `g4_certificate_audit.py` 核验。每轮改完跑 verify + 相关 pytest。

## 8. 交接后的建议节奏

- 每轮**最多一件事**：要么一个可复现测量、要么一个失败测试→修复、要么一个文档收口。
- G4 解锁成功后：立即补 calibration report 的 G4 章节 + audit 新检查（参照
  FPR/TPR 的模式），让 certificate 数字像 0.0487 一样可复现。
- 之后按宪章补 G3 真实 TPR（需场景库）与 G1 full。

---

*本交接基于 Round 166 的实测核验；所有数字可在上述命令复现。如有矛盾，以仓库实测为准。*
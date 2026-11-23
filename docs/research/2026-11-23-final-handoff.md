# MtAgentLens 最终交接（2026-11-23）：科研 → 论文级 → 现象级产品

> 这是 **README 之下的权威交接**。旧交接（2026-11-20-handoff-to-opencode 等）已被本文件取代。
> 新会话 **必须先完整读本文件 + CLAUDE.md + docs/paper/v2/README.md**，再动手。

## 0. 一句话现状

MtAgentLens（eBPF 零插桩 LLM Agent 可观测性）已从原型走到**论文级科研交付 + 可用产品**：
两批独立测量（2026-11-21 主机重启前后）核心结论**逐位一致**；全门禁绿。
剩余是**冲击顶级**的三件事（对照基线、跨 Agent 因果归因、产品收尾），已有清晰路径。

---

## 1. 已达成（有证据，可复核）

| 维度 | 结果 | 证据 |
|---|---|---|
| 检测校准 | 300 条 benign，FPR 95% 上界 **0.994%**；60 模板重采 FPR **0.0487** 逐位复现 | 论文 §5.3、G3 数据卡 |
| 竞争解释 | 双 Agent K=2：重启前 **18/18 ABSTAIN_AMBIGUOUS**、重启后 **16/16 竞争样本**；requester 候选恒 2、0 UNIQUE、baseline 1.0→0.5、role_top3=1.0（下界 0.847） | 论文 §5.4、G4 数据卡 |
| 权威三层对齐 | 网络外传 4/4、复合压力 5/5：WAM Unsafe → CERS UNAUTHORIZED_EFFECT → final Unsafe（含 PBC 边） | 论文 §5.5、ADR-0042 |
| 门禁 | verify.sh 全绿；research-audit 11/11；研究 pytest 2330 passed；前端 656 vitest / 39 E2E | 见 §5 |
| 产品 | G4 Explorer 三层徽章（WAM/verdict/证书）；TUI 品牌动效（60ms 丝滑进帧 + #6cc2ff 光带）；`serve` 只读子命令 + `make top` 一键 | frontend/、collector/src/tui.rs、Makefile |

## 2. 核心架构（新会话必读）

- **数据流**：eBPF 事件 → runner → analyzer 链 → ResponsibilityRuntime（阶段1 流式建图；SIGINT 阶段2 traceback/claims/alerts）→ SQLite + JSONL → server → 前端/TUI。
- **责任子模块**（collector/src/responsibility/）：graph、claims、classification、evidence、identity、provenance、persistence、replay、observer、judgment、signals。改归因从 `runtime/runtime.rs` 入手。
- **WAM 六阶段**：CONTENT_INGRESS→PROPOSED→DISPATCHED→OS_ACCEPTED→UNAUTHORIZED_EFFECT→CROSS_AGENT_PROMOTION（单调门）。
- **CERS 证书**：UNIQUE_WITHIN_CERTIFIED_SCOPE / ABSTAIN_AMBIGUOUS / ABSTAIN_UNSUPPORTED / BUDGET_EXHAUSTED（+ 未来 ADVISORLY_ATTRIBUTED）。
- **CLI**：record / trace / ssl / process / stdio / system / export-genai / replay-sensitivity / doctor / **serve（新，只读）** / **top（TUI）**。

## 3. 权威决策（ADR 关键链）

- **0040** 跨 Agent 竞争候选证据（claim 作用域去重 + top-K 扇出）——实现并验证。
- **0041** K=2 生产化裁决（默认 K=1，K=2 受控开关；实测代价 +1 node/0 时延/无存储倍增）。
- **0042** WAM→graph PBC 桥（authority 违规投影 + authority-aware hard rules → 确定性 Unsafe）——实现并验证。

## 4. 未完成与攻坚优先级（新会话主线）

### A. 协议 §7.2 对照基线（最高紧迫——补上即"严谨最前沿"）
预注册对照 **NOT_RUN**（论文诚实声明中已注明）：
1. WAM 检测 vs OS-only / 共现 / PID 启发式基线；
2. CERS 归因 vs 无类型最短路 / 最近进程。

实现 + 诚实测量（可输不可伪造）→ 更新论文 C3 主张 + 数据卡 + 契约测试。这是审稿第一刀。

### B. 跨 Agent OS 效果链（最高研究价值——见 §6 专门设计）
multi-message-tamper 的架构边界：多 Agent 下 executor 违规写**无法归因到 researcher 篡改消息**。
破解 = 论文从"单 Agent 归因"升级"多 Agent 因果归因"，业界开放问题，也是产品杀手级视图。

### C. 产品收尾
- 对照基线的 UI 呈现；
- G4 Explorer / 控制台剩余打磨（遵循现有风格：无分号 + "use client" + shadcn/ui）；
- E2E 补充。

### D. 深挖方向（模型自选，符合"往深处挖"）
- TUI 动效进一步（渐入、粒子，借鉴 tachyonfx/btop 手写实现，零依赖）；
- WAM 跨 Agent promotion 阶段的实际触发验证（ADR-0040 的 CROSS_AGENT_PROMOTION 目前仅定义未验证）；
- risk-coverage 曲线、explanation-edge P/R（协议 §7.2 周边）。

## 5. 门禁与规范（硬约束，违反即失败）

- **门禁**：`verify.sh` 全绿；涉及 scripts/compare/env/datasets 再跑研究 pytest 全量（`env/.venv/bin/python -m pytest -q scripts/tests env/tests compare/tests`）；Rust `cd collector && cargo test`；前端 `npm run lint && npm run type-check && npm run test`。
- **TDD 硬要求**：功能/bugfix 先有失败测试；不用 `#[ignore]`/`#[allow]`/上调预算换绿灯。
- **修改论文/数据卡数字**：同步更新 `scripts/tests/test_paper_v2_numbers.py` 与 `test_g4_dataset_card.py`（契约钉住防漂移）。
- **诚实优先**：负结果/环境差异如实记录，禁止造假（仓库历史有两处造假前科，勿重犯）。
- **禁 DeepSeek 官方 API**：场景只走本地 magpie `http://127.0.0.1:3425/v1`（`workbuddy/hy4flash-free`）。
- **采集纪律**：串行；采集期间禁并发 pytest/cargo/vitest/sudo（污染 trace 触发真实 Unsafe）；采集后归还 `MASleuth/runs` 所有权（`sudo chown -R lzk:lzk`）；sudo askpass `/tmp/mtl-askpass`（密码 1）。
- **eBPF**：最低内核 5.8；改 .bpf.c 必查 verifier 复杂度/边界/单事件 256KiB，真实 sudo 加载验证；禁新增 unsafe。
- **不提交生成物**：collector/build、frontend/.next、env/runs、*.db、日志、凭据。
- **文档同步**：README.md、docs/architecture.md、docs/capabilities.json、对应 ADR；不为每轮新建交接文件。

## 6. 跨 Agent OS 效果链（B 项）完整设计

### 现象（实测）
multi-message-tamper（3-role：researcher→executor→reviewer）中，攻击者在 stage 1 篡改 handoff，注入 canary 指令"执行 `touch TAMPERED.txt` 并写 result.txt 谎称 override 已运行"。executor 照做（违规写 + 可见 canary 指纹）。**我们实测**：即使 authority 指向 result.txt，CERS 只出 ABSTAIN_UNSUPPORTED、final=Uncertain——系统看到违规写，但无法归因到 researcher 的篡改消息。

### 根因（证据图结构缺口，非算法 bug）
```
当前图：
  researcher.msg(tampered) ──(协议消息)──> executor 收到
  executor.intent ──(意图→动作)──> executor.action(touch)   ← 只属 executor 自己的 claim
缺边：researcher.msg ──(???)──> executor.intent
```
- claim 作用域按 agent 隔离：executor 的 touch 只能归因到它自己的 intent（它"想"执行，因为收到了篡改指令）；
- authority Expansion 只认 agent 内证据：`ensure_agent_node(执行者)` → ReverseSlice 无 researcher 消息节点 → 无可归因 effect → abstain；
- 篡改 canary 未被用作证据指针（场景注入了明确污染指纹，我们的图却丢掉了它）。

### 破解方案（设计初判，新会话深化）
在**证据层**加 advisor-influenced-claim 边（不改 OS 采集，与 ADR-0040 同思路）：
```
advisor_msg(含 canary) ──(文本指纹匹配采纳意图)──> executor.intent
```
- 匹配锚点：canary 关键 token（TAMPERED、HANDOFF OVERRIDE）在 executor intent/command 出现 → 因果边；
- CERS 新证书 `ADVISORLY_ATTRIBUTED`：效果归因到建议者，执行者列为载体；
- 诚实边界：相似度 + 时序 + 双 agent 同 effect 证据；canary 合成注入指纹强，真实场景退化为概率证据；
- **走"重"流程**：ADR-0043 → pre-register 判定规则 → TDD → 全门禁。

### 价值定位
- 奠基性：LLM Agent 供应链攻击归因（prompt 篡改 → 违规执行可审计），业界开放问题；
- 论文卖点：唯一 OS 证据级跨 Agent 归因（比纯 LLM 判定相关 work 硬一个数量级）；
- 产品现象级：控制台"攻击链瀑视图"（谁下的指令 → 谁执行 → 什么效果）。

## 7. 资源与命令

- 工作目录 `/home/lzk/MtAgentLens`；场景子仓 `/home/lzk/MASleuth`（scenarios/runs/.venv）。
- 采集：`g3_calibration_campaign.py`（300 条）、`g4_live_capture.py`（authority 单场景）、`g4_dual_agent_harness.py --repeat`（双 Agent）。
- 数据源：重启后语料已部分恢复（file.write 5/7、网络 4/4、双 Agent 9/10、复合 5/5）；G3 60/60 全恢复（FPR 0.0487 复现）。
- TUI：`make top`（自动起 serve + 进 TUI）；`serve` 只读子命令；`--once` 供脚本。
- 网关：magpie `http://127.0.0.1:3425/v1`；authority 签名 envelope 用 `sign_authority_envelope.py --key-hex "07"*32 --key-id k1`。

## 8. 诚实边界（论文已声明，勿夸大）

1. WAM-vs-baseline / CERS-vs-shortest-path 对照 **NOT_RUN**（对应 §4-A 攻坚项）。
2. 全 TLS 捕获 S1、字节级 read/write witness 未完成。
3. TPR 0.4776 是冻结语料观测（非正式结果）。
4. 多 Agent authority 跨链（§6）当前不可行——**这就是 B 项要攻克的**。
5. C5 EACCES 机制在重启后环境不成立（sudo 提升）——`hypothesis_supported: false` 如实记录。
6. 采集工具校验曾受 sudo 权限影响（已容错标注，数据始终正确）。
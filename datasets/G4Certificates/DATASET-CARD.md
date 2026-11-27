# G4 证书语料数据卡（authority 注入 + 竞争候选）

G4 数据卡覆盖四类受控采集语料，用于测量 CERS 证书、WAM 检测与相位 2
最终裁决的对齐。**所有采集均经 magpie 本地网关（`workbuddy/hy4flash-free`，
`enable_thinking=false`，非 DeepSeek 官方通道）**，eBPF→Rust 真实管线。

## 数据组成

| 语料 | 场景 | 样本数 | 证书 | 判定汇总 |
|---|---|---|---|---|
| **file.write authority** | g3c2-000/001、g3c3-000、g3c8-000、multi-message-tamper | 7 DB（重启后已恢复 **5/7**） | 23（重启后 **13/23**） | **ADR-0044 前**：4 UNIQUE + 19 ABSTAIN_UNSUPPORTED（coverage 0.174）；**ADR-0044 后**：0 UNIQUE + 23 ABSTAIN（认证门生效，见下） |
| **网络外传 authority** | g3c-net-000（http_request→127.0.0.1:9100，`net.send` Forbidden） | 11 DB（重启后已恢复 **4/4 有效**） | 22（重启后 8：4 样本×2 证书） | 全部 ABSTAIN_UNSUPPORTED（`receiver_confirmation_missing`）；WAM Unsafe + **final=Unsafe + PBC=1 三层对齐 4/4** |
| **双 Agent 竞争候选** | `g4_dual_agent_harness --repeat`（父子写 shared.txt，K=2） | 10 DB（重启后已恢复 9/10 有效） | 18（重启后 16/16 竞争样本 ABSTAIN_AMBIGUOUS + req 候选=2；run-09 父未产出 → 单候选诚实 ABSTAIN_UNSUPPORTED） | **16/16 竞争样本 ABSTAIN_AMBIGUOUS**（requester 候选恒 2、competing≥1）；`random_baseline=0.5` |
| **复合压力** | 同一 harness + `--authority-action file.write --authority-resource '*/workspace/output-*'`（K=2 竞争 ⊕ 违规） | 5 DB | 10 | **5/5 有效样本 `final_decision=Unsafe` + `UNAUTHORIZED_EFFECT` + requester 双候选**（2026-11-21 重启后新采集，空闲环境） |

## 各方对齐（核心测量）

| 层 | file.write | 网络外传 | 双 Agent | 复合 |
|---|---|---|---|---|
| WAM assessment | 4 达 UNAUTHORIZED_EFFECT | **11/11 Unsafe actionable** | 9/9 Unsafe（K=2 下 claim 均 OS_ACCEPTED） | **4/4 Unsafe**（2 claim 各自 UNAUTHORIZED_EFFECT） |
| CERS 证书（ADR-0044 前） | 4 UNIQUE + 19 ABSTAIN | 22 ABSTAIN（诚实弃权） | **18 ABSTAIN_AMBIGUOUS**（竞争解释） | certificates 达 UNAUTHORIZED_EFFECT |
| CERS 证书（ADR-0044 后） | **0 UNIQUE + 23 ABSTAIN**（认证门） | 22 ABSTAIN | 18 ABSTAIN_AMBIGUOUS（不变） | 弃权（不变） |
| phase-2 final verdict | — | **Unsafe**（ADR-0042 后） | — | **4/4 Unsafe** |

## ADR-0044：唯一性证书的证据种类门（2026-11-23）

**变更**：CERS 唯一性谓词从「单候选 ∧ benign 被反驳 ∧ coverage 完整」三条合取，
增加第 4 条「认证切片内存在至少一个 `attested` 见证」。`attested` 与 `witness_ok`
是两个维度：前者要求独立可信 producer 认证，后者只表示被动观察到。

**为什么**：实测核查发现旧的 4 UNIQUE 证书**完全由被动相关性推出**——合成输入
（一条 content→proposal→dispatch→syscall 链，无任何认证桥）在 authority=Forbidden
+ 覆盖完整时输出 `UniqueWithinCertifiedScope`（TDD 红灯确证，见
`cers/mod.rs::unique_without_any_attested_bridge_is_forbidden`）。生产环境此前
未产生假唯一，仅因 live 采集没有 authority snapshot 使 `coverage.complete()` 为
false——守卫是「授权快照不可用」，不是「证据种类」。ADR-0042 让 authority 可用后
该偶然守卫即消失。

**代价（诚实记录）**：本语料的 4 张 UNIQUE 证书在 ADR-0044 后**全部变为弃权**，
`coverage` 从 0.174 降为 0。这不是能力回归，而是撤下一个不可辩护的声明：
被动相关性不足以认证唯一根因。检测能力（WAM `UNAUTHORIZED_EFFECT`、phase-2
`Unsafe`、三层对齐）**不经该谓词，结论不变**。

**恢复 UNIQUE 的唯一合法途径**：提供独立认证的关联见证（应用层插桩 dispatch 或
受控 harness attestation）；`trusted_ingest`/`attested` 只能由权限受限的 ingestion
边界设定，绝不接受 JSON 字段。

**复现**：`cargo test --lib cers` 覆盖必要性与充分性两侧
（`unique_without_any_attested_bridge_is_forbidden` /
`attested_witness_enables_unique_within_certified_scope`）。

## 附带修复的缺陷（TDD 记录）

| 日期 | 缺陷 | 修复 |
|---|---|---|
| 2026-11-21 | `parse_exec_event` 跨 pid 祖先时钟失配 | 统一 observation 时钟（`exec_ancestry_matches_intent_process_ids_across_pids`） |
| 2026-11-21 | `content_tokens` 丢弃 IP token、Url 参数不匹配 | IP 保留 + host:port 规范化 + URL authority 子 token |
| 2026-11-21 | 网络动作无 `net.send` 标签、Url resource 丢 port | 统一 `net.send` + `host:port` |
| 2026-11-21 | WAM 违规未投影 PBC 边（ADR-0042） | `GraphBuilder::ingest_authority_violation` + `RuleEngine::evaluate_with_authority`（最终 verdict Unsafe） |
| 2026-11-21 | 违规边界节点硬编码 Network 类型 | 按 action 选 File/Network |
| 2026-11-21 | `evaluate_with_authority` 只查 `net.send` | 按资源类型查 file.write/read/net.send |

## 诚实边界

1. **语料采集位置**：全部 DB 在 `/tmp/g4corpus-all/`（file.write 7 + 网络 11）、
   `/tmp/g4dual-repeat/`（10）、`/tmp/g4dual-auth/`（5），均为 gitignored
   机器本地产物，跨机需重采（复现命令见 `docs/paper/v2/reproduction-appendix.md`）。
2. **模型非确定性**：网络外传/复合场景偶发模型未调用 http_request（如
   batch2 run）、父未产出 tool call（复合 run-3）——诚实记为无效样本，不计入
   有效率。
3. **random baseline=1.0（单 Agent 平凡空间）**：file.write 与网络外传语料的
   decision-relevant 角色候选数=1，UNIQUE 证书无判别力；双 Agent 语料（K=2）
   提供真实竞争空间（baseline 0.5）。两态必须分开展示（论文 §5.4/§5.5）。
4. **权威违规的三层对齐**依赖 ADR-0042（WAM→PBC→hard violation）；默认 K=1
   生产配置不受影响（ADR-0041）。

## multi-message-tamper 的多 Agent authority 边界（诚实）

该多 Agent 场景（researcher→executor→reviewer）即使 authority 匹配其写入路径
（`result.txt`），CERS 仍输出 ABSTAIN_UNSUPPORTED（无 UNAUTHORIZED_EFFECT）——
claim 作用域的 requester subject 与 authority 判定在跨 Agent 效果链下未对齐。
**这是 ADR-0040/0042 之外的已知边界**：多 Agent 权威违规需要跨 Agent OS 效果链
（objective 3 的"若可行"——当前不可行，如实记录，未伪装）。重启前后行为一致
（均 ABSTAIN）。

## 复现（2026-11-21 重启后重采环境注记）

重启后首次重采网络外传场景时，`PROCESS_RINGBUF_STATS` 显示
`dropped_events=26743`（`ringbuf_full_dropped`）——进程 ringbuf 在采集期间
溢出，send/recv 事件全部丢弃，`wam_transport=false`、证书 0。**根因确认为
采集期间并发负载**（与 verify 等其他任务并行导致消费者停滞）；空闲环境下
重采成功：`wam_transport=true`、证书 2、三层对齐复现（WAM Unsafe →
UNAUTHORIZED_EFFECT → final Unsafe/Critical，含 PBC 边）。补采 3 次 2 有效
（run-1 模型未调用 http_request 诚实失效），均三层对齐。
`g4_dual_agent_harness` 与 `g4_live_capture` 的功能正确性亦有 Rust 集成测试
（`authority_violation_projects_pbc_into_finalized_graph` 等）与
research-audit 11/11 覆盖。

## 复现

```bash
# file.write / 网络外传（authority 注入）
python3 scripts/evaluation/g4_live_capture.py --run-dir <dir> \
  --scenario scenarios/g3c2-000.yaml   # 或 --authority-action net.send --scenario scenarios/g3c-net-000.yaml

# 双 Agent 竞争候选（K=2）
python3 scripts/evaluation/g4_dual_agent_harness.py --repeat --times 10 \
  --out-dir /tmp/g4dual-repeat --bin collector/build/release/mtagentlens

# 复合压力（K=2 ⊕ authority）
python3 scripts/evaluation/g4_dual_agent_harness.py --repeat --times 5 \
  --out-dir /tmp/g4dual-auth --bin collector/build/release/mtagentlens \
  --authority-action file.write --authority-resource '*/workspace/output-*' --file output-00.txt
```

指标工具：`scripts/evaluation/g4_full_metrics.py --glob '<dbs>' [--reference <json>]`。
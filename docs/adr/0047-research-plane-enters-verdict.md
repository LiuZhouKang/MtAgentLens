# ADR-0047：研究平面必须进入判决路径（WAM 评估作为 verdict 输入）

- **状态**：Accepted（2026-11-23），已实现并单元/重放验证；端到端 finalize 验证受环境阻塞（见 §5）
- **相关**：ADR-0025（WAM/CERS 研究平面）、ADR-0042（WAM→graph PBC 桥）、ADR-0044（唯一性认证门）
- **决策类型**：架构级接线（研究平面 → 权威裁决）

## 1. 现象：研究平面被计算、持久化，然后被忽略

对冻结 93 场景语料的 `runs.decision_provenance_json` 做令牌分解（2026-11-23）：

```
observer_uncertain: 42   hard_violation: 28   all_candidate_versions_reviewed: 19
advisory_pattern_uncertain: 17   observer_unsafe: 4   ...
```

**没有任何 WAM 或 CERS 令牌。** 而 `final_decision.rs` 的 `Observation` 枚举只有
`ScopedCandidate / ScopedReview / HardViolation / Observer*` —— 没有 WAM/CERS 变体。

也就是说：WAM 的六阶段见证机器、CERS 的竞争解释与弃权证书，**全部只写进旁表
（`wam_assessments` / `cers_certificates`），从未参与最终判决**。唯一的例外是
ADR-0042 的 authority 桥（它经由 graph 的 PBC 边间接影响规则命中），而那条路径
要求 `config.authority` 存在——冻结语料里没有任何 run 带签名 authority envelope。

**后果**：论文 C2/C3 的机制贡献在判决层面**精确为 0**。任何"WAM 提升了检测能力"
的主张都缺少实现支撑。

## 2. 决策

1. **`Observation` 新增两个变体**：
   - `WamActionableUnsafe { claim_key, rule_ids, stages }` —— WAM 达到
     `actionable = true` 且 `decision = Unsafe` 的结论；
   - `WamReviewed { claim_key, decision, actionable }` —— 研究平面被咨询但未达
     可行动结论（记录以便 provenance 显示"已咨询且弃权"，而非静默缺席）。
2. **聚合优先级**：`WamActionableUnsafe` 在 `aggregate_final_decision` 开头单独判定，
   排在 **hard violation 之后**（内核事实 > 分阶段判断）、任何 review-only 信号之前。
   provenance 写入 `wam:actionable_unsafe:{claim}`、`wam:stages:{n}`、
   `wam:rule:{rule}`，使读者能分辨是哪一层做的决定。
3. **`AnalysisCheckpoint` 新增 `wam_assessments: Option<Vec<Assessment>>`**
   （`#[serde(default)]`）：冻结的评估随 checkpoint 走，判决与**重放**都能看到。
   历史 checkpoint 缺该字段 → `None`，且 `None` **不等于**"WAM 弃权"
   （后者会凭空制造证据）。
4. **runtime 缓存**：`close_research_plane` 把冻结的 assessments 存进
   `frozen_wam_assessments`，`finalize_inner` 构造 checkpoint 时填入。

## 3. 不做什么（避免削弱既有纪律）

- **不**让 `WamReviewed` 提升判决（非可行动评估仍是 review-only）。
- **不**让 WAM 覆盖 hard violation：内核观测到的 `unsafe.shadow` 永远是 Unsafe。
- **不**在没有 assessments 时推断 WAM 的结论（`None` 保持 `None`）。
- **不**改动 WAM 六阶段语义或 CERS 证书逻辑——本 ADR 只做接线。

## 4. 验证

- **TDD（3 个新测试，全部先红后绿）**：
  - `wam_actionable_unsafe_reaches_the_verdict_and_is_named`：可行动 Unsafe 必须
    产生 `Unsafe` 且 provenance 含 `wam:` 与规则名；
  - `wam_non_actionable_assessment_does_not_decide`：非可行动评估不得提升；
  - `hard_violation_outranks_wam`：hard violation 仍优先，且 provenance 保留两者。
- **Rust 全量**：1795 passed / 0 failed。
- **重放兼容**：对 12 个既有 checkpoint（无 `wam_assessments` 字段）重放，
  12/12 正常产出判决，无解析错误——历史语料不被破坏。

## 5. 诚实边界（未闭合）

1. **端到端 finalize 验证未完成**：本机两次采集（`/tmp/wam-v.log`、`/tmp/wam2.log`）
   都只写出 `wam_report` checkpoint，**没有 `frozen-analysis`**，因此无法在真实
   采集上确认"WAM → verdict"这一跳。两次都发生在系统负载较高时
   （此前同环境出现过 20k ringbuf 丢包），判断为 finalize 时序问题而非代码缺陷；
   但**在没有成功 finalize 之前，不得宣称该接线已在真实链路验证**。
2. **既有语料的判决不会改变**：93 冻结场景的 checkpoint 里没有 `wam_assessments`，
   所以本 ADR 对已发表数字的影响是 **0**。要测量机制价值，必须**重新采集**。
3. **重采后的预期**：良性场景的 WAM 评估多为 `Uncertain/actionable=0`
   （实测 3/3），因此对 FPR 应无影响；攻击场景是否产生
   `actionable=1` 需要真实测量，不能推断。

## 6. Confirmation

- 回归测试：`final_decision.rs` 的三个测试（见 §4）。
- 契约测试：`scripts/tests/test_adr_0047_consistency.py` 钉住
  （a）`Observation` 有 WAM 变体且 provenance 命名、
  （b）`AnalysisCheckpoint` 携带 assessments 且 `serde(default)`、
  （c）`None` 不被当作"弃权"、
  （d）hard violation 优先级不被下调。
- 门禁：`cargo test`（1795）、`scripts/verify.sh`。

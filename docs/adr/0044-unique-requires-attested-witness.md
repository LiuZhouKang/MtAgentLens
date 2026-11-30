# ADR-0044：唯一性证书必须要求独立认证的关联见证（证据种类门）

- **状态**：Accepted（2026-11-23），已实现并回归测试
- **相关**：ADR-0017（证据保全/分层身份）、ADR-0025（WAM/CERS 研究平面）、
  ADR-0042（authority 桥）、ADR-0043（证据缺失必须弃权）
- **决策类型**：证据语义正确性（可证伪缺陷修复）
- **外部审计依据**：ChatGPT 离线审计 `2026-11-23-evidence-first-wam-cers-contract.md`
  §2「do not promote correlations into causes」、§4 M2→M3 行
  （`PhaseIndicator::Authoritative` 不得当作已证明原因）；参考实现
  `research/wam_reference/model.py` 的四值语义（MUST/MAY/NO/INDETERMINATE）。

## 2026-11-30 更新：认证必须覆盖具体关联

现行实现收紧旧唯一性谓词的认证条件。仅认证 OS 效果，仍可让旧谓词把被动匹配的请求者升级为唯一。现要求选中效果锚点明确引用同一 claim 中的已认证派发，且派发记录明确引用选中的请求节点。两个引用都须来自经验证的生产者记录。被动图边、指向其他节点的认证记录、同一 claim 内重复且无法区分的事实 ID 均无法补齐这两段。缺项报告为 `attested_effect_to_request_binding`，仍保留被动候选。

合成回归覆盖仅认证效果、两段关联各自的错链、后到重复事实尝试覆盖原见证、以及两段都正确绑定。生产仍未接入认证关联的见证来源。当前门仍沿用 CERS 既有候选、授权和覆盖条件，未证明上游候选穷尽，也未把内容来源相关性提升到因果结论。原有数据与历史裁决见下文。

## 1. 现象：零假唯一归因是 coverage 副产物，不是算法保证

论文 §5.4/§8 曾以「18/18 ABSTAIN_AMBIGUOUS、`unique_declared=0`」作为
「CERS 不会猜测不可信唯一根因」的证据。实测核查（2026-11-23）表明该结论的
**守卫位置**与表述不符：

- `cers/mod.rs` 的唯一性谓词只有三条：**单候选** ∧ **benign 被授权反驳** ∧
  **coverage 完整**（`cers/mod.rs:1062-1077`）。它**不要求任何"已认证的关联见证"**。
- 既有单测 `unique_requires_singletons_benign_refuted_and_complete_coverage`
  直接在「一条被动相关性 + authority 禁止 + 覆盖完整」的合成链上**断言 UNIQUE 成功**。
- 生产环境当前之所以没有产生假唯一，是因为 **live 采集没有 authority snapshot**
  → `AuthoritySnapshotMissing` 进入 coverage → `coverage.complete()` 为 false。
  守卫是「授权快照不可用」，不是「证据种类」。
- 而 ADR-0042（已 Accepted，实测 11/11）正在把 authority 变成可用输入——
  一旦落地，上述守卫消失，**被动相关性即可认证唯一根因**。

反例（已写入回归测试，TDD 红灯确证）：`chain_facts` 构造一条完全由被动观测
（content span → proposal → dispatch → syscall effect）组成的链，无任何独立认证
桥，在 authority=Forbidden + 完整覆盖下，旧谓词输出
`UniqueWithinCertifiedScope`。

这与项目核心原则直接冲突：**判断的强度不得超越支持它的见证**。被动相关性是
MAY（候选），把它当 MUST（已见证）就是审计点名的「把相关升格为因果」。

## 2. 决策

1. **给证据节点增加 `attested` 维度**（`EvidenceNode.attested: bool`），与
   `witness_ok` 严格区分：
   - `witness_ok` 回答「我们是否观察到它」（被动管线即可为 true）；
   - `attested` 回答「产生该观察的 producer 是否被独立验证」（默认 **false**，
     只有独立可信边界可以置 true）。
2. **唯一性谓词增加第 4 个合取项**：认证切片内必须存在至少一个
   `attested && witness_ok` 的见证节点。否则输出
   `AbstainUnsupported { detail: "uniqueness_not_certified" }`。
3. 生产环境目前**没有任何 attestation 通道**，因此该门当前**关闭所有 UNIQUE 路径**。
   这是有意为之：把「零假唯一」从 coverage 副作用变成**显式设计约束**。
4. 既有单测语义同步更新（断言「单候选 + 反驳 + 完整覆盖但无认证 ⇒ 弃权」），
   而不是放宽谓词换绿灯。

## 3. 影响（诚实记录）

- **G4 的 UNIQUE 证书在当前采集下将全部消失**：`datasets/G4Certificates/DATASET-CARD.md`
  记录的 file.write 语料「4 UNIQUE + 19 ABSTAIN」变为「0 UNIQUE + 23 ABSTAIN」。
  这不是回归，而是**纠正了一个不可辩护的声明**：那些 UNIQUE 由被动相关性 +
  可用 authority 推出，不具备审计意义。数据卡与论文必须同步改写（见 §5）。
- **coverage 指标下降**：`coverage = UNIQUE / all` 从 0.174 变为 0。论文不得再把
  coverage 当作能力指标；应报告「证据种类门导致的弃权率」。
- **检测能力不受影响**：WAM 六阶段、`UNAUTHORIZED_EFFECT`、phase-2 `Unsafe` 判定
  与 authority 桥（ADR-0042）都不经过该谓词。三层对齐结论不变。
- **诚实边界的改善**：论文可以把「zero false-unique」的论证从
  「by construction（因为没有声明）」升级为「by evidence-kind gate（MAY 不能声明唯一）」，
  后者是可检验、且在被攻击后仍成立的强主张。

## 4. 未来如何合法恢复 UNIQUE（不在本 ADR 范围）

要让唯一性重新可达，必须提供**独立认证的关联见证**，例如：

- 应用层插桩的 dispatch 见证（`trusted_ingest` 只能由权限受限的 ingestion 边界设定，
  绝不接受 JSON 字段——与 `wam/authority_import.rs` 的签名边界同思路）；
- 或受控实验中的 harness attestation（仅用于评测，不得用于产品主张）。

在提供该通道前，`UNIQUE_WITHIN_CERTIFIED_SCOPE` 在生产中应当不可达，这是正确状态。

## 5. Confirmation（保持决策为真的机制）

- 回归测试：`cers/mod.rs::unique_without_any_attested_bridge_is_forbidden`
  （TDD 红灯 → 绿）；`unique_requires_singletons_benign_refuted_complete_coverage_and_attestation`
  （语义已更新，断言只有认证门在阻断）。
- 契约测试：`scripts/tests/test_adr_0044_consistency.py`（钉住 `attested` 维度存在、
  谓词含该合取项、生产无 attestation 通道这一事实）。
- 门禁：`cargo test --lib`（1774 passed）、`scripts/verify.sh`。
- 反回退检查点：若未来有人把 `attested` 从谓词中移除、或让某个构造点无条件写
  `attested: true`，上述测试必须变红。

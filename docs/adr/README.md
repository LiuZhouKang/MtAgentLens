# Architecture Decision Records

MADR-minimal: YAML front matter + Context / Options / Outcome / **Confirmation**.
`Confirmation` is the part that matters — it names the mechanism that keeps the
decision true, because a decision recorded without a guard is a decision that rots.

Only **irreversible or expensive-to-reverse** decisions are recorded here. Records describe decisions in their original context. Their dates and status are not a current implementation checklist; consult `docs/architecture.md` and the confirmation mechanisms. Current capability boundaries are maintained in `docs/capabilities.json`.

## Index

| ADR | Decision |
|---|---|
| [0001](0001-single-verification-entry-point.md) | One verification entry point, with budgets instead of disables |
| [0002](0002-dual-license.md) | Dual `Apache-2.0 OR MIT`, upstream MIT untouched |
| [0003](0003-rust-lints.md) | Enable `dead_code_pub_in_binary` + `unreachable_pub`; reject `unused_crate_dependencies` |
| [0004](0004-ignored-tests-are-tracked-debt.md) | Ignored tests require explicit reasons and a decreasing budget (historical count) |
| [0005](0005-single-schema.md) | 单一 schema：版本脊梁、身份信念、退役因果面（ignored 25→3） |
| [0006](0006-scenario-vocabulary-is-data.md) | 场景词表是数据（TOML + 单一加载器 + 运行时覆盖），不是三份代码副本 |
| [0007](0007-file-mutation-producer.md) | 文件变更生产者并入 `process`（unlinkat/truncate），删除未接线 `fileaccess` |
| [0008](0008-data-egress-defaults.md) | 数据出口安全默认值：无内容导出、出口脱敏、仅回环、库文件 0600 |
| [0009](0009-dependency-audit-gates.md) | 依赖审计门：预算只降不升、缺失工具即失败、npm 只门生产依赖 |
| [0010](0010-network-event-producers.md) | 网络事件生产者：syscall tracepoint、AF_INET 解析、AF_INET6 显式未支持不伪造 |
| [0011](0011-one-match-level.md) | 唯一 MatchLevel：审计后删除 legacy 证据宇宙（无持久化、无消费者），单一分类 + 单定义门 |
| [0012](0012-graph-pattern-templates-inert.md) | 图模式模板：14 个模板全部依赖无生产者类型（matcher 从不命中）；显式声明 + 收缩门 |
| [0013](0013-architecture-consolidation.md) | 架构收口：单一类型真源、纯删除死模块、静默失败可观测（diagnostics/计数器/门） |
| [0014](0014-no-ci-local-gate.md) | 不设 CI：移除未接入的 CI 配置，默认门禁 `scripts/verify.sh`，审计为独立本地命令 |
| [0015](0015-alert-actionability-and-taint-authorization.md) | 只有 `decision=Unsafe` 是可行动告警；TaintedContextUse 需未授权共享 + Observed 置信度；安全分数下的 claim 只作信息信号 |
| [0016](0016-no-event-level-alignment-without-shared-anchor.md) | `event_alignment_available` 保持 false；无共享可核验锚点不得做事件级对齐，时间相近/字符串相似不算证据 |
| [0017](0017-evidence-bounded-attribution.md) | 证据保全、分层身份与授权、偏序归因及独立参考；已授权分阶段实施，验收未全部完成 |
| [0018](0018-agent-protocol-integration.md) | Agent 与协议解耦，复用 agtap 协议能力；保留单一采集和责任分析主链 |
| [0019](0019-universal-agent-catalog.md) | 通用 Agent 目录与读取时祖先解析；提示不是认证，未知保持未知，新增产品只加数据 |
| [0020](0020-multi-strategy-tls-capture.md) | 多策略 TLS 明文捕获：静态 BoringSSL 字节模式 + 偏移 uprobe；已知构建可命中，未知构建显式失败 |
| [0021](0021-unified-observability-snapshot.md) | Superseded：旧观测快照产品契约由 0022 取代；TLS/Agent 能力证据仍有效 |
| [0022](0022-unified-telemetry-and-investigation.md) | 统一 telemetry 与 investigation 平面；L0-L6 移除，OTel 形状 + 证据轴分离 |
| [0023](0023-production-telemetry-runtime.md) | 生产级 telemetry 运行时：增量投影 + ArcSwap 快照、尾部窗口、keyset 分页、压缩、`/metrics`、非回环 fail-closed |
| [0024](0024-http2-grpc-shadow-parsing.md) | HTTP/2/gRPC 被动解析：h2 shadow connection + stream id 配对；只解析事实，不判定协议违规 |
| [0025](0025-wam-cers-research-plane.md) | WAM/CERS：G0 先行、6 阶段见证、有界竞争解释、预注册评测；G0 前 research_preview=unavailable |
| [0026](0026-otlp-interop-export-posture.md) | OTLP 互操作：双 scope、GenAI 三道门、属性注册表、版本化 price book；不伪造兼容 |
| [0028](0028-retire-legacy-observability.md) | 退役 legacy `/api/observability`：字段 parity 映射、显式退役 L0–L6、`/observability` 仅保留 302 |
| [0029](0029-write-locality-single-index-and-ordered-ids.md) | 遥测写入局部性：`actions` 收敛为单一 `(run_id, timestamp_ns)` 索引；新 ID 使用 UUIDv7 |
- [ADR-0027: 单一归因内核 + 在线 provisional / 闭合 closure](0027-attribution-kernel-online-provisional-closure.md) — Proposed；Phase 1/2 双实现重构裁决，未批准前不改主路径。

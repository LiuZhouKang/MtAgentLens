# MtAgentLens 文档

MtAgentLens 在 Linux 上采集 Agent 的 TLS 明文、进程、文件和网络事件，将工具意图与执行事实关联，并提供运行调查与证据查询。

## 使用与开发

| 要做什么 | 从哪里开始 |
|---|---|
| 安装、构建、首次运行 | [项目入门](../README.md#快速开始) |
| 采集、配置、回放和导出 | [Collector 使用指南](../collector/README.md) |
| 检查底层探针 | [eBPF 工具](../bpftools/README.zh-CN.md) |
| 理解系统模块与数据流 | [系统架构](architecture.md) |
| 查看统一观测重构设计 | [Agent Observability 重构 spec](superpowers/specs/2026-11-11-agent-observability-redesign-design.md)、[ADR-0022](adr/0022-unified-telemetry-and-investigation.md)、[生产级 v2 计划](superpowers/plans/2026-11-15-production-observability-v2.md) |
| 查看 2026-11 生产化/协议/研究平面决策 | [ADR-0023 运行时](adr/0023-production-telemetry-runtime.md)、[ADR-0024 HTTP/2](adr/0024-http2-grpc-shadow-parsing.md)、[ADR-0025 WAM/CERS](adr/0025-wam-cers-research-plane.md)、[ADR-0026 OTLP](adr/0026-otlp-interop-export-posture.md)、[ADR-0027 实时归因内核](adr/0027-attribution-kernel-online-provisional-closure.md)、[ADR-0028 legacy 退役](adr/0028-retire-legacy-observability.md) |
| **新会话交接（最新）** | **[2026-11-23 session handoff](verification/2026-11-23-session-handoff.md)** |
| 历史交接 | [2026-11-16 session handoff](verification/2026-11-16-session-handoff.md) |
| 交接边界与 40 轮证据审计 | [2026-11-16 最终边界审计](verification/2026-11-16-final-boundary-audit.md) |
| 查看实时归因深度设计与真实 G1 证据 | [实时归因设计](research/2026-11-15-realtime-attribution-deep-design.md)、[G1 捕获 smoke](research/2026-11-15-g1-capture-smoke.md)、[G1 17 场景 pilot](research/2026-11-15-g1-pilot.md)、[真实 HTTP/2](research/2026-11-15-g1-http2-real.md)、[M2b 证据](verification/2026-11-16-realtime-m2b.md) |
| 查看 2026-11 一手调研 | [OSS 架构](research/2026-11-15-oss-observability-architecture.md)、[采集/规模化](research/2026-11-15-rust-capture-scale.md)、[WAM/CERS SOTA](research/2026-11-15-wam-cers-sota.md)、[语义互操作](research/2026-11-15-agent-semantics-interop.md) |
| 使用会话工作台 | Web `/sessions?run=live`；终端 `mtagentlens top`；字段与配对口径见 [telemetry API 契约](contracts/telemetry-api-v1.md) |
| 查阅领域术语与不可混淆边界 | [术语表](../GLOSSARY.md) |
| 理解判定逻辑 | [评分与判定](design/scoring-engine.md) |
| 开发、测试与发布 | [开发与维护](../scripts/README.md)、[生产部署与运维](operations/deployment.md)、[真实捕获 G2/WAM smoke 手册](operations/real-capture-smoke.md) |
| 开发前端 | [前端说明](../frontend/README.md) |
| 检查安全边界 | [威胁模型与安全报告](security/threat-model.md) |
| 查询能力约束与设计理由 | [能力清单](capabilities.json)、[架构决策](adr/README.md) |
| 查看各 Agent 的可观测边界 | [Agent 可观测性矩阵](research/agent-observability-matrix.md) |

## 数据、实验与论文

| 要做什么 | 从哪里开始 |
|---|---|
| 使用 FuxiBench 场景与标签 | [数据集](../datasets/FuxiBench/README.md)、[数据卡](../datasets/FuxiBench/DATASET-CARD.md) |
| 执行实验场景 | [Benchmark 环境](../env/README.md) |
| 理解评估方法 | [实验方法](evaluation/experimental-design.md) |
| 查看当前结果、图表与原始数据 | [结果总览](evaluation/CURRENT-EVIDENCE.md)、[实验交付](../compare/results/README.md) |
| 重算已交付结果 | [复现手册](evaluation/REPRODUCE.md) |
| 按审稿意见查证据 | [证据索引](evaluation/EVIDENCE-INDEX.md) |
| 准备论文与回复 | [论文工作区](paper/README.md) |
| 查阅论文、比赛和演示原件 | [原始材料](materials/README.md) |

## 文档维护

操作说明随对应模块维护；系统机制以源码和当前契约为依据；实验数值以匹配版本的冻结产物为依据。
结果表与图统一维护在 `compare/results/`，本目录引用其入口。

旧交接、逐轮进度和已替代的实施计划通过 Git 历史追溯，不再作为现行文档保存。
实验导航与历史来源说明见 [实验文档](evaluation/README.md)。

# 0022 — 统一 Telemetry 与 Investigation 平面

## Status

accepted（设计层；实现前以 spec 为准）

## Context

旧 `/api/observability` 把采集能力、Agent 目录、调用摘要和自创 L0–L6 混在同一快照中；Web/TUI 各自拼装，无法支撑模型/Token/工具/时延等产品指标，也容易把“观察到”误写成“已执行/已验证”。同时，DSH 的 Trajectory/Stats/Session Inspector 证明了 turn/step 账本、统计口径和 raw 诊断的产品价值。

## Decision

- 产品面采用 **OTel GenAI 形状的 canonical telemetry**，被动采集身份用 `mtl.*` + provenance；OTLP wire 只在 Required 字段完备时导出 GenAI span，否则用 `io.mtagentlens` scope。
- Session = agent root process 实例；无 root 退化为 run 级，不伪造。
- **MVP 不做 Turn/Step 推断**；只做 request/span 统计。Turn/Step 仅显式边界或 Phase 2 实验验证后出现。
- 三层证据轴分离：run-level S0/S1/S2 profile、record-level source grade、claim-level 四值 stage（多值、无序、需独立见证）。
- L0–L6 从产品删除；matrix 保留，只改 L 编号；Investigation 使用宪章术语，WAM/CERS 当前 NOT_RUN。
- DSH 只做语义/纯函数移植，不引入 Cordis runtime；Agent Prism Phase 2 仅 data adapter。
- 旧 `/api/observability` 删除前必须通过 capture/health/agents/calls/activity/effects/artifact-only 的 parity gate。

## Consequences

- 需要先补 request/response pairing、首内容 token、cache 归一化；未通过前 Stats UI 不得上线。
- 需要新增 telemetry projection 表与 OTLP mapper；旧 snapshot/activity 代码删除。
- 产品不显示 L0–L6，也不声称 OpenInference 兼容或 WAM/CERS 有效。
- 详细契约、API、迁移和验收见 `docs/superpowers/specs/2026-11-11-agent-observability-redesign-design.md`。

## Supersedes

ADR-0021 的 observation snapshot 产品契约部分；其 TLS/Agent 能力描述仍有效。

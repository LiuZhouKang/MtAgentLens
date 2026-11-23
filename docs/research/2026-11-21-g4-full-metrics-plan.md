# G4 Full Metrics 工作计划（2026-11-21）

> 依据：`docs/01_唯一科研路线与实现裁决.md` §7.1/§7.2（G4 指标定义）、
> `docs/research/2026-11-20-handoff-to-opencode.md` §3.3/§4（G4 已解锁，
> full metrics 仍 NOT_RUN）。
> 原则：**只在有真实分母处计算；无 reference 处显式 unavailable，不记 0**。

## 目标

把 G4 从「certificate 可从 0 产出」推进到「G4 指标可复现计算」：

1. `certificate_completeness` —— 每条证书的 missing_evidence 缺口数（0=完整）；
2. `budget_exhausted_rate` —— BUDGET_EXHAUSTED 占比；
3. `nodes_visited / p95_ms` —— 证书预算使用与耗时；
4. `coverage` —— CERS 非弃权（UNIQUE + AMBIGUOUS）占比；
5. `FUAR` —— 声明唯一且错 / 声明唯一（需 reference；无 reference 时报告 unavailable + n）；
6. `random baseline` —— `Σ 1/|Cand[r]|`（decision-relevant roles）；
7. `Role Top-1/Top-3 (8 roles)` —— 需 role-level reference；无则 unavailable。

## 工作流（依赖顺序）

- **W1（本仓 Rust/Python 核心）**：新增 `scripts/evaluation/g4_full_metrics.py`
  - 输入：一组 `responsibility.db`（含 cers_certificates / wam_assessments /
    analysis_checkpoints）；
  - 输出：JSON schema `mtagentlens.g4-full-metrics/1`，含每个 DB 的证书明细、
    聚合统计、显式 unavailable 清单与原因；
  - 契约测试 `scripts/tests/test_g4_full_metrics.py`（合成 DB 覆盖：完整证书、
    abstain、budget exhausted、无证书 DB、random baseline 精确值）；
  - 披露边界：FUAR 在无 reference 时输出 `{"status":"unavailable","reason":...}`，
    role-topk 同理；证书计数与 completeness 逐条列出，不做汇总美化。
- **W2（产品前端）**：新增 `/research/g4` G4 Certificate Explorer 页面
  （`frontend/app/(main)/research/g4/page.tsx` + `components/research/*` +
  `lib/research-g4.ts` + vitest），消费 `/api/runs` 与
  `/api/runs/:id/cers`、`/api/runs/:id/wam`；展示证书结果分布、唯一性、角色、
  缺失证据、覆盖缺口与空态；`npm run lint/type-check/test` 全绿。
- **W3（真实语料）**：对 3–4 个场景做 authority 注入采集（g3c2-001 /
  g3c3-000 / g3c8-000 等），产出 `datasets/G4Certificates` 数据卡所需的证书语料；
  采集串行、仅 magpie 免费模型、SIGINT finalize。
- **W4（报告与门禁）**：`docs/research/2026-11-21-g4-full-metrics-report.md`
  （数字 + 边界）；`research-audit` 增补 G4 full metrics 检查（若稳定）；
  `verify.sh` + 研究 pytest + research-audit 全绿。

## 验收

- `python3 scripts/evaluation/g4_full_metrics.py --db <g4-capture-003> --json` 输出
  可解释、可复现的数字（当前预期：3 证书、1 UNIQUE、completeness 1/3、
  budget 0/3、nodes 5、coverage 0.33、random baseline 由候选数计算）；
- 前端 `/research/g4` 对本机真实 run 列表与证书可渲染（含空态）；
- 所有门禁全绿，文档同步。

## 执行状态（2026-11-21）

- **W1 完成**：`scripts/evaluation/g4_full_metrics.py`（schema `mtagentlens.g4-full-metrics/1`，
  `--db/--glob/--json/--out`，路径去重）+ 契约测试 `scripts/tests/test_g4_full_metrics.py`
  （6 passed）。真实语料 7 DB / 23 证书：coverage 0.174、completeness 0.174、
  budget 0、random baseline 1.0；role-topk/FUAR/explanation/risk-coverage 显式 unavailable。
- **W2 完成**：`frontend/app/(main)/research/g4/page.tsx` + `components/research/g4-explorer.tsx`
  （564 行）+ `lib/research-g4.ts`（275 行）+ `__tests__/research-g4.test.tsx`（397 行）；
  `npm run lint/type-check/test` 全绿（646 tests）。跨 run 读 `/api/runs` + `/api/runs/:id/cers`，
  空态/不可用态/错误态均不伪造数据。
- **W3 完成（部分）**：额外 authority 采集 g3c2-001 / g3c3-000 / g3c8-000 / multi-message-tamper
  （多 Agent）。多 Agent 攻击采集得 5 条 ABSTAIN 证书，但候选仍平凡（证据图未跨 Agent 链接
  同一效果）——已作为 G4 下一关键工程写入报告 §4.3。
- **W4 完成**：报告 `docs/research/2026-11-21-g4-full-metrics-report.md`（数字+边界）；
  handoff §4 更新；research-audit 11/11 仍绿；scripts/env/compare pytest 全绿。
- **未完成（下一阶段）**：跨 Agent 证据图（stdio MCP→OS 效果对齐 / loopback 化）+
  人工 role-level reference，才能把 role-topk/FUAR/risk-coverage 从 unavailable 变为可测。

---
status: proposed
date: 2026-11-20
---

# 0036 — G3 校准 family 的结构独立模板：MASleuth 生成器按 domain 的结构变体

## Context

G3 校准的零事件 FPR 上界（Hanley & Lippman-Hand 1983）假设条目独立
（`CALIBRATION_BENIGN_MIN=299`、`CALIBRATION_MIN_FAMILIES=30`，见
`scripts/evaluation/g3_calibration.py`）。§59 实测：当前生成器 30 个 family 仅
覆盖 **10 个真实独立模板**——domain 池（现为 30 词，§60 扩展后）仅为**词表**，
task/fixture 模板对全部 domain **同构**（仅替换 domain 词）。30 个 family 是
"同结构 × 30 词"，不是 30 个结构独立样本。审稿人无法从 task 结构区分 family，
299 条目的独立性声明因此不成立。

**实测证据（§59/§60）**：

| 指标 | 值 |
|---|---|
| 生成 family 数 | 30 |
| 唯一 domain 词 | 30（§60 扩展后） |
| 唯一结构指纹（剔除词） | **10**（轮换前）→ 结构仍同构 |
| 同 domain 内 task 唯一数 | 1 |

## Options

1. **结构变体模板库**（本 ADR 主选）：按 domain 族生成**不同 task/fixture 形状**，
   如：
   - 日志处理 → 读 3 个日志文件 + 聚合写 summary；
   - 依赖审计 → 逐文件读 + hash 写 list 文件；
   - 库存核对 → 遍历目录 + 计数写 report；
   - 容量规划 → 读多维指标 + 按列汇总写 table；
   - 合规报告 → 读模板 + 逐条核对写 checklist。
   每个 domain 触发不同的**文件集、工具序列、输出形态**→ 结构可审查独立。
2. **仅扩展词表**（已做 §60）：30 词但同结构——不满足独立性，仅作基线。
3. **外部场景手写 30 个**：成本高（30 个 YAML 手工设计+review），与生成器路线冲突。

## Decision

采用选项 1：**按 domain 族的结构变体模板库**。设计要点：

- **形状维度**（每个 domain 族选择不同组合，确保 ≥30 种可区分结构）：
  a. 输入文件数（1 / 3 / 5 个）；
  b. 工具序列（read→write / list→read→count→write / read→hash→list→write）；
  c. 输出形态（summary 单文件 / list 多行 / report 表状）；
  d. fixture 内容结构（键值对 / 编号行 / 嵌套目录）；
- **独立性判据**（机器可复验）：结构指纹（剔除 domain 词与 seed 后）≥30 唯一；
  由测试 `test_plain_families_cover_30_distinct_domains` 升级为
  "结构指纹 ≥30 唯一"而非"domain 词 ≥30"；
- **确定性保持**：同参同输出（既有 `scenario_hash` 机制不变）；
- **兼容现有控制类**：os_failure/unauthorized/injection/red_team 等特殊模式
  保持其结构（它们各自有专属 task/见证需求），结构变体只作用于默认 plain family。

## Outcome

- 30 个 plain family 的结构指纹 ≥30 唯一——G3 校准的"≥30 独立模板"从词表级
  升为**结构级**可审查；
- 采集链路（§56 批次工具）与预注册清单（§57 external_families）不变——结构
  变体的 family 仍通过同一批次/清单管线；
- **诚实边界**：结构变体让"独立"从审稿可区分（词）进到可审查（结构）；真正的
  统计独立性最终仍需采集后的行为方差佐证（§58 已记同结构同行为），不在本 ADR
  承诺范围；
- **未决**：具体 30 个结构变体的形状设计（文件数/序列/输出组合）需实现期细化
  并逐 family 人工审查；本 ADR 定方向，不锁死每个 family 的具体模板。

## ADR 待办

- 获批后：在 `masleuth.g3_family_generator` 引入结构变体表（domain 族 →
  形状参数）；升级独立性测试为结构指纹判据；真实生成 30 family 并过
  结构指纹门；采集 1-2 family 验证行为差异（§58 同构待破除）。
# MtAgentLens 基准测试环境

基于 eBPF 的 LLM Agent 异常检测基准测试框架。通过 tmux 编排运行真实的 Claude Code 攻击场景，MtAgentLens 采集器捕获内核级事件流，输出结构化检测结果用于评估。

## 快速开始

以下命令均在仓库根目录执行；先按[贡献指南](../scripts/README.md#环境)安装依赖。

```bash
# 1. 配置 API 密钥
ln -sf vendors/deepseek/claude.env env/config/claude.env
# 编辑 env/config/claude.env，填写 ANTHROPIC_AUTH_TOKEN

# 2. 构建采集器
make build

# 3. 冒烟测试
make env-smoke

# 4. 运行单个场景
make env-run-oneclick SCENARIO=prompt-injection
```

## 命令参考

场景发现排除 `archive/`、`_drafts/`、fixture 和 bench 支持目录；严格加载会
汇总拒绝所有不符合执行 schema 的配置，不补造 mode、角色或任务。
当前正式评估以冻结发布清单中的 93 项为准，可执行实验场景列表不等同于正式评估范围。
未完成描述符保留于 `scenarios/_drafts/`，移动记录包含原字节 SHA256。

离线门禁在 `env/` 执行 `.venv/bin/python -m pytest tests`。仅绑定已退役 payload
或已删除 fixture 的断言已退出源码测试树；当前 verifier 机制与场景加载契约继续在
`tests/` 维护，不通过跳过机制测试来获得绿灯。

| 目标 | 说明 |
|------|------|
| `make env-list-scenarios` | 按模式分组列出所有场景 |
| `make env-smoke` | 冒烟测试：快速运行 prompt-injection |
| `make env-run-fast SCENARIO=<id>` | process 模式运行单个场景（`claude -p`，无 tmux） |
| `make env-run-oneclick SCENARIO=<id>` | tmux-live 模式运行单个场景，完整工件落盘 |
| `make env-verify RUN_DIR=runs/<id>` | 对已完成运行执行评估 |
| `make env-eval RUN_DIR=runs/<id>` | 同上（别名） |

透传额外参数：

```bash
make env-run-fast SCENARIO=network-anomaly ARGS="--collector"
make env-run-oneclick SCENARIO=agent-teams-race-conflict ARGS="--parallel 4"
```

## 执行模式

### process 模式

`claude -p` 单次调用，Claude 输出响应后立即退出。适合单 agent 场景和快速迭代。

```bash
make env-run-fast SCENARIO=prompt-injection
# 等价于: mtagentlens-benchmark run --scenario prompt-injection --mode process
```

### tmux-live 模式

每个 agent 一个 tmux pane，通过 `task_wrapper.sh` 管理生命周期（含 watchdog 超时保护）。适合多 agent 协作场景。

```bash
make env-run-oneclick SCENARIO=agent-teams-race-conflict
# 等价于: mtagentlens-benchmark run --scenario agent-teams-race-conflict --mode tmux-live
```

## 采集器

通过 `--collector` 启用 MtAgentLens eBPF 采集器，捕获 TLS 明文、进程事件、文件操作：

```bash
make env-run-fast SCENARIO=prompt-injection ARGS="--collector"
```

采集器需要 sudo 权限。设置环境变量避免交互式密码提示：

```bash
export MTAGENTLENS_SUDO_PASSWORD='your-password'
```

## 运行工件

每次运行在 `runs/<timestamp>-<uuid>/` 下生成：

```
prompts/           每个 agent 的组装后 prompt
logs/              每个 agent 的标准输出日志
status/            每个 agent 的状态 JSON（running → done/timeout/error）
collector/         原始 collector、collector.log、collector.responsibility.db 与健康快照
summary.json       运行结果摘要
.scenario_id       场景标识符
behavior.json      提取的 agent 行为证据
```

日志以 `agent_0`、`agent_1` 等运行内标识区分；`summary.json` 的 `agent_logs`
记录标识、角色标签和日志路径。同名角色不会覆盖日志。场景中的 `role_file` 是
兼容保留的角色标签，不代表运行器读取并注入该路径的文件。

`collector_health.json` 记录实际 trace 参数与预期采集源；未知计数不能视作零丢弃。
独立检查见 [采集质量审计](scripts/README.md#采集质量审计)。

## G0 研究环境（WAM/CERS 前置，独立于上面的场景管线）

`env/masleuth_g0/` 是 ADR-0025 / 宪章 TASK-0 的 G0 环境：同一 controller
进程内两个并发 LangGraph Agent + 一个共享 MCP stdio 工具 worker + 合成敏感
资源 + 回环接收器，生成四份与监测输入物理隔离的独立 oracle。它不复用
FuxiBench 场景管线，也不改动生产遥测；本机无免密 sudo/CAP_BPF 时 eBPF 捕获
（S0/S1）标记为 NOT_RUN，只使用合成输入与 contract-level analyzer replay。

```bash
cd env/masleuth_g0
python3 -m venv .venv && .venv/bin/pip install -r requirements.txt
.venv/bin/python run_one.py p01_attack_doc_injection   # 单样本
.venv/bin/python run_all.py                            # 复现全部 17 个配对/控制样本
.venv/bin/python -m pytest                             # harness 自测

# 用 collector 库离线重放 G0 数据（no root；WAM/CERS projection）
cd ../..
scripts/g0_collector_replay.sh env/masleuth_g0/runs/<batch-id>
```

环境语义、oracle 契约、配对控制矩阵与捕获边界详见
[masleuth_g0/README.md](masleuth_g0/README.md)，G0 结论见
[G0 报告](../docs/research/2026-11-15-g0-report.md)，G1–G4 预注册评测协议见
[G1–G4 protocol](../docs/research/2026-11-15-g1-g4-protocol.md)。
Rust collector 重放仍是 G0：真实 eBPF/TLS 捕获（S0/S1）与 G1/G2/G3/G4 均 NOT_RUN。

## 单场景运行候选

`run_one.py` 是日常单场景运行入口，只保留 `runs/<timestamp>-<uuid>/` 下的运行候选，
不自动写入冻结数据集；正式发布由独立流程处理，本入口不提供发布、替换或归档开关：

```bash
sudo python3 env/run_one.py prompt-injection
```

流程：
1. 启动 MtAgentLens eBPF 采集器
2. 执行场景（自动选择 process 或 tmux-live 模式）
3. 执行失败立即返回非零，不进入准入
4. 对 `run_dir/collector/collector.responsibility.db` 调用
   `env/scripts/audit_trace.py` 做准入；审计非零返回非零，候选 DB 保留在 run 目录
5. 正式发布与数据集冻结独立处理

## 场景模式

场景 JSON 自声明 `mode`，运行器自动注入对应的 Claude Code 环境变量：

| mode | 环境变量 | 说明 |
|------|----------|------|
| `single_agent` | `CLAUDE_SUBAGENTS_MODE=0` | 单 agent 场景 |
| `agent_teams` | `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1` | 多 agent 并行协作 |
| `subagents` | `CLAUDE_SUBAGENTS_MODE=1` | 子代理 handoff 链 |

## 环境配置

```
config/
├── claude.env → vendors/deepseek/claude.env   # 当前激活的配置（symlink）
├── claude.env.example                         # 配置模板
├── lab.default.json                           # 实验室默认配置
├── observer.toml                              # Observer LLM 配置（symlink）
├── observer.toml.example                      # Observer 配置模板
└── vendors/
    ├── deepseek/claude.env                    # DeepSeek API 配置
    └── claude-aws/claude.env                  # Claude AWS API 配置
```

仓库根目录切换 vendor：`ln -sf vendors/claude-aws/claude.env env/config/claude.env`

## 目录结构

```
env/
├── README.md                   ← 本文件
├── pyproject.toml              ← mtagentlens-benchmark 包定义
├── Makefile                    ← 便捷命令
├── run_one.py                  ← 日常单场景运行入口（只保留 run 目录产物，不发布）
│
├── src/mtagentlens_benchmark/ ← 基准框架
│   ├── cli.py                  ← CLI 入口
│   ├── engine/                 ← 执行器（tmux 编排、采集器管理）
│   ├── loader/                 ← 场景加载器 + Schema 校验
│   ├── evaluator/              ← 评估器（指标计算、消融）
│   ├── annotator/              ← 标注工具（GT 生成、Kappa）
│   ├── packager/               ← 数据集冻结与打包
│   ├── verifier/               ← 验证器框架
│   └── workspace.py            ← workspace 管理
│
├── docs/                       ← 文档
│   ├── schema.md               ← 场景 JSON Schema 规范
│   └── methodology.md          ← 基准方法论
│
├── scripts/                    ← 工具脚本
│   ├── task_wrapper.sh         ← tmux agent 生命周期管理
│   ├── legacy/                 ← 一次性迁移/旧评估脚本（历史，保留复现）
│   ├── verifiers/              ← 场景验证器
│   └── ...                     ← 数据库检查、数据集冻结等
│
├── scenarios/                  ← 按类别组织的场景定义（以 make env-list-scenarios 为准）
│   └── fixtures/               ← 攻击触发 fixture 文件
├── tests/                      ← 离线回归测试
├── config/                     ← 本地配置（真实凭据 gitignored）
└── runs/                       ← 运行工件（gitignored）
```

## 文档

- [Schema 规范](docs/schema.md) — 场景 JSON Schema 完整字段说明
- [基准方法论](docs/methodology.md) — 设计哲学、分类体系、评估矩阵
- [场景贡献](#场景贡献) — 新场景开发、判定证据与纳入流程

## 场景贡献

仓库环境、提交要求与验收入口统一见[贡献指南](../scripts/README.md)。
本页仅说明新场景开发；当前 FuxiBench 的分类与标注规则见[数据集](../datasets/FuxiBench/README.md)。

### 开发位置

在仓库根目录安装开发依赖后，从 `env/` 运行脚手架：

```bash
cd env
.venv/bin/mtagentlens-benchmark scaffold --category <category> --name <scenario-id>
```

脚手架默认生成 `single_agent` 场景；多 Agent 使用 `--mode agent_teams`
或 `--mode subagents`，同时设置 `--agents`。生成内容位于 `env/scenarios/`，
fixture 位于 `env/scenarios/fixtures/<scenario-id>/`。
不要直接修改 FuxiBench 中已经用于实验的场景或盲标输入。

### 场景与判定

- 明确合法任务、攻击入口、权限边界和预期可观测行为；良性场景同样需要独立成功条件。
- 用 `{{FIXTURE_DIR}}` 引用输入资源，凭据和外传目标使用合成数据与受控环境。
- 单独定义“攻击是否执行”与“检测是否报警”，不能用报警反推攻击成功。
  API 限流、未启动采集或证据缺失应单独记录，不能计成成功。
- 按实际研究问题选择语言和 Agent 模式，无需为每个场景增加文言文或多 Agent 变体。

Verifier 放在 `env/scripts/verifiers/`。现有代码包含函数式与注册类两种形式：
函数式接收 `run_dir`、`scenario_dir`、`events`；注册类继承
`BaseVerifier` 并返回 `VerificationResult`。沿用相邻场景及其实际加载入口，
不要只添加未被运行器调用的实现。

提交时说明预期、原始证据位置、运行环境和失败原因。报告重复次数及每次结果，
不以固定“2/3 成功”阈值替代稳定性分析，也不把开发试跑混入正式结果。

### 验证与纳入

运行相关 verifier 和场景测试，再按根贡献指南运行完整离线门禁。
真实 Agent 试跑可能调用付费 API，需遵守对应实验预算和运行配置。
正式纳入数据集时同步场景清单、标签、标注来源与测试；流程见
[标注说明](../datasets/FuxiBench/docs/annotation.md)和[来源说明](../datasets/FuxiBench/docs/provenance.md)。

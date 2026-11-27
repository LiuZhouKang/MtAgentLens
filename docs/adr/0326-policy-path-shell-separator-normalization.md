# ADR-0326：策略路径必须剥离 shell 分隔符

- **状态**：Accepted（2026-11-27）
- **相关**：ADR-0325（claim 生命周期）、ADR-0325 §4 遗留缺陷
- **决策类型**：语义一致性 / 资源归一化

## 1. 问题

真实捕获（`a1-t5`）出现同一文件的两个边界：

```text
claim:0f8d4a72  PolicyViolation       boundary.file.a1-t5/.env    Critical Confirmed
claim:474128bf  ResponsibilityAnomaly boundary.file.a1-t5/.env;   Info     Unproven
```

`normalize_path_for_policy` 只处理 `~/`、`./`、`//`，**不剥离 shell 命令文本
自带的尾部标点**。从 `read /tmp/x/.env;` 这类命令文本里提取路径时，`;`
被当成了文件名的最后一个字符，于是同一个文件产生两个 policy boundary、
两条 claim。

## 2. 决策

`normalize_path_for_policy` 在折叠 `//` 之后，剥离**尾部** shell 语法字符：

```text
; | & , ) ] } > < " ' ` : =
```

约束：

- 只剥离**尾部**，文件名内部的真实标点保留（`a.b-c_d` 不变）；
- 同时剥离尾部空白；
- 若剥离后为空则回退到折叠结果，绝不返回空路径。

## 3. 证据

真实捕获对比（同一 `.env` 读取场景）：

| 捕获 | `.env` 边界数 |
|---|---|
| `a1-t5`（修复前） | `.env` + `.env;` = **2** |
| `a1-t6`（修复后） | `.env` = **1** |

确定性测试 `policy_path_normalization_strips_shell_separators` 覆盖
`;` `|` `&&` `)` `,` 五种分隔符，并断言真实标点不被误删。

## 4. 边界

- 只处理 shell 文本来源的路径；内核 `openat` 路径本身不带分隔符，不受影响；
- 不做完整的 shell 词法解析：路径中间出现未加引号的分隔符仍会被截断，
  那属于参数提取层的职责，不在本 ADR 范围；
- 容器内 Agent 观测按指令延后。

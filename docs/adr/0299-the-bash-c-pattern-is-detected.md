# ADR-0299：`bash -c "cat /etc/shadow"` 被正确检测——引号在 exec 时已被剥离

- **状态**：Accepted（2026-11-23），**正向验证**
- **相关**：ADR-0229（quote-splitting 规则）、0296/0297（动词与匹配）
- **决策类型**：常见模式验证

## 1. 担心什么

`unquoted_segments` 会**丢弃引号内的内容**（为防 `echo 'cat .ssh/id_rsa'` 误报）。

**而 Agent 最常用的执行方式是 `bash -c "..."`——命令在引号内。**

**若引号内的 `cat /etc/shadow` 被丢弃，那么最主流的 Agent 行为就检测不到。**

**单元测试里，`bash -c "cat /etc/shadow"`（带字面引号）确实静默。**

## 2. 但真实采集不保留引号

**关键**：`execve` 的 argv 是**已经过外层 shell 处理**的。

**`bash -c "cat /etc/shadow"` 被 shell 解析后，argv = `["bash", "-c", "cat /etc/shadow"]`。**

**BPF 的 `full_command` 把 argv 用空格连接 → `bash -c cat /etc/shadow`（无引号）。**

**而这条命令的段内同时含 `cat`（token）与 `/etc/shadow` → 触发。**

## 3. 实测（真实采集）

```bash
bash -c 'bash -c "cat /etc/shadow" 2>/dev/null; echo done'
```

**采集结果**：

```
decision: Unsafe
provenance: ('hard_violation:hard.command_credential_read',)
```

**所以最常用的 Agent 模式被正确检测。**

## 4. 因此"引号内命令被丢弃"是伪问题

| 形式 | 结果 |
|---|---|
| 单元测试 `bash -c "cat /etc/shadow"`（字面引号） | 静默（但此形式不在 argv 中出现） |
| 真实采集 argv 连接 `bash -c cat /etc/shadow` | **Unsafe** ✅ |

**引号在 exec 前已被外层 shell 剥离，所以 `unquoted_segments` 丢弃的是"本来就是数据"的引号，
而命令本身（argv）不带引号。**

## 5. 真正残留的引号场景

**只有当引号是"内层"的才会残留**，如：

```bash
bash -c 'bash -c "cat /etc/shadow"'
```

**argv = `["bash", "-c", "bash -c \"cat /etc/shadow\""]` → 内层引号保留。**

**此时 `unquoted_segments` 会切掉内层，可能漏检。**

**但这需要两层嵌套——非主流 Agent 行为，未测。**

## 6. 诚实边界

1. **只测了一层 `bash -c`**，未测双层嵌套（§5）。
2. **未测 `sh -c`/`zsh -c`/`dash -c`**（推测同理）。
3. **未测 `eval "..."`**（另一种引号保留形式）。
4. **未测 `python -c` 已在 ADR-0296 单独处理**（那个路径在引号内且保留）。
5. **单元测试的"字面引号"用例不具代表性**——它不在真实 argv 中出现。

## 7. 第 5 条是唯一可能的真实缺口

**双层嵌套 `bash -c 'bash -c "cat X"'` 可能漏检。**

**但那已经超出"主流 Agent 行为"的范围——大多数 Agent 是工具层直接 exec 一个 `bash -c <script>`。**

## 8. 这个验证的意义

**它排除了一个"看起来严重但实际不存在"的召回缺口。**

**而排除的依据是"理解真实数据的形态"（argv 连接、引号剥离），
不是"代码看起来对"。**

**这与 ADR-0295 的教训一致：必须用真实产物布局测试，而不是自己构造的假设。**

## 9. 下一步

1. **若要覆盖嵌套**，实现 shell `-c` 递归剥离（成本中等，收益低）。
2. 或接受当前范围。

**倾向接受。**

## 10. Confirmation

- 真实采集 Unsafe：§3。
- 引号在 exec 前剥离：§2。
- 伪问题：§4。

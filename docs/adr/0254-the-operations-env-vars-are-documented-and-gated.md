# ADR-0254：运维环境变量被文档化，并由门禁保证名字真实

- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0249（`MTAGENTLENS_RAW_EVENT_LOG` 只写在 ADR 里）
- **决策类型**：可运维性 + 门禁

## 1. 问题

ADR-0249 新增了 `MTAGENTLENS_RAW_EVENT_LOG`（诊断 tee）。

**它只在那个 ADR 里被提到。**

**运维人员排查"探针是否发出过某事件"时，没有任何入口能发现这个能力。**

**而这不是孤例**：采集器读 **92** 个环境变量，`docs/architecture.md` 只提了 1 个
（`MTAGENTLENS_BIND`）。

## 2. 做法：只文档化"部署必须知道"的那一组

**92 个全列不现实**，且大多数是内部调优。

新增 `### 运维环境变量` 一节，列 10 个，每个注明作用与 ADR：

| 变量 | 作用 |
|---|---|
| `MTAGENTLENS_BIND` | Web 监听地址 |
| `MTAGENTLENS_AGENT_COMMS` / `_EXE` / `_CGROUP` | Agent 判定（三层） |
| `MTAGENTLENS_EXTRA_SIDE_EFFECT_TOOLS` / `_FILE_MUTATING_TOOLS` | 部署时声明工具名（ADR-0185） |
| `MTAGENTLENS_IGNORE_FILE_COMM_PREFIXES` | 忽略某些 comm 的文件事件（ADR-0200/0202） |
| `MTAGENTLENS_AUTHORITY_KEY` / `_KEY_ID` | WAM 的 HMAC 密钥 |
| `MTAGENTLENS_AUTH_TOKEN` | Web API Bearer token |
| **`MTAGENTLENS_RAW_EVENT_LOG`** | **诊断 tee** |

**并写明诊断 tee 的代价**：一次 100 秒采集约 150 万行，**只在诊断时启用**。

## 3. 门禁：文档化的名字必须在代码里存在

`scripts/tests/test_env_vars_documented.py`：

1. 提取 `### 运维环境变量` 一节里的所有 `MTAGENTLENS_*`/`MTL_*`；
2. 提取 `collector/src/**/*.rs` 里所有被读的变量名；
3. **断言前者是后者的子集**。

**反证有效**：把表格里的名字改成 `MTAGENTLENS_TOTALLY_FAKE_VAR`，门禁立刻失败：

```
AssertionError: documented but never read by the collector: ['MTAGENTLENS_TOTALLY_FAKE_VAR']
```

**所以"文档说可以设 X"现在有保证。**

## 4. 为什么这个门禁值得

**环境变量是运维与代码之间最脆弱的契约**：

- 改名 → 运维设了一个被忽略的变量，**无任何报错**；
- 删除 → 同上；
- 新增 → 运维不知道。

**前两种现在会被门禁捕获。第三种仍需人工记得更新文档。**

## 5. 诚实边界

1. **只覆盖 10/92 个变量**——其余 82 个未文档化。
2. **未检查反向**（代码有但文档没有）——那是 82 个，不现实。
3. **未验证 `MTAGENTLENS_AUTH_TOKEN` 的真实语义**（可能是别的名字）。
4. **表格里的 ADR 编号未由门禁校验**。
5. **未测 tee 在长采集下的实际磁盘占用**（150 万行是单次观察）。

## 6. 第 1 条是有意的取舍

**列全部 92 个会让文档失去可读性，而大多数变量对部署无意义。**

**但"哪些该文档化"没有客观标准**——我按"部署时必须知道"判断。

**未验证这个判断。**

## 7. 下一步

1. 若发现某个变量在生产事故中被误用，加入此表；
2. 考虑让门禁也校验表格里的 ADR 编号存在（ADR-0211 已有类似机制）。

**第 1 条是经验驱动的，无法预先穷举。**

## 8. Confirmation

- 92 vs 1 的落差：§1。
- 门禁反证：§3。
- 三种失效模式：§4。

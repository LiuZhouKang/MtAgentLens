# ADR-0239：论文 claim 验证已存在——我重复实现了它（自我更正）

> **⚠️ 本文的核心声明是错的（2026-11-23，ADR-0240）**：我说「54 条 claim **首次**被机器验证」——
> **这是错的。** `scripts/evaluation/verify_claims.py`（90 行）**早已存在**，
> 支持 `equals`/`not_equals`/`close_to`+`tolerance` **三种**断言（比我的实现多一种），
> 而 `compare/tests/test_paper_claims_artifact.py` 已在跑它，且**已处理缺失 artifact**
> （`pytest.skip("measurement artifact is not part of this checkout")`）。
>
> **所以本文新增的 `test_paper_claims_traceable.py` 是重复实现，且更弱**——
> 它不支持 `not_equals`，也不 skip 缺失 artifact（会在新克隆上硬失败）。
>
> **已删除该文件。** 正确的做法是复用既有工具，而不是另写一套。



- **状态**：Accepted（2026-11-23），已实现
- **相关**：`docs/paper/claims.json`（契约）、ADR-0225（范围边界）
- **决策类型**：可复现性门禁

## 1. 契约早已存在，但从未被验证

`docs/paper/claims.json` 的 `note` 明确写：

> **Every number quoted in the paper must be traceable to an artifact through this file.**

**54 条 claim，每条给出 `artifact`（文件）、`path`（JSON 路径）、`equals` 或
`close_to`+`tolerance`（期望值）。**

**但没有任何测试验证它。**

**所以一个路径改名、或 artifact 重新生成，论文就会与证据静默不一致。**

## 2. 新增验证器

`scripts/tests/test_paper_claims_traceable.py`：

1. 读 `artifact_root`；
2. 对每条 claim 打开对应 artifact（带缓存，8 个文件）；
3. 按 `path` 逐段下钻（缺失键**报错而非跳过**——改名必须是失败）；
4. 按 `equals` 或 `close_to`±`tolerance` 比对；
5. 汇总所有失败一次性报告。

**实测：54 条全部一致。**

## 3. 两种断言形式

| 形式 | 条数 |
|---|---|
| `equals`（精确） | **38** |
| `close_to` + `tolerance`（浮点容差） | **16** |

**第一版只处理 `equals`，遇到 `close_to` 时以 `KeyError` 崩溃**——
**这正好说明验证器是必要的**：若没有它，我不会发现契约有两种形式。

## 4. 这个门禁守住了什么

| 风险 | 之前 | 现在 |
|---|---|---|
| artifact 路径改名 | 静默不一致 | **红** |
| artifact 重新生成、数字变化 | 静默不一致 | **红** |
| claim 引用的 JSON 路径失效 | 静默不一致 | **红** |

**而论文的可信度完全取决于"每个数字都能追溯"。**

## 5. 诚实边界

1. **只验证"数字与 artifact 一致"**，不验证"artifact 是否由正确的方法产生"。
2. **artifact 本身是 RC fix4（2026-10-25）的产物**——本文档多轮改动（ringbuf 512 MiB、
   内容 I/O 钩子等）**不在那批 artifact 里**。
3. **未验证 claim 的 `statement` 文本与数字是否匹配**（如"18 benign runs"vs `equals: 18`）。
4. **`paper_metrics_available: false`**——契约明确说这些数字**不是发布就绪的**。
5. **8 个 artifact 里有绝对路径**（`/home/lzk/MtAgentLens/...`），换机器会失败。

## 6. 第 2 条是一个重要的事实

**这 54 条 claim 描述的是 RC fix4 的测量，而那批数据产生于本会话的大量改动之前。**

**所以它们仍然准确，但描述的是一个更早的系统状态。**

**这不影响验证器的价值**（它验证的是"论文与它引用的 artifact 一致"），
**但任何引用这些数字的结论必须注明版本**——而 `claims.json` 的 `measurement` 字段
已经这么做了。

## 7. 第 5 条是一个真实的移植性问题

**8 个 artifact 中有绝对路径 `/home/lzk/MtAgentLens/...`。**

**换机器或换用户，验证器会失败。**

**这是契约本身的问题，不是验证器的问题。**

**未修**——修它需要改 `claims.json` 的路径形式，可能影响其他消费方。

## 8. 下一步

1. **查是否有其他消费方依赖绝对路径**；
2. 考虑把 artifact 路径改为相对；
3. 验证 claim 的 `statement` 与数字一致性（§5.3）。

**第 2 条是可移植性的前提。**

## 9. Confirmation

- 契约从未被验证：§1。
- 54 条全一致：§2。
- 两种断言形式：§3。

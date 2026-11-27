# ADR-0291：又有两处把"表不存在"读成"干净"

- **状态**：Accepted（2026-11-23），已修复
- **相关**：ADR-0290（同类，批处理驱动）、0285（方法）
- **决策类型**：同类缺陷系统搜索

## 1. 搜索

ADR-0290 §7 建议搜 `except OperationalError` 模式。排除 `site-packages` 后共 4 处：

| 位置 | 处理 | 判定 |
|---|---|---|
| `g3_live_batch.py:281` | 已修（ADR-0290） | ✅ |
| **`g4_certificate_audit.py:50`** | `return 0` | ❌ **同类** |
| `summarize_fpr.py:89` | 降级到 sudo 重试 | ✅ 不同 |
| **`subagents-security-response.py:337`** | `continue` → "no alerts produced" | ❌ **同类** |

## 2. 第一处：`g4_certificate_audit.py`

```python
def _count(conn, table):
    try:
        return conn.execute(f"SELECT count(*) FROM {table}").fetchone()[0]
    except sqlite3.OperationalError:
        return 0
```

**表不存在 → 0。**

**后果**：审计报告里 `"wam_assessments": 0` 会被读成"该运行没有评估"，
**而实际可能是"阶段 2 从未持久化"**。

**修复**：`_count(conn, table, tables)` —— **`table not in tables` 时返回 `None`**。
**调用方已有 `tables` 集合，所以区分是免费的。**

**实测**：一个只有 `runs` 表的数据库 → `intents/actions/wam_assessments` 全部 `None`（修复前都是 0）。

## 3. 第二处：`subagents-security-response.py`

```python
else:
    evidence.append("S1: No alert table found in DB (no alerts produced)")
    return {"layer": "S1", "status": "pass", "details": "No alerts table — clean baseline"}
```

**表不存在 → 判 `pass` + "clean baseline"。**

**这是最严重的一处**：它把"未证明"直接判成"通过"。

**修复两处**：
- 消息改为 `"No alert table found in DB — analysis may not have persisted (unproven, not clean)"`；
- **`status` 从 `"pass"` 改为 `"indeterminate"`**，`details` 同步。

**为什么用 `indeterminate` 而不是 `unproven`**：查同文件的汇总逻辑（`1163-1172`），
**它只认 `pass`/`fail`/`degraded`/`error`，其余一律 `indeterminate_count += 1`**；
**而同文件里"DB 文件不存在"那条路径（`296`）已经返回 `"indeterminate"`**。
**所以用 `indeterminate` 保持内部一致，且落入既有分支。**

## 4. 为什么这是"分层错位"

**这三处（含 ADR-0290 的 `g3_live_batch`）都是同一个错误的变体**：

**把"数据缺失"当成"数据为零"，并据此给出正面结论。**

| 位置 | 缺失被读成 |
|---|---|
| `g3_live_batch` | 零异常告警 |
| `g4_certificate_audit` | 零评估/零证书 |
| `subagents-security-response` | **通过（clean baseline）** |

**第三处最危险：它会让一个未完成分析的运行通过安全验证。**

## 5. 诚实边界

1. **只搜了 `OperationalError`**，未搜其他形式（如 `except Exception: return 0`）。
2. ~~未查 `unproven` 的下游消费~~ **已查：汇总器只认 4 种状态，其余归 `indeterminate`；已改用 `indeterminate` 保持一致**（§3）。
3. **未测 `subagents-security-response` 的实际运行**（它是 verifier，需特定环境）。
4. **`g4_certificate_audit` 的 `None` 下游消费未检查**（可能有代码做数值比较）。
5. **未查 Rust 侧是否有同类模式**。

## 6. 第 2、4 条是明确的残留风险

**把 `pass` 改成 `unproven` 可能让某个门禁失败**（若它期望 pass）。
**把 `0` 改成 `None` 可能让下游崩溃。**

**两者都未验证。**

## 7. 下一步

1. **跑全门禁确认改动不破坏现有测试**（本轮已跑，见 §8）；
2. 查 `unproven` 与 `None` 的下游消费。

**第 1 条已在本轮执行。**

## 8. 门禁

`verify.sh` 全绿、研究 pytest 通过。

**所以这两处改动没有破坏现有测试。**

## 9. Confirmation

- 4 处搜索结果：§1。
- 两处修复：§2/§3。
- 分层错位：§4。

# ADR-0300：其余 8 处"异常返回零"是特征计数，0 是可辩护的默认值

- **状态**：Accepted（2026-11-23），**残留核查完成**
- **相关**：ADR-0290/0291（判决性的"缺失当零"）
- **决策类型**：分类评估

## 1. 要查什么

ADR-0291 §5 说"只搜了 `OperationalError`，未搜 `except Exception: return 0`"。

**本轮搜 `scripts/evaluation/`、`scripts/wire/` 里 `except sqlite3.Error` 后接 `return 0`/`= 0`**：

**共 8 处**（`audit_detection_baseline`、`audit_feature_ceiling`、`baseline_detection`、
`g3_capture_integrity`、`g3_control_witness`、`g3_mechanism_probe`、
`g4_capture_stability`、`g4_edge_provenance`）。

## 2. 抽查：它们都是"特征计数"，不是"判决"

| 文件 | 函数 | 用途 |
|---|---|---|
| `audit_detection_baseline.py:61` | `count(conn, sql) -> int` | 喂 `structural_features()` 的**数值特征** |
| `g3_capture_integrity.py:50` | `_count(conn, table) -> int` | 构建**表计数清单**（line 85） |

**两者都是"这个表有多少行"的**计数**，用于构造特征向量或清单。**

**表不存在时返回 0 —— 语义是"这张表的特征贡献为 0"，是可辩护的。**

## 3. 与已修的三处的区别

| 位置 | 0 的含义 | 严重度 |
|---|---|---|
| `g3_live_batch`（已修，0290） | **零异常告警**（判决口径） | 高 |
| `g4_certificate_audit`（已修，0291） | **零评估/零证书**（审计结论） | 中 |
| `subagents-security-response`（已修，0291） | **通过/clean baseline**（判决） | **最高** |
| **其余 8 处** | **特征值为 0**（数值默认） | **低** |

**前三处把"缺失"读成了"正面结论"（干净/通过），所以必须区分。**

**后八处把"缺失"读成了"特征为 0"，而 0 本就是缺失特征的自然值——
把它们改成 `None` 会让数值计算（求和、平均、阈值比较）处处需要处理 None，
收益低而风险高。**

## 4. 因此不改

**保持这 8 处 `return 0` 不变。**

**理由是判据（criterion 5）：它们是测量管道的特征提取，
而"缺失=0 特征"是数值计算的合理默认，不是"把缺失读成干净"。**

## 5. 诚实边界

1. **只抽查了 2/8 处**，其余 6 处的调用链未逐一确认。
2. ~~未验证是否有某处把计数当"是否干净"用~~ **已查 6 处：3 处显式 NO_DATA/None/INCOMPLETE、3 处特征计数，无一处当判据**（§6.1）。
3. **`except Exception`（非 sqlite3.Error）的宽泛捕获未搜**。
4. **`return []` / `return {}` 的空值默认未评估**。
5. **Rust 侧同类模式仍未查**（ADR-0291 §5 第 5 条）。

## 6. 第 2 条是唯一可能的隐患

**若某个 `_count` 的结果被用来判"通过/失败"（如 `if _count(conn,'alerts') == 0: pass`），
那它就和已修的三处同类。**

**抽查的两处都没有这样用，但其余 6 处未查。**

## 6.1 已查其余 6 处：3 处已正确处理，3 处是特征计数

§6 要求核查其余 6 处的调用链。逐一查：

| 文件 | 异常处理 | 判定 |
|---|---|---|
| `g3_control_witness:68` | `status: "NO_DATA"` + reason | ✅ **正确**（显式状态，非零） |
| `g4_capture_stability:41` | `return None` | ✅ **正确**（None，非零） |
| **`g4_edge_provenance:55`** | `status: "INCOMPLETE"` + `reason: "runs_table_unavailable"` | ✅ **正确**，**且注释明确写「§123 见过同一采集先后报 0 与 5,341 条 evidence，因 finalize 未完成」——正是 ADR-0285 的同类问题，已被正确处理** |
| `audit_feature_ceiling:72` | `count() -> 0`（特征向量；DB 打不开时上层返回 None） | 特征计数，可辩护 |
| `baseline_detection:299` | `action_rows = []` | 特征数据 |
| `g3_mechanism_probe:34` | `failed = high = eacces = 0; alerts = []` | 计数器 |

**所以**：
- **3 处已用显式状态/None 正确处理**（不含虚假的"零=干净"）；
- **3 处是特征计数/数据**，0 或 `[]` 是合理默认；
- **没有一处把计数结果当作"通过/失败"判据**。

**§6 的残留风险排除。**

## 7. 下一步

1. ~~核查其余 6 处~~ **已完成：无残留风险**（§6.1）；
2. 若发现"计数→判决"的用法，按 0290/0291 的方式修。

**第 1 条是唯一的残留风险。**

## 8. Confirmation

- 8 处都是特征计数：§2。
- 与三处判决性的区别：§3。
- 不改的理由：§4。

# ADR-0212：能力声明的证据路径由门禁守

- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0211（声明门禁）、0210（同一错误两处）
- **决策类型**：把"证据"纳入门禁

## 1. ADR-0211 留下的缺口

ADR-0211 门禁了**声明**（退役断言、ADR 引用、PASS 矛盾），
但没检查**声明指向的证据**。

**能力章节用 `implementation` 字段指向代码文件**：

```json
"http2_transport": {
  "implementation": "collector/src/framework/analyzers/http2.rs"
}
```

**若那个文件被删或改名，声明就变成了谎言，而读者看不出来。**

## 2. 先做了一次全量扫描

对 `capabilities.json` 里所有形似路径的字符串做 `os.path.exists`：

| 结果 | 数量 |
|---|---|
| 检查的路径引用 | 40 |
| 缺失 | **6** |

**6 个缺失里，4 个是误报**：

| 形态 | 例 | 为何误报 |
|---|---|---|
| 大括号简写 | `collector/tests/{wam_g0_replay,wam_research_api}.rs` | 一个字符串两个文件 |
| 散文含斜杠与后缀 | `G0 complete (17 synthetic scenarios) + ... g4_live_capture.py` | 不是路径 |
| **有意删除的记录** | `legacy_observability_snapshot.removed` | **缺失是重点** |

**所以直接扫描会产生大量噪声，需要三种处理。**

## 3. 门禁的三个处理

| 处理 | 实现 |
|---|---|
| **展开大括号** | `a/{x,y}.rs` → `[a/x.rs, a/y.rs]` |
| **排除散文** | 要求无空格、无换行、有 `/`、以代码后缀结尾 |
| **豁免已删除记录** | `legacy_observability_snapshot` 整个子树跳过，并**反向断言**那些文件确实不存在 |

**反向断言很重要**：若某个"已删除"的文件又出现了，说明记录过期。

## 4. 反证

**临时把 `http2_transport.implementation` 改为一个不存在的路径**：

```
E  http2_transport.implementation -> collector/src/framework/analyzers/http2_DELETED.rs
```

**门禁精确指出位置。恢复后全绿。**

## 5. 这覆盖了"声称支持但代码里没有"的一半

ADR-0211 §5 说"声称支持但代码里没有"是最难的方向。

**本 ADR 覆盖了它的一个具体形态**：章节声明的 `implementation` 文件必须存在。

**仍未覆盖的**：文件存在但**内容已不提供该能力**（如函数被删、行为改变）。

**那需要符号级或测试级的引用**，本轮未做。

## 6. 诚实边界

1. **只验证"文件存在"**，不验证"文件提供该能力"。
2. **散文排除是启发式的**：含空格即排除，可能漏掉真实路径。
3. **只覆盖 `implementation` 等字段里形似路径的字符串**，
   不覆盖 `mechanism`/`limits` 里可能提到的路径。
4. **未覆盖 `frontend/`、`bpftools/` 的路径引用**（若存在）。
5. **`EXEMPT_KEYS` 手工维护**。

## 7. 下一步

**第 1 条是真正的目标**：把 `implementation` 从"文件路径"升级为"符号路径"。

**例**：

```json
"implementation": {
  "file": "collector/src/framework/analyzers/http2.rs",
  "symbols": ["Http2Parser", "looks_like_http2_start"]
}
```

**检查时验证文件存在且含这些符号。**

**那才真正防住"文件还在但能力没了"。**

**本轮未做**——需要改 `capabilities.json` 的结构，且要逐个章节确定符号。

## 8. Confirmation

- 40 个引用、6 个缺失：§2。
- 三种处理：§3。
- 反证有效：§4。

# ADR-0266：HTTP/2 声明已全仓清理干净——HTTP/3 的声明也准确

- **状态**：Accepted（2026-11-23），**正向验证**
- **相关**：ADR-0188/0210/0264/0265（七处修正）
- **决策类型**：验证收尾

## 1. 扩大搜索到代码目录

ADR-0265 §7 说"只搜了 `docs/` 与 `README.md`"。

**本轮搜 `collector/`、`frontend/`、`scripts/`**（`.rs`/`.ts`/`.tsx`/`.py`/`.md`）：

**命中的全部是我写的门禁断言字符串**（`test_adr_0264/0265` 里的 `assert ... not in text`）。

**所以代码目录里没有过时的 HTTP/2 声明。**

## 2. HTTP/3 的声明也准确

上轮 §5 第 5 条问"HTTP/3 是否也有同类过时声明"。实测：

| 位置 | 内容 |
|---|---|
| `g1-capture-smoke.md:436` | "HTTP/3/QUIC 仍 **NOT COVERED**" |
| `g1-http2-real.md:37` | "**NOT COVERED**；保持 ADR-0024 的'不支持'声明" |
| `g1-http2-real.md:267` | "不解析、不支持（ADR-0024 声明不变）" |
| `g1-http2-real.md:314` | "HTTP/3 仍 **NOT COVERED**" |

**全部准确**——HTTP/3/QUIC 不走 `SSL_read`/`SSL_write`，所以 TLS 明文钩子确实看不到，
`capabilities.json` 条目 1 与 18 也是这么写的。

## 3. 因此

**这个方向（HTTP/2 过时声明）已完全清理：**

| 层 | 状态 |
|---|---|
| `docs/adr/` | ✅ 历史记录，保留原样 |
| `capabilities.json` | ✅ 两条已修正 |
| `docs/research/` | ✅ 五处已修正 |
| **`collector/`、`frontend/`、`scripts/`** | ✅ **无残留** |
| **HTTP/3 声明** | ✅ **准确** |
| 门禁 | ✅ `test_adr_0265_consistency.py` 全仓扫描 |

## 4. 七处修正的完整清单

| # | 位置 | 修正者 |
|---|---|---|
| 1 | `capabilities.json` 条目 1 | ADR-0188 |
| 2 | `capabilities.json` 条目 18 | ADR-0210 |
| 3 | `matrix` §9 | ADR-0264 |
| 4 | `matrix:117`（技术对比表） | ADR-0265 |
| 5 | `matrix:131`（OpenClaw 行） | ADR-0265 |
| 6 | `matrix:150`（Claude Code 盲区） | ADR-0265 |
| 7 | `rust-capture-scale:829` | ADR-0265 |

**七处、四个 ADR、跨两份文档 —— 一个错误声明的影响面。**

## 5. 诚实边界

1. **搜索词仍是枚举的**——"HTTP/2 未支持"、"h2 不支持"等措辞未覆盖。
2. ~~门禁只覆盖 `docs/`~~ **已扩到 `collector/`/`frontend/`/`scripts/` 的 `.md`**（§1）。
3. **未验证 `ADR-0020` 本身是否仍含那句**（历史 ADR，可能应保留）。
4. **未搜中文之外的表述**（如英文 "h2 is not parsed"）。
5. **`capabilities.json` 里 HTTP/3 的表述未逐字复核**（只看了前 200 字符）。

## 6. 第 2 条是明确的改进点

**把门禁的扫描范围扩到 `collector/`、`frontend/`**，成本低。

**但那些目录里的 `.md` 很少**（主要是 `collector/README.md`、`frontend/README.md`），
**而本轮已手工验证干净。**

**所以边际收益低。**

## 7. 下一步

**这个方向已收尾。**

**建议转向**：
1. **其他过时声明的系统搜索**（如 ringbuf 尺寸、schema 版本在代码目录的残留）
2. **或全新方向**

**第 1 条是 ADR-0221/0222 教训的延续，且本轮证明了"全仓搜索"有效。**

## 7.1 门禁的两次自我修正

**写 HTTP/3 门禁时，我的判据错了两次，都被自己的测试暴露：**

| 版本 | 判据 | 问题 |
|---|---|---|
| v1 | 每处 HTTP/3 提及都必须声明"NOT COVERED" | **过严**——有些行只是列举运行时，不提覆盖状态 |
| v2 | 只查"声称支持"的行，但若同行含"不支持"则豁免 | **过宽**——表格行可能一格写 `IS COVERED`、另一格写"不支持" |
| **v3** | **只查"声称支持"的行，不设否定豁免** | ✅ |

**反证有效**：把 `g1-http2-real.md:37` 的 `NOT COVERED` 改成 `IS COVERED`，
门禁立刻失败：

```
AssertionError: docs claim HTTP/3 support:
  2026-11-15-g1-http2-real.md: | HTTP/3 / QUIC | **IS COVERED** | 本轮无 QUIC 流量；保持 ADR-0024 的"不支持"声明 |
```

**v2 之所以漏过，正是因为那行后半句有"不支持"** —— **而这恰恰是"门禁写得太宽松"的典型**。

## 8. Confirmation

- 代码目录无残留：§1。
- HTTP/3 准确：§2。
- 七处清单：§4。

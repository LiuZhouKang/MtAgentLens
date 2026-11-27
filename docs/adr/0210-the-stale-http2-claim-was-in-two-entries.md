# ADR-0210：过时的 HTTP/2 声明在两条局限里——只修一条不够

- **状态**：Accepted（2026-11-23），已修正
- **相关**：ADR-0188（修正条目 1）、0024（HTTP/2 实现）
- **决策类型**：遗漏（同一错误的多处存在）

## 1. ADR-0188 修了一处，留了一处

ADR-0188 发现 `known_limitations[1]` 声称 "HTTP/2 is not parsed"，
与同一文件的 `http2_transport.real_capture_validation`（144/144 通过）矛盾，并修正了它。

**但 `known_limitations[18]` 末尾仍然写着**：

> HTTP/2, HTTP/3/QUIC remain out of scope (NONGOAL-01).

**同一个错误在另一条里原封不动。**

## 2. 为什么会漏

ADR-0188 的检查方法是"对每个能力章节，看它的关键词是否在 `known_limitations` 里被否定"。

**它找到 `http2_transport` → 条目 1，修完就停了。**

**没有做的是**：修完后**搜索整个文件里还有没有同样的字符串**。

**这是"修了症状，没搜同类"**——与 ADR-0200/0201（补一个清单项而不搜同类清单）
是同一模式。

## 3. 修正

条目 18 改为：

> **HTTP/3/QUIC remain out of scope (NONGOAL-01)** — they do not traverse
> SSL_read/SSL_write, so the TLS plaintext hook never sees them. HTTP/2 is *not* out of
> scope: it is parsed via passive shadow connections (see `http2_transport`, ADR-0024).

**保留了真正成立的局限（HTTP/3/QUIC），删掉了错误的（HTTP/2）。**

## 4. 本轮同时否决了 `readv`/`writev` 钩子

上轮建议补这两个钩子。**先测频率**：

| 工作负载 | `read` | `write` | 向量 I/O |
|---|---|---|---|
| `bash` + `python`（20 轮） | 1,205 | 21 | **0** |
| `node`（50 次 readFileSync） | — | — | **0** |

**向量 I/O 占 0%。**

**所以补 `readv`/`writev` 对本项目语料无收益，不做。**

**这是"先测再改"的又一次应用**——若直接按上轮建议动手，会得到零收益的改动。

## 5. 诚实边界

1. ~~未搜其他"同一错误多处存在"~~ **已系统核对**（§6.1），且加了通用守卫测试。
2. **未验证 HTTP/2 在真实 Agent 流量下的表现**——ADR-0189 已确认单元测试 19 个通过。
3. **`readv`/`writev` 的零频率只测了两个工作负载**。
4. **无机制防止"修一处漏一处"**——本 ADR 提出了模式但没有工具化。
5. **`capabilities.json` 已修正 4 次（条目 0 三次、条目 1 一次、条目 18 一次）**，
   说明它长期缺乏系统性核对。

## 6. 第 4 条是值得工具化的

**可能的检查**：`capabilities.json` 里出现"X remain out of scope"时，
要求 X 在 `http2_transport` 之类的章节里**没有** PASS 记录。

**自然语言检查脆弱**，但**限定在少数几个固定短语**上可行。

**本轮未做。**

## 6.1 已系统核对：无其他同类矛盾

用各章节的 PASS 记录反查 `known_limitations`：

| 章节 | 含 PASS 记录 | 关键词在局限中被否定 |
|---|---|---|
| `http2_transport` | ✅ | **是 → 已修正（本轮）** |
| `research_plane_wam_cers` | ✅ | 否 |

**所以只有 2 个章节带 PASS 记录，其中 `http2_transport` 是唯一被错误否定的。**

**其余 31 条局限未与任何 PASS 记录冲突。**

**且本轮加的契约测试 `test_no_limitation_claims_http2_is_out_of_scope`
是通用守卫**——它扫描**全部** 33 条局限，任何一条再出现该字符串都会失败。

## 7. 下一步

1. ~~搜索其他"声称不支持但已实现"~~ **已完成**（§6.1）；
2. 考虑把"条目 0/1/18 的三次同类错误"归纳成一条检查。

**第 1 条是系统性核对，成本中等、价值明确。**

## 8. Confirmation

- 两处同错：§1。
- 遗漏原因：§2。
- 向量 I/O 0%：§4。

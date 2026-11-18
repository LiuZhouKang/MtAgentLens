---
status: accepted
date: 2026-11-10
---

# 0020 — 多策略 TLS 明文捕获：静态 BoringSSL 的字节模式与偏移 uprobe

## Context

ADR-0018/0019 的观测链假设 TLS 明文可通过 OpenSSL 的 `SSL_read`/`SSL_write` 符号 uprobe 获得。但当前主要目标 Claude Code 2.1.319 是 **Bun 1.4.4 编译的原生 ELF，静态内嵌 BoringSSL 且导出符号中没有 `SSL_read`/`SSL_write`**（`readelf -sW` 计数为 0）。只按符号附加时，这类进程没有任何 TLS 明文，责任分析只能退化为 OS-only。

AgentSight（eunomia-bpf，MIT）给出了可复用的方向：不依赖符号，扫描 ELF 中 BoringSSL 函数序言的字节模式，再按**文件偏移**附加 uprobe。MtAgentLens 已有该方向的第一版实现（Bun 1.3.x 的 `SSL_read` 模式 + 固定相对距离），但对 Bun 1.4.x 失效：`SSL_read` 序言改变，读取入口实际是 `SSL_peek`，导致整条静态 BoringSSL 识别在第一步就退出。

## Options

1. 依赖 `SSLKEYLOGFILE`/应用配合：不满足零插桩被动观测；且需要额外密文抓取与解密链。
2. LD_PRELOAD/Frida：对静态链接无效或改变目标进程，违反被动边界。
3. 只支持动态 OpenSSL：放弃 Claude Code/OpenCode 等主流 Bun 产品，等于放弃本轮目标。
4. **字节模式 + 偏移 uprobe**：不修改目标、不新增 daemon；对已知构建族可命中，未知构建显式失败。

采用第 4 项，并把它做成可诊断、可降级的多策略层。

## Outcome

### 策略顺序

1. **符号 uprobe**：`libssl.so`、GnuTLS、NSS 保持原路径。
2. **静态 BoringSSL 偏移**（本 ADR 新增）：
   - 扫描目标 ELF，匹配 `SSL_write` 与读取入口（Bun 1.3 `SSL_read` / Bun 1.4 `SSL_peek`）的序言。
   - 用 **QUIC 判别指令**（`cmp qword ptr [ssl+0x98], 0`）验证候选，避免把相同序言的其他函数当成 TLS 入口。
   - 先验证已观测的 read→write 相对距离（`0xE60`/`0xCA0`/`0xC70`）；失败时全文件单遍扫描并通过 QUIC 判别选择 `SSL_write`（覆盖 LTO 后函数远离的构建）。
   - 按文件偏移附加进入/返回 uprobe。读取入口若是 `SSL_peek`，其 `(ssl, buf, num)` 参数布局与返回值语义和 `SSL_read` 相同，复用同一读探针。
   - 读入口缺失但写入口可用时，明确降级为 **write-only** 并在诊断中报告，不伪装成完整捕获。
3. **目标二进制解析**：显式 `--binary-path` → `/proc/<pid>/exe` → `-c` 进程名匹配（带有限等待，适配 `record` 先起探针再启动 Agent 的顺序）。
4. **进程级过滤**：`-c` 是进程选择器；Bun 的 TLS 事件线程名可能是 `HTTP Client`，不能按事件 `comm` 直接过滤，必须回查 `/proc/<pid>/comm`。

### 明确边界

- 字节模式是**构建相关**的：Bun 1.3/1.4、Claude Code 2.1.319 已验证；未知/加壳/裁剪构建可能识别失败，必须报 `TLS_CAPTURE_ERROR`/诊断而不是静默空结果。
- 只重组 HTTP/1.1；HTTP/2/3 的明文仍会以单次 SSL 调用出现，但没有 HTTP 语义解析。
- rustls（Codex CLI）、Go `crypto/tls`、Chromium/BoringSSL（Electron）不在本 ADR 范围；AgentSight 的 rustls funnel 方案需要单独的版本化模式与验收，不能顺带宣称。
- `SSLKEYLOGFILE`、kTLS、内存取钥、主动代理都未采用；它们要么需要应用配合，要么改变目标进程。
- 偏移 uprobe 绑定文件的 inode/内容；构建更新后必须重新扫描，不能复用旧偏移。
- 读取入口是 `SSL_peek`：应用若自己先调用 `SSL_peek` 再调用 `SSL_read`，同一段明文可能被捕获两次（`SSL_read` 内部会再次调用 `SSL_peek`）；当前目标未观察到这种调用，HTTP 解析也未出现重复消息，但该边界必须保留。

### 与既有系统的关系

不新增采集 daemon、数据库表或第二套事件格式；`tls_capture` 输出仍走既有 `Event` → `HTTPParser/SSEProcessor` → 责任分析链。偏移识别只改变“在哪里挂探针”，不改变“事实如何被解释”。`-c` 过滤修正只影响 TLS 事件是否被错误丢弃，不改变任何归因结论。

## Confirmation

- `make -C bpftools test-tls_capture-boringssl-offsets`：合成 fixture 覆盖分块边界、可选 handshake、LTO 后备扫描、Bun 1.4 `SSL_peek`、peek 优先、缺失写入口、IO 错误、空/截断文件与 128 MiB 地址空间上限。
- 真实 ELF 扫描（`MTAGENTLENS_CLAUDE_BINARY=<claude.exe>`）：识别 `SSL_peek=0x2f8eaf0`、`SSL_write=0x2f8e950`，测试通过。
- 真实加载与产品运行（2026-11-10）：`tls_capture --binary-path <claude.exe>` 在 root 下附加 14 个探针，`core_read/core_write=true`；真实 Claude Code 2.1.319 对**本地 TLS mock**运行时，捕获到 `POST /v1/messages?beta=true` 请求与 `HTTP/1.1 401` 响应明文。未向真实 provider 发送新的模型请求；原始捕获内容仅用于当次验证并已删除。
- `-c claude` 自动解析 + 进程级过滤路径同样以本地 mock 复测通过，避免 `HTTP Client` 线程名导致的静默丢事件。
- `./scripts/verify.sh` 全绿，预算不上调。
- 产品级 provider 身份、真实账号流量、HTTP/2、rustls/Go/Chromium 仍需各自验收；本 ADR 只证明“该构建的静态 BoringSSL 明文可被被动捕获”。

## Addendum（2026-11-15）：API 覆盖缺口与可归因性

本附录记录第一轮实现后的覆盖补齐与仍然存在的边界，不改变上面的决策。

### 新增覆盖

- OpenSSL 符号路径补齐 `SSL_write_ex` / `SSL_read_ex`（1.1.1+）与
  `SSL_write_ex2`（3.3+）。`SSL_write_ex2` 用专用 enter/return 探针对，因为第 4
  参数是 `uint64_t flags`；QUIC 的 `SSL_WRITE_FLAG_CONCLUDE` 单独计数，明文
  仍来自 `(buf, num)`。静态 BoringSSL 没有 `_ex` 系列，偏移路径不受影响。
- `SSL_sendfile`（3.0+，kTLS 零拷贝）通过 ELF 符号探测识别，并挂一个**只计数**
  的 enter 探针：调用参数里没有明文，因此它是显式能力缺口
  （`gaps[]` + `capabilities.ssl_sendfile.plaintext_capturable=false`），绝不
  伪造 payload 事件。
- 特性探测：先读目标 ELF 的 `SHT_SYMTAB`/`SHT_DYNSYM` 判断符号存在性，再按
  `libssl.so` 的 `OpenSSL ` 版本串报告运行时版本；attach 失败按
  `EACCES/EPERM`、符号缺失、其他失败分类，避免“旧运行时没有该 API”和“符号
  存在但挂不上”混为一谈。
- 版本化指纹层：内置 pattern family 表（Bun 1.4 `SSL_peek`、Bun 1.3
  `SSL_read`、共享 `SSL_write`/`SSL_do_handshake`、QUIC 判别、观察 delta）+
  外部 TOML 精确构建注册表（sha256/build-id 键、逐函数偏移、绝对 guard
  字节、evidence、confidence/status）。未知构建显式 `unknown_build`；pattern
  回退保持本 ADR 兼容行为但只报 `observed` 置信度；
  `MTAGENTLENS_TLS_FINGERPRINT_STRICT=1` 时未知构建不 attach。guard 不符是
  硬失败，不做“最接近匹配”。详见 `bpftools/CAPTURE_CONTRACT.md`。
- 诊断只扩展既有 `TLS_CAPTURE_PROBES` / `TLS_CAPTURE_ERROR` /
  `TLS_RINGBUF_STATS` 对象（collector 原样纳入 CAPTURE_HEALTH），没有新增
  事件类型、daemon 或数据库表。

### Known API coverage gaps

- **`SSL_sendfile` / kTLS 零拷贝**：明文不可从 uprobe 参数恢复；只统计“是否
  被调用”。核心 `SSL_read/SSL_write` 仍完整时 `capture_complete=true`，但
  `gaps[]` 必须列出该缺口；若计数非 0，零事件归因会点名
  `ktls_sendfile_zero_copy_used`。
- **`SSL_WRITE_FLAG_CONCLUDE` / QUIC**：flag 与调用被计数，但 HTTP/3 帧层不
  解析；QUIC stream SSL 对象的明文若经过已挂钩 API 仍可捕获，不能据 flag 推断
  协议。QUIC/HTTP3 是零事件的可能原因之一，不是被证明的结论。
- **仅 HTTP/1.1 语义**：本 ADR 仍只重组 H1。HTTP/2 明文解析由
  ADR-0024 的 shadow connection 负责；H2/HTTP3 的协议覆盖不能从本 ADR 的
  capture 成功推导，H1-only 边界保持不变。
- **运行时边界不变**：rustls（Codex CLI）、Go `crypto/tls`、Chromium/
  BoringSSL（Electron）、容器内 helper 进程树仍未验证。
- **`SSL_peek` 双捕获边界不变**：应用显式先 peek 再 read 时同一段明文可能
  被捕获两次。
- **真实加载本机未验证**：新 BPF 探针只经过 clang/`bpftool gen skeleton` 编译
  与用户态注册表/诊断单测；本机无 passwordless sudo，未做真实 load 或 attach。
  证据边界见 `docs/verification/2026-11-15-tls-capture-api-coverage.md`。

# 采集事实与关闭契约

文件及网络事件通过 `raw_syscalls/sys_enter` 保存参数，使用对应架构的
`asm/unistd.h` 系统调用编号分派；`raw_syscalls/sys_exit` 补充返回值后才发送。
不对 `/proc`、`/dev` 或库目录进行丢弃式过滤。不同文件数量达到压力阈值时
附加警告，仍保留行为证据。

事件的 `outcome` 为 `succeeded`、`failed`、`pending` 或 `unknown`，
`syscall_ret` 保留原始返回值；无法证明完成的历史/合成事件使用 `null`。
`connect` 的 EINPROGRESS/EALREADY 仅表示等待完成。成功 open 证明成功打开，
不能单凭它声明内容已经读出；成功 connect 也不能证明发送了敏感数据。

进程身份为 TGID 加主线程启动时间，父身份读取父进程主线程。
文件聚合区分进程生命周期、路径、flags 和调用结果；首条事件立即发送，
随后聚合只发送额外次数。聚合表满时直接发送一次，不丢失或重复行为。

关闭时 helper 处理 SIGTERM/SIGINT，先停止生产、排空 ring buffer，再输出最终
统计。Rust supervisor 独立持有 helper，消费流被丢弃时仍请求关闭和排空；
超时强制终止、缺少最终统计和非零退出必须保留为采集质量缺口。
`capture_health_snapshot()` 在未配置探针时返回 `not_configured`，不冒充健康。

无害内核验收：以 root 运行 `python3 bpftools/tests/test_capture_integration.py`。
仅使用临时文件、`/proc/self/status` 和本机回环连接，验证 fork 未 exec、
线程身份、成功/失败返回值和最终统计。加载需要 BPF ring buffer 支持（Linux
5.8 起）；当前实际验证为本机 Linux 7.0.0-38-generic。其他内核/架构没有在
本次运行中验证，不能声称兼容矩阵已经完成。

TLS 采集附加说明：静态 BoringSSL 不依赖导出符号，而是扫描目标 ELF 的
`SSL_write` / `SSL_peek` 序言，以 `ssl+0x98` 的 QUIC 判别指令验证候选，再按
文件偏移附加 uprobe。字节模式与构建相关；识别失败、只识别到写入口或只识别到
读入口都必须在诊断中明确报告，不能把空捕获当作“目标没有 TLS 调用”。详见
`docs/adr/0020-multi-strategy-tls-capture.md`。

## TLS API 覆盖与已知缺口

TLS 探针覆盖（动态库走符号 uprobe，静态 BoringSSL 走文件偏移）。缺少某个
API 时必须在诊断中显式报告，不能把“目标走了未挂钩的路径”伪装成“没有流量”。

| API | 版本 | 状态 | 说明 |
|---|---|---|---|
| `SSL_write` / `SSL_read` | OpenSSL 1.0+ | 进入+返回探针 | 明文在 `(buf, num)`，返回值为字节数 |
| `SSL_write_ex` / `SSL_read_ex` | OpenSSL 1.1.1+ | 进入+返回探针 | 成功返回 1 时再从 `written` 指针读取字节数 |
| `SSL_write_ex2` | OpenSSL 3.3+ | 专用进入+返回探针 | 第 4 参数是 `uint64_t flags`（不是 `size_t*`）；QUIC 的 `SSL_WRITE_FLAG_CONCLUDE` 计入 `SSL_write_ex2_flagged` 独立计数，明文仍在 `(buf, num)` |
| `SSL_do_handshake` | OpenSSL 1.0+ | 可选 | 只提供握手元数据，不承载请求明文 |
| `SSL_sendfile` | OpenSSL 3.0+ | **仅计数，不可取明文** | 启用 kTLS 时零拷贝发送，完全绕过 `SSL_write`；调用参数里没有明文。能力缺口写入 `gaps[]`，`capabilities.ssl_sendfile` 明确 `plaintext_capturable=false`，绝不伪造 payload 事件 |

符号与版本探测：先解析目标 ELF 的 `SHT_SYMTAB`/`SHT_DYNSYM` 判断符号是否存在，
再按 `libssl.so`（OpenSSL 3.x 的版本串实际在 `libcrypto`，会做同目录
sibling 探测）内的 `OpenSSL ` 版本串报告运行时版本；attach 失败按
`EACCES/EPERM`、符号缺失、其他失败分类。这样“OpenSSL 太老没有
`SSL_write_ex2`”（不是缺口）与“符号存在但挂不上”（真实缺口）不会混为一谈。

已知边界（不复制 ADR-0024 的 H2 工作）：

- 本工具只重组 **HTTP/1.1**。HTTP/2 的明文仍会以单次 SSL 调用出现，但协议语义
  由 ADR-0024 的 shadow parser 负责；不能据本工具声称 H2 覆盖。
- HTTP/3/QUIC 的帧层不解析；QUIC stream 的 SSL 对象明文在挂钩的 API 参数中时
  仍可捕获，`SSL_write_ex2` 的 flag 只用于归因计数。
- kTLS 的普通发送路径是 record layer 下移，**不绕过** `SSL_write`，仍可捕获；
  真正的绕过只有 `SSL_sendfile` 和应用直接 `send()` 到已装 `TLS_TX` 的 socket
  两条路，前者已显式计为能力缺口。
- rustls（Codex CLI）、Go `crypto/tls`、Chromium/BoringSSL（Electron）不在覆盖
  范围；静态 BoringSSL 只对通过指纹/guard 校验的构建生效。
- 读入口是 `SSL_peek`（Bun 1.4）时，参数布局和返回值语义与 `SSL_read` 相同；
  “应用先 peek 再 read 导致同一明文被捕获两次”的边界保持不变。

## CAPTURE_HEALTH 诊断字段（现有事件扩展，不新增事件）

不新增事件类型、daemon 或数据库；只在既有三个 stderr 诊断对象上增加字段，
collector 会原样放进 `CAPTURE_HEALTH.health.sources.<SSL:pid>.diagnostics`：

- `TLS_CAPTURE_PROBES`：保留 `attached/failed/core_read/core_write`，新增
  `capture_complete`、`api{}`（逐 API 的 `state`：`attached` /
  `symbol_missing` / `permission_denied` / `attach_failed` / `unhookable`）、
  `capabilities{ssl_sendfile,quic,openssl_version}`、`target{path,attach_mode}`、
  `fingerprint{}`、`gaps[]`、`core_read_source`/`core_write_source`。
- `TLS_CAPTURE_ERROR`：保留 `reason`，新增 `reason_class`
  （`no_probe_attached` / `symbol_missing` / `permission_denied` /
  `fingerprint_mismatch` / `unknown_build` / `registry_error` /
  `target_unresolved`）、`api{}`、`fingerprint{}`、`gaps[]`、`possible_causes[]`。
- `TLS_RINGBUF_STATS`：保留 `dropped_events/ringbuf_full_dropped/
  state_map_dropped`，新增 `events_emitted/events_write/events_read/
  events_handshake`、`api_calls{}`（BPF `api_calls` array map，退出时读取）、
  `coverage{}`、`zero_event_diagnosis{kind,total_api_calls,possible_causes[]}`。

“attach 成功但零事件”的归因规则（`zero_event_diagnosis.kind`）：

1. `events_emitted > 0` → `captured`；
2. 没有探针 → `attach_failed`，根因由 `TLS_CAPTURE_ERROR.reason_class` 给出；
3. 有探针且 `api_calls` 全 0 → `no_traffic`：目标没有经过已挂钩 API 的调用；
   若 `SSL_sendfile` 符号存在或出现 QUIC flag，只在 `possible_causes` 里列为
   **可能**旁路，不声称一定发生；
4. 有调用但零事件 → `calls_without_plaintext`：调用发生了但没有可捕获的正向
   明文字节，`possible_causes` 会列出缺失的核心方向探针、kTLS/`SSL_sendfile`、
   QUIC flag 等候选原因。

`api_calls` 的统计范围与探针过滤一致：配置 `-p`/`-u` 时只统计目标的调用；
未配置过滤时统计本机所有命中进程。没有进程过滤时 `no_traffic` 只能说明
“本机没有任何进程调用已挂钩 API”，不能据此断言某个特定 agent 没有 TLS 流量。

## 版本化指纹注册表

两层，职责不同：

1. **pattern family（内置数据表，按版本从新到旧）**：Bun 1.4.x 的
   `SSL_peek`、Bun 1.3.x 的 `SSL_read`、共享的 `SSL_write` /
   `SSL_do_handshake` 序言、`ssl+0x98` QUIC 判别、观察到的 read→write delta。
   命中必须通过序言 + QUIC 判别（优先观察 delta），置信度为 `observed`，
   永远不会报告成 `verified`。新增已知构建族 = 加表项，不改扫描代码。
2. **精确构建条目（外部 TOML；内置表当前为空）**：按 `sha256` 和/或 ELF GNU
   `build_id`（可选 `size` 限定）匹配，条目带逐函数文件偏移、**绝对偏移的
   guard 字节**、`evidence`、`confidence`、`status`。所有 guard 回读一致才
   升级为 `verified`；任一 guard 不符 → `guard_mismatch` 显式失败，不回退
   猜测、不 attach。

未知构建：注册表 miss 明确记录 `fingerprint.status=unknown_build`。默认仍允许
经过 guard 校验的 pattern family 命中（保持 ADR-0020 的兼容行为），但诊断里
只报 `observed` 置信度；设置 `MTAGENTLENS_TLS_FINGERPRINT_STRICT=1` 时未知构建
直接不 attach 并显式失败。

外部注册表通过 `MTAGENTLENS_TLS_FINGERPRINT_REGISTRY=/path/file.toml` 加载，
语法是严格 TOML 子集：

```toml
[[fingerprint]]
id = "bun-1.4.4-claude-2.1.319"
runtime = "bun-boringssl"
version = "Bun 1.4.4 / Claude Code 2.1.319"
arch = "x86_64"
sha256 = "<64 hex>"           # sha256 和/或 build_id 至少一个
build_id = "<elf build-id hex>"
size = 1234567                 # 可选；0/缺省表示不限
read_offset = 0x2f8eaf0
write_offset = 0x2f8e950
handshake_offset = 0           # 0 表示不可用
read_is_peek = true
confidence = "verified"
status = "active"
evidence = "https://example.invalid/evidence"
guard_read = "0x2f8eb00:55 48 89 e5"      # 绝对偏移:十六进制字节
guard_write = "0x2f8e990:41 57 41 56"
```

加载器硬性要求：`id`/`evidence` 必填；每个非零 offset 至少一个对应 guard；
`sha256` 必须是 64 位十六进制；未知键、缺 identity、缺 guard、格式错误都是
加载错误（加载失败 → `TLS_CAPTURE_ERROR.reason_class=registry_error`，不
attach）。许可说明：pattern 常量是公开观测得到的事实数据，本目录实现按
ELF / FIPS 180-4 规范重写，未复制 AgentSight 源码；AgentSight 的 per-file
SPDX 头是 `LGPL-2.1 OR BSD-2-Clause`，引用关系见 `THIRD-PARTY-NOTICES.md`。

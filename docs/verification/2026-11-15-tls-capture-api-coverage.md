# 2026-11-15 TLS 捕获 API 覆盖与指纹注册表验收说明

- 工作区：`/home/lzk/MtAgentLens`（dirty tree；未 commit、未 reset，保留其他改动）
- 机器：Linux `7.0.0-42-generic`，x86_64，当前用户 uid=1000（**无** passwordless sudo）
- 范围：`bpftools/tls_capture/**`、`bpftools/tests/**`、`bpftools/Makefile`、
  `bpftools/CAPTURE_CONTRACT.md`、ADR-0020 附录、本文件
- 决策记录：`docs/adr/0020-multi-strategy-tls-capture.md`（Addendum 2026-11-15）

## 1. 已完成的实现

| 项 | 落点 |
|---|---|
| `SSL_write_ex` / `SSL_read_ex` / `SSL_write_ex2`（OpenSSL 3.3+，QUIC flag 计数）覆盖 | `tls_capture.bpf.c` 的 `probe_SSL_write_ex2_enter/exit` 等；`tls_capture.c` 逐符号特性探测与 attach |
| `SSL_sendfile`（3.0+，kTLS 零拷贝）探测与能力缺口 | ELF 符号探测 + 计数型 enter 探针；`gaps[]` / `capabilities.ssl_sendfile.plaintext_capturable=false` |
| 符号/版本特性探测、失败分类 | `tls_fingerprint.c` 的 ELF `SHT_SYMTAB`/`SHT_DYNSYM` 扫描 + `OpenSSL ` 版本串；`capture_diag.c` 的 `reason_class` |
| 逐 API 调用计数与零事件归因 | BPF `api_calls` array map；`TLS_RINGBUF_STATS` 增加 `api_calls{}`、`zero_event_diagnosis{kind,possible_causes[]}` |
| 版本化 pattern family + 精确构建指纹注册表（sha256/build-id + 绝对 guard 字节 + evidence + confidence/status） | `tls_fingerprint.c`；外部 TOML 加载器 + `MTAGENTLENS_TLS_FINGERPRINT_REGISTRY` |
| CAPTURE_HEALTH 元数据扩展（仅既有事件） | `capture_diag.c`：`TLS_CAPTURE_PROBES` / `TLS_CAPTURE_ERROR` / `TLS_RINGBUF_STATS` 加字段，未新增事件类型/daemon |

## 2. 本机可验证的证据（非 root）

编译（生产二进制）：

```bash
cd /home/lzk/MtAgentLens
make -C bpftools .output/bin/tls_capture .output/bin/stdiocap .output/bin/process
# exit 0；本次实际输出包含：
#   CC       .output/tls_capture.o
#   BINARY   .output/bin/tls_capture
#   .output/bin/tls_capture.sha256 = eb916edf74577896bcca3866…（前 24 hex）
# BPF 目标在源文件修改后重新生成：
#   .output/tls_capture.bpf.o   2026-11-15 15:39:23
#   .output/tls_capture.skel.h  2026-11-15 15:39:26
```

测试（全部非 root）：

```bash
make -C bpftools test        # exit 0，16 个测试程序全绿
```

| 测试程序 | 结果 |
|---|---|
| `test_tls_capture_boringssl_offsets`（既有） | 通过（含 128 MiB RLIMIT_AS 稀疏扫描、分块边界、Bun 1.3/1.4、LTO 回退、IO 错误） |
| `test_tls_capture_header`（既有） | `13 passed, 0 failed` |
| `test_tls_capture_fingerprints`（新增） | `58 passed, 0 failed`（带 `MTAGENTLENS_LIBSSL` 时）：SHA-256 向量、ELF build-id/符号探测、版本串、pattern family 数据约束、注册表匹配/guard 反例/未知构建/坏条目/build-id 键 |
| `test_tls_capture_diagnostics`（新增） | `38 passed, 0 failed`：现有事件名/字段保持、逐 API 状态、gaps、SSL_sendfile 缺口、`zero_event_diagnosis` 四类归因、指纹归因、JSON 转义与单行合法性 |
| 其余 process/stdio/JSON 测试（既有） | 全部通过 |

说明：新增测试用真实 `/proc/self/exe` 验证 build-id 与符号扫描；没有依赖 root。

真实 `libssl` 特性探测（非 root，第一手）：

```bash
MTAGENTLENS_LIBSSL=/usr/lib/x86_64-linux-gnu/libssl.so.3 \
  bpftools/.output/bin/test_tls_capture_fingerprints
# 58 passed, 0 failed
#   real libssl SSL_write_ex2 present: no      <- OpenSSL 3.0 运行时没有该 API，属于“不存在”而非缺口
#   real libssl SSL_sendfile present: yes      <- 能力缺口：存在但明文不可从调用参数取得
#   real libssl version: OpenSSL 3.0.13 30 Jan 2024   <- 版本串在 libcrypto，已做 sibling 探测
#   real libssl build-id: e33015d57b8e510a25d82399804f4bdd8d18453e
```

这证明符号/版本/能力探测本身不依赖 root；attach/load 才依赖。

## 3. Root-only 边界（未验证，不伪造）

真实 eBPF load / attach / verifier / 真实 TLS 流量都需要 root 或
`CAP_BPF+CAP_PERFMON+CAP_SYS_ADMIN`。本机**没有** passwordless sudo，因此：

- **没有**执行真实 BPF load，**没有** verifier 通过记录；
- **没有**对真实 agent 进程做 attach 或捕获；
- 新 BPF 探针只经过 `clang -target bpf` 编译 + `bpftool gen skeleton`（用户态
  也成功解析对象），这不等于 verifier 验收。

非 root 运行的实际失败证据（如实记录）：

```bash
$ .output/bin/tls_capture
libbpf: Failed to bump RLIMIT_MEMLOCK (err = -EPERM), you might need to do it explicitly!
libbpf: Error in bpf_object__probe_loading(): -EPERM. Couldn't load trivial BPF program. ...
libbpf: failed to load BPF skeleton 'tls_capture_bpf': -EPERM
failed to load BPF object: -1
$ echo $?
1
```

另一个边界：本机不存在 Claude Code ELF（`MTAGENTLENS_CLAUDE_BINARY` 缺省路径
不存在），因此既有 offsets 测试的“真实 ELF 扫描”分支被 SKIP；未新增/伪造
真实二进制偏移证据。

需要 root 才能关闭的剩余验证项：

1. 真实 load 通过 verifier（重点：`SSL_write_ex2` 的 5 参数宏、`api_calls` array
   map 自增、`SSL_sendfile` 计数探针）；
2. 真实动态 OpenSSL 目标（Node/Python）attach 后 `api_calls` / `zero_event_diagnosis`
   与真实流量一致（本机 `ldconfig` 不在 PATH，动态库发现路径本身也需在目标环境复核）；
3. 真实静态 Bun 目标：pattern family 命中与 `capture_complete` / 零事件归因；
4. 权限拒绝场景的 `reason_class=permission_denied` 端到端（需要能构造
   attach 失败的环境）。

## 4. 归因字段速查

- `TLS_CAPTURE_ERROR.reason_class`：`permission_denied`、`symbol_missing`、
  `fingerprint_mismatch`、`unknown_build`、`registry_error`、`target_unresolved`、
  `no_probe_attached`。
- `TLS_CAPTURE_PROBES.api.<name>.state`：`attached`、`symbol_missing`、
  `permission_denied`、`attach_failed`、`unhookable`。
- `TLS_RINGBUF_STATS.zero_event_diagnosis.kind`：`captured`、`attach_failed`、
  `no_traffic`、`calls_without_plaintext`。
- `TLS_CAPTURE_PROBES.fingerprint.status`：`verified`、`unknown_build`、
  `guard_mismatch`、`registry_error`、`identity_error`、`not_evaluated`；pattern
  回退额外带 `fingerprint.pattern_family.confidence=observed`。

## 5. 许可与来源边界

- 新增指纹/ELF/SHA-256 代码按公开 ELF 与 FIPS 180-4 规范实现；pattern 常量是
  公开观测得到的事实数据。未复制 AgentSight 源码。
- 既有 `THIRD-PARTY-NOTICES.md` 将 AgentSight `bpf/sslsniff.c` 记为 MIT；工作区
  中该文件实际 per-file SPDX 为 `LGPL-2.1 OR BSD-2-Clause`。该文件同时被
  task-6/task-9 的写入范围覆盖，本次未改，留给 Lead 统一修正。

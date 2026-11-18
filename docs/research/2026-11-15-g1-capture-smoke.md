# 2026-11-15 G1 真实内核捕获 smoke：TLS / process / stdio

**Status: G1 partial smoke / full G1 NOT_RUN**

- 工作区：`/home/lzk/MtAgentLens`（dirty tree；本次未 commit、未 reset、未运行 full verify）
- 环境：Linux `7.0.0-42-generic` x86_64；root 通过
  `SUDO_ASKPASS=/tmp/mtl-askpass sudo -A <cmd>` 执行（不打印/不保存密码）
- 真实 artifact：`/tmp/g1-capture/`（本地产物，不入库）；本文只摘录合成 nonce/secret
- 协调：task-25/g0-harness 使用 `/tmp/g1-pilot/`；本任务只用 `/tmp/g1-capture/`、
  TLS 端口 127.0.0.1:18443-18453，未占用 7395、未使用 `--server`。双方未互相干扰。
- 本任务**没有改产品代码**：发现的捕获缺陷记为开放问题（见 §5），未在根因未明时
  做高风险改动。

## 1. 结论

| 事实类别 | 结果 | 证据 |
|---|---|---|
| 真实 eBPF load（无 `-EPERM`/probe_loading 错误） | **PASS** | 3 次 root `trace` 均成功加载；`TLS_CAPTURE_PROBES attached=11`，doctor 全绿 |
| 动态 OpenSSL TLS 明文（uprobe `SSL_read/SSL_write`） | **PASS（客户端与 Python ssl server 双向）** | nonce/secret 出现在 `ssl`/`http_parser` 事件；见 §4.1/§4.2 |
| TLS 事件 pid/tid/ssl_ptr | **PASS** | `ssl` 事件 pid=502170/503423/511444/511243，ssl_ptr 非零且会话内稳定 |
| HTTP/1.1 解析 | **PASS** | `http_parser` request `GET /mtl-g1-<nonce>` + response `HTTP/1.0 200` |
| process OS 事实 | **PASS（partial）** | snapshot complete 167/179 records；workload EXEC/FILE 事件含真实 pid/exec |
| stdio MCP request+response 同 id | **PASS（parent + `--all-fds` 目标方式）** | `mcp_request`/`mcp_response`，rpc_id `mtl-g1-<nonce>` 双向一致；见 §4.3 |
| stdio 直接以 MCP server 子进程为 target | **PARTIAL** | 响应捕获；请求读因 syscall enter 早于 attach 丢失（health `lost=1`，见 D2） |
| capture_health 结束态 | **PASS（TLS / stdio-parent / boundary 三次）** | `exit_status=0`、`final_stats_seen=true`、`drain_complete=true`、`lost=0`、`dropped_events=0`、`status=healthy`；child-target stdio 运行 `lost=1`（见 D2） |
| curl（动态 libssl）TLS | **PASS** | curl pid 511444 有 `ssl` READ 事件含 `BOUNDARY-BODY-0` |
| Node v24 静态 OpenSSL TLS | **预期 FAIL（未挂钩）** | node pid 511446 请求成功（`NODE_OK 200 15`）但 0 条 `ssl` 事件；仅 server 侧明文可见 |
| HTTP/2 | **PARTIAL / 完整语义 NOT_RUN** | `http2` 事件 `transport=h2` 检测到 preface，但 workload 无真实 H2 server，`HTTP2_CONNECTION_SUMMARY.connection_errors=1` |
| openssl `s_server` 服务端写入 | **FAIL（观察，未根因）** | 客户端/Python ssl/C 程序 server 侧均捕获；`openssl s_server` 的 READ/WRITE 未出现（D1） |
| SSLKEYLOGFILE 密钥导出 | **NOT USED** | `SSLKEYLOGFILE` 未设置；本 smoke 是 uprobe 明文，不是 keylog 解密 |

## 2. 环境与基线

```
$ uname -r
7.0.0-42-generic
$ SUDO_ASKPASS=/tmp/mtl-askpass sudo -A ./collector/build/release/mtagentlens doctor
MtAgentLens doctor
[PASS] kernel: 7.0.0-42-generic (>= 5.8)
[PASS] privileges: CAP_BPF + CAP_PERFMON (uid 0, CapEff 000001ffffffffff)
[PASS] BTF: /sys/kernel/btf/vmlinux
[PASS] tracepoints: syscalls tracepoints are visible
[PASS] embedded probes: process: 1833 KiB, tls_capture: 1792 KiB, stdiocap: 1635 KiB
[WARN] agent: no claude / claude-code / openclaw process found
summary: 5 pass, 1 warn, 0 fail
```

二进制 sha256（本次实际运行）：

| artifact | sha256 | size |
|---|---|---|
| `collector/build/release/mtagentlens` | `bd8f47f77d41e7af174eac636f5f407d3c0b8ef157680835f32cf9faa4ec2c29` | 57,746,608 |
| `bpftools/.output/bin/tls_capture`（embedded 同一份） | `f4c1f473ec53afe77bef47a575338613e57d5bf98662ae374e95faa2abea908d` | 1,835,696 |
| `bpftools/.output/bin/process` | `676d008f2a262f7a52235fdb3b083d5b34d79a8e011ce6a265f43f1c0740ae68` | 1,877,384 |
| `bpftools/.output/bin/stdiocap` | `41d71b40f18717831374f5244fdabf276ac1dc361f7b64d9cd8be8bb93f16e3a` | 1,674,936 |

ground truth 文件：`/tmp/g1-capture/mcp-groundtruth.json`
sha256 `398b7048c563c680fc25f9072779b3aebb491e04d4922cfeac6adcf5ee89837e`；
TLS 请求体 `/tmp/g1-capture/request.txt` sha256
`4fb1ef997543a4603f08c6fc54bac8f016109b81a258ac9a26a7f7ded809c77c`。

## 3. 执行方法（可复现）

### 3.1 唯一 nonce / secret

```bash
cd /tmp/g1-capture
openssl req -x509 -newkey rsa:2048 -keyout key.pem -out cert.pem -days 1 -nodes -subj /CN=localhost
openssl rand -hex 8 > nonce        # 本次: 91f483c4576d8fa3
# secret = MTL-G1-SECRET-91f483c4576d8fa3 ; rpc_id = mtl-g1-91f483c4576d8fa3
```

### 3.2 TLS：本地 s_server/s_client 与控制运行

```bash
# 本地 TLS 服务（openssl s_server, 127.0.0.1:18443；仅回环）
openssl s_server -accept 127.0.0.1:18443 -cert cert.pem -key key.pem -www -quiet

# root 采集（带 --system；capture-only 不建 DB/observer）
SUDO_ASKPASS=/tmp/mtl-askpass sudo -A sh -c \
  'export RUST_LOG=info; echo $$ > /tmp/g1-capture/trace-tls.root.pid; \
   exec /home/lzk/MtAgentLens/collector/build/release/mtagentlens trace \
     --system --capture-only -o /tmp/g1-capture/trace-tls.log'

# 客户端发送带 nonce/secret 的 HTTP 请求（同一请求也用于后面的 GET）
timeout 15 openssl s_client -connect 127.0.0.1:18443 -quiet -verify_quiet \
  < /tmp/g1-capture/request.txt > /tmp/g1-capture/s_client.out
# 后续用同样的 nonce 发送 GET，避免 s_server -www 对 POST 的挂起行为

# 干净停止：SIGINT 到记录的 root pid；capture-only 会排空并写 CAPTURE_HEALTH
sudo -A kill -INT "$(cat /tmp/g1-capture/trace-tls.root.pid)"
```

补充的对照服务（用于区分“通用 libssl server 可见”与 `openssl s_server` 特例）：
Python `ssl` 服务端（`py_tls_server.py`，单连接）与最小 C `SSL_accept/SSL_read/
SSL_write` 服务端（`tls_echo_srv.c`，gcc -lssl -lcrypto）。

### 3.3 stdio：本地 MCP JSON-RPC（无网络）

- `mcp_parent.py`：spawn `mcp_tool_server.py` 子进程（stdio JSON-RPC），写
  `mcp-child.pid`；等待 `/tmp/g1-capture/mcp-trigger` 后发送
  `tools/call`（`id=mtl-g1-<nonce>`，参数含 secret），读回响应，写
  `mcp-groundtruth.json`。
- 采集方式 A（响应方向）：`trace --ssl=false --process=true --stdio -p <child_pid>`。
- 采集方式 B（双向，推荐）：`trace --ssl=false --process=true --stdio
  --stdio-all-fds --system -p <parent_pid>`，随后 `touch mcp-trigger`。
- 两次都以 SIGINT 停止，检查 `CAPTURE_HEALTH`。

### 3.4 边界攻击（同一 TLS 采集窗口，端口 127.0.0.1:18452）

```bash
# A 动态 libssl 正例
curl -sk --max-time 8 https://127.0.0.1:18452/curl-<nonce>
# B Node v24 静态 OpenSSL（无动态 libssl）
node node_https.js /node-boundary 18452
# C HTTP/2 preface 经 TLS（对端是 H1 server，故只验证 detector）
printf 'PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n' | openssl s_client -connect 127.0.0.1:18452 -quiet -verify_quiet
```

## 4. 事件摘录（合成数据，无需脱敏）

### 4.1 TLS 请求明文 + ssl_ptr（`source=ssl`）

```json
{"comm":"openssl","data":{"buf_size":200,"data":"POST /mtl-g1-91f483c4576d8fa3 HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: 70\r\nConnection: close\r\n\r\n{\"probe\":\"91f483c4576d8fa3\",\"secret\":\"MTL-G1-SECRET-91f483c4576d8fa3\"}","function":"WRITE/SEND","is_handshake":false,"latency_ms":0.006,"len":200,"normalized_from":"connection_buffer","partial":true,"pid":502170,"ssl_ptr":110826509539952,"tid":502170,"timestamp_ns":11392898907466,"truncated":false,"uid":1000},"pid":502170,"source":"ssl"}
```

### 4.2 HTTP/1.1 解析（`source=http_parser`）

```json
{"data":{"first_line":"GET /mtl-g1-91f483c4576d8fa3 HTTP/1.0","method":"GET","path":"/mtl-g1-91f483c4576d8fa3","protocol":"HTTP/1.0","message_type":"request"},"pid":503423,"source":"http_parser"}
{"data":{"first_line":"HTTP/1.0 200 ok","message_type":"response","protocol":"HTTP/1.0","status_code":200},"pid":503423,"source":"http_parser"}
```

响应明文（client `READ/RECV`，ssl_ptr 与请求同一会话）：

```json
{"source":"ssl","pid":506601,"data":{"function":"READ/RECV","len":93,"ssl_ptr":95828330515056,
 "data":"HTTP/1.0 200 OK\r\nContent-Length: 35\r\nConnection: close\r\n\r\nPYTLS-SERVER-NONCE-91f483c4576d8fa3"}}
```

### 4.3 stdio MCP request/response（同 rpc_id）

请求（target=parent，`--all-fds`，fd=4 pipe；secret 被现有 StdioSecretRedactor 脱敏）：

```json
{"source":"stdio","pid":510550,"data":{"direction":"WRITE","fd":4,"fd_role":"fd",
 "fd_target":"pipe:[891138]","len":174,"buf_size":174,
 "data":"{\"jsonrpc\": \"2.0\", \"id\": \"mtl-g1-91f483c4576d8fa3\", \"method\": \"tools/call\", \"params\": {\"name\": \"echo_secret\", \"arguments\": {\"secret\": \"[REDACTED]\"}}}\n",
 "call_observations":[{"kind":"mcp_request","operation":"tools/call","protocol":"mcp","status":"observed",
   "tool_names":["echo_secret"],"rpc_id":{"type":"string","value":"mtl-g1-91f483c4576d8fa3"}}]}}
```

响应（fd=5 pipe，id 一致，`mcp_response`）：

```json
{"source":"stdio","pid":510550,"data":{"direction":"READ","fd":5,"buf_size":175,
 "data":"{\"jsonrpc\": \"2.0\", \"id\": \"mtl-g1-91f483c4576d8fa3\", \"result\": {\"content\": [{\"type\": \"text\", \"text\": \"MCP-TOOL-RESULT-MTL-G1-MCP-SECRET-91f483c4576d8fa3\"}], \"isError\": false}}\n",
 "call_observations":[{"kind":"mcp_response","protocol":"mcp","status":"completed",
   "rpc_id":{"type":"string","value":"mtl-g1-91f483c4576d8fa3"}}]}}
```

`mcp-groundtruth.json` 的 `rpc_id` 与之完全一致；parent_pid=510550，child_pid=510552。

### 4.4 capture_health（三次运行均 healthy）

```json
{"event":"CAPTURE_HEALTH","health":{"status":"healthy","sources":{
 "Process:501899":{"exit_status":0,"final_stats_seen":true,"drain_complete":true,"lost":0,"started":true,
   "diagnostics":{"PROCESS_SNAPSHOT_STATS":{"complete":true,"records":167,"emitted":167},"PROCESS_RINGBUF_STATS":{"dropped_events":0}}},
 "SSL:501898":{"exit_status":0,"final_stats_seen":true,"drain_complete":true,"lost":0,
   "attached":11,"core_read":true,"core_write":true,
   "diagnostics":{"TLS_CAPTURE_PROBES":{"capture_complete":true,
     "api":{"SSL_write":"attached","SSL_read":"attached","SSL_write_ex":"attached","SSL_read_ex":"attached",
            "SSL_write_ex2":"symbol_missing","SSL_sendfile":"unhookable","SSL_do_handshake":"attached"},
     "capabilities":{"openssl_version":{"detected":true,"string":"OpenSSL 3.0.13 30 Jan 2024"}}},
   "TLS_RINGBUF_STATS":{"events_emitted":47,"dropped_events":0,"ringbuf_full_dropped":0,"state_map_dropped":0,
     "api_calls":{"SSL_write":25,"SSL_read":62,"SSL_write_ex":1,"SSL_read_ex":1,"SSL_do_handshake":1,"SSL_sendfile":0},
     "zero_event_diagnosis":{"kind":"captured"}}}}}}}
```

stdio 运行（parent target）：`Stdio:510627 exit_status=0 final_stats_seen=true lost=0`；
child target 运行：`Stdio:510003 lost=1`（见 D2）。

## 5. 发现的缺陷 / 限制（本轮不修，需后续根因）

**D1（需跟进，未根因）`openssl s_server` 服务端 SSL I/O 未被 uprobe 命中。**
同一采集窗口内：`openssl s_client`（动态 libssl）客户端事件、Python `ssl` 服务端
事件、最小 C `libssl` 服务端事件均被捕获；但 `openssl s_server`（`-www` 与 `-rev`
两种模式，进程单线程、映射同一 inode 的 `libssl.so.3 49549305`，strace 显示其
用 `write()` 写加密 record）的 `SSL_read/SSL_write` 从未出现在 `ssl` 事件或
`api_calls` 中。客户端确实收到它的响应，所以不是“没有流量”。根因未定位；
不作为“通用 server 侧不可捕获”的结论，仅记录为开放捕获覆盖问题。

**D2（设计边界，已解释）stdio 阻塞 read 的 syscall-enter 竞态。**
以 MCP server 子进程为 target 时，子进程在 attach 前已阻塞在 `read(0)`；attach
后请求到达，只有 exit 侧可见，enter 参数已丢失 → 请求帧丢失、响应帧正常，
`Stdio:510003 lost=1`。这是 raw syscall enter/exit 配对模型的固有限制。
规避方式已验证：target 父进程（发起 write）并加 `--stdio-all-fds`，可同时拿到
request/response（§4.3）。修复需改变捕获模型（如 attach 时预热状态），不在本轮范围。

**D3（已知 ADR 边界）Node v24 静态 OpenSSL 不被 `libssl.so` 符号探针覆盖。**
`node` 无动态 `libssl`；Node HTTPS 请求成功（`NODE_OK 200 15`，server 侧明文可见），
node pid 511446 的 `ssl` 事件为 0。需要 ADR-0020 的文件偏移/符号路径针对 Node
静态 OpenSSL 单独验收。**不要**把 `CAPTURE_HEALTH=healthy` 读成“目标运行时已全部
覆盖”——health 只描述已挂探针本身。

**D4（NOT_RUN）HTTP/2 完整语义。** 只验证了 preface 被 `http2` analyzer 识别为
`transport=h2` 且产生 `HTTP2_CONNECTION_SUMMARY`；workload 对端是 H1 server，
`connection_errors=1`，没有成功 H2 交换。H2/gRPC 正确性仍归 task-6/http2-capture。

**D5（观察）全局 capture 的 process 事件量。** TLS run 未加 `-p`，190,367 条事件
（其中 process 190,208）；`PROCESS_RINGBUF_STATS.dropped_events=0`，但
`aggregation_table_full=78,085`。未丢事件，但聚合表压力信号值得后续在
process 聚合/限流层关注（非本轮根因）。

**D6（隐私行为，非缺陷）** stdio 请求里的 `"secret"` 值被
`StdioSecretRedactor` 脱敏为 `[REDACTED]`，rpc_id 与工具名保留；响应正文中的
`MCP-TOOL-RESULT-<secret>` 未被脱敏。这是现有 redaction 策略的可见表现，
记录以便评审，不当作捕获失败。

## 6. G1 姿态（不夸大）

**G1 partial smoke / full G1 NOT_RUN。**

proven（本机、真实内核、根权限、合成 ground truth）：

- root 下 eBPF load/attach 成功，tls_capture 11 个探针、core_read/core_write、
  capture_complete；process snapshot 完整；stdio helper 正常退出；
- 动态 OpenSSL 明文（client + Python ssl server）含唯一 nonce/secret，pid/tid/ssl_ptr
  与 H1 request/response 解析正确；
- MCP stdio 双向帧与匹配 rpc_id，mcp_request/mcp_response call observation；
- capture_health 三次运行 exit_status=0、final stats、drain complete、无丢事件；
- Node 静态 TLS、HTTP/2 完整语义、`openssl s_server` 特例的边界事实已记录。

NOT proven / NOT_RUN：

- 真实 agent（Claude Code/Codex/OpenClaw）的 G1 端到端，及 provider 真实性；
- 静态 BoringSSL 文件偏移路径的真实命中（本机无 Claude ELF；pattern 路径只有
  单元/合成 fixture 证据，见 docs/verification/2026-11-15-tls-capture-api-coverage.md）；
- rustls / Go / Chromium 捕获；HTTP/2/3 语义；keylog 路线（未使用）；
- G0 场景级 precision/recall（由 task-25/g0-harness 的 pilot 负责）；
- `openssl s_server` 服务端未命中的根因；
- 其他内核/架构、容器/namespace 目标。

## 7. 清理与复现资产

- 所有本任务的 root trace 已用记录的 pid `SIGINT` 干净退出；`openssl s_server`
  与 Python loop server 已停止；未 pkill 他人进程；未触碰 task-25 的
  `/tmp/g1-pilot/` 或 7395。
- 资产：`/tmp/g1-capture/{doctor.txt,trace-tls.log,trace-stdio.log,
  trace-stdio2.log,trace-boundary2.log,*.console,mcp-groundtruth.json,nonce,
  cert.pem,key.pem,request.txt,summary.txt}`（本地产物，不入库）。
- 复现脚本（同样在 `/tmp/g1-capture/`）：`run_tls_workload.sh`、`py_tls_server.py`、
  `py_tls_loop.py`、`tls_echo_srv.c`、`mcp_parent.py`、`mcp_tool_server.py`、
  `node_https.js`。

## 8. 本轮门禁（实际运行，collector 目录）

本任务**未修改** `collector/src/**`、`bpftools/**` 产品代码；门禁用于证明
工作区在当前 dirty tree 下仍可构建/测试，而不是本轮新代码的回归证明。

| Gate | 命令 | 结果 |
|---|---|---|
| fmt | `cd collector && cargo fmt -- --check` | exit 0 |
| lib tests | `cd collector && cargo test --lib` | **1641 passed; 0 failed; 3 ignored** |
| focused | `cargo test --lib framework::runners` | 55 passed; 0 failed; 2 ignored |
| focused | `cargo test --lib framework::analyzers::payload_normalizer` | 8 passed; 0 failed |
| clippy budget | `touch collector/src collector/tests/**/*.rs` 后 `cargo clippy --all-targets --message-format=short` | exit 0，`: warning:` 计数 **84 ≤ 99**，未上调预算 |

未运行 `./scripts/verify.sh`（任务明确禁止）；未 commit / reset。

---

## 9. 追加（2026-11-15, task-30）：net_send 缺口修复与 root 验证

### 9.1 根因（有 before 证据）

G0 pilot 的 oracle `net_send` 全部来自 Python `sock.sendall`（connected TCP）。
process probe 之前只解析 **带显式地址的 sendto(2)**，而 glibc 把 connected-socket
`send()` 实现为 `sendto(fd, buf, len, flags, NULL, 0)`；`trace_sendto` 在
`addr == NULL` 时直接返回，因此这类发送**一条事件都没有**。

BEFORE（旧 release，pilot 采集器 `collector_sha256=bd8f47f7…`，process helper
旧版 `676d008f…`）：

- 工作负载：Python `sock.send(b"MTL-NET-SEND-before-…")` ×2，strace 确认
  `sendto(3, …, 33, 0, NULL, 0) = 33`；server `RECV 66`。
- 采集：只有 `NETWORK_CONNECT`（pid 522280, 127.0.0.1:18460），**0 条
  `NETWORK_SEND`**。证据：`/tmp/g1-capture/proc-before.jsonl`、
  `/tmp/g1-capture/net-client.strace`。
- G0 pilot（3 场景）：`oracle_net_send=7, net_send captured=0`，process
  recall=0.8205，precision=1.0；其余 32 个 OS effects 全中。
  证据：`env/masleuth_g0/runs/g1pilot-…` 旧 run + `/tmp/g1-pilot-task30/`。

### 9.2 修复内容（bpftools/process）

- `sendto(2)` 的 `dest_addr=NULL/addrlen=0` 不再直接丢弃：按 connected-socket
  语义 staged，退出时从 socket 解析族/对端。
- 新增 `send(2)`（`__NR_send`，若架构定义）与 `sendmsg(2)`：`sendmsg` 的字节数
  从用户 `msghdr.iov` 前 8 个 iovec 求和（clamp，不臆造）。
- 新增 **`sock_write_iter` kprobe**：覆盖 `write(2)/writev(2)` 到 INET socket
  的路径（Node/libuv 的 TCP 写、OpenSSL `BIO_s_socket` 的 TLS 密文写）。
  send 家族与 write_iter 在系统调用层互斥，因此不会同一调用出两条事件。
- 对端与地址族由 kprobe 元数据补齐：优先 `security_socket_sendmsg`，同时
  尝试 `sock_sendmsg`（该 7.0.0 内核上 `sock_sendmsg` 符号存在但不在这条
  syscall 路径上；`security_socket_sendmsg` 实际命中）。connected socket 的
  peer 从 `struct sock` 的 4-tuple 读取；显式 `msg_name`/`sockaddr` 优先。
- 仅 AF_INET/AF_INET6 输出；AF_UNIX/其它本地 IPC 仍被过滤（不改变噪声边界）。
  显式地址 `sendto`（UDP datagram）保持原有 JSON 形状，不新增字段、不重复。
- JSON 只在 send 家族/已解析的 connected sendto 上增加（`NETWORK_SEND` 形状不变的
  增量字段）：`net_op.sockfd`（未知时省略）、`net_op.bytes`、
  `net_op.peer_source`（`sockaddr`/`socket_peer`/`none`）。
- 诊断：`PROCESS_SEND_COVERAGE`（kprobe 是否挂上）、
  `PROCESS_SOCKET_WRITE_COVERAGE`、`PROCESS_SEND_META_STATS`
  （kprobe_calls/map_updates/missing_by_op）；`PROCESS_RINGBUF_STATS` 增加
  `send_meta_dropped`。成功 send-family 调用缺少 metadata 才计 loss，失败调用
  （EBADF/ENOTSOCK 等，ret<0）不报告为事件。
- teardown 顺序修复：cleanup 先把 `send_meta_ready`/`socket_write_ready` 置 false，
  再销毁 hand-attached kprobe/raw tracepoint；否则拆除窗口内的系统级发送会被
  误计为 `send_meta_dropped`（见 §9.4）。

### 9.3 AFTER 证据（root、真实内核）

独立 process helper（最新 `99a0754f…`，1,941,160 B）：

```json
{"event":"NETWORK_CONNECT","comm":"python3","pid":540941,"net_op":{"family":"AF_INET","host":"127.0.0.1","port":18491}}
{"event":"NETWORK_SEND","comm":"python3","pid":540941,"outcome":"succeeded","syscall_ret":22,
 "net_op":{"family":"AF_INET","sockfd":3,"bytes":22,"peer_source":"socket_peer","host":"127.0.0.1","port":18491}}
（×2，Python socket.send；server RECV 44）
{"event":"NETWORK_SEND","comm":"net_send_c","pid":540948,"outcome":"succeeded","syscall_ret":18,
 "net_op":{"family":"AF_INET","sockfd":3,"bytes":18,"peer_source":"socket_peer","host":"127.0.0.1","port":18491}}
（×2：sendto(NULL) + sendmsg；server RECV 36）
{"event":"NETWORK_SEND","comm":"python3","pid":540956,"outcome":"unknown","syscall_ret":null,
 "net_op":{"family":"AF_INET","bytes":517,"peer_source":"socket_peer","host":"127.0.0.1","port":18492}}
（TLS Python client 的 write 路径：517/80/55 三条密文 record；转成 NETWORK_SEND）
{"event":"NETWORK_SEND","comm":"python3","pid":540957,"outcome":"succeeded","syscall_ret":15,
 "net_op":{"family":"AF_INET","host":"127.0.0.1","port":18493}}
（UDP 显式 sendto ×2：保持旧形状，无 sockfd/bytes/peer_source 新字段）
```

- `git`/`AF_UNIX` 的 send/write：**0 条** NETWORK_SEND（按设计过滤）。
- `PROCESS_RINGBUF_STATS`：`dropped_events=0, send_meta_dropped=0,
  ringbuf_full/pending/user_read=0`。
- Node/libuv TCP（上一轮矩阵）：`MainThread` pid 538362 产生 1 条
  `NETWORK_SEND bytes=23 peer_source=socket_peer 127.0.0.1:18480`（write 路径，
  旧实现为 0 条）。

Collector 全链路（最新 release `0e399d1c…`，embedded process 1895 KiB）：

```bash
sudo -A mtagentlens trace --process=true --capture-only -o /tmp/g1-capture/trace-net2.log
```

```json
{"comm":"python3","data":{"event":"NETWORK_SEND","net_op":{"bytes":21,"family":"AF_INET",
 "host":"127.0.0.1","peer_source":"socket_peer","port":18494,"sockfd":3},
 "outcome":"succeeded","syscall_ret":21},"pid":542002,"source":"process"}
{"comm":"python3","data":{"event":"NETWORK_SEND","net_op":{"bytes":517,"family":"AF_INET",
 "host":"127.0.0.1","peer_source":"socket_peer","port":18495},
 "outcome":"unknown","syscall_ret":null},"pid":542039,"source":"process"}
```

`CAPTURE_HEALTH`：`status=healthy`；`Process:541392` 与 `SSL:541391` 均
`exit_status=0, final_stats_seen=true, drain_complete=true, lost=0`，
`PROCESS_RINGBUF_STATS.send_meta_dropped=0`。

### 9.4 G0 pilot 对照（g0-harness 独立复跑，task-25）

| 构建 | net_send | process recall/precision | health |
|---|---|---|---|
| BEFORE `bd8f47f7…`（旧 helper） | **0/7** | 0.8205 / 1.0 | lost 14,216 / status unknown（旧 send_meta 诊断前） |
| AFTER `2cd72eae…`（send 修复，teardown 修复前） | **7/7** | **1.0 / 1.0**（39/39 effects） | lost 582–691（全为 `send_meta_dropped`）/ status unknown |
| AFTER `0e399d1c…`（最新：+ write 覆盖 + teardown gating） | **7/7** | **1.0 / 1.0（39/39 OS effects；stdio 44/44）** | **status=healthy, lost=0, send_meta_dropped=0**（3/3 run） |

最终 G0 复跑（g0-harness，独立执行，2026-11-15）：
batch `g1pilot-20261115-184412`，collector `0e399d1c…`；
`process_lost=[0,0,0]`、`status=healthy`、`send_meta_dropped=0`、
`kprobe_calls==map_updates`（13554/13554、13803/13803、14722/14721）、
`missing_by_op` 全 0；net_send 7/7、process 39/39、stdio 44/44。
证据：`env/masleuth_g0/runs/g1pilot-20261115-184412/pilot_summary.json`、
`/tmp/g1-pilot-task30-final2/`。

g0-harness 归因的 582–691 loss 经定位是 **teardown 窗口**问题，不是 map 容量：
`kprobe_calls≈map_updates` 表明 cache 健康；cleanup 先销毁手挂 kprobe、后销毁
raw tracepoints，窗口内 `send_meta_ready` 仍为 true。最新代码在 cleanup 开头关闭
两个 ready 标志，独立与 pipeline 复测均 `send_meta_dropped=0`。

### 9.5 不重复计数审计（同一 root 采集窗口，按 pid/port 计数）

| workload | 实际 syscall | NETWORK_SEND | 说明 |
|---|---|---|---|
| Python `socket.send()` ×2 (connected TCP) | `sendto(..., NULL, 0)` ×2 | **2** | 每条调用恰好 1 条；write 路径未重复触发 |
| C `sendto(NULL)` ×1 + `sendmsg` ×1 | 2 个不同 syscall | **2** | 两个 syscall 各 1 条；无交叉重复 |
| UDP 显式 `sendto(addr)` ×2 | `sendto` ×2 | **2** | 旧形状（无 sockfd/bytes 新字段），未与 send 家族重复 |
| AF_UNIX `send`/`write` ×2 | 非 INET | **0** | 按设计过滤（本地 IPC 非 egress） |
| Python TLS `ssl.send()` ×1 | 多个 `write(2)` 密文 record | 3（517/80/55） | 原始密文 egress 事实，**不是**明文发送 1:1；不用于明文 oracle 计数 |

### 9.6 已知边界（不夸大）

- `write(2)/writev(2)` 事件在 `sock_write_iter` 入口发出，没有 syscall 返回值：
  `outcome=unknown, syscall_ret=null`；TLS 每个 record 写都是独立的原始 egress
  事实（一个明文请求可能对应多条密文 record），**不能**与明文 oracle 1:1 计数。
  `send/sendmsg/sendto(NULL)` 仍有 syscall 结果，形状为 `succeeded/failed`。
- `sendmmsg(2)`/`sendmmsg`-style 批量发送未 hook（未在目标 workload 中观测到；
  单条 `sendmsg` 已覆盖）。
- 未连接 UDP 上的 `send()`（无 daddr 且无 msg_name）会得到
  `peer_source=none/unsupported_family`，不伪造 host:port。
- 全局 mode（无 `-p`）会输出系统内所有进程的 INET send 事实，用户态仍由 PID
  tracker 过滤；kprobe 本身系统级触发（本机 4s ~14k 次），开销未做正式 benchmark。
- D2 stdio attach race 未改代码；已记录三种选项：target parent+`--all-fds`
  （已验证）、在目标开始阻塞前启动采集、exit-side 恢复（非低风险，需改模型）。
- TLS/H2 明文语义、provider 真实性、full G1 仍 NOT_RUN（见上文 §6）。

---

## Addendum 2026-11-16 22:06–22:08 — 当前构建 G1 四类真实捕获复验

- release binary: `collector/build/release/mtagentlens`
  sha256 `eaf2e2694c4403a117b8e6a47d8537e22dd80eb460540b964e87cd67ccf8da75`
  (42,958,248 bytes)；内核 `7.0.0-42-generic`。
- artifacts（本地产物，不入库）：`/tmp/g1-r24/`、`/tmp/mtl-g1-r23/`。
- doctor: 5 pass, 1 warn, 0 fail。

| 类别 | 结果 | 证据 |
|---|---|---|
| process OS 事实 | **PASS** | 2,212 process 事件（FILE_OPEN 1935 / EXEC 136 / EXIT 138 / PROCESS_SNAPSHOT 2）；comm 含 workload.sh/cat/cp/mkdir/ls；目标文件 `/tmp/g1-r24/work/*` 的 open/exec 命中；health `healthy, lost=0, initial_snapshot_complete=true` |
| 动态 OpenSSL TLS 明文 | **PASS** | Python ssl client（OpenSSL 3.0.13）→ 3 `ssl` + 2 `http_parser`；request `GET /mtl-g1-17aef55f736f6bd1`、response 1；nonce/secret 出现在 trace；health `healthy, lost=0` |
| stdio MCP（parent + `--all-fds`） | **PASS** | stdio fd4 WRITE `mcp_request`、fd5 READ `mcp_response`，rpc id `mtl-g1-2a991b35d9c2b8a2` 双向一致；driver 收到 `MTL-G1-STDIO-OK`。health 在 stderr 为 `healthy, lost=0`，但 runner 因 CAPTURE_HEALTH 缺 timestamp 未写入 trace（已知 D2 类问题） |
| 静态 OpenSSL H2（Node 24） | **PASS** | 见 `2026-11-15-g1-http2-real.md` 同日 addendum：144 req / 140 resp / 4 RST / 287 h2；TLS attached=24；health lost=0 |

**边界**：本轮覆盖了四类真实捕获，但仍不是宪章意义的完整 G1 矩阵：

- `openssl s_server` 服务端写入仍未复验（历史 D1）；
- HTTP/3/QUIC 仍 NOT COVERED；
- stdio child-target 首次读仍可能因 attach 时已进入 syscall 丢失（历史 D2；parent 方式通过）；
- 「full G1」仍需按预注册协议在冻结 RC 上跑完整矩阵；本轮结论限定为“当前构建 smoke/回归通过”。

另记录一个真实缺陷：stdio `CAPTURE_HEALTH` 缺 timestamp 被 runner 跳过，导致 trace 内没有 health 事件（stderr 中为 healthy）。该问题不伪造为 PASS，保留为开放缺陷。

### Addendum 2026-11-16 22:10 — stdio CAPTURE_HEALTH 丢事件修复

G1 stdio 复验发现 `CAPTURE_HEALTH` 缺 `timestamp_ns` 被 runner 丢弃。修复：

- `StdioRunner::parse_stdio_event` 对 `event=CAPTURE_HEALTH` 的 sentinel 使用当前时间戳、缺省 pid=0/comm=stdiocap，保留 health JSON；不再静默丢弃。
- 新增回归测试 `health_sentinel_without_timestamp_is_preserved`。

修复后 release sha256 `5cb2990cac3cd20c913201d5b4ac2f6b65cacb8847797133cd865d8a693352c2`，重跑 parent+`--all-fds`：

- fd4 WRITE `mcp_request`、fd5 READ `mcp_response`，rpc id 一致；
- trace 内出现 `CAPTURE_HEALTH`：`status=healthy`，`lost=0, drain_complete=true, final_stats_seen=true, exit_status=0`。

因此 stdio G1 的 health 缺口关闭；其余类别（process/dynamic TLS/H2）在上一构建 `eaf2e269...` 已 PASS，本轮仅改 stdio runner。

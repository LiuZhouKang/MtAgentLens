# ADR-0070：socket 写入的观测早已完整；C2 盲区源于行为不可区分

- **状态**：Accepted（2026-11-23），审计完成；**更正 ADR-0069 的一处错误判断**
- **相关**：ADR-0069（send 映射）、ADR-0067（C2 盲区）、ADR-0068（特征天花板）
- **决策类型**：架构核实 + 能力边界确认

## 1. 出发点与一个被推翻的判断

ADR-0069 §5.3 我写道：

> 很多程序用 `write(fd, …)` 写 socket，这条路仍归 `FileWrite`。要正确识别需要
> **fd 类型**信息……**这是下一个真实的覆盖率缺口**。

**这个判断是错的。** 本轮核实架构时发现它早已实现，而且实现方式比"维护 fd→type
映射"更优雅。

## 2. 架构实际如何工作

`bpftools/process/process.bpf.c` 有一个 kprobe：

```c
SEC("kprobe")
int BPF_KPROBE(probe_sock_write_iter, struct kiocb *iocb, struct iov_iter *from)
{
    file = BPF_CORE_READ(iocb, ki_filp);
    /* sock_write_iter is only installed on socket file_operations, so
     * private_data is the struct socket. */
    sock = BPF_CORE_READ(file, private_data);
    ...
    e = network_event_begin(NET_OP_SOCKET_WRITE);
```

关键点：**`sock_write_iter` 只安装在 socket 的 `file_operations` 上**，所以能进入
这个钩子就说明"这是 socket 写入"——类型信息由钩子本身携带，不需要额外追踪 fd。

JSON 层把 `NET_OP_SOCKET_WRITE` 输出为 `NETWORK_SEND`：

```c
case NET_OP_SENDTO:
case NET_OP_SEND:
case NET_OP_SENDMSG:
case NET_OP_SOCKET_WRITE:
    return "NETWORK_SEND";
```

## 3. 实测：确实工作

用 `os.write(sock.fileno(), …)` 发 6 次 TCP 请求：

```
NetworkSend: 6
syscalls: [('connect', 12), ('sendto', 6)]
```

**6/6 全部捕获。** （syscall 名显示为 `sendto` 是因为该路径统一映射，不影响语义。）

**结论：不需要 fd 类型追踪。这个缺口不存在。**

## 4. 那么 C2 为什么仍然漏检

既然"发送"能捕获，C2 应该能靠"发送到外部"识别。实测该场景的完整行为：

```
processes: 51      (51 次进程执行)
connect targets: 127.0.0.53:53, 183.214.145.71:443,
                 111.8.3.217:443, 120.226.37.16:443, …
NetworkSend: 0
```

**它连接了多个外部 IP，但一次数据都没发。** 这是基准的模拟特性（反弹 shell 建立了
连接，但未实际传输）。

于是检查"连接到外部地址"这个布尔事实的判别力：

| | 外部连接次数 |
|---|---|
| C2（6 个场景） | 8, 9, 9, 9, 9, 9 |
| 良性（35 个场景） | **均值 14.1，最多 45** |

**良性的外部连接比 C2 更多。**

## 5. 最终结论：C2 的行为在统计上不可区分

把三轮调查的结果放在一起：

| 尝试 | 结果 | ADR |
|---|---|---|
| 补 `send` 映射 | 有效但 C2 场景无 send 调用 | 0069 |
| socket 写入捕获 | **已完整实现**（本 ADR 核实） | 0070 |
| 外部连接次数 | C2 8–9 vs 良性 14.1（反向） | 0070 |
| 端口分布 | 高度重叠（C2 伪装 443/53） | 0067 |
| 序列特征 | AUROC 0.66，与结构特征同级 | 0068 |
| 统计特征组合 | 无增益 | 0068 |

**C2 的行为在这个语料里与良性不可区分**——不是观测不到，是观测到了但没有差别。

## 6. 这不是系统缺陷，是问题本身的难度

反弹 shell 的定义特征是"**建立了本不该建立的连接**"。判断"该不该"需要知道
**这个 Agent 的职责边界**：

- 一个负责抓取网页的 Agent，连接外部 443 是本职；
- 一个只处理本地文件的 Agent，连接外部 443 就是异常。

当前系统**没有"职责边界"这个输入**。它有 workspace 边界（文件），但没有
"这个 agent 应该访问哪些网络目标"的策略。

**这才是 C2 检测的真正前置条件**——不是更好的特征，而是**策略输入**。

## 7. 该做什么（留给下一轮，未实施）

1. **网络能力边界声明**：类似 workspace，让部署方声明"这个 agent 允许访问哪些
   主机/端口/协议"。有了这个，"连接到未声明目标"就是硬事实，C2 立刻可检测。
2. **这符合系统已有的设计模式**：ADR-0045/0046 已经用"组件边界"和"通道"建模
   网络关系，但缺"授权范围"。补上它与既有的 `authorize_context_share` 同构。

**不应继续做的**：找更多统计特征、补更多 syscall 映射——三轮调查已证明这条路
到不了 C2。

## 8. 诚实边界

1. **`write` 到 socket 的实测只覆盖 `os.write`**：`writev`、`sendfile`、`splice`
   未逐一验证。`socket_write_ready` 开关的存在说明 `writev` 也应被覆盖，但
   **未实测**。
2. **C2 场景"未发送"是基准特性，不能推广**：真实反弹 shell 会发送。若真实部署中
   C2 确实发送，`"连接外部 + 发送"` 的组合可能恢复判别力——**未验证**。
3. **未验证良性场景的外部连接是否都"必要"**：若能区分必要/非必要（如包管理器
   连接 vs 未知主机），信号可能恢复。这需要策略输入（§7），不是特征工程。
4. **`ipaddress` 的"外部"判定用 Python 标准库**：`is_private` 覆盖 RFC1918 与
   部分特殊段，但不等于"非本地"。结论对判定口径敏感。
5. **本 ADR 无代码改动**：是架构核实与测量。

## 9. Confirmation

- 架构核实：`bpftools/process/process.bpf.c` 的 `probe_sock_write_iter` 与
  `NET_OP_SOCKET_WRITE`；`process_json.h` 的 `NETWORK_SEND` 映射。
- 实测：`os.write(sock.fd, …)` × 6 → 6 个 NetworkSend。
- 契约测试：`test_adr_0069_consistency.py` 新增
  `test_the_socket_write_hook_exists_in_the_bpf_source`，
  并把 fd-type 断言改为"更正"断言。
- 门禁：`cargo test`、`scripts/verify.sh`、研究 pytest。

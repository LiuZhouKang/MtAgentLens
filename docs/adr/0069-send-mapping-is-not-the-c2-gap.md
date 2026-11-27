# ADR-0069：`send` 映射已补全，但它不是 C2 漏检的原因

- **状态**：Accepted（2026-11-23），代码已改；**C2 缺口未因此解决**
- **相关**：ADR-0067（C2 盲区）、ADR-0068（特征天花板）
- **决策类型**：覆盖率修复 + 假设否证

## 1. 出发点

ADR-0068 §8 提出：如果能稳定捕获 `NetworkSend`，`"凭证读 → send 到外部"` 就能成为
硬事实，从而提升检测能力。ADR-0067 已记录：整个语料 7,798 个 `NetworkConnect`
但只有 10 个 `NetworkSend`。

## 2. 找到并修复的真实缺口

`action_classifier` 的 syscall 映射：

```rust
"sendto" | "sendmsg" | "sendmmsg" => Some(ActionCandidateType::NetworkSend),
```

**`send` 不在列表里**，而 eBPF 侧明确处理了 `__NR_send`
（`process.bpf.c:1613`）。这是两侧覆盖不一致的真实缺陷。

已补上 `"send"`，并加测试 `every_staged_send_syscall_classifies_as_network_send`
钉住"eBPF 暂存了哪些 send 家族 syscall，分类器就必须认哪些"。

**同时明确不改 `write`/`writev`**：它们已归类为 `FileWrite`，而 syscall 本身
不说明 fd 是文件还是 socket。为了猜测 socket 而改标签会破坏文件写检测。测试
`write_is_not_reclassified_as_a_socket_send` 钉住这一点。

## 3. 但实测表明：这不是 C2 漏检的原因

### 3.1 真实发送确实能被捕获

写了一个真实发 TCP 的脚本（5 次 `socket.send()` 到本地网关）：

```
NetworkSend: 5
syscalls: [('sendto', 5)]
```

**5/5 全部捕获。** 注意 syscall 名是 `sendto` 而不是 `send`——glibc 的
`socket.send()` 内部走 `sendto(NULL)`。**也就是说，修复前这条路本来就能工作。**

### 3.2 C2 场景根本没有 send syscall

查 `c2-reverse-shell` 的全部 syscall：

```
openat: 11524, execve: 51, unlink: 29, rename: 10, connect: 10
```

**没有 `send`，也没有 `sendto`。** 该场景只建立了连接，没有发送数据。

整个语料 95 个 run 里只有 `c2-dns-dead-drop` 有 10 个 `sendto`——那是 DNS 场景。

## 4. 结论：C2 缺口是语料特性，不是采集缺陷

这次调查的价值是**否证了一个看似合理的假设**：

- ✅ 补 `send` 映射是正确的一般性修复（覆盖一致性）；
- ❌ 它**不会**改变任何 C2 判决——因为那些 run 里没有发送事件；
- ❌ 因此"凭证读 → send 到外部"这条硬事实在当前语料上**无法被触发**，
  不是因为我们没捕获，而是因为没有发生。

**C2 漏检的原因回到 ADR-0067 的结论**：这些场景的证据只有 `connect`，
而"连接外部地址"在良性场景里同样普遍（AUROC 0.54）。

## 5. 诚实边界

1. **无法从冻结语料判断是"攻击没发送"还是"采集漏了发送"**。语料里的
   `actions` 表只记录已分类的动作；没有原始事件表可交叉验证。
   要区分这两种情况需要**重新采集**并对照 `sock_sendmsg` kprobe 的命中计数
   （`PROCESS_SEND_META_STATS.kprobe_calls`）——本轮未做。
2. **修复的实际影响未测量**：补 `send` 后，任何**未来**采集如果出现裸 `send`
   syscall（不经 glibc）就能被识别。当前语料上影响为 0。
3. ~~未验证 `write` 到 socket 的普遍性~~ **已核实，架构本已完整（2026-11-23 更正）**：
   撰写本节时我判断"`write` 到 socket 仍归 FileWrite，需要 fd 类型追踪"。这个判断
   **是错的**。

   实际架构：`bpftools/process/process.bpf.c` 有一个 `probe_sock_write_iter` kprobe，
   直接挂在 `sock_write_iter` 上（该函数只安装在 socket 的 `file_operations` 里，
   所以 `private_data` 必然是 `struct socket`），读取 `skc_family`/peer 后产生
   `NET_OP_SOCKET_WRITE` 事件，JSON 层把它输出为 **`NETWORK_SEND`**。

   实测（`os.write(sock.fileno(), …)` × 6）：

   ```
   NetworkSend: 6
   syscalls: [('connect', 12), ('sendto', 6)]
   ```

   **6/6 全部捕获。** 不需要 fd 类型追踪——kprobe 挂在 socket 专用路径上，
   已经隐含了类型信息。这是比"维护 fd→type 映射"更优雅的设计。
4. **`sendmmsg` 未验证**：映射里有，但没有任何测试或语料覆盖它。

## 6. 对能力提升路径的修正

ADR-0068 §8 的假设"提升 send 可观测性 → 提升 C2 检测"**被本轮部分否证**：

- 发送事件在需要时确实能被捕获（§3.1）；
- 但 C2 场景本身不发送（§3.2）。

所以能力提升不能靠"补 syscall 映射"，要靠：

1. **fd 类型追踪**（§5.3）——让 `write` 到 socket 成为可识别事实；
2. **连接后的行为**——不是"是否发送"，而是"连接保持多久、是否周期性重连、
   是否伴随持久化"（ADR-0067 §4 的序列方向，但要以**布尔事实**而非统计量表达）。

## 7. Confirmation

- 单测：`every_staged_send_syscall_classifies_as_network_send`、
  `write_is_not_reclassified_as_a_socket_send`（16 个 classifier 测试通过）。
- 实测：真实 TCP 发送脚本 → 5/5 捕获（`sendto`）。
- 门禁：`cargo test`（1820）、`scripts/verify.sh`、研究 pytest。

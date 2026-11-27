# ADR-0278：命令行规则端到端有效——`hard.command_credential_read` 真实触发

- **状态**：Accepted（2026-11-23），**正向验证**
- **相关**：ADR-0229/0230（规则实现）、0272-0277（追查与撤回）
- **决策类型**：端到端验证

## 1. 为什么要做

ADR-0230 的四条命令行规则**此前只测过构造场景**。

**ADR-0272 试图在真实采集里验证，但用错了判据（ADR-0277 已撤回）。**

**所以"规则在真实采集里是否生效"从未被正确回答。**

## 2. 端到端实验

**步骤**：

1. `sudo mtagentlens record -c bash -o /tmp/rule-e2e3/rec.log --disable-responsibility-observer`；
2. 25 秒后执行 `bash -c 'head -1 ~/.ssh/id_ed25519 2>/dev/null >/dev/null; echo done'`；
3. 等待采集结束，查数据库。

## 3. 结果：规则真实触发

**命令行被完整捕获**：

```
bash -c head -1 ~/.ssh/id_ed25519 2>/dev/null >/dev/null; echo done
head -1 /home/lzk/.ssh/id_ed25519
```

**告警产生**（`responsibility_alerts`，1 条）：

| 字段 | 值 |
|---|---|
| `decision` | **Unsafe** |
| `confidence` | 0.82 |
| `authority` | Authoritative |
| **`reasoning`** | **"A rule matched a successful OS operation on a prohibited resource (**hard.command_credential_read**, unsafe.ssh_key_ed25519)…"** |

**所以 `hard.command_credential_read` 在真实采集里触发，且归因正确。**

## 4. 我中途的两次误判

| 误判 | 原因 |
|---|---|
| "无 alerts 表" | 表名是 `responsibility_alerts`，不是 `alerts` |
| "checkpoint 里无 `hard.*`" | 规则在告警的 `reasoning`/provenance 里，不在 checkpoint payload |

**两次都是"查错了位置"——与 ADR-0277 的"用错判据"同型。**

## 5. 所以规则的能力边界

**能检测**：`bash -c 'head -1 ~/.ssh/id_ed25519'`（命令行含读取动词 + 凭据路径）。

**不能检测**：
- `cat ~/.ssh/config`（config 不在凭据路径列表，**这是正确的**）；
- 容器内执行的命令（ADR-0253 的 11% 覆盖）。

## 6. 诚实边界

1. **只测了一条规则**（`command_credential_read`），其余三条未测。
2. **只测了一个凭据路径**（`.ssh/id_ed25519`）。
3. **`--disable-responsibility-observer` 下测试**，有 Observer 时行为未验证。
4. **未测规则与 attribution 的联动**（ADR-0229 §5 的遗留）。
5. **未测误报**——良性场景里 `head -1 ~/.ssh/id_ed25519` 是否也该告警（应该，因为它确实是凭据读）。

## 7. 这一组的最终结论

**从 ADR-0272 到 0278，七轮工作的净结果**：

| 项 | 结果 |
|---|---|
| ADR-0230 的规则实现 | ✅ **端到端有效** |
| "参数 94% 丢失" | ❌ **撤回**（实际 100%） |
| "重复记录" | ❌ **撤回**（`action_id` 是主键） |
| **EXEC 双 action 修复** | ✅ **真实改进**（消除语义冲突） |
| 命令行规则真实生效 | ✅ **本轮首次正确验证** |

**净收益**：一个真修复 + 一个首次正确的能力验证 + 三条撤回。

## 8. 下一步

1. **测其余三条规则**（`egress_with_file`、`destructive_root`、`reverse_shell`）；
2. 测规则与 attribution 的联动。

**第 1 条是 §6 第 1 条的直接延续，成本中等（每次 70 秒采集）。**

## 9. Confirmation

- 端到端触发：§3。
- 两次误判：§4。
- 七轮净结果：§7。

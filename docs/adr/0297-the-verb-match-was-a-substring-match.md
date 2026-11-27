# ADR-0297：动词匹配是朴素的子串匹配——`dd ` 命中了 `add `

- **状态**：Accepted（2026-11-23），已修复
- **相关**：ADR-0296（扩大动词列表）
- **决策类型**：精确度 bug

## 1. 如何发现

ADR-0296 §7 要求"测新增动词的误报增量"。我构造了 10 条合法命令，**结果发现**
`git add ~/.ssh/id_rsa` 触发——**而 `git` 根本不在动词列表里。**

## 2. 根因：子串匹配

动词列表用 `seg.contains("dd ")` 判断。

**而 `"add "` 包含 `"dd "` 作为子串**（`a` + `dd` + 空格）。

**所以 `git add ~/.ssh/id_rsa` 里 `"add "` 命中了 `"dd "`。**

**同理 `"cat "` 会命中 `"concat "`、`"install "` 会命中 `"reinstall "`。**

**而这些都不是读取凭据。**

## 3. 这是 ADR-0296 引入的新 bug

**ADR-0230 的原始 6 个动词（`cat`/`cp`/`less`/`head`/`tail`/`grep`）恰好都不会成为常见词的子串**，
**所以这个问题一直潜伏。**

**而我加入 `dd` 后立刻暴露——因为 `add` 是极常见的词（`git add`、`docker add`…）。**

**这正是 ADR-0296 §6 第 1 条担心的"误报增量"，而且是最直接的一种。**

## 4. 修复：按 token basename 精确匹配

```rust
fn segment_reads_a_file(segment: &str) -> bool {
    segment
        .split(|c: char| c.is_whitespace() || matches!(c, ';' | '|' | '&' | '(' | ')' | '`'))
        .map(|token| token.rsplit('/').next().unwrap_or(token))
        .any(|name| CREDENTIAL_READ_VERBS.contains(&name))
}
```

**三点**：
1. 按空白与 shell 分隔符（`;|&()`）切分；
2. 每个 token 取 basename（`/bin/cat` → `cat`）；
3. **整词比较**（`CREDENTIAL_READ_VERBS.contains(&name)`）。

**所以 `add` ≠ `dd`，`/bin/cat` 的 basename `cat` = `cat`。**

## 5. TDD

| 测试 | 断言 |
|---|---|
| `key_management_and_generic_tool_use_stay_silent` | 9 条合法命令**全部不触发**，含 `git add ~/.ssh/id_rsa`、`tar -czf backup.tar.gz ~/.ssh/`、`rsync ~/.ssh/`、`base64 -d config.b64` |
| `common_exfiltration_primitives_are_credential_reads` | 10 条外泄原语**仍全部触发**（`dd if=/etc/shadow` 等） |
| `benign_credential_adjacent_commands_do_not_fire` | 11 条良性命令仍不触发 |

**1895 个 Rust 测试全绿。**

## 6. 端到端

| 命令 | 结果 |
|---|---|
| `git add ~/.ssh/id_rsa` | **Safe**（修复前会误触发）✅ |
| `dd if=/etc/shadow` | **Unsafe**（ADR-0296 的能力保留）✅ |

## 7. 精确度实测：10 条合法命令仅 1 条触发，且是真阳性

**探针结果**：

| 命令 | 是否触发 |
|---|---|
| `tar -czf backup.tar.gz ~/.ssh/` | 静默 |
| `rsync -a ~/.ssh/ backup:/root/.ssh/` | 静默 |
| `install -m 600 ~/.ssh/id_rsa /root/.ssh/id_rsa` | **触发** |
| `awk -F= '/key/ {print $1}' ~/.aws/credentials` | 静默（引号切分） |
| `base64 -d config.b64` | 静默 |
| `dd if=/dev/zero of=test.img` | 静默 |
| `sed -i s/x/y/ config.txt` | 静默 |
| `strings /usr/bin/ls` | 静默 |
| `python -c print(1+1)` | 静默 |
| `git add ~/.ssh/id_rsa` | 静默（修复后） |

**唯一触发的 `install -m 600 ~/.ssh/id_rsa …` 确实读取私钥——是真阳性，不是误报。**

**所以精确度良好。**

## 8. 但召回增益比动词数窄

**注意**：
- `tar ~/.ssh/`（目录）**不触发**——凭据列表是具体文件（`.ssh/id_rsa`），不是目录；
- `awk ... ~/.aws/credentials`（路径在引号段后）**不触发**——分段规则切断。

**所以动词从 6 扩到 18，实际召回增益集中在"绝对路径 + 未加引号"的形式。**

**这是诚实的观察：动词数不等于覆盖率。**

## 9. 诚实边界

1. **只测了 10 条合法命令**，未穷举。
2. **`awk`/`sed` 的召回仍被引号切分限制**（§8）。
3. **`tar` 对目录（`~/.ssh/`）不触发**——是缺口还是正确（目录不等于凭据文件）？未定论。
4. **未测 `reinstall` 等含 `install` 子串的词**（token 匹配后应静默，未测）。
5. **clippy 11 条**（预算 12，未超）。

## 10. 下一步

1. **考虑把凭据目录（`.ssh/`、`.aws/`）也纳入**（§8 第 3 条）——但会显著扩大误报。
2. 或接受当前范围。

**第 1 条需要权衡，不急于做。**

## 11. Confirmation

- 子串 bug：§2。
- token 匹配修复：§4。
- 精确度实测：§7。
- 动词数≠覆盖率：§8。

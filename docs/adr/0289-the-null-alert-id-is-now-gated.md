# ADR-0289：`alert_id: null` 现在有门禁

- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0288（9 个采集无 alert 行）
- **决策类型**：门禁

## 1. 缺什么

ADR-0288 §7.1 确认 API 能正确返回 `{"decision":"Uncertain","alert_id":null}`。

**但那只是代码看起来对——没有任何测试覆盖它。**

**`web.rs` 的两个 verdict 测试都插入了带 `final_alert_id` 的行。**

**所以若有人把 `Option<String>` 改成 `String` 并用 `unwrap_or_default()`，
测试不会发现。**

## 2. 新增测试

```rust
fn final_verdict_is_served_when_there_is_no_alert_id() {
    // 插入一行 decision='Uncertain' 但无 final_alert_id
    // 断言 verdict 可读、decision 正确、alert_id 是 null
}
```

**断言 `verdict["alert_id"].is_null()`** —— 而不是 `""` 或缺失。

## 3. 反证有效

**临时把实现改成 `unwrap_or_default()`**（把 `null` 变成 `""`）：

```
thread '...final_verdict_is_served_when_there_is_no_alert_id' panicked:
a missing alert id must be null, not absent:
  {"alert_id":"","authority":"Unavailable","decision":"Uncertain","severity":"Warning"}
```

**门禁精确指出差异（`""` vs `null`）。恢复后通过。**

**所以这个测试真的在检查它声称的东西。**

## 4. 为什么这个区别重要

**前端若用 `if (alert_id)` 判断"有无告警"，`""` 与 `null` 在 JS 里都是 falsy——没差别。**

**但若用 `alert_id !== null`，`""` 会通过，前端就会去取一个不存在的 alert。**

**所以 `null` 是语义正确的表示**，`""` 不是。

## 5. 诚实边界

1. **只覆盖 `read_final_verdict`**，未覆盖其他读 `final_alert_id` 的路径。
2. **未验证前端对 `null` 的实际处理**。
3. **未查是否有其他字段也用 `unwrap_or_default()` 掩盖 null 语义**。
4. **未测 `alert_id` 为空字符串的历史数据**（若存在，前端行为未验证）。
5. **反证只做了一次**（`unwrap_or_default`），未测其他变形（如 `unwrap()`）。

## 6. 第 3 条是值得查的

**`unwrap_or_default()` 把 `Option` 压成默认值，会丢失"缺失"与"空"的区别。**

**在 `web.rs` 里搜它，可能有类似问题。**

**未查。**

## 6.1 已查：另外 3 处 `unwrap_or_default()` 无语义风险

§6 要求搜其他用法。`web.rs` 里共 3 处：

| 行 | 用法 | 风险 |
|---|---|---|
| 3408 | `serde_json::to_string_pretty(&manifest).unwrap_or_default()` | 序列化失败返回空串——**是错误降级，不是 null 语义** |
| 3855 | `String::from_utf8(bytes.to_vec()).unwrap_or_default()` | 非 UTF-8 返回空串——**同上** |
| 4456 | `body["error"].as_str().unwrap_or_default().contains("sort")` | 测试里的字符串比较——**无影响** |

**三者都不涉及"缺失 vs 空"的语义区分，所以无风险。**

**结论：`alert_id` 那处是唯一需要 `Option` 语义的地方，且已被门禁覆盖。**

## 7. 下一步

1. ~~搜其他 `unwrap_or_default()`~~ **已查：3 处均无语义风险**（§6.1）；
2. 若发现，逐个评估。

**第 1 条成本低，且是同类问题的系统搜索。**

## 8. Confirmation

- 测试：§2。
- 反证：§3。
- `null` vs `""` 的区别：§4。

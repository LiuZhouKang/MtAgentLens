# ADR-0258：容器化判定从前端移到后端——环境变量扩展点在这里不适用

- **状态**：Accepted（2026-11-23），已实现
- **相关**：ADR-0256/0257（前端的 `isContainerised`）
- **决策类型**：分层纠正

## 1. 我原本打算做什么

ADR-0257 §7 建议"让运维扩展 marker 列表（类似 ADR-0185 的 env 扩展点）"。

**先验证前提**：前端能否读环境变量？

```
grep "process.env.NEXT_PUBLIC" frontend/lib/*.ts
→ （空）
```

**前端是浏览器代码，`process.env` 只在构建时注入。** 所以：

- 要么用 `NEXT_PUBLIC_*`（构建时固定，改它要重新构建）；
- 要么由**后端**判定并写入 API。

**而 ADR-0185 的扩展点是 collector 进程级 env** —— **前端读不到。**

**所以那个建议的前提不成立。**

## 2. 正确的分层

**`process_events` 在数据库里，只有后端能读。**

**前端猜"是否容器化"是在错误的层做判断。**

**所以判定移到后端。**

## 3. 实现

**`rule_engine::is_containerised(comms)`**（后端，8 个 marker，与 ADR-0257 一致）：

```rust
pub fn is_containerised(comms: impl IntoIterator<Item = impl AsRef<str>>) -> bool
```

**TDD**：8 个 marker 全部识别、宿主列表 false、空列表 false、大小写与空白不敏感。

**`PersistenceReader::get_process_comms(run_id)`**：查 distinct `comm`。

**API**：`serve_live_resource` 的响应新增

```json
"capture_scope": { "containerised": true | false | null }
```

**`null` 表示"无法判断"，不是"非容器化"** —— 这一点写进了注释。

## 4. 诚实边界

1. **前端仍用静态文案**（"若该 Agent 使用容器"）——**尚未消费新字段**。
2. **前端的 `isContainerised` 现在是重复实现**——与后端同名同职责。
3. **`containerised` 只加在 live 资源**，归档 run 的 API 未加。
4. **未做端到端验证**（未启动服务查该字段）。
5. **`list_runs().first()` 取的是最新 run**，多 run 场景可能错。

## 5. 第 2 条是我刚犯的重复实现

**ADR-0240 的教训是"写新工具前先搜是否已存在"。**

**而我这次先写前端版（0256/0257），再写后端版 —— 结果是两份同职责代码。**

**正确顺序应该是**：先确认"哪一层该做这个判断"，再写一份。

**未删除前端版**——它仍被 rail 的静态文案逻辑间接依赖（虽然只是测试）。

**这是一个待清理的重复。**

## 6. 第 5 条值得单独处理

**应删除 `frontend/lib/capture-scope.ts` 里的 `isContainerised`**，让前端只消费后端字段。

**但当前前端还没接入 API**，所以删除会让那段逻辑无处可用。

**顺序**：先接入 API，再删除前端版。

## 7. 下一步

1. **前端接入 `capture_scope.containerised`**；
2. **删除前端的 `isContainerised`**（重复实现）；
3. 归档 run 的 API 也加该字段。

**第 1、2 条应一起做，否则重复会留下。**

## 8. Confirmation

- 前端读不到 env：§1。
- 分层纠正：§2。
- 新重复：§5。

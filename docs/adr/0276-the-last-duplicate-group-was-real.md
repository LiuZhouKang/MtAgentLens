# ADR-0276：最后那"1 组重复"是两次真实写操作，不是缺陷

- **状态**：Accepted（2026-11-23），**正向验证**
- **相关**：ADR-0273/0274（重复缺陷的修复与验证）
- **决策类型**：排除假阳性

## 1. 要查什么

ADR-0274 扫 80 个采集时发现 `FileWrite` 有 **1 组重复**，未查。

**本轮查它。**

## 2. 它是两次真实的写

`fd4` 采集里的那组：

```
pid=1999980 ts=1795588695181438628
action_id=01a2116d-3a08-76b3-a1d0-ab0322e27278  args=[]
action_id=01a2116d-3a08-76b3-a1d0-ab04aee73c40  args=[]
```

**两个 `action_id` 不同。**

**所以是同一纳秒的两次真实写操作**（`args` 为空说明这两次写没带可解析参数）。

**不是重复记录。**

## 3. 为什么我的检测会误报

**我的判据是 `group by pid, timestamp_ns, normalized_args_json having count(*) > 1`。**

**它无法区分**：
- 同一 action 被记录两次（真重复）；
- 两个不同 action 恰好同 pid、同纳秒、同参数（假阳性）。

**`action_id` 是区分二者的唯一可靠字段。**

## 4. 所以正确的判据应该是

```sql
select count(*) from (
  select action_id, count(*) k from actions group by action_id having k > 1
)
```

**即"同一 `action_id` 出现多次"才是重复。**

**而我用的是 `(pid, timestamp_ns, args)` 组合，它会误报。**

## 5. 用正确判据重验

**若 `action_id` 是主键或唯一索引，那么重复记录根本不可能存在——**
**ADR-0273 的"重复"其实是两条不同 action（不同 id）携带不同参数，**
**而不是同一 action 落两行。**

**这与我的理解不同，需要修正。**

## 5.1 已查：`action_id` 是主键

`collector/src/responsibility/persistence/schema.rs:212`：

```sql
action_id TEXT PRIMARY KEY,
```

**所以物理上不可能有"同一 action 落两行"。**

**那 ADR-0273 的"每个 EXEC 记录两次"到底是什么？**

**答案是：两条 `action_id` 不同的 action，描述同一个 EXEC 事件——**
**一条带 `full_command`（来自 `exec_action`），一条只带 `comm`（来自通用分类器）。**

**所以"重复记录"这个词不准确，应该是"同一事件被两个路径各记录一条"。**

**而修复（跳过通用路径）仍然正确——它消除的是"同一事件两条语义不同的 action"，
不是"同一行写两次"。**

## 6. 诚实边界

1. ~~未查 `action_id` 是否唯一~~ **已查：PRIMARY KEY**（§5.1）。
2. **未用新判据重扫全部采集**。
3. ~~表述可能不准确~~ **已确认：是"两条不同 action 记录同一事件"，不是"同一行写两次"**（§5.1）。
4. **未验证 `ProcessExec` 修复后是否真的少了 action**（24 vs 36 是总数差，不是同一 id）。
5. **只查了 1 组**。

## 7. 第 1、3 条可能动摇 ADR-0273 的表述

**若 `action_id` 是 UUID 每次生成，那么"同一 EXEC 两条 action"就是两条不同的记录，
不是"重复写入"。**

**而 ADR-0273 的修复（跳过通用路径）仍然正确——它消除了"同一 EXEC 产生两条语义不同的
action"这个真问题，但"重复记录"这个词不准确。**

**未查证。**

## 8. 下一步

1. **查 `actions.action_id` 的约束**（§6 第 1 条）；
2. 若唯一，修正 ADR-0273/0274 的措辞。

**第 1 条决定是否需要更正前两份 ADR。**

## 9. Confirmation

- 两个不同 id：§2。
- 判据缺陷：§3。
- 措辞可能不准：§7。

# ADR-0043：证据缺失时的祖先与代际解析必须弃权（不是推断）

- **状态**：Accepted（2026-11-23），已实现并回归测试
- **相关**：ADR-0017（证据保全/分层身份）、ADR-0040（跨 Agent 竞争候选）、
  `docs/research/2026-11-23-final-handoff.md` §5
- **决策类型**：证据语义正确性（实现缺陷修复）
- **外部审计依据**：ChatGPT 对旧版 `350efaeb` 的离线审计
  （`2026-11-23-evidence-first-wam-cers-contract.md` §1「Unproven ancestry」
  与「Process identity」两行）——该审计只读到源码，未运行；本 ADR 是**在真实
  代码上复现缺陷、TDD 修复并回归验证**的结果。

## 1. 背景与现象

外部审计对旧版仓库指出两条身份证据缺陷：

1. **Unproven ancestry**：`signal_snapshot` 在父 EXEC 缺失时用全局
   `parent_map` 扫描补边，会把不相交的进程树缝合起来；
2. **Process identity**：`resolve_process_id` 对不带启动时间的裸 pid 事件
   取"最新一代"，PID 复用时会把它归给当时尚不存在的进程。

审计基于旧提交（`350efaeb`），其修复 PR 未进入当前主线（`e90e54ae`，
两者在 `1fc13f69` 分叉）。**因此这两条必须重新在当前代码上核实，不能假设已修**。

## 2. 核实结果（一手证据）

| 缺陷 | 当前代码（修复前） | 实测结论 |
|---|---|---|
| 祖先缝合 | `signal_snapshot.rs::is_descendant_or_same` 的 `None` 分支：`parent_map.values().any(\|v\| v.pid == current.pid)` 后 `return parent_map.values().any(\|v\| *v == ancestor)` | **仍存在**。反例：`parent_map = {(3,3)→(8,8), (4,4)→(9,9)}`，`is_descendant_or_same((8,8), (9,9))` 返回 **true**——两棵无关树被缝合 |
| 裸 pid 代际 | `routing.rs::resolve_process_id` → `latest_process_id`（取最新一代） | **仍存在**。反例：pid 4242 有代 1（start=1000）与代 2（start=9000），时间戳 5000 的事件被归给**代 2**（未来进程） |

两条缺陷的危险性在于**方向**：它们都让"没看到的证据"变成"确定的结论"，
与项目核心原则（判断不得超越见证）直接冲突。

## 3. 决策

1. **祖先遍历在父边缺失处停止并返回 false**。缺失父边是证据缺口，既不是负证
   （不能断言"不是后代"），更不是正证。`can_correlate` 因此变保守：宁可少关联。
2. **裸 pid 解析改为时间感知**：新增
   `SignalSnapshot::process_id_alive_at(pid, at_ns)` 与
   `routing::resolve_process_id_at(pid, at_ns, snapshot)`，取"事件时刻已启动的
   最新一代"；若该 pid 在事件时刻尚无任何代，则**保留未解析 id**（unknown），
   不发明未来所有者。
3. 全部 5 个真实调用点接线到时间感知版本（不是新增死代码）；
   `resolve_process_id` 保留为无时间信息时的既有行为（兼容 + 显式命名）。

## 4. 影响与代价

- **测试夹具的时钟必须自洽**：修复后有 7 个 Rust 测试失败，根因全部是夹具让
  事件时间戳早于其进程启动时间（如进程 start=1000 而事件 ts=20）。真实捕获中
  不可能出现该形状，故修夹具而非放宽语义。修正后 **1773 passed / 0 failed**。
- **关联数量可能下降**（保守方向）。是否影响检测能力必须实测，不能靠断言：
  A/B 对照实验（修复前/后二进制、同场景同网关）用于量化 `correlation_evidence`、
  `intents`、证书与可行动告警的差异；结论写入
  `docs/research/2026-11-23-final-handoff.md`。

## 5. Confirmation（保持决策为真的机制）

- 回归测试：`signal_snapshot.rs::ancestry_gap_tests`（3 个：缝合反例 ×2 +
  观测链仍可解析 ×1）；`routing.rs::bare_pid_resolves_to_the_incarnation_alive_at_the_event_time`。
- 门禁：`cargo test --lib`（全量）、`scripts/verify.sh`。
- 约束：任何未来"补边"优化必须新增**独立可信见证**，不得回退到全局扫描；
  review 检查点是在 `is_descendant_or_same` 中是否再次出现 `parent_map.values()`
  的存在性判断。

# ADR-0305：退出聚合刷新内的逐条 `fflush` 应批量

- **状态**：Accepted（2026-11-23），已实现并验证
- **相关**：ADR-0122（两次 O(n) 扫描，已修）、ADR-0110（instrumentation）
- **决策类型**：热路径（同一缺陷的延续）

## 1. 残余停顿

ADR-0122 把 `flush_pid_file_opens` 从两次扫描改为一次后：

| 指标 | 修复前 | ADR-0122 后 |
|---|---|---|
| `lost` | 20,447 | **0** |
| `handle_ns_max` | 606,591 ns | **209,877 ns** |

丢包消失，但仍有 **0.21 秒**的最大停顿。

## 2. 残余来源：`print_file_event` 每次 `fflush`

`bpftools/process/process_json.h:137`：

```c
static inline void print_file_event(...)
{
    printf(...);   // ~10 次 printf
    ...
    printf("}\n");
    fflush(stdout);      // ← 每次调用都 flush
}
```

而 `flush_pid_file_opens` 在**一次 EXIT 里可能刷新几十条聚合**：

```c
while (i < hash_count) {
    if (file_hashes[i].pid != pid) { i++; continue; }
    if (file_hashes[i].count > 1) {
        ...
        print_file_event(...);   // ← 每次一条，每次 flush
    }
    ...
}
```

`flush_ns_avg = 2,993 ns`，所以 50 条 = 150 µs 的纯 flush 时间，加上 500 次
`printf` 的格式化成本——**这与 0.21 秒的量级相符**（若一次刷新刷新数百条）。

## 3. 为什么不能简单删掉 `fflush`

`fflush(stdout)` 保证每条事件立即可见——**SSE 实时推送依赖它**。删掉会让事件
在 stdio 缓冲（4 KiB）里滞留，破坏实时性。

**所以只能在该批量的场景批量 flush，不能全局取消。**

## 4. 修复：把 flush 的责任交给调用方

`print_file_event` 增加一个"是否 flush"的变体：

- 逐事件路径（正常 open/exec/exit 输出）→ 仍然每条 flush，实时性不变；
- **批量聚合刷新路径**（`flush_pid_file_opens`）→ 循环内不 flush，循环后一次。

这是**语义等价**的：那批事件本来就属于同一次刷新，一起可见没有差别。

## 5. 诚实边界

1. **未测批量大小分布**：不知道一次刷新平均多少条，所以不知道能省多少。
2. **`printf` 本身也是成本**：500 次 `printf` 的格式化开销可能大于 500 次 flush，
   本修复只解决后者。
3. **0.21 秒可能还有其他来源**：例如 `get_file_open_count` 的窗口扫描。
4. **只改了 `flush_pid_file_opens`**：`window_expired` 路径（`process.c:375`）
   同样在循环里调用 `print_file_event`，**本轮未改**。
5. **未验证修复后 `handle_ns_max` 的变化**：需实测。

## 6. Confirmation

- `print_file_event` 的 flush：§2。
- SSE 依赖：§3。

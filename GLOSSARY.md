# MtAgentLens

MtAgentLens 是零插桩 Agent 可观测与证据系统：采集产品面事实，并把事实与调查结论严格分开。

## Language

**Session**:
一次 Agent 根进程实例的产品级运行上下文；由 `root_pid + root_start_ns` 切分，无法归因时退化为 run 级。
_Avoid_: 对话、conversation、run

**Run**:
一次 collector 采集/实验产物；可包含多个 Session，是存储与归档边界。
_Avoid_: session、trace

**Trace**:
一组有父子关系的 Span；被动采集的 trace ID 可能是合成的。
_Avoid_: session、run

**Span**:
一个有开始/结束、属性、状态和父子的操作记录；OTLP wire 使用 OTLP 字段，内部身份字段用 `mtl.*`。
_Avoid_: event、log

**Observation**:
原始采集事实（进程、文件、网络、TLS 明文、stdio 帧），是事实源，不可被投影覆盖。
_Avoid_: evidence、claim

**Evidence**:
调查层对 Observation 的引用与类型化解释，带来源等级和 directness；不等同于 Observation。
_Avoid_: observation、fact

**Claim**:
Investigation 对行为/归因的命题；当前 WAM/CERS 未实现，只允许 `research_preview=unavailable`。
_Avoid_: alert、finding

**Source grade**:
记录级证据等级：observation / assertion / authority / assessment；不对应可排序强弱。
_Avoid_: confidence、score

**Profile S0/S1/S2**:
Run 级观测剖面：OS-only / passive TLS+IPC / 认证运行态额外见证；不是逐事件层级。
_Avoid_: layer、L0、L1

**Claim stage**:
Claim 级四值集合：tool_proposed、tool_dispatched、OS_accepted、independently_verified_harm；多值、无序，各值需独立见证。
_Avoid_: evidence stage、level

**Turn / Step**:
产品级轮次/步骤，仅当有显式边界时存在；MVP 不推断，缺失显示 `—`/unscoped。
_Avoid_: request、span

**Request**:
一次 provider 请求/响应交换；MVP 统计单位，可由 pairing 闭合。
_Avoid_: turn、step

**Tool proposed**:
模型输出里出现 tool_use/function_call；不等于派发或执行。
_Avoid_: tool call、tool executed

**Tool dispatched**:
运行时实际发出 MCP 请求或派生进程；需要独立见证。
_Avoid_: tool executed、OS accepted

**OS accepted**:
系统调用成功返回或实际效果被见证；不等于授权或伤害。
_Avoid_: verified harm

**Reasoning**:
Provider 真正暴露的 thinking/summary/thought 内容；不包含隐藏 CoT，不推断。
_Avoid_: CoT、chain of thought

**Synthetic ID**:
被动采集生成的确定性 trace/span ID；必须标 `mtl.synthetic_ids=true`，不冒充上游。
_Avoid_: trace ID、W3C traceparent

**Provenance**:
事实来源（TLS/process/file/stdio/import）、PID/TID/comm、basis；用于解释“怎么知道的”。
_Avoid_: confidence、trust

# `mtagentlens top` — 黑白 Agent CLI 设计说明（TUI v3）

状态：2026-11-16。适用于 `collector/src/tui.rs`；不改变任何 API/数据语义。
截图与 ANSI 抓帧：`/tmp/tui-v3/`（80/120/160 × splash/dashboard/trace/stats，12 PNG + 12 ANSI）。

## 设计意图

这不是 dashboard，而是一个常驻终端的 agent 工作台：信息密但安静，层级靠
**留白、字重、灰度、符号**，不靠颜色、边框或 emoji。读取顺序是
“品牌/上下文 → 当前视图 → 内容 → 命令”，其他所有元素都可以被删掉。

## 视觉系统

- **颜色**：纯黑白灰。所有 `Color::Rgb` 的三个通道相等；测试
  `shell_is_pure_monochrome_across_views_and_splash` 逐 cell 断言没有任何
  彩色 fg/bg。语义只通过亮度区分：`ACCENT`（纯白，焦点/选中）、`TEXT`
  （正文）、`DIM`（次要标签）、`FAINT`（装饰/提示）、`RULE`（细线）。
- **字体/字形**：终端自身等宽字体；大字号使用 `tui-big-text 0.7.1` 的
  font8x8 像素字（splash only）。正文不使用 emoji；少量几何符号
  `▍ ▸ › ● ○ ◐ ⟂ ━ ─` 作为状态与结构语义。
- **层级**：标题 `bold + TEXT`；section 元信息 `DIM`；正文 `TEXT`；
  说明/键位 `FAINT`。没有 box border；详情 overlay 也是通栏排版 + 细横线。
- **留白**：header/status/body/footer 之间分别留 0/1 行呼吸；表格不使用
  border，列间距 1–2；125 列以上出现 Preview/Inspector，80 列仅保留主列表。

## 组件

- **Header（v3）**：只有 `MtAgentLens` + 一个 run/scope badge（`● live` /
  `all runs (n)`）+ 右侧固定 UTC 时钟列；不再有第二行状态句或 breadcrumb
  长串。brand/status 在 live 时做极轻的亮度呼吸。
- **No status sentence**：v3 删除了第二行状态条；health / link / pairing /
  profile / research / drops / window 全部收进 `?` 帮助 overlay（Runtime
  段），默认界面不出现标签堆。
- **Section/Footer（v3）**：section 只有名称 + 计数（`Sessions 2`），排序用
  列头 `↓`；默认 footer 只有 `› filter sessions` 与 `? help`，health / pairing /
  drops / window / research 全部收进 `?` Runtime 段。
- **列表**：`›` 为唯一选中符号，选中行只用 `SELECT` 底色；表头全大写、
  `DIM`、无框线，排序列名带 `↓`。Sessions header 只有 `Sessions` + 计数，
  不再有 `scope · sort · visible` 句子；run scope 只在顶部 badge。身份、工具、
  effect、errors 放在 Preview，避免“六列挤压”。
- **参考**：本地 `agentsight/frontend/src/app/globals.css` 的纯黑白
  `#0a0a0a/#ededed` 是最近似的审美；gitui/lazygit/bottom/helix/zellij 的
  borderless、单焦点、按需 help 原则被采用，但没有复制任何上游代码。
- **Tokens**：表格显示精确 `in/out` 数字 + 8 点 `▁▂▃▄▅▆▇█` sparkline；
  Preview 再给一张同源 sparkline（sqrt 缩放，in/out/cache-read/cache-write
  各两点）与 cache 明细。数字总是相邻；没有块状 progress cell。
- **Prompt / footer**：整条 footer 只有 `› filter …` + `? help`；没有
  第二行诊断条、view tab strip 或键位串。health/pairing/drops/window 在
  `?` 中按需查看，help 另附 trace 符号图例。
- **Splash**：≥100 列用 BigText 像素字 `MTAGENTLENS`；80 列用 65 列宽的原生
  5×5 ASCII 字标（完整 `MTAGENTLENS`，不再使用 MTL 缩写），保持 crisp；
  手工灰度 shimmer（对角亮度带）+ 移动 scanline；一行 tagline、一行 live status、
  `press any key to enter`。`--once` 与测试为 tick 0，完全确定；`--no-splash`
  直接进入工作台。
- **Motion**：250ms tick。live 点亮度呼吸（offline/stale 为不同 glyph），
  splash shimmer/scanline，选择即时反色；不做逐帧动画、不闪烁，`--once`
  不动画。无 `tui-shimmer`（其要求 ratatui 0.30）。

## 响应式与文案

- 80×24：无 preview、无 legend；header 只有 brand/badge/时钟，footer 只有
  prompt + `?`；splash 用完整 ASCII 字标。
- 120：preview 出现；section header 只有标题与计数；footer 仍只有 prompt。
- 160：trace KIND 列宽 14 完整显示 `tool_proposed`；无常驻状态句/键位；
  所有诊断/health 只在 `?`。
- 文案原则：只写有信息量的标签；`—` 表示未知、`0` 表示真实测量；不把
  “无数据”写成 0。`run pairing`/`run diagnostics` 是诊断语义，不是装饰。
- 审查项：typography（字重/层级）、spacing（留白一致）、hierarchy（先内容
  后 chrome）、color（纯灰阶）、motion（250ms、低幅度）、microinteraction
  （`›`、选中、`?`）、responsive（80/120/160）、originality（自有
  meter/shimmer/排版，不复制上游代码）。

## 依赖与许可

新增 `tui-big-text 0.7.1`（MIT OR Apache-2.0，ratatui 0.29 兼容，rust 1.80，
本机 cargo cache 已有）；其传递依赖 `font8x8` 为 MIT/Apache-2.0，仅通过
BigText 公共 API 使用。许可记录见 `THIRD-PARTY-NOTICES.md`。未添加
`tui-shimmer`（要求 ratatui 0.30）与 `throbber-widgets-tui`（对现有 motion
无净收益）。

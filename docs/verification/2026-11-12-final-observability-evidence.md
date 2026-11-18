# 2026-11-12 最终可观测性验收证据

- 采集时间：2026-11-12T14:20:57+0800
- 工作区：/home/lzk/MtAgentLens（未 commit；用户原有未提交改动保留）
- demo：./scripts/demo-observability.sh（合成 artifact，source=events_artifact，synthetic_ids=true；监听 127.0.0.1:7395）
- 会话：s-4001-1794464340972120120

## 1. 事实层（真实 API 输出）

- /api/runs/live/sessions：requests=3，pairing=paired，llm_ms=2200，ttft_avg_ms=350，ttft_requests=1，tool_sum_ms=250，input/output=3500/680，spans=12，profile=S1
- diagnostics：requests_total=3，requests_paired=3，requests_ambiguous=0，requests_unpaired=0，tools_proposed=3，tools_dispatched=1，tools_paired=1，open_spans=1，unattributed_effects=0
- /api/runs/live/sessions/<id>/stats：derivation=request_paired，llm_ms=2200，ttft_sum_ms=350，tool_sum_ms=250，tool_union_ms=250，decode_ms=250，decode_tokens=220，wall_ms=4500
- /api/runs/live/sessions/<id>/spans：12 spans，max depth 4；span kinds={session,process,request,tool_proposed,tool_dispatched,file,network}；每 span 有 mtl.span.kind 与 mtl.profile=S1；未知 duration=null/open
- 层级：session → process → request → tool_proposed → tool_dispatched；file/network effect 挂在同 pid process span；proposal→dispatch 由唯一 arguments_digest 见证（mtl.link.basis=args_digest）
- /observability → 302 /sessions?run=live；/api/observability → 200（parity 保留，未删除）

## 2. 门禁

| Gate | 结果 |
|---|---|
| ./scripts/verify.sh | 18/18，exit 0（日志 /tmp/final-verify.log，“verify: all gates passed”） |
| cargo clippy --all-targets short count | 99 = budget 99，未上调 |
| Rust lib / bin | 1505 passed / 48 passed，0 failed |
| frontend npm run test | 94 files / 748 tests passed |
| frontend type-check / lint | clean / 0 errors（仅 vendored Agent Prism Avatar 既有 img warning） |
| frontend build | 11/11 static pages，frontend/out 已重建；collector 重新 embed 后 /sessions HTML sha256 == frontend/out/sessions.html |
| sessions mock e2e | 15 passed（13 mock + 2 axe；color-contrast 开启，0 serious/critical） |
| sessions real live e2e | 4 passed（真实 collector + static export，无 mock；/spans 12 spans depth 4；stats request_paired） |
| evidence harness | 6/6 PASS：1440/1600/390 × overview/trace，overflow 0px，axe serious 0，未 allowlist console error 0 |
| shell a11y regression | a11y-axe + a11y-navigation 7 passed |
| TUI | cargo test --bin 48 passed（含 33 TUI tests）；top --once exit 0 且可重复；80×24/offline/stale 已由测试与 /tmp 捕获验证 |

## 3. 截图 / 捕获

- Web 最终截图：/tmp/mtl-shots/final-overview-1440.png、final-overview-1600.png、final-trace-1440.png、final-stats-1440.png、final-mobile-390.png
- Web 证据 harness：/tmp/mtl-evidence/report.json + sessions-{overview,trace}-{1440x900,1600x1000,390x844}.png + axe JSON
- Investigation research preview：/tmp/mtl-shots/final-investigations-1440.png
- TUI（PTY 捕获 + ANSI 渲染）：/tmp/final-tui-sessions.png、/tmp/final-tui-trajectory.png、/tmp/final-tui-stats.png；原始 ANSI/文本：/tmp/final-tui-*.ansi、/tmp/final-tui-once.txt

## 4. 未完成边界（不掩盖）

- turn/step 不推断；统计单位是 request。
- cost/pricing 未实现，UI 显示 —（无 price book）。
- proposal→dispatch 只在 arguments_digest + tool name 唯一匹配时连接；否则 unlinked（不按名字猜）。
- 旧 /api/observability、旧 components/observability、旧 tests/e2e 保留；parity gate 未完成前不删除。
- WAM/CERS 仍 NOT_RUN；Investigation 只展示已有 alerts/evidence，标 research_preview=unavailable。
- 合成 demo 会追加 live system/health 事件，diagnostics.window_end 因此是 artifact 窗口而非会话窗口。
- /sessions 首屏 hero 在 900px 高度内滚动，底部 span 行会被裁切（密度取舍）。
- Agent Prism In/Out 默认隐藏（无 payload 证据）；Attributes 暴露 provenance/属性。

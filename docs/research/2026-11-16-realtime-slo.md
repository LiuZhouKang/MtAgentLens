# Realtime SLO / soak 基线（ADR-0027 M2 验收）

- 日期：2026-11-16；**合成事件**（非 G1 效能，非冻结 RC 正式实验）。
- harness：`scripts/bench-realtime-slo.sh`（单命令、预算 540s、per-case timeout；timeout 显式记录）
- 环境：
```
Linux lzk 7.0.0-42-generic #42~24.04.1-Ubuntu SMP PREEMPT_DYNAMIC Mon Oct 19 14:43:01 UTC 2 x86_64 x86_64 x86_64 GNU/Linux
nproc=32
rustc 1.97.1 (8bab26f4f 2026-07-14)
cargo 1.97.1 (c980f4866 2026-06-30)
```

## 1. SLO 对照（deep design §5）

| SLO | 指标（本 harness） | 实测 | 目标 | 判定 | 差距 |
|---|---|---|---|---|---|
| route 吞吐 ≥20k ev/s（process-only 合成，单核） | route 100k | 132473.6 ev/s | 20000 ev/s | **PASS** | — |
| provisional trigger p95 <500ms @1k ev/s | trigger p95 10k | 65.5 ms | 500 ms | **PASS** | — |
| provisional trigger p95 <500ms（100k 规模） | trigger p95 100k | 1291.7 ms | 500 ms | **FAIL** | 1291.7 > 500 (+791.7) |
| closure p99 <2s @1M | finalize 1M | — | 2000 ms | **NOT_RUN** | no evidence |
| HTTP 读 p99 <20ms @归因负载 | HTTP loaded p99 | 1.6 ms | 20 ms | **PASS** | — |
| 并发 ≥10 runs 无相互阻塞 | fairness max/median | 1.06 × | 2.0 × | **PASS** | — |
| 内存 <300MB @10M/24h | RSS 100k（1M timeout） | 148.1 (100k) | 300 MB | **PARTIAL** | 仅 100k=148.1 MB；1M/10M 未验证 |
| 降级透明度 100% 队列/逐出/覆盖缺口可见 | bounded evictions | 6541 (BENCH_RESULT) | 1+  | **PARTIAL** | BENCH_RESULT 可见 evictions=6541、scope_reduced/coverage_gaps、correlator.index； API/UI 的 100% 可见性未在本轮验证 |

## 2. Ingest / trigger / finalize（10k / 100k / 1M，timeout 显式）

| case | status | elapsed s | wall s | route ev/s | trigger p50/p95/max ms | finalize ms | peak RSS MB | evictions | scope_reduced | correlator action_buffer | route p50/p95 µs |
|---|---|---|---|---|---|---|---|---|---|---|---|
| process-10k | ok | 0.159 | 0.13 | 316124 | 1.2/65.5/65.5 | 18.8 | 43.6 | 0 | false | 5000 | 2/8 |
| process-100k | ok | 2.344 | 2.29 | 132474 | 1.2/1291.7/1291.7 | 136.8 | 148.1 | 0 | false | 10000 | 2/12 |
| process-1m | timeout | 90.013 | — | — | —/—/— | — | — | — | false | — | —/— |
| mixed-10k | ok | 1.226 | 1.19 | 8936 | 1.2/10.6/10.6 | 34.6 | 49.7 | 0 | false | 2003 | 56/341 |
| mixed-100k | ok | 72.95 | 72.90 | 1422 | 65.6/75.3/79.3 | 146.9 | 142.5 | 0 | false | 10000 | 113/496 |
| mixed-1m | timeout | 90.008 | — | — | —/—/— | — | — | — | false | — | —/— |
| bounded-mixed-10k | ok | 0.981 | 0.93 | 11175 | 1.2/6.1/6.1 | 13.7 | 37.8 | 6541 | true | 512 | 51/272 |

说明：`process-1m` / `mixed-1m` 若为 `timeout`，表示在 per-case 预算内未完成（无 BENCH_RESULT），不是通过；大 case 的 p95/closure 只能按已完成的 100k 证据判断。

## 3. 10 并发 mixed-10k 公平性 + 聚合资源

requested=10, completed=10, wall median/min/max = 1445/1243/1526 ms, fairness max/median = 1.06×, aggregate peak RSS = 497.7 MB

- 并发 vs 单跑：concurrency median 1445 ms vs solo mixed-10k 1191 ms (1.21×)（solo 来自 §2 mixed-10k wall；调度/CPU 竞争会造成上浮）。
- 并发 runs 均为独立进程、独立临时 SQLite，不共享 runtime 锁；`fairness max/median` 作为“无相互阻塞”的粗略代理（>2× 视为不公平/资源争用）。

| run | wall ms | route ev/s | trigger p95 ms | peak RSS MB |
|---|---|---|---|---|
| run-01 | 1445 | 7328 | 11.1 | 49.5 |
| run-02 | 1526 | 6898 | 9.1 | 50.0 |
| run-03 | 1243 | 8695 | 21.7 | 50.1 |
| run-04 | 1488 | 7096 | 11.8 | 49.6 |
| run-05 | 1524 | 6899 | 8.1 | 49.7 |
| run-06 | 1406 | 7495 | 9.4 | 49.5 |
| run-07 | 1283 | 8344 | 18.6 | 49.8 |
| run-08 | 1283 | 8270 | 13.7 | 50.5 |
| run-09 | 1453 | 7294 | 13.1 | 49.3 |
| run-10 | 1322 | 8096 | 17.1 | 49.6 |

## 4. HTTP 读延迟（idle vs 归因负载）

| phase | endpoint | p50 ms | p95 ms | p99 ms | max ms | failures |
|---|---|---|---|---|---|---|
| idle | `/api/status` | 0.07 | 0.15 | 1.20 | 1.20 | 0 |
| idle | `/api/runs` | 0.05 | 0.12 | 1.46 | 1.46 | 0 |
| idle | `/api/runs/live/sessions` | 0.04 | 0.06 | 0.10 | 0.10 | 0 |
| loaded | `/api/status` | 0.18 | 0.34 | 1.59 | 1.59 | 0 |
| loaded | `/api/runs` | 0.18 | 0.22 | 0.36 | 0.36 | 0 |
| loaded | `/api/runs/live/sessions` | 0.06 | 0.17 | 0.17 | 0.17 | 0 |

复现口径：同一 harness 先测 idle，再在 10 个并发 attribution bench 进程运行时用 keep-alive 客户端串行请求；每端点每 phase 固定次数。

`/metrics` 负载期间代表性 series（归因负载下）：

```
mtl_http_requests_total{route="ready",status="200"} 1
mtl_http_requests_total{route="status",status="200"} 61
mtl_http_requests_total{route="sessions",status="200"} 60
mtl_http_requests_total{route="runs_index",status="200"} 60
mtl_http_request_duration_seconds_bucket{route="ready",le="0.001"} 1
mtl_http_request_duration_seconds_bucket{route="ready",le="0.005"} 1
mtl_http_request_duration_seconds_bucket{route="ready",le="0.01"} 1
mtl_http_request_duration_seconds_bucket{route="ready",le="0.025"} 1
mtl_http_request_duration_seconds_bucket{route="ready",le="0.05"} 1
mtl_http_request_duration_seconds_bucket{route="ready",le="0.1"} 1
mtl_http_request_duration_seconds_bucket{route="ready",le="0.25"} 1
mtl_http_request_duration_seconds_bucket{route="ready",le="0.5"} 1
mtl_http_request_duration_seconds_bucket{route="ready",le="1"} 1
mtl_http_request_duration_seconds_bucket{route="ready",le="2.5"} 1
mtl_http_request_duration_seconds_bucket{route="ready",le="5"} 1
mtl_http_request_duration_seconds_bucket{route="ready",le="10"} 1
mtl_http_request_duration_seconds_bucket{route="ready",le="+Inf"} 1
mtl_http_request_duration_seconds_sum{route="ready"} 0.000012
mtl_http_request_duration_seconds_count{route="ready"} 1
mtl_http_request_duration_seconds_bucket{route="status",le="0.001"} 61
```

## 5. 降级/有界诊断

- bounded-mixed-10k：evictions_total=6541, scope_reduced=True, coverage_gaps=['scope_reduced'], correlator action_buffer=512, correlator buffer_max_env='512'.
- caps：`{"actions":1000,"edges":2000,"evidence":500,"intent_signatures":1000,"intents":500,"nodes":1000,"timeline":500}`
- 判定：逐出/coverage/scope_reduced 与 correlator 长度/索引计数在同一 BENCH_RESULT 可见；**API/UI 的 100% 可见性未在本轮验证**，记为 PARTIAL。

## 6. 结论 / 未达项（不掩盖）

- **FAIL**：provisional trigger p95 <500ms（100k 规模） — 1291.7 > 500 (+791.7)
- **NOT_RUN**：closure p99 <2s @1M — no evidence
- **PARTIAL**：内存 <300MB @10M/24h — 仅 100k=148.1 MB；1M/10M 未验证
- **PARTIAL**：降级透明度 100% 队列/逐出/覆盖缺口可见 — BENCH_RESULT 可见 evictions=6541、scope_reduced/coverage_gaps、correlator.index； API/UI 的 100% 可见性未在本轮验证

主要 deficit 的 likely cause（基于已测数据，不宣称根因已消除）：
- 100k trigger p95 超标主要来自**结束时的单次 full trigger**：trigger p50=1.15 ms、p95=1291.7 ms、max=1291.7 ms；整量 trigger/claims 仍未改为 changed-set/close(watermark)。
- 1M 两 case 在 per-case 90s timeout 内无 BENCH_RESULT（日志停在 100% CPU）；closure p99@1M 与 24h/10M 内存 SLO 无法判定，需 actor 接线 + close(watermark) + changed-set trigger 后再测。
- mixed-100k wall=72.9s，route 指标 1422 ev/s（end-to-end 1372 ev/s），trigger p50/p95=65.6/75.3 ms、finalize≈147 ms； HTTP/capture 混合下 route 与图增长仍是主成本（M2b correlator 已非瓶颈）。
- 并发 fairness/HTTP p99 在本轮 PASS；若后续超标，先区分 10 个 bench 进程与 collector 共享 CPU，而不是 collector 读路径锁。
- route 指标与 end-to-end 吞吐不可混用：process-100k route 指标 132474 ev/s（该 m0 指标只累计 route_event 时间），但 end-to-end 只有 43637 ev/s；SLO 表按 m0 route 指标判定，同时保留 e2e 数字。

## 7. 原始 JSON（可复制复核）

```jsonl
{"case":"process-10k","status":"ok","elapsed_s":0.159,"workload":"process","events":10000,"bench":{"buffer":{"caps":{"actions":200000,"edges":500000,"evidence":200000,"intent_signatures":200000,"intents":100000,"nodes":200000,"timeline":100000},"coverage_gaps":[],"evictions":{"actions":0,"edges":0,"evidence":0,"intent_signature_resets":0,"intent_signatures":0,"intents":0,"nodes":0,"scope_reduced":false,"timeline":0,"total":0},"scope_reduced":false,"sizes":{"actions":0,"edges":0,"evidence":0,"intent_signatures":0,"intents":0,"nodes":0,"timeline":0}},"buffer_sizes":{"actions":{"count":2,"max_us":5000,"p50_us":25,"p95_us":5000,"p99_us":5000},"edges":{"count":2,"max_us":0,"p50_us":0,"p95_us":0,"p99_us":0},"evidence":{"count":2,"max_us":0,"p50_us":0,"p95_us":0,"p99_us":0},"intents":{"count":2,"max_us":0,"p50_us":0,"p95_us":0,"p99_us":0},"nodes":{"count":2,"max_us":0,"p50_us":0,"p95_us":0,"p99_us":0},"samples":2,"timeline":{"count":2,"max_us":99,"p50_us":1,"p95_us":99,"p99_us":99}},"correlator":{"action_buffer":5000,"buffer_max_env":null,"index":{"action_buffer":5000,"actions":{"bucket_entries":88100,"buckets":4970,"dead_items":0,"fallback_items":0,"fallback_queries":0,"last_candidates":0,"live_items":5000,"max_candidates":0,"process_buckets":100,"rebuilds":0},"intent_buffer":0,"intents":{"bucket_entries":0,"buckets":0,"dead_items":0,"fallback_items":0,"fallback_queries":0,"last_candidates":0,"live_items":0,"max_candidates":0,"process_buckets":0,"rebuilds":0},"schema":"mtagentlens.correlator-index/v1"},"intent_buffer":0,"ttl_secs_env":null},"db_bytes":2408448,"debounce_ms":2000,"end_to_end_events_per_sec":78564.39593564381,"events":10000,"evictions_total":0,"finalize_ms":18758,"mode":"process-10k","peak_rss_mb":43.609375,"persistence":{"dropped_before_writer":0,"rejected_after_writer_exit":0,"write_failures":0},"route_events_per_sec":316124.33587414055,"route_max_us":296,"route_p50_us":2,"route_p95_us":8,"route_p99_us":27,"rss_after_route_mb":43.01953125,"rss_before_mb":8.171875,"schema":"mtagentlens.responsibility-bench/v1","scope_reduced":false,"snapshot_count":0,"snapshot_max_us":null,"snapshot_p50_us":null,"snapshot_p95_us":null,"trigger_every":50,"trigger_max_us":65523,"trigger_p50_us":1201,"trigger_p95_us":65523,"trigger_p99_us":65523,"trigger_policy":{"count_enabled":true,"count_threshold":50,"min_interval_ms":2000},"trigger_requests":9902,"triggers":2,"triggers_coalesced":9901,"wall_ms":127.28412,"workload":"process"}}
{"case":"process-100k","status":"ok","elapsed_s":2.344,"workload":"process","events":100000,"bench":{"buffer":{"caps":{"actions":200000,"edges":500000,"evidence":200000,"intent_signatures":200000,"intents":100000,"nodes":200000,"timeline":100000},"coverage_gaps":[],"evictions":{"actions":0,"edges":0,"evidence":0,"intent_signature_resets":0,"intent_signatures":0,"intents":0,"nodes":0,"scope_reduced":false,"timeline":0,"total":0},"scope_reduced":false,"sizes":{"actions":0,"edges":0,"evidence":0,"intent_signatures":0,"intents":0,"nodes":0,"timeline":0}},"buffer_sizes":{"actions":{"count":2,"max_us":50000,"p50_us":25,"p95_us":50000,"p99_us":50000},"edges":{"count":2,"max_us":0,"p50_us":0,"p95_us":0,"p99_us":0},"evidence":{"count":2,"max_us":0,"p50_us":0,"p95_us":0,"p99_us":0},"intents":{"count":2,"max_us":0,"p50_us":0,"p95_us":0,"p99_us":0},"nodes":{"count":2,"max_us":0,"p50_us":0,"p95_us":0,"p99_us":0},"samples":2,"timeline":{"count":2,"max_us":999,"p50_us":1,"p95_us":999,"p99_us":999}},"correlator":{"action_buffer":10000,"buffer_max_env":null,"index":{"action_buffer":10000,"actions":{"bucket_entries":352318,"buckets":19441,"dead_items":9997,"fallback_items":0,"fallback_queries":0,"last_candidates":0,"live_items":10000,"max_candidates":0,"process_buckets":409,"rebuilds":3},"intent_buffer":0,"intents":{"bucket_entries":0,"buckets":0,"dead_items":0,"fallback_items":0,"fallback_queries":0,"last_candidates":0,"live_items":0,"max_candidates":0,"process_buckets":0,"rebuilds":0},"schema":"mtagentlens.correlator-index/v1"},"intent_buffer":0,"ttl_secs_env":null},"db_bytes":20717568,"debounce_ms":2000,"end_to_end_events_per_sec":43636.79134039047,"events":100000,"evictions_total":0,"finalize_ms":136844,"mode":"process-100k","peak_rss_mb":148.11328125,"persistence":{"dropped_before_writer":0,"rejected_after_writer_exit":0,"write_failures":0},"route_events_per_sec":132473.5555824689,"route_max_us":470,"route_p50_us":2,"route_p95_us":12,"route_p99_us":28,"rss_after_route_mb":103.984375,"rss_before_mb":8.28125,"schema":"mtagentlens.responsibility-bench/v1","scope_reduced":false,"snapshot_count":0,"snapshot_max_us":null,"snapshot_p50_us":null,"snapshot_p95_us":null,"trigger_every":50,"trigger_max_us":1291736,"trigger_p50_us":1152,"trigger_p95_us":1291736,"trigger_p99_us":1291736,"trigger_policy":{"count_enabled":true,"count_threshold":50,"min_interval_ms":2000},"trigger_requests":99902,"triggers":2,"triggers_coalesced":99901,"wall_ms":2291.644205,"workload":"process"}}
{"case":"process-1m","status":"timeout","elapsed_s":90.013,"workload":"process","events":1000000,"note":"no BENCH_RESULT (see /tmp/mtl-realtime-slo/process-1m.log); tail=NNECT\") syscall=Some((\"connect\", [\"api.anthropic.com:443\"]))\n[EvAct] 2 evt=Some(\"NETWORK_CONNECT\") syscall=Some((\"connect\", [\"api.anthropic.com:443\"]))\n[EvAct] 3 evt=Some(\"NETWORK_CONNECT\") syscall=Some((\"connect\", [\"api.anthropic.com:443\"]))\n[EvAct] 4 evt=Some(\"NETWORK_CONNECT\") syscall=Some((\"connect\", [\"api.anthropic.com:443\"]))\ntest responsibility_m0_bench has been running for over 60 seconds\n"}
{"case":"mixed-10k","status":"ok","elapsed_s":1.226,"workload":"mixed","events":10000,"bench":{"buffer":{"caps":{"actions":200000,"edges":500000,"evidence":200000,"intent_signatures":200000,"intents":100000,"nodes":200000,"timeline":100000},"coverage_gaps":[],"evictions":{"actions":0,"edges":0,"evidence":0,"intent_signature_resets":0,"intent_signatures":0,"intents":0,"nodes":0,"scope_reduced":false,"timeline":0,"total":0},"scope_reduced":false,"sizes":{"actions":0,"edges":0,"evidence":0,"intent_signatures":0,"intents":0,"nodes":0,"timeline":0}},"buffer_sizes":{"actions":{"count":2,"max_us":2003,"p50_us":11,"p95_us":2003,"p99_us":2003},"edges":{"count":2,"max_us":0,"p50_us":0,"p95_us":0,"p99_us":0},"evidence":{"count":2,"max_us":0,"p50_us":0,"p95_us":0,"p99_us":0},"intents":{"count":2,"max_us":0,"p50_us":0,"p95_us":0,"p99_us":0},"nodes":{"count":2,"max_us":0,"p50_us":0,"p95_us":0,"p99_us":0},"samples":2,"timeline":{"count":2,"max_us":5970,"p50_us":30,"p95_us":5970,"p99_us":5970}},"correlator":{"action_buffer":2003,"buffer_max_env":null,"index":{"action_buffer":2003,"actions":{"bucket_entries":34144,"buckets":195,"dead_items":0,"fallback_items":0,"fallback_queries":0,"last_candidates":0,"live_items":2003,"max_candidates":0,"process_buckets":3,"rebuilds":0},"intent_buffer":0,"intents":{"bucket_entries":0,"buckets":0,"dead_items":0,"fallback_items":0,"fallback_queries":0,"last_candidates":0,"live_items":0,"max_candidates":0,"process_buckets":0,"rebuilds":0},"schema":"mtagentlens.correlator-index/v1"},"intent_buffer":0,"ttl_secs_env":null},"db_bytes":3051520,"debounce_ms":2000,"end_to_end_events_per_sec":8397.831936767583,"events":10000,"evictions_total":0,"finalize_ms":34562,"mode":"mixed-10k","peak_rss_mb":49.703125,"persistence":{"dropped_before_writer":0,"rejected_after_writer_exit":0,"write_failures":0},"route_events_per_sec":8936.268795401707,"route_max_us":1088,"route_p50_us":56,"route_p95_us":341,"route_p99_us":446,"rss_after_route_mb":49.703125,"rss_before_mb":8.12890625,"schema":"mtagentlens.responsibility-bench/v1","scope_reduced":false,"snapshot_count":3997,"snapshot_max_us":0,"snapshot_p50_us":0,"snapshot_p95_us":0,"trigger_every":50,"trigger_max_us":10550,"trigger_p50_us":1212,"trigger_p95_us":10550,"trigger_p99_us":10550,"trigger_policy":{"count_enabled":true,"count_threshold":50,"min_interval_ms":2000},"trigger_requests":9902,"triggers":2,"triggers_coalesced":9901,"wall_ms":1190.783535,"workload":"mixed"}}
{"case":"mixed-100k","status":"ok","elapsed_s":72.95,"workload":"mixed","events":100000,"bench":{"buffer":{"caps":{"actions":200000,"edges":500000,"evidence":200000,"intent_signatures":200000,"intents":100000,"nodes":200000,"timeline":100000},"coverage_gaps":[],"evictions":{"actions":0,"edges":0,"evidence":0,"intent_signature_resets":0,"intent_signatures":0,"intents":0,"nodes":0,"scope_reduced":false,"timeline":0,"total":0},"scope_reduced":false,"sizes":{"actions":0,"edges":0,"evidence":0,"intent_signatures":0,"intents":0,"nodes":0,"timeline":0}},"buffer_sizes":{"actions":{"count":38,"max_us":20025,"p50_us":14006,"p95_us":19941,"p99_us":20025},"edges":{"count":38,"max_us":0,"p50_us":0,"p95_us":0,"p99_us":0},"evidence":{"count":38,"max_us":0,"p50_us":0,"p95_us":0,"p99_us":0},"intents":{"count":38,"max_us":0,"p50_us":0,"p95_us":0,"p99_us":0},"nodes":{"count":38,"max_us":0,"p50_us":0,"p95_us":0,"p99_us":0},"samples":38,"timeline":{"count":38,"max_us":8613,"p50_us":1226,"p95_us":4065,"p99_us":8613}},"correlator":{"action_buffer":10000,"buffer_max_env":null,"index":{"action_buffer":10000,"actions":{"bucket_entries":170780,"buckets":729,"dead_items":24,"fallback_items":0,"fallback_queries":0,"last_candidates":0,"live_items":10000,"max_candidates":0,"process_buckets":15,"rebuilds":1},"intent_buffer":0,"intents":{"bucket_entries":0,"buckets":0,"dead_items":0,"fallback_items":0,"fallback_queries":0,"last_candidates":0,"live_items":0,"max_candidates":0,"process_buckets":0,"rebuilds":0},"schema":"mtagentlens.correlator-index/v1"},"intent_buffer":0,"ttl_secs_env":null},"db_bytes":12353536,"debounce_ms":2000,"end_to_end_events_per_sec":1371.7391561873962,"events":100000,"evictions_total":0,"finalize_ms":146899,"mode":"mixed-100k","peak_rss_mb":142.45703125,"persistence":{"dropped_before_writer":0,"rejected_after_writer_exit":0,"write_failures":0},"route_events_per_sec":1421.8128394921043,"route_max_us":931,"route_p50_us":113,"route_p95_us":496,"route_p99_us":814,"rss_after_route_mb":131.35546875,"rss_before_mb":8.296875,"schema":"mtagentlens.responsibility-bench/v1","scope_reduced":false,"snapshot_count":20000,"snapshot_max_us":0,"snapshot_p50_us":0,"snapshot_p95_us":0,"trigger_every":50,"trigger_max_us":79296,"trigger_p50_us":65627,"trigger_p95_us":75318,"trigger_p99_us":79296,"trigger_policy":{"count_enabled":true,"count_threshold":50,"min_interval_ms":2000},"trigger_requests":98138,"triggers":38,"triggers_coalesced":98101,"wall_ms":72900.15711,"workload":"mixed"}}
{"case":"mixed-1m","status":"timeout","elapsed_s":90.008,"workload":"mixed","events":1000000,"note":"no BENCH_RESULT (see /tmp/mtl-realtime-slo/mixed-1m.log); tail=\nrunning 1 test\n[EvAct] 0 evt=Some(\"EXEC\") syscall=Some((\"execve\", [\"/usr/local/bin/claude\", \"\"]))\n[EvAct] 2 evt=Some(\"NETWORK_CONNECT\") syscall=Some((\"connect\", [\"api.anthropic.com:443\"]))\ntest responsibility_m0_bench has been running for over 60 seconds\n"}
{"case":"bounded-mixed-10k","status":"ok","elapsed_s":0.981,"workload":"mixed","events":10000,"bench":{"buffer":{"caps":{"actions":1000,"edges":2000,"evidence":500,"intent_signatures":1000,"intents":500,"nodes":1000,"timeline":500},"coverage_gaps":["scope_reduced"],"evictions":{"actions":1054,"edges":0,"evidence":0,"intent_signature_resets":0,"intent_signatures":0,"intents":0,"nodes":0,"scope_reduced":true,"timeline":5487,"total":6541},"scope_reduced":true,"sizes":{"actions":0,"edges":0,"evidence":0,"intent_signatures":0,"intents":0,"nodes":0,"timeline":0}},"buffer_sizes":{"actions":{"count":2,"max_us":949,"p50_us":11,"p95_us":949,"p99_us":949},"edges":{"count":2,"max_us":0,"p50_us":0,"p95_us":0,"p99_us":0},"evidence":{"count":2,"max_us":0,"p50_us":0,"p95_us":0,"p99_us":0},"intents":{"count":2,"max_us":0,"p50_us":0,"p95_us":0,"p99_us":0},"nodes":{"count":2,"max_us":0,"p50_us":0,"p95_us":0,"p99_us":0},"samples":2,"timeline":{"count":2,"max_us":483,"p50_us":30,"p95_us":483,"p99_us":483}},"correlator":{"action_buffer":512,"buffer_max_env":"512","index":{"action_buffer":512,"actions":{"bucket_entries":16657,"buckets":82,"dead_items":466,"fallback_items":0,"fallback_queries":0,"last_candidates":0,"live_items":512,"max_candidates":0,"process_buckets":2,"rebuilds":1},"intent_buffer":0,"intents":{"bucket_entries":0,"buckets":0,"dead_items":0,"fallback_items":0,"fallback_queries":0,"last_candidates":0,"live_items":0,"max_candidates":0,"process_buckets":0,"rebuilds":0},"schema":"mtagentlens.correlator-index/v1"},"intent_buffer":0,"ttl_secs_env":null},"db_bytes":4096,"debounce_ms":2000,"end_to_end_events_per_sec":10710.22489426625,"events":10000,"evictions_total":6541,"finalize_ms":13663,"mode":"bounded-mixed-10k","peak_rss_mb":37.81640625,"persistence":{"dropped_before_writer":0,"rejected_after_writer_exit":0,"write_failures":0},"route_events_per_sec":11174.536863553387,"route_max_us":829,"route_p50_us":51,"route_p95_us":272,"route_p99_us":335,"rss_after_route_mb":36.58984375,"rss_before_mb":8.29296875,"schema":"mtagentlens.responsibility-bench/v1","scope_reduced":true,"snapshot_count":3997,"snapshot_max_us":0,"snapshot_p50_us":0,"snapshot_p95_us":0,"trigger_every":50,"trigger_max_us":6105,"trigger_p50_us":1194,"trigger_p95_us":6105,"trigger_p99_us":6105,"trigger_policy":{"count_enabled":true,"count_threshold":50,"min_interval_ms":2000},"trigger_requests":9902,"triggers":2,"triggers_coalesced":9901,"wall_ms":933.6872099999999,"workload":"mixed"}}
```

```json
{
  "http_idle": {
    "status": "ok",
    "phase": "idle",
    "requests_per_endpoint": 30,
    "endpoints": {
      "/api/status": {
        "p50_ms": 0.0721100004739128,
        "p95_ms": 0.148516999615822,
        "p99_ms": 1.1984099983237684,
        "max_ms": 1.1984099983237684,
        "failures": 0
      },
      "/api/runs": {
        "p50_ms": 0.05215599958319217,
        "p95_ms": 0.11968100079684518,
        "p99_ms": 1.4599320020352025,
        "max_ms": 1.4599320020352025,
        "failures": 0
      },
      "/api/runs/live/sessions": {
        "p50_ms": 0.038299000152619556,
        "p95_ms": 0.059628000599332154,
        "p99_ms": 0.1048400008585304,
        "max_ms": 0.1048400008585304,
        "failures": 0
      }
    }
  },
  "http_loaded": {
    "status": "ok",
    "phase": "loaded",
    "requests_per_endpoint": 30,
    "endpoints": {
      "/api/status": {
        "p50_ms": 0.17562000357429497,
        "p95_ms": 0.34160799987148494,
        "p99_ms": 1.5912070011836477,
        "max_ms": 1.5912070011836477,
        "failures": 0
      },
      "/api/runs": {
        "p50_ms": 0.17612499868846498,
        "p95_ms": 0.22203000116860494,
        "p99_ms": 0.35998499879497103,
        "max_ms": 0.35998499879497103,
        "failures": 0
      },
      "/api/runs/live/sessions": {
        "p50_ms": 0.05800900180474855,
        "p95_ms": 0.16690699703758582,
        "p99_ms": 0.17121099881478585,
        "max_ms": 0.17121099881478585,
        "failures": 0
      }
    }
  },
  "concurrency": {
    "status": "ok",
    "runs_requested": 10,
    "runs": [
      {
        "index": 1,
        "wall_ms": 1445.260518,
        "route_events_per_sec": 7327.700362992732,
        "end_to_end_events_per_sec": 6919.167773183437,
        "trigger_p95_us": 11132,
        "peak_rss_mb": 49.5390625
      },
      {
        "index": 2,
        "wall_ms": 1526.193236,
        "route_events_per_sec": 6897.545589103401,
        "end_to_end_events_per_sec": 6552.2502420525725,
        "trigger_p95_us": 9140,
        "peak_rss_mb": 50.0078125
      },
      {
        "index": 3,
        "wall_ms": 1243.441926,
        "route_events_per_sec": 8695.041683695072,
        "end_to_end_events_per_sec": 8042.193037650558,
        "trigger_p95_us": 21657,
        "peak_rss_mb": 50.05859375
      },
      {
        "index": 4,
        "wall_ms": 1488.05337,
        "route_events_per_sec": 7095.590998713771,
        "end_to_end_events_per_sec": 6720.189074938891,
        "trigger_p95_us": 11847,
        "peak_rss_mb": 49.61328125
      },
      {
        "index": 5,
        "wall_ms": 1524.3429320000002,
        "route_events_per_sec": 6898.680285772698,
        "end_to_end_events_per_sec": 6560.203606467733,
        "trigger_p95_us": 8098,
        "peak_rss_mb": 49.70703125
      },
      {
        "index": 6,
        "wall_ms": 1406.1732259999999,
        "route_events_per_sec": 7495.374937670148,
        "end_to_end_events_per_sec": 7111.499362312564,
        "trigger_p95_us": 9449,
        "peak_rss_mb": 49.46484375
      },
      {
        "index": 7,
        "wall_ms": 1283.278773,
        "route_events_per_sec": 8343.898885689576,
        "end_to_end_events_per_sec": 7792.539088465075,
        "trigger_p95_us": 18592,
        "peak_rss_mb": 49.84765625
      },
      {
        "index": 8,
        "wall_ms": 1282.640923,
        "route_events_per_sec": 8269.560761759158,
        "end_to_end_events_per_sec": 7796.414273615064,
        "trigger_p95_us": 13686,
        "peak_rss_mb": 50.47265625
      },
      {
        "index": 9,
        "wall_ms": 1453.1329799999999,
        "route_events_per_sec": 7293.600193240144,
        "end_to_end_events_per_sec": 6881.682638570353,
        "trigger_p95_us": 13133,
        "peak_rss_mb": 49.33203125
      },
      {
        "index": 10,
        "wall_ms": 1322.491375,
        "route_events_per_sec": 8096.360381099764,
        "end_to_end_events_per_sec": 7561.485987006909,
        "trigger_p95_us": 17145,
        "peak_rss_mb": 49.6484375
      }
    ],
    "wall_ms_median": 1445.260518,
    "wall_ms_min": 1243.441926,
    "wall_ms_max": 1526.193236,
    "fairness_max_over_median": 1.056,
    "peak_rss_mb_sum": 497.7,
    "peak_rss_mb_max": 50.47265625
  }
}
```

## 8. 复现

```bash
# 单命令（默认预算 540s；release 构建一次，用例逐条 timeout）
./scripts/bench-realtime-slo.sh
# 更快/更紧的预算
MTL_SLO_BUDGET_SECS=420 MTL_SLO_CASE_TIMEOUT_SECS=60 ./scripts/bench-realtime-slo.sh
# 只跑原始测量，不覆盖报告
MTL_SLO_WRITE_REPORT=0 ./scripts/bench-realtime-slo.sh
```

产物：`$MTL_SLO_OUT`（默认 `/tmp/mtl-realtime-slo`）下的 `results.jsonl`、`http.json`、`concurrency.json`、`metrics-loaded.txt`、各 case log。


## 9. 2026-11-16 post-fix：routing COW 快照泄漏修复（重要）

在 perf 调查中发现 `runtime/routing.rs` 在 evidence/TLS 分支持有 `SignalGraph::snapshot()` 期间继续 `observe_tls/observe_native_tool_call/observe_message`，导致每次 TLS/HTTP 事件都触发整图 COW 克隆。修复为“解析用临时 snapshot，drop 后再 mutate；correlator 在 mutation 后用新 snapshot”，并加 `routing_drops_transient_snapshots_before_mutating_the_signal_graph` 回归测试（`state_ptr` 不变）。

同机 release 重测（mixed-100k，与上表同 workload/mode）：

| 指标 | 修复前 | 修复后 |
|---|---|---|
| wall | 72,900 ms | **5,729 ms** |
| route | 1,422 ev/s | **19,582 ev/s** |
| route p50/p95 | 113/496 µs | **24/74 µs** |
| trigger p50/p95 | 65.6/75.3 ms | **56.0/120.6 ms** |
| finalize | 146.9 ms | **147.5 ms** |
| RSS | 142.5 MB | 149.7 MB |

- 这是 **post-fix 合成 benchmark**，不是 G1/G3/G4 效能；上表 §1–§8 仍是修复前基线，保留以便审计。
- mixed-1M 在 180s 内仍未产生 BENCH_RESULT（NOT_RUN），不能据此宣称 1M 达标；trigger 全量重算/1M closure 仍是剩余问题。
- 复现：`MTL_BENCH_EVENTS=100000 MTL_BENCH_WORKLOAD=mixed MTL_BENCH_DEBOUNCE_MS=2000 MTL_BENCH_TRIGGER_EVERY=50 responsibility_bench ...`（见 §8）。

## 10. 2026-11-16 后续修复：trigger 热点（pattern/scorer/actor flush）

在 §9 之后继续做 perf 定位，发现三个结构性热点并修复：

1. **Pattern matcher 全图扫描**：`try_match` 每个 template 扫描所有边，`match_component` 每个 component 扫描所有节点。改为使用图的 `edges_of_type` 索引和 `get_node`，并在 trigger 内缓存 `pbc_repetition_count`。
2. **D6 baseline 全历史重放**：每个 trigger 对每个 agent 遍历整个 `graph_buffer.actions`。新增 `baseline_action_cursor`，每 trigger 只观察新增 action；保留 `seen_actions` 去重。`scorer_loop` 从 1.13s → 4.6ms @100k process。
3. **trigger 同步等待 WAM actor**：`flush_research_plane` 在 trigger 内 `flush_actor_and_wait`，100k 时约 650ms/trigger、1M 时约 2s/trigger。trigger 改为 `publish_research_plane`（请求 flush + 立即持久化已发布 snapshot，不等待 worker）；finalize 仍使用 blocking `close_at(watermark)`。
4. 额外：`SignalSnapshot` 新增 `process_to_tls_sessions` 反向索引，`tls_sessions_for_process`/`messages_for_process` 不再扫描全部 TLS session（mixed 300k 从 36.0s → 22.3s）。
5. `writer_task` 原来每轮循环都 stat/chmod SQLite sidecar；改为只在启动后前 4 轮检查，之后权限已稳定。300k mixed 下该函数约占 6% CPU。

### Post-fix 实测（release，合成事件，非 G1/G3/G4 效能）

| case | before | after |
|---|---|---|
| process-100k trigger p95 | 1,291.7 ms | **19.6 ms**（wall 1.53s） |
| process-1M | >600s / no result | **23.66s**，trigger p95 **76.8 ms**，finalize 2.64s，RSS 453 MB，evictions 300k |
| mixed-100k | 72.9s（更早）→5.7s（§9） | **~5.7s**，trigger p95 ~10.9ms |
| mixed-300k | 36.0s | **22.3s**，route 15.7k ev/s，finalize 2.30s，RSS 280MB |
| mixed-1M | timeout 300s / no result | **197.8s 完成**（sidecar 修复前；修复后未重跑 1M），route 5.26k ev/s，trigger p95 38ms，finalize 2.38s，RSS **710 MB**，evictions 12.5k |

**仍不满足**：mixed-1M 的 route 吞吐仍随规模下降（5.3k ev/s），RSS 710MB 超过 300MB 目标；finalize 2.3–2.6s 超过 closure <2s 目标；1M 只完成、未达标。下一步仍需 mixed route 分阶段 profile、close(watermark) 与内存窗口/逐出优化。

复现：`BENCH_RESULT` 由 `responsibility_m0_bench` 输出；SLO harness 见 §8；这仍是合成压测，不作为 G1/G3/G4 证据。

## 11. 2026-11-16 续：actor 发布节流与 request-context 窗口

1. **Actor 每批发布 snapshot 是 1M 的主要浪费**：worker 每 64 facts 调 `kernel.snapshot()`，而 snapshot 会 clone 全部保留 facts（20k）并重建全部 assessment。1M 下产生数千次全量 snapshot。新增 `publish_interval_ms`（默认 500ms），按时间间隔发布；explicit flush/close 仍强制完整发布。
   - mixed-1M：**197.8s → 130.9s**，route **5.26k → 8.01k ev/s**，trigger p95 35.3ms，finalize 2.20s，RSS 710MB。
   - 同轮另一次运行 189.5s（系统负载噪声），因此区间记 131–190s；不把最好值当稳定值。
2. **`captured_request_contexts` 无界**：改为 10,000 条最近窗口 + `captured_request_contexts_dropped` 计数；新增 `captured_request_context_window_is_bounded_and_counted` 测试。该 workload 下 contexts 未成为主因（RSS 693MB，仍在 700MB 级），因此内存结论仍是 NOT_RUN。
3. **close 语义修正**：`close()` 先 flush 并等待已应用 facts 的发布，再取 watermark；避免“已 apply 未 publish”时 close 落后。finalize 使用该 watermark。

**仍不达标**：mixed-1M RSS ~700MB（目标 300MB）、finalize 2.2s（目标 <2s）、10 并发/10M 未验证。下一步需要 graph/action 保留窗口或真正的增量图投影，并把 finalize 拆成有界 close。

## 12. 2026-11-16 续：保留窗口实验与内存结论

1. **Graph/action/evidence 保留窗口可配置**：新增 `GraphConfig::from_env()`（`MTL_RUNTIME_GRAPH_MAX_NODES/EDGES/EVICTION_BATCH`），runtime 启动时读取；`GraphDeltaBuffer` 原已有 `MTL_RUNTIME_MAX_BUFFER_*`。默认值不变。
2. **`review_evidence` 有界**：该 Vec 原先跨 trigger 只增不减；改为最近 10,000 条 + `review_evidence_dropped`。
3. **1M mixed 保留窗口实验（release，单机）**：

| 配置 | wall | route | finalize | peak RSS |
|---|---|---|---|---|
| 默认（graph 50k/200k, actions 200k） | 130.9–189.5s | 5.5–8.0k ev/s | 2.20–2.38s | 683–710 MB |
| tight（graph 5k/20k, actions 50k） | 202.2s | 5.09k ev/s | 1.93s | 595 MB |
| extreme（graph 1k/5k, actions 10k） | 174.2s | 5.90k ev/s | **1.80s** | 577 MB |

结论：**内存没有达到 300MB**。即使把图/动作窗口压到极小，RSS 仍 ~577MB，说明剩余大头不在这些保留结构（可能在 SQLite/allocator 驻留、WAM 保留、基础运行时）；需要 heap 级别剖析，不能靠继续降 cap 解决。finalize 在 extreme 窗口下 1.80s 达到 <2s，但这是用检测窗口换来的，不能作为生产默认的 closure 证据。

**NOT_RUN**：1M/300MB、10 并发/10M 内存、生产默认下 finalize<2s。下一步：heap 剖析 + 真正的增量图投影/close，而不是继续无证据地调参。

## 13. 2026-11-16 续：堆归因实验

在 §12 的 cap 实验基础上继续做归因，目的是确认 700MB 到底来自哪里：

| 实验（1M mixed） | wall | after-route RSS | peak RSS | finalize |
|---|---|---|---|---|
| 默认 | 130.9–189.5s | 656 MB | 683–710 MB | 2.20–2.38s |
| WAM 极小保留（claims 256 / witnesses 16 / facts 1000） | 152.5s | 645 MB | 665 MB | 2.31s |
| graph/action 极小保留（§12 extreme） | 174.2s | — | 577 MB | 1.80s |
| `MALLOC_ARENA_MAX=1`, `MALLOC_TRIM_THRESHOLD_=131072` | 222.2s | **503 MB** | **633 MB** | 2.64s |

结论：

- **WAM 保留不是主因**（只省 ~18MB）。
- **graph/action 窗口**影响约 100MB，且 extreme 窗口牺牲检测范围。
- **glibc arena 驻留**约 150MB；`MALLOC_ARENA_MAX=1` 能显著降低 after-route RSS（656→503MB），但 wall 变差（多线程分配争用）。
- 即使叠加这些措施，1M 仍远高于 300MB；remaining 500MB 左右需要 heap 级 allocator 剖析或更换分配器/分片进程，不能继续盲调 cap。

新增能力：`MTL_WAM_MAX_CLAIMS / MAX_WITNESSES / MAX_FACTS` 可配置（默认不变），graph 已支持 `MTL_RUNTIME_GRAPH_*`。

**NOT_RUN**：1M/300MB；当前生产默认 683–710MB。

## 14. 2026-11-16：mimalloc A/B（可选分配器）

新增可选 feature `mimalloc`（默认关闭，`cargo build --features mimalloc`）；库根声明 `#[global_allocator]`，仅在该 feature 下生效。A/B 结果：

| 1M mixed | glibc 默认 | mimalloc | mimalloc + `MIMALLOC_PURGE_DELAY=0` |
|---|---|---|---|
| wall | 130.9–189.5s | **59.2s** | 61.8s |
| route | 5.5–8.0k ev/s | **18.2k ev/s** | 17.2k ev/s |
| trigger p95 | 35–38ms | 37.7ms | — |
| finalize | 2.20–2.38s | 2.02s | **1.64s** |
| after-route RSS | 656MB | 664MB | **228MB** |
| peak RSS | 683–710MB | 740MB | 635MB |

结论：

- mimalloc 把 1M mixed 的 wall 从 131–190s 降到 **59–62s（2.2–3.2×）**，route 翻倍；默认分配器下的 allocator 争用是主要性能瓶颈之一。
- 加 `MIMALLOC_PURGE_DELAY=0` 后 **after-route RSS 228MB，首次进入 <300MB 目标**；但 **peak RSS 仍 635MB**（finalize 的批量 correlation/graph snapshot 瞬时峰值），所以“1M RSS<300MB”仍只能标 **PARTIAL / NOT_RUN**，不能只看 after-route。
- finalize 1.64s 达到 <2s（该配置），但需在 10 并发/10M 下复验。
- 生产建议：需要低稳态内存时使用 `MIMALLOC_PURGE_DELAY=0`；默认 feature 仍关闭，避免未经全量门禁的分配器替换。

**NOT_RUN**：peak RSS<300MB；10 并发；10M。

## 15. 2026-11-16 续：finalize 的 FrozenGraph 克隆移除

`GraphBuilder::finalize()` 会构造 `FrozenGraph`，而 `FrozenGraph::new()` 再次 clone 全部 nodes/edges；runtime 只用了其中的 refinements，整份图克隆白做。新增 `GraphBuilder::finalize_refinements()` seam：runtime 只取 refinements，并把唯一一份 `GraphSnapshot` 交给 checkpoint / persistence，避免 `_frozen.snapshot` 的第二份图。

1M mixed（mimalloc + `MIMALLOC_PURGE_DELAY=0`）：

| 指标 | 移除前 | 移除后 |
|---|---|---|
| wall | 61.8s | 60.2s |
| route | 17.2k ev/s | 17.8k ev/s |
| finalize | 1.64s | 2.02s（噪声；同量级） |
| **after-route RSS** | 228MB | **212MB** |
| peak RSS | 635MB | **627MB** |

peak 只降 8MB，说明 finalize 峰值主要不是 FrozenGraph，而是 batch correlation / graph snapshot / checkpoint 的瞬时结构；after-route 稳态降到 212MB。

门禁变化：`scripts/verify.sh` 新增 `cargo check --features mimalloc --lib --bins` gate；`test_builder_finalize` 增加 `finalize_refinements` 与 `finalize` refinement 数一致的断言。

**仍 NOT_RUN**：peak<300MB、10 并发、10M；finalize<2s 在默认 allocator 未达。

## 16. 2026-11-16 续：phase-2 batch correlation 按进程分组

`EvidenceCorrelator::correlate_batch` 原实现对每个 `(intent, action)` 调用一次 `snapshot.can_correlate`，1M mixed 下是 O(intents × actions)。改为：

1. 先按 `action.process_id` 分组；
2. 对每个 intent，每个进程组只调用一次 `can_correlate`；
3. 只遍历该进程组内可关联的 action，并保持 action 原始顺序（候选索引排序）。

1M mixed（mimalloc + `MIMALLOC_PURGE_DELAY=0`）：

| 指标 | 分组前 | 分组后 |
|---|---|---|
| wall | 60.2s | **51.0s** |
| route | 17.8k ev/s | **21.1k ev/s** |
| finalize | 2.02s | **1.62s** |
| after-route RSS | 212MB | 220MB |
| peak RSS | 627MB | **624MB** |
| trigger p95 | — | 待复测 |

结论：

- phase-2 finalize **1.62s < 2s**（mimalloc+purge 配置）；默认 glibc 下仍需复测。
- 稳态 RSS 220MB < 300MB；**peak 624MB 仍未达标**，剩余峰值不在 batch correlation 的进程二元组，需要继续分解 finalize 的 graph snapshot/checkpoint 路径。
- 该优化是语义等价的候选集裁剪：进程组 eligibility 与旧逐对检查一致，候选顺序保留。

## 17. 2026-11-16 续：finalize RSS phase 采样与 checkpoint graph 移动

新增 `MTL_RUNTIME_FINALIZE_PROFILE=1` 诊断（只在设置时读 `/proc/self/status`，不进入正常热路径），1M mixed（mimalloc+purge）采样：

| 阶段 | RSS | VmHWM |
|---|---|---|
| start | 369MB | 395MB |
| identity | 421MB | 435MB |
| batch_correlation | 435MB | 446MB |
| checkpoint_written | 564MB | 577MB |
| checkpoint_graph_moved | 564MB | 577MB |
| evaluated | 465MB | **630MB** |
| before_close | 474MB | 630MB |
| after_close | 321MB | 630MB |

结论：**峰值在 checkpoint 序列化 + `checkpoint.evaluate()`**，不是 batch correlation。`evaluate()` 会从 snapshot 再构建一份完整 `ResponsibilityGraph`；runtime 现在把 checkpoint graph **move** 进 `evaluate_with_graph()`，不再克隆，并保留 `evaluate()` 供 replay。

效果（mimalloc+purge）：

| 指标 | 移动前 | 移动后 |
|---|---|---|
| wall | 51.0s | **42.1s** |
| finalize | 1.62s | 1.85s |
| after-route RSS | 220MB | 223MB |
| peak RSS | 624MB | **615MB** |

- 稳态 223MB < 300MB；**peak 615MB 仍不达标**，剩余峰值来自 checkpoint JSON 字符串 + evaluation 的瞬时结构。
- 新增 `evaluate_with_graph_matches_evaluate` 等价性测试。
- 下一步是 **streaming checkpoint serialization**（避免完整 JSON String）或分片写出，而不是继续移动 graph。

## 18. 2026-11-16 续：streaming checkpoint serialization

`serde_json::to_string(&checkpoint)` 会先构造完整 JSON String；writer 再 zstd/base64。新增：

- `codec::encode_json_value<T: Serialize>()`：`serde_json::to_writer` 直接写入 zstd encoder，再 base64；
- `PersistRecord::AnalysisCheckpointSerialized`：writer 原样存储已编码 payload，不再二次构造/压缩；
- runtime finalize 使用该路径；新增 `streaming_encoder_roundtrips_large_values` 与 `evaluate_with_graph_matches_evaluate` 测试。

1M mixed（mimalloc+purge）采样：

| 阶段 | 改造前 HWM | 改造后 HWM |
|---|---|---|
| checkpoint_written | 577MB | **479MB** |
| evaluated | 630MB | **631MB** |
| peak | 615MB | 616MB |

结论：

- **序列化峰值确实下降了 ~100MB**，说明 streaming 方向正确；
- 但 **evaluate 仍是峰值主因**（HWM 在 evaluate 内从 479 跳到 631）；下一步必须在 `AnalysisCheckpoint::evaluate_with_graph` 内做分阶段采样；
- wall/finalize 在这两次运行中波动较大（42–67s / 1.85–2.65s），不能用单次数字下结论；稳态 RSS 223MB 稳定。
- 该改造保留了更小的 DB 载荷（不再存完整明文 JSON），但也说明“只改序列化”不足以解决 peak。

## 19. 2026-11-16 续：evaluate HWM 分阶段归因到 AttributionBuilder

在 streaming checkpoint 之后，`checkpoint_written` HWM 已降到 ~480MB；继续在 `evaluate_with_graph` 内采样：

| evaluate 阶段 | RSS | VmHWM |
|---|---|---|
| start | 479MB | 481MB |
| patterns | 479MB | 481MB |
| classified | 479MB | 481MB |
| candidates | 485MB | 494MB |
| rules / hard_rules | 465–485MB | 494MB |
| pending / claims / tracebacks | 465MB | 494MB |
| **attributions** | 469–481MB | **618–635MB** |
| run_metrics | 470MB | 619–636MB |
| after_close | 306–323MB | 619–636MB |

结论：**峰值在 `AttributionBuilder::build`**。原来每个 claim 都全量扫描 `checkpoint.evidence`，并线性 `find` intent/action；1M 下是 O(claims × evidence)。修复：

- `AttributionIndex`：evidence/intents/actions 一次性建 `HashMap`；
- `contexts_by_process`：captured request contexts 按进程索引，避免每个 target 扫描全部 contexts；
- 语义等价（只按 id 查找，不再线性 find）。

效果（mimalloc+purge）：

| 指标 | 索引前 | 索引后 |
|---|---|---|
| wall | 60.0s | **49.2–59.4s**（波动） |
| finalize | 2.33s | 2.14–2.26s |
| after-route RSS | 226MB | **213MB** |
| peak RSS | 621MB | **608MB** |

峰值仍高：attribution 内部还会为每个 claim 构造 occurrences/edges/executors/sources 等结构，且在 allocator 中形成瞬时峰值。**1M peak<300MB 仍是 NOT_RUN。** 下一步是在 `build_claim` 内按 claim 采样，并考虑把 attribution 输出改为有界/流式，而不是每个 claim 同时保留全部中间结构。

## 20. 2026-11-16 续：RunMetrics 的 identity view 重复构建

继续在 evaluate 内采样后发现：`claim_count=0` 时 `AttributionBuilder` 已提前返回，但 HWM 仍在 `RunMetrics::build` 处从 480MB 跳到 630MB。根因是 `RunMetrics` 又构建了一次完整 `identity_view_for_checkpoint`（units/partitions 覆盖全部 intents/actions）。

修复：

- `identity_coverage_with_limit(checkpoint, limit)`：当 `intents+actions` 超过预算时不构建全量 identity view，写入显式
  `identity_coverage_skipped_over_budget: units=... limit=...`；
- 默认预算 `MTL_RUNTIME_IDENTITY_COVERAGE_UNIT_LIMIT=100_000`；
- 新增单元测试 `identity_coverage_is_skipped_over_explicit_budget`；
- `AttributionBuilder` 在 0 claims 时提前返回（此前会构建 identity view）。

1M mixed（mimalloc+purge）结果：

| 指标 | 修复前 | 修复后 |
|---|---|---|
| wall | 49–60s | **40.7s** |
| finalize | 2.1–2.3s | **1.27s** |
| after-route RSS | 213–231MB | **231MB** |
| peak RSS | 608MB | **476MB** |

- 峰值从 608MB 降到 **476MB**，finalize 1.27s < 2s；稳态 231MB < 300MB。
- **peak 300MB 仍未达标**：finalize 开始前基础 RSS 已达 ~378MB；剩余需要降低运行期基础驻留（graph/action/SQLite/allocator）或把 finalize 放到独立进程。

## 21. 2026-11-16 续：运行期基础内存归因

在 finalize 开始前记录 `finalize_start`（`m0_metrics.state.finalize_start`）：

```
actions=187750  actions_capacity=262144  action_size=120B  actions_estimate≈31MB
nodes=0 edges=0 intents=0 evidence=0 captured_contexts=0 validation...
rss=374MB anonymous=366MB
```

`/proc/self/smaps` 显示单个匿名 mapping 约 **362MB**；action 结构本身仅 120B，容量估算 31MB，**actions 不是基础内存主因**。

mimalloc stats（`MIMALLOC_SHOW_STATS=1`）：

- arenas reserved 1.0GiB，**committed 569MiB**，purged 5.2GiB；
- process peak RSS 473MiB，finalize 后 current committed 仍高。

增加 `MIMALLOC_ARENA_EAGER_COMMIT=0` 后（仍 `PURGE_DELAY=0`）：

| 指标 | purge only | purge + eager_commit=0 |
|---|---|---|
| finalize_start RSS | 374MB | **351MB** |
| wall | 40.8–61.6s | **48.7s** |
| finalize | 1.28–1.38s | **1.25s** |
| after-route RSS | 217MB | **190MB** |
| peak RSS | 461–482MB | **437MB** |

结论：

- 基础驻留主要由 allocator committed pages 决定；`MIMALLOC_ARENA_EAGER_COMMIT=0` 可再降 ~30MB。
- **1M peak 437MB 仍 >300MB**，但已从 700MB 降下来；剩余需要更激进的 allocator 策略（jemalloc/mimalloc purge 参数、进程隔离）或降低运行期基础结构。
- 下一步不再盲调 cap；把 allocator 参数纳入生产启动脚本/文档，并在默认 glibc 下重测。

## 22. 2026-11-16 续：mimalloc `mi_collect` 与生产启动参数

新增 `trim_allocator(force)`（仅 `mimalloc` feature；无 feature 时 no-op），在 finalize 开始前调用 `mi_collect(true)`，把空闲页尽量还给 OS：

- 未设置 purge/eager：peak 489MB、after-route 489MB；
- `MIMALLOC_PURGE_DELAY=0` + `MIMALLOC_ARENA_EAGER_COMMIT=0` + `mi_collect(true)`：finalize_start 349MB、peak **436MB**、after-route **195MB**、finalize **1.20s**、wall 52.1s。

结论：

- `mi_collect` 对 **peak 几乎没有额外收益**（436 vs 437MB）；峰值由 finalize 期间新分配决定，而不是 finalize 前的空闲页。
- 真正有效的 allocator 参数是 `MIMALLOC_PURGE_DELAY=0` + `MIMALLOC_ARENA_EAGER_COMMIT=0`；应固化到发布启动脚本，而不是继续增加 `mi_collect` 频率。
- **1M peak 300MB 目标仍 NOT_RUN**；当前最佳 ~436MB，稳态 ~195MB。
- `trim_allocator` 保留为 feature 下的可选钩子（SAFETY 注释说明 `mi_collect` 无指针前置条件），但不作为 SLO 手段宣传。

## 23. 2026-11-17：mixed 超线性根因（TLS 反向索引逐事件克隆）

§22 之后 `mixed-1M` 仍需 ~160s，而 `process-1M` 只要 ~20s。本轮用同一 release bench 先做缩放曲线，再用临时插桩（`Instant`/原子计数，测后已全部移除，`grep TEMP-DIAG` 为空）定位到代码路径。

### 缩放曲线（mixed，同配置，未插桩）

| events | wall |
|---|---|
| 100k | 3.59s |
| 200k | 10.37s |
| 400k | 30.0s |
| 800k | 93.6s |
| 1M | 164.1s |

约 n^1.66：超线性是真实回归，不是偶发超时。400k 插桩分阶段：dispatch 22.5s = `ident` 14.2s + `classify` 4.35s + `tls` 1.17s + `extract` 2.0s；`observe_native_tool_call` 计数为 0（不是热点）。

### 根因

1. `SignalSnapshot::tls_sessions_for_process` 每次调用都 `clone()` 整条 per-process TLS 列表。identity 解析和 `has_agent_ancestry` 在**每个事件**都调用它，成本随会话数线性增长 → 整体二次。
2. `SignalGraph::observe_tls` 用 `Vec::contains` 去重，每次重观测一条 TLS 会话是 O(sessions)。

### 修复（语义不变）

- `tls_sessions_for_process` 返回 `&[TlsSessionId]`，借用反向索引、不分配；删除“手工构造快照”的线性 fallback，`process_to_tls_sessions` 成为唯一真源（`observe_tls` 与 `RawIdentityInput::to_snapshot` 都维护它）。
- `SignalGraph` 新增 live-only `live_tls_owners: HashSet<(ProcessId, TlsSessionId)>`，`observe_tls` 去重 O(1)；snapshot 内的有序 `Vec` 仍是读契约。

### 效果（release，合成事件，非 G1/G3/G4）

| 指标 | 修复前 | 修复后 |
|---|---|---|
| mixed-400k wall | 25.9s | **6.1s** |
| mixed-100k wall | 3.59s | **1.16s** |
| mixed-1M wall | 164.1s（pre-fix harness 120s 超时） | **14.05s** |
| 1M dispatch 分阶段 | ident 14.2s @400k | ident 0.27s、classify 0.18s @1M |
| 1M finalize | ~1.69s | **1.34s** |
| 1M peak RSS | 495–513MB | **463.6MB** |
| 10 并发 mixed-10k wall median | 394ms（本轮修复前实测；§3 的 1445ms 是更早的代码） | **222ms** |

### 指标采样修正（否则上表分位数会误导）

`LatencySamples` 原来只保留前 20,000 个观测：p50/p95/p99 描述的是预热段，长尾被截断。改为 reservoir sampling（Algorithm R）+ 每序列 `total_count/total_ns/mean_us`；`BENCH_RESULT.triggers` / `snapshot_count` 改用 `total_count`，不再在 20k 处冻结。

同机 A/B（mixed-400k，两轮）：

| 采样 | route p50/p95/p99 | max | route ev/s |
|---|---|---|---|
| 只留前 20k | 4/17–20/20–22 µs | 470–522 µs | 102–104k |
| reservoir | 5/23–24/27–29 µs | 2268–2269 µs | 107–109k |

即旧采样把 p95/p99/最大值系统性低估 ~25–78%，吞吐无差异。

### 本轮 SLO harness 复测（`MTL_SLO_OUT=/tmp/mtl-slo-20261117-post`，72s 内完成全部 case）

| case | status | wall | route ev/s | route p50/p95/p99 µs | trigger p50/p95 ms | finalize ms | peak RSS MB | evictions |
|---|---|---|---|---|---|---|---|---|
| process-10k | ok | 0.14s | 326,779 | 2/7/17 | 0.07/1.12 | 58.7 | 40.4 | 0 |
| process-100k | ok | 1.78s | 160,953 | 2/16/38 | 0.08/13.6 | 999.3 | 124.4 | 0 |
| process-1m | ok | 19.35s | 61,422 | 3/20/130 | 34.0/49.9 | 1235.9 | 385.0 | 300,000 |
| mixed-10k | ok | 0.18s | 143,995 | 4/20/27 | 0.07/2.19 | 53.7 | 50.5 | 0 |
| mixed-100k | ok | 1.16s | 149,626 | 4/18/21 | 0.07/15.8 | 220.6 | 158.9 | 0 |
| mixed-1m | ok | **14.05s** | 102,897 | 5/24/29 | 38.2/64.3 | **1344.2** | 463.6 | 31,250 |
| bounded-mixed-10k | ok | 0.17s | 136,078 | 4/20/30 | 0.07/0.24 | 41.6 | 39.3 | 6,541 |

- 10 并发 mixed-10k：wall median/min/max = 222/194/239ms，fairness 1.073×，aggregate peak RSS 483.3MB。
- HTTP loaded p99：`/api/status` 1.64ms、`/api/runs` 0.34ms、`/api/runs/live/sessions` 0.30ms（目标 20ms）。
- 与 §1 判定对照：trigger p95@100k 由 FAIL（1291.7ms）变为 13.6ms；closure@1M 首次有单次实测 1.24–1.34s（仍不是 p99，记 PARTIAL）。

### 仍未达标 / 未验证（不掩盖）

- **peak RSS <300MB 仍 NOT_RUN**：mixed-1m 463.6MB、process-1m 385.0MB（默认 glibc）。1M/10M/24h 内存 SLO 无证据。
- **1M 不是全量检测能力**：`scope_reduced=true`，mixed-1m 逐出 31,250（actions 12,500 + timeline 18,750），process-1m 逐出 300,000。该 wall 数字与检测范围必须一起读。
- 1M route 时间 ~9.7s 中 dispatch ~6.0s，`extract`（每个 HTTP body 的解析/意图提取）3.9s 是最大单项；下一步应做内容级剖析，而不是继续加容量。
- `resolve_process_id` 在 `start_time_ns==0` 时仍线性扫描全部进程；本轮 bench 只有几十到几百个进程（未触发），大进程数的生产环境未测，记为已知风险。
- finalize/closure 的 p99 需要多次运行；本轮每个 case 只有一次实测。

## 24. 2026-11-17：route 热点、SQL cache 拒绝、actor fact 覆盖修复

§23 之后 `mixed-100k` 已到 1s 量级，但 `mixed-1M` 仍在 11–14s，且
`attribution_actor` 在 1M 运行中只接收了 62,466 / 200,249 个 fact。
本轮先做真实 profile，再分别处理 CPU 热点、被拒绝的 persistence cache，
以及这个 69–77% 的静默覆盖缺口。

### 24.1 真实 profile（mixed-100k，LBR call graph）

命令：`perf record -F 999 --call-graph lbr -- <release bench>`，用
`perf script` 聚合 inclusive 栈。下表的百分比是 bench 线程样本内占比；
`captured_span` / `sha256_hex` 是 route 栈内的占比。

| 符号 | 修复前 | 修复后 |
|---|---:|---:|
| `IntentExtractor::extract` | 9.6% | 0.7% |
| `regex_lite` | 9.3% | 0.4% |
| `route_event` | 23.2% | 19.3% |
| `dispatch_event` | 15.9% | 8.9% |
| route 内 `captured_span` | 21.8% | 未再出现 |
| route 内 `sha256_hex` | 12.9% | 未再出现 |

修复后 route 内部剩下的热点是
`<str as serde_json::value::Index>::index_into` 24.5% of route、
`EvidenceCorrelator::on_action` 12.5%、`observe_tls` 7.9%、
`ingest_wam_action` 7.5%；这些没有在本轮改动。

### 24.2 内容提取修复（语义不变）

- `intent_extractor` 每个 body 只解析一次 JSON，provider 提取器改为接收
  `&serde_json::Value`；raw-buffer 路径同样只解析一次。
- routing 直接借用已解析的 request messages 调用
  `extract_from_request_messages`，不再 clone 后重新序列化。
- 3 个 fallback regex 改为 `LazyLock`。
- `captured_span` 在没有可链接长 token 时直接返回 `None`，不再对必然
  无法匹配的 body 计算 SHA-256/分配 token。
- `sha256_hex` 改用 `hex::encode`，输出保持同一小写十六进制格式。

### 24.3 SQLite prepared-statement cache：A/B 后拒绝

| 变体 | mixed-1m wall（两轮） | finalize | profile 中 `sqlite3_prepare` |
|---|---:|---:|---:|
| 无 prepared cache | 11.2–11.4s | 1.38–1.42s | ~7.9% |
| prepared cache | 11.8–11.9s | 1.48–1.54s | ~0.3% |

cache 把 `sqlite3_prepare` 的 CPU 占比从 7.9% 降到 0.3%，但 wall 变差
~0.5s、finalize 变差 ~0.1s。已完整回退；`writer.rs` 中没有
`prepare_cached`/`execute_cached` 残留。这是一个“CPU 局部下降但端到端
变差”的复杂度，不保留。

### 24.4 actor 覆盖缺口：69–77% fact 被丢弃

修复前（`/tmp/mtl-slo-20261117-final`，capacity 4096）：

| case | received | applied | dropped_overload | 丢弃率 |
|---|---:|---:|---:|---:|
| process-1m | 499,976 | 113,356 | 386,620 | 77.3% |
| mixed-1m | 200,249 | 62,466 | 137,783 | 68.8% |

根因有两处，都在 WAM kernel：

1. `WamEngine::trim_facts` 用 `Vec::drain(0..1)`，每收一个 fact 就要搬移
   最多 20,000 个 fact（默认 `max_facts`）；worker 吞吐低于 producer，
   capacity 4096 的 inbox 很快填满。
2. `evict_one_claim` 只把第一个 claim 标记为 `evicted`，从不从
   `BTreeMap` 删除；`max_claims` 实际不是内存边界，唯一 claim 越多，
   worker 越慢。旧测试只检查 `evicted_claims` 计数，没有检查 map 大小。

修复：

- `facts` 改为 `VecDeque`，`drain(..remove)` 变成摊还 O(1)；新增测试
  `retained_facts_keep_the_newest_and_preserve_order`。
- `evict_one_claim` 真正 `remove` 字典序最小的 claim；新增测试
  `max_claims_is_a_real_bound_not_a_tombstone` 断言 assessments 数量
  受 policy 约束、计数与 `scope_reduced/truncated` 仍可见。确定性字典序
  是为了 replay 稳定，live LRU 留作后续改进。
- 语义变化：被驱逐 claim 不再作为 `evicted=true` 的评估行输出，而是从
  assessments 中移除；聚合 `evicted_claims` 与
  `coverage.truncated/scope_reduced` 仍然可见。因此前端逐条 “evicted”
  chip 不会覆盖这些 claim，验收必须看 coverage 聚合。
- actor 默认 capacity 4096 → 16384（`MTL_RUNTIME_ACTOR_CAPACITY`），
  4096 在 final 树上仍会丢 0–801 个 fact。

A/B（mixed-1m，capacity 4096/8192/16384，各两轮）：

| capacity | applied / dropped | wall | finalize | peak RSS |
|---|---:|---:|---:|---:|
| 4096（VecDeque + claim bound） | 200,249 / 0–801 | 8.56–8.71s | 1.19–1.26s | 445–448MB |
| 8192 | 200,249 / 0 | 7.61–7.81s | 1.05–1.10s | 472–477MB |
| 16384 | 200,249 / 0 | 7.63–7.79s | 1.13s | 450MB |

修复前后（SLO harness，最终树 capacity 16384）：

| case | 指标 | 修复前 | 修复后 |
|---|---|---:|---:|
| process-1m | applied / dropped | 113,356 / 386,620 | **499,976 / 0** |
| process-1m | wall | 23.68s | **13.64s** |
| process-1m | finalize | 1511ms | **902ms** |
| mixed-1m | applied / dropped | 62,466 / 137,783 | **200,249 / 0** |
| mixed-1m | wall | 11.44s | **8.67s** |
| mixed-1m | finalize | 1379ms | **1225ms** |

这是**事实入 actor 的覆盖率修复**，不是 G3 检测率或 G4 归因准确率提升；
`scope_reduced` 仍为 true。

### 24.5 actor 修复后的 SLO（有界 dedupe 之前，`/tmp/mtl-slo-20261117-actor-final`）

| case | wall | route ev/s | route p50/p95/p99 µs | trigger p50/p95 ms | finalize ms | peak RSS MB | evictions |
|---|---:|---:|---|---:|---:|---:|---:|
| process-10k | 0.13s | 350,450 | 2/6/17 | 0.07/1.11 | 53.0 | 40.0 | 0 |
| process-100k | 0.79s | 283,968 | 2/6/29 | 0.07/10.9 | 293.8 | 127.8 | 0 |
| process-1m | 13.64s | 89,717 | 3/9/121 | 38.3/66.0 | 902.5 | 416.5 | 300,000 |
| mixed-10k | 0.14s | 326,534 | 2/5/10 | 0.08/2.18 | 55.3 | 47.6 | 0 |
| mixed-100k | 0.88s | 274,041 | 3/7/12 | 0.09/16.5 | 208.3 | 149.5 | 0 |
| mixed-1m | 8.67s | 242,363 | 3/8/13 | 34.7/50.4 | 1225.3 | 454.7 | 231,250 |
| bounded-mixed-10k | 0.13s | 305,960 | 2/6/11 | 0.09/0.29 | 39.9 | 37.0 | 6,541 |

- 10 并发 mixed-10k：median 169.7ms、min 159.7ms、max 199.2ms、
  fairness 1.247×、max RSS 49.6MB。
- HTTP loaded p99：`/api/status` 1.72ms、`/api/runs` 0.338ms、
  `/api/runs/live/sessions` 0.434ms（目标 20ms）。
- 该树门禁：`./scripts/verify.sh` → all gates passed，2020 passed /
  0 failed / 3 ignored（log `/tmp/verify-actor-final.log`）。

### 24.5.1 有界 dedupe 后最终 SLO（`/tmp/mtl-slo-20261117-bounded`）

| case | wall | route ev/s | route p50/p95/p99 µs | trigger p50/p95 ms | finalize ms | peak RSS MB | evictions |
|---|---:|---:|---|---:|---:|---:|---:|
| process-10k | 0.11s | 392,154 | 2/5/16 | 0.07/1.5 | 33.7 | 38.8 | 0 |
| process-100k | 0.78s | 288,058 | 2/7/32 | 0.07/13.0 | 274.0 | 131.6 | 0 |
| process-1m | 12.33s | 99,254 | 3/8/95 | 31.4/55.6 | 786.5 | **292.4** | 300,000 |
| mixed-10k | 0.15s | 332,142 | 2/5/9 | 0.08/2.6 | 57.3 | 49.7 | 0 |
| mixed-100k | 0.82s | 312,806 | 2/6/11 | 0.09/15.2 | 188.9 | 147.9 | 0 |
| mixed-1m | 7.98s | 262,308 | 3/7/13 | 40.2/65.8 | 1133.4 | 410.4 | 281,250 |
| bounded-mixed-10k | 0.14s | 346,411 | 2/5/10 | 0.09/0.3 | 39.0 | 37.0 | 6,541 |

- process-1m / mixed-1m actor：499,976 / 499,976 与 200,249 / 200,249，
  `dropped_overload=0`。
- 10 并发 mixed-10k：median 161.6ms、min 149.9ms、max 175.7ms、
  fairness 1.172×、max RSS 49.6MB。
- HTTP loaded p99：`/api/status` 1.17ms、`/api/runs` 0.25ms、
  `/api/runs/live/sessions` 0.86ms。
- 最终树门禁：`./scripts/verify.sh` → all gates passed，2026 passed /
  0 failed / 3 ignored（log `/tmp/verify-bounded-dedupe.log`）。

### 24.6 有界 dedupe：10M 缩放

有界 dedupe 之前的 mixed 缩放（1M 取自 actor-final SLO，2M/4M/10M 为同
release bench 直接运行；合成事件，非 G3/G4）：

| events | wall | route ev/s | peak RSS | after-route RSS | finalize | applied facts |
|---|---:|---:|---:|---:|---:|---:|
| 1M | 8.67s | 242,363 | 455MB | — | 1.23s | 200,249 |
| 2M | 17.38s | 231,751 | 697MB | — | 1.93s | 400,483 |
| 4M | 36.50s | 223,919 | 1,174MB | — | 3.94s | 800,951 |
| 10M | 95.04s | 210,891 | 3,028MB | 2,478MB | 9.69s | 2,002,355 |

fact/event 比约 0.2，RSS 随 applied facts 近似线性（~1.2–1.5KB/fact）。
`WamCersKernel::seen_facts` 为每个 fact 保存 `(claim_key, fact_id)` 两个
字符串，runtime 的 `wam_ingested_facts` 再保存一份 fact id；
`wam_persisted_assessments` 随 trigger 次数增长。24h 运行下三者都会无界增长。

修复（`collector/src/responsibility/types/bounded.rs` 的 `RecentSet`）：

- kernel `seen_facts` → 65,536 个最近 `(claim_key, fact_id)`；
- runtime `wam_ingested_facts` → 65,536 个最近 fact id；
- runtime `wam_persisted_assessments` → 262,144 个最近
  `(claim_key, revision)`；表本身是 `INSERT OR IGNORE`，忘记旧键只多一次
  幂等写。
- kernel 先检查 `order < watermark.capture_order`，再写入 dedupe 窗口。
  窗口外的旧 fact 仍会以 `BeforeWatermark` 被拒绝，不会二次应用；新增测试
  `dedupe_window_is_bounded_and_old_ids_are_rejected_by_watermark`。

复现（直接 bench；产物 `/tmp/scaling-mixed-10m*`）：

```bash
cd collector
cargo test --release --test responsibility_bench --no-run
MTL_BENCH_EVENTS=10000000 MTL_BENCH_WORKLOAD=mixed \
MTL_BENCH_MODE=scaling-mixed-10m MTL_BENCH_DEBOUNCE_MS=2000 \
MTL_BENCH_TRIGGER_EVERY=50 \
build/release/deps/responsibility_bench-<hash> responsibility_m0_bench --nocapture
```

10M mixed A/B（同负载、同 release bench）：

| 指标 | 无界 | 有界 |
|---|---:|---:|
| peak RSS | 3,028MB | **2,366MB** |
| after-route RSS | 2,478MB | **1,988MB** |
| wall | 95.04s | **82.96s** |
| finalize | 9.69s | **7.71s** |
| route ev/s | 210,891 | **235,415** |
| actor applied / dropped | 2,002,355 / 0 | **2,002,355 / 0** |
| db_bytes | 842.6MB | 842.9MB |

RSS 下降 662MB（-21.9%）；DB 文件大小几乎不变（842.6MB → 842.9MB），
说明收益来自内存集合而不是少写。wall/finalize 也下降，但这是单次运行，
不能把全部差值归因于 dedupe。10M 仍有 2.37GB peak；DB 文件为 842MB
（磁盘），bench 的 action buffer、WAM 输出和分配器保留仍是内存大头；
RSS<300MB 依旧 NOT_RUN。

### 24.7 仍未达标 / 未验证（不掩盖）

- **peak RSS <300MB 未整体达标**：有界 dedupe 后 process-1m 单次 292.4MB，
  但 mixed-1m 仍为 410.4MB；默认 glibc 与 24h 未测。
- **1M wall 必须与 evictions 一起读**：mixed-1m 逐出 281,250、process-1m
  逐出 300,000，`scope_reduced=true`；这不是全量检测能力。
- **actor 0 drop 只是入队覆盖**：10M mixed 已实测
  2,002,355/2,002,355、0 drop，但 10M process 与 24h 仍未测；有界 dedupe
  只把 10M peak 从 3.03GB 降到 2.37GB，仍远高于 300MB。
- **G1 冻结 RC 矩阵、G3 检测率/FPR/校准、G4 归因评测、共享 worker 正向
  绑定、H2/gRPC/stdio 的 S2、10M process/24h、HTTP/3、G5/G6、UI 逐出
  可见性**仍未运行。
- 每个 case 的 finalize 只有单次实测，不是 p99。

## 25. 2026-11-17：10M 超线性根因（每事件全量克隆身份表）

§24 之后 1M 已进入 5–13s，但 2M/5M/10M process 分别要 41.3s / 407.8s /
1616.5s：2M→5M 是 9.9×（2.5 倍事件），5M→10M 是 4.0×（2 倍事件），
明显超线性。本轮用 profile 定位到唯一根因并修复。合成事件，不是
G3/G4 检测效能。

### 25.1 先排除“卡死/IO”

- 10M 运行期间进程一直活着，DB 持续增长（1.14GB → 1.87GB），不是死锁。
- `major page faults = 0`（2M/5M 用 `/usr/bin/time -v` 复测），排除 swap
  与页回收抖动；`nproc=32`。
- 但 `route_event` 的 `total_ns` 是 1500.1s，而 route 线程 CPU 只有
  1–2 分钟、p50 仅 4µs / p95 10µs / p99 3.7ms。**耗时不在 route 计算的
  分布尾部**，而是分布在一亿次调用的均值上：每事件
  `4µs + ~1.8ns × 进程数`（100k 进程时 161µs）。
- 另一条独立证据：2M 时 user 69.2s + sys 11.5s / wall 50.4s ≈ 1.6 核；
  5M 时 466s + 42s / wall 407.8s ≈ 1.25 核。单线程 CPU 是饱和的。

### 25.2 根因：`detect_delegations` 每事件物化全量身份表

`perf record --children`（2M process，`/tmp/perf-2m-hi.data`）：

| 符号 | inclusive | self |
|---|---:|---:|
| `Cloned<Values<ProcessId, _>>` | **14.64%** | 0.53% |
| `__memmove_avx_unaligned_erms` | 14.53% | 14.50% |
| `_int_malloc` + `malloc` + `_int_free` + `cfree` | ~49% | — |
| `String::clone` | 5.24% | 0.56% |

`Cloned<Values<ProcessId, _>>` 只可能来自
`IdentityResolver::provisional_identities()`：

```rust
pub fn provisional_identities(&self) -> Vec<ProvisionalIdentity> {
    self.provisional_map.values().cloned().collect()   // 全量克隆
}
```

`ResponsibilityRuntime::detect_delegations` 在**每个事件**上调用它，再重建
`HashMap<u32, String>`（`pid → agent`），只为回答“这个 EXEC 的 ppid 属于
哪个 agent”。10M 事件 × 100k 进程 ≈ 10¹² 次字符串克隆，正好是 1616.5s。
`runtime.rs` 里另有两处 `.provisional_identities().first()`（
`trigger_inner` 的 fallback subject 与 `run_metrics`），是 per-trigger 的
同型问题（10M 时 805 次）。

### 25.3 修复

- `DelegationTracker::drain_delegations` 改为回调
  `impl FnMut(u32) -> Option<String>`：只查询 tracker 里真正 pending 的
  child pid，不再接收整张 `pid → agent` 表。
- runtime 改为
  `signal_graph.snapshot()` → `latest_process_id(pid)` →
  `resolver.agent_for_process(process_id)` 按需解析；`SignalSnapshot` 的
  `processes` 已是 `BTreeMap`，`latest_process_id` 用
  `range(..).next_back()` 取该 pid 的最新 incarnation，O(log n)，且 PID
  复用不再靠哈希迭代顺序。
- 新增 `IdentityResolver::any_provisional_agent()` /
  `has_provisional_identities()`，两处 `.first()` 不再克隆整张表。
- 测试：新增 `drain_queries_only_pending_child_pids`（断言只查询 pending
  pid）、`latest_process_id_picks_newest_incarnation_of_that_pid_only`、
  `bare_pid_resolves_to_newest_incarnation_and_full_ids_pass_through`；
  更新 `drain_does_not_reeemit_a_consumed_pair` 与
  `drains_pending_delegations` 到新签名。

### 25.4 缩放实测（同机、release bench、process 负载、`trigger_every=50`）

命令（产物 `/tmp/delegation-fix-*`、`/tmp/scaling-process-10m-postfix-plain*`）：

```bash
cd collector && cargo test --release --test responsibility_bench --no-run
MTL_BENCH_EVENTS=<N> MTL_BENCH_WORKLOAD=process \
MTL_BENCH_MODE=scaling-process-10m-postfix MTL_BENCH_DEBOUNCE_MS=2000 \
MTL_BENCH_TRIGGER_EVERY=50 \
build/release/deps/responsibility_bench-<hash> responsibility_m0_bench --nocapture
```

| events | wall 修复前 | wall 修复后 | 加速 | route ev/s 前→后 | peak RSS 前→后 | dropped_before_writer 前→后 |
|---|---:|---:|---:|---|---|---:|
| 2M | 41.3s | **12.6/13.8s** | 3.0–3.3× | 53,400 → 193k–212k | 387 → 325MB | 22,542 → 419k–450k |
| 5M | 407.8s | **33.2s** | 12.3× | 13,040 → 191,560 | 612 → 472MB | 22,023 → 1,097,148 |
| 10M | 1616.5s | **68.6s** | **23.6×** | 6,666 → 184,181 | 1,227 → 678MB | 18,793 → 2,853,457 |

- 修复前每档都是单次实测（n=1），修复后 2M 为两轮、5M/10M 各一轮。
- 缩放形状已从超线性变成近似线性：修复后 1M→2M = 2.28×、
  2M→5M = 2.55×（2.5 倍事件）、5M→10M = 2.07×（2 倍事件）。
- **代价是丢弃陡增**：route 从 6.7k ev/s 提升到 184k ev/s 后，writer 跟
  不上，10M 有 2,853,457 / 约 500 万条 action 记录在
  route→writer 通道被丢弃。harness 以
  `persistence: {"dropped_before_writer": 2853457}` 明示
  DEGRADED，不是静默丢失；DB 只有 958MB（修复前 2047MB），正因为写得少。

### 25.5 新的唯一瓶颈：writer 每行成本

零丢包对照（2M，`channel_capacity=300000`，`batch_size=1000`）：wall
18.7–19.2s、drops 30k–43k，即 writer 处理约 1.005M 行 / 18.7s ≈
**54k 行/s（18.6µs/行）**；从保留的 DB 里直接读 `actions` 计数是
975,251 行（2M 事件约 1 条 action/2 事件），不是 2M 行。

纯 SQLite 下限（同一 DB 副本上再插 100k 行，WAL、`synchronous=NORMAL`、
每 1000 行一个事务、语句复用）：

| 变体 | 行/s | µs/行 |
|---|---:|---:|
| baseline（随机 UUID 文本主键 + 3 个二级索引） | 95,472 | 10.5 |
| 去掉 `idx_actions_process` | 117,036 | 8.5 |
| 去掉 `idx_actions_ts` | 114,217 | 8.8 |
| 去掉全部 3 个二级索引 | 133,192 | 7.5 |
| 顺序主键（`a000…` 递增） | 228,668 | 4.4 |
| UUIDv7 形态（同毫秒内随机尾） | 140,807 | 7.1 |
| `cache_size=64MB` | 103,573 | 9.7 |

结论：`actions.action_id` 是**随机 UUID 文本主键**，每行落在 B-tree 的
随机叶子，单这一项约 6µs（2.4×）；三个二级索引再占约 3µs（30%）；
page cache 加大只值 8%。这不是 Rust 序列化问题（`serde_json`/`format!`
合计不到 2% 样本）。

两个配置级候选都实测过、都**未采纳**：

| 候选 | 饱和路径 | mixed-1M（§24.3 的原判定负载） | 结论 |
|---|---|---|---|
| `PRAGMA cache_size=-65536` | 2M 11.65/11.92s、drops 367k–381k（对照 12.64/13.78s、419k–450k） | 未测 | 只值 ~10%，不足以改变结论，回退 |
| `prepare_cached`（actions/process 两条 INSERT） | 2M 零丢包下 1.005M 行/18.7s = 54k 行/s；固定 capacity 下 drops 330k–357k（对照 419k–450k） | **7.97/8.10s** vs 对照 **7.57/7.87s**（−4%） | 按 §24.3 “端到端不能变差”回退，`writer.rs` 无残留 |

### 25.6 结论与未做

- 超线性已消除：10M process 从 1616.5s 降到 68.6s（23.6×），
  且 wall 随事件数近似线性。
- 本条留到 §26 处理：route 184k ev/s vs writer 40–54k 行/s，10M 丢 57%
  的 action 记录。§26 把索引收敛成一条并把 ID 改成时间有序后，10M 的通道
  丢弃只剩 identity 记录（297/1,340，两次运行），wall 54.6–61.0s；
  §26.7 又修掉驱逐边界上每批 1 条的确定性 action 丢失，
  5,000,000/5,000,000 行全部落盘。
- 候选（均未实施，按仓库规则需要先写 ADR）：action_id 改时间有序
  （实测 1.8× writer 吞吐）、去掉只有全局时间戳语义的 `idx_actions_ts`
  （+16%）、减少写入量（保留/采样策略）、或在 route 侧做有界背压
  （`route_event` 是同步函数，在 tokio 上下文里不能 `blocking_send`，
  需要改调用模型）。
- 同一类（per-event O(n)）但**未修**的最坏情况：
  `SignalSnapshot::has_agent_ancestry` 在 `parent_map` 缺少当前进程时，
  用 `parent_map.values().any(|v| v.pid == current.pid)` 线性扫描
  （`signal_snapshot.rs`）。当前 100k 进程负载里父条目齐全、route 仍
  184k ev/s，说明本轮没有触发；但父 EXEC 落在 BPF 探针启动窗口内时，
  该进程的每条 action 都会 O(n) 扫描。修复需要一个 parent 反向索引，
  不在本轮范围。
- NOT_RUN：10M 的零丢包变体、24h、G1 冻结 RC 矩阵、G3 检测率/FPR、
  G4 归因评测、默认 glibc 全矩阵、HTTP/3。

## 26. 2026-11-17：写入局部性（单索引 + 时间有序 ID）

§25 把超线性消掉后，writer 成为唯一瓶颈：10M process 丢 2,853,457 条
action 记录（57%）。本轮先审计“到底谁在读 `actions`”，再决定改哪一层。
决策记录见 `docs/adr/0029-write-locality-single-index-and-ordered-ids.md`。

### 26.1 审计：三个索引没有一个服务那条唯一查询

全仓只有一处读 `actions`（`reader.rs::get_actions`）。

```
WHERE run_id = ?1 ORDER BY timestamp_ns ASC
```

在 100 万行实测库上的执行计划：

```
SEARCH actions USING INDEX idx_actions_run (run_id=?)
USE TEMP B-TREE FOR ORDER BY
```

即：索引只做了过滤，排序每次都要把整个 run 排一遍；`idx_actions_ts` 完全
没被使用；`idx_actions_process` 在 Rust/前端/脚本里**没有任何消费者**
（`process_start_time_ns` 只出现在 SELECT 列表，从不出现在谓词里）。
三者在写入侧各自是一棵 B-tree。

### 26.2 决策与实现

- schema v8：`DROP idx_actions_run / idx_actions_ts / idx_actions_process`，
  `CREATE idx_actions_run_ts(run_id, timestamp_ns)`。一个索引同时给过滤和
  顺序，活跃 run 的插入落在索引尾部。
- 新生成的 ID 改 UUIDv7（`Uuid::now_v7()`）：仍是 UUID 文本、仍是
  `INSERT OR IGNORE` 幂等，只是从“无序随机”变成“毫秒有序 + 随机后缀”。
  `from()` / `ClaimId::from_key()` 的确定性语义不变。
- 迁移是纯 DDL，可重建旧索引回退；旧行保留 v4 id（id 是不透明字符串）。

### 26.3 每行成本（同 DB 副本再插 100k 行，两轮均值）

| 变体 | µs/行 | 行/s |
|---|---:|---:|
| 修复前（3 索引 + 随机 v4 主键） | 9.88 | 101k |
| 单索引 + v4 主键 | 8.10 | 124k |
| **单索引 + UUIDv7 主键** | **4.25** | **235k** |
| 单索引 + 纯递增主键 | 4.48 | 223k |
| 去掉 `action_id` 唯一索引（INTEGER 主键） | 1.18 | 847k |

`action_id` 唯一索引是随机主键的代价；去掉它虽然能到 847k 行/s，但会放弃
replay 幂等，属于语义退让，不采纳。

### 26.4 端到端实测

| 负载 | 修复前 | 单索引 + UUIDv7 | 驱逐修复后（2026-11-18） |
|---|---|---|---:|
| process-2M | 12.64 / 13.78s；drops 450,172 / 418,750 | 11.74 / 11.86s；drops 0 / 408 | **10.47 / 10.99s**；drops 720–890（全为 identity） |
| process-10M | 68.65s；drops 2,853,457 | 61.00s；drops 297 | **54.63s**；drops 1,340（全为 identity） |
| mixed-1M | 7.57 / 7.87s | **7.15 / 7.07s** | 未重跑 |

- 行数硬证据（保留 DB 后直接 `COUNT(*)`）：2M 为
  `actions_produced=1,000,000 / actions=1,000,000`，10M 为
  `5,000,000 / 5,000,000`，delta 均为 0。修复前 2M 恒为 999,936
  （见 §26.7），500k 为 249,996。
- 10M 的 1,340 条 `dropped_before_writer` 全部是 `identity_mapping` /
  `provisional_identity`，不是 action。`attribution_actor.metrics` 为
  `received 5,000,000 / applied 4,999,412 / dropped_overload 588 /
  lag 588 / max_queue_depth 16,384`；这是事实流入 actor 的覆盖，不是
  action 行丢失。
- 10M 的 DB 从 958MB 增到 **1.90GB**：不是变慢，而是**真的写进去了**；
  peak RSS 678 → 902MB 也是同一原因（在途记录更多）。route 约
  235k ev/s。
- wall 是单次运行样本：同一台机器上 v8 两次为 11.74–11.86s（2M）和
  61.0s（10M），本轮为 10.47–10.99s 和 54.63s。没有证据表明差异来自
  驱逐修复本身（它只多写 64/384 行），按运行间方差记录，不据此宣称
  提速。
- 读路径同时变快：读取一个 975,251 行的 run 从 1726ms 降到 1361ms
  （−21%），页数 106,510 → 99,519（−6.6%）。
- `scope_reduced=true` 仍然成立：10M 在内存中驱逐了 4,800,000 条
  buffer action（384 个批次）。持久化完整性不等于内存中仍保留全量，
  两者不能混为一谈。

### 26.5 测试

- `types::ids::new_ids_are_time_ordered_uuid_v7`：断言 v7 版本号与跨毫秒
  字典序；`claim_ids_without_a_key_are_also_ordered`。
- `schema::write_locality_tests::actions_keeps_only_the_run_timestamp_index`：
  断言 v8 之后 `actions` 的索引恰好是 `{idx_actions_run_ts,
  sqlite_autoindex_actions_1}`。
- `reader::action_order_tests::get_actions_returns_one_run_in_timestamp_order`：
  另一个 run 的时间交错行不得混入，顺序按 timestamp 而非插入顺序。
- `runtime::tests::tiny_buffer_caps_evict_with_witnesses_and_keep_the_appended_item`：
  容量驱逐后，触发驱逐的 item 必须仍在 `persist_new_*` 的切片内（§26.7）。

### 26.6 仍未做

- 10M 的 wall 现在由 route 决定；下一轮若要继续压，应看 route 的
  `serde_json` 索引热点与 `trigger_inner` 的 per-trigger
  `provisional_identities()`（§25.3 提到的第三处）。
- 24h、G1 冻结矩阵、G3/G4 仍未运行。
- DB 体量本身（10M → 1.9GB）没有保留策略；这是产品决策，需要单独 ADR。

### 26.7 驱逐边界上的确定性 action 丢失（2026-11-18）

§26.4 的行数核对暴露出一个与通道无关的缺口：2M 保留 DB 连续三轮
`dropped_before_writer = 816 / 0 / 201`，但 `actions` 行数恒为
**999,936**。缺失的 64 条索引精确为 `200,000 + k·12,500`
（k=0..63），即每 12,500 条 action 固定缺 1 条。

机制是确定的：

1. `BufferCaps::actions = 200,000`，`enforce_cap` 每次越过上限就从头部
   批量驱逐 `cap/16 = 12,500` 条。
2. `push_action` 先把新项追加到尾部（200,001），再驱逐 12,500 条，
   `len` 变为 187,501；新项落在 index 187,500。
3. 旧实现用 `new_items_start(before, len) = min(before, len)`，得到
   187,501；切片 `[187,501..]` 为空，**触发驱逐的那条 action 被排除在
   `persist_new_*` 之外**。后续事件只持久化自己的尾部后缀，不会补写，
   于是每个驱逐批次永久丢 1 条。
4. 这条路径从未到达 writer，所以 `dropped_before_writer` 和
   `write_failures` 都看不见它；只有直接对保留 DB 做 `COUNT(*)` 才能
   发现。

修复是在 dispatch 前后读取 `BufferEvictions`，按
`new_items_start(before, len, evicted) = (before - evicted).min(len)`
计算真正的新增后缀起点；`intents` / `actions` / `evidence` 三者统一。
驱逐仍然发生（`scope_reduced=true` 照旧），但边界项不再被漏写。

测试 `runtime::tests::tiny_buffer_caps_evict_with_witnesses_and_keep_the_appended_item`
在旧实现下断言 `after_len - start == 1` 失败（实际为 0），修复后通过。
原测试曾把“post-eviction appended suffix is empty”写成预期，等于把数据
丢失固化成了契约；本次一并纠正。

复测（保留 DB、直接计数）：2M `1,000,000 / 1,000,000`、10M
`5,000,000 / 5,000,000`，delta 均为 0。此前 2M 恒缺 64、500k 缺 4 的现象
消失。

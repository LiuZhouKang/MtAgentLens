# 生产部署与运维（单机参考）

本文件是**部署模板与运维边界说明**，不是“已在所有生产环境验证”的声明。真实内核版本、Agent 运行时、权限与故障注入仍需在目标环境实测。

## 1. 单二进制部署（推荐先用 systemd）

```bash
# 构建（见 README / Makefile）；产物：collector/build/release/mtagentlens
sudo useradd --system --home /var/lib/mtagentlens mtl
sudo install -d -o mtl -g mtl /var/lib/mtagentlens /var/log/mtagentlens /etc/mtagentlens
sudo install -m 0755 collector/build/release/mtagentlens /opt/mtagentlens/bin/mtagentlens
sudo install -m 0644 deploy/mtagentlens.service /etc/systemd/system/mtagentlens.service
sudo install -m 0600 deploy/mtagentlens.env.example /etc/mtagentlens/mtagentlens.env
sudo systemctl daemon-reload
sudo systemctl enable --now mtagentlens
```

- 默认只绑 `127.0.0.1:7395`。跨机访问必须设置 `MTAGENTLENS_AUTH_TOKEN`，并且建议在前置反向代理做 TLS、来源限制与访问日志；collector 本身**不提供多用户鉴权或 TLS 终端**。
- 非回环绑定但缺 token 时，collector 会 fail-closed 拒绝启动（ADR-0023）。
- `CAP_BPF`/`CAP_PERFMON`/`CAP_SYS_ADMIN` 的实际需求取决于内核与采集模式；先用 `make check` / `mtagentlens doctor` 在目标机验证，不要把 Dockerfile 的 `--privileged` 当成生产安全配置。

## 2. 健康与自观测

| 端点 | 含义 |
|---|---|
| `/health` | 采集管线与阶段健康；不包含明文 |
| `/ready` | 读模型是否已有 snapshot；冷启动可能 503 warming + Retry-After |
| `/metrics` | Prometheus 文本；固定 label 白名单，无 run/session id；需 Bearer（非回环模式） |

建议告警：`mtl_projection_warming=1` 持续、`mtl_bpf_dropped_total` 增长、`mtl_http_rejections_total{reason="too_many_connections"}`、`mtl_line_errors_total` 增长、磁盘剩余空间、artifact 增长率。

## 3. 数据、保留与备份

- 事实源：`-o` 指定的 events JSONL（append-only）。投影快照是派生缓存，删除安全。
- 运行产物默认不轮转；`--log-rotate`/`--max-log-size` 可开启轮转，但**当前实时投影只跟当前文件**，轮转前的历史事件不再进入实时窗口。需要长期保留时请把 artifact 归档到独立目录，并在采集端启用轮转前先评估窗口语义。
- 运行数据库（record 模式）与 artifact 都是本地产物，包含可能的敏感明文；目录权限建议 `0700`，磁盘加密与保留周期由部署方决定。
- 不要直接暴露 `/api/runs/**`、数据库或导出目录到公网。

### 3.1 运行索引与保留（dry-run，只读）

- `GET /api/runs` 默认返回 newest-first 裸数组（TUI/前端兼容）；带 `limit/cursor/query` 时返回带
  `diagnostics{total,returned,truncated,cache_age_ms,errors}` 的对象。索引按 runs root 缓存
  （`MTL_RUNS_INDEX_TTL_MS`，默认 3000 ms），扫描上限 1000 个 run，畸形 summary 计入 `errors` 而不拖垮索引。
- `GET /api/retention` 是**只读 dry-run**：读取 `MTL_RETENTION_MAX_RUNS` / `MTL_RETENTION_MAX_AGE_DAYS` /
  `MTL_RETENTION_MAX_BYTES`（空或 0 = 关闭；非法值进 `policy.errors` 且视为关闭），返回候选 run 与 reasons
  （`older_than_max_age_days` / `exceeds_max_run_count` / `exceeds_max_total_bytes`），并硬编码
  `deletion_performed=false`。**collector 永不自动删除文件，也没有删除 API。**
- 清理是运维的显式动作，必须人工复核 + 备份。建议流程（示例，不是自动删除器）：

```bash
# 1) 读取 dry-run 候选（配置 token 时加 -H 'Authorization: Bearer …'）
curl -s http://127.0.0.1:7395/api/retention   | jq -r '.candidates[] | [.run_id, .path, (.reasons|join(","))] | @tsv'   > /tmp/mtl-retention-candidates.tsv
# 2) 人工复核该文件；确认没有活跃 run、候选原因符合预期
# 3) 备份 + 移入隔离目录（先 mv，不直接 rm；确认备份可恢复后再删除隔离目录）
backup_dir=/var/backups/mtagentlens/$(date +%Y%m%dT%H%M%S)
mkdir -p "$backup_dir" /var/tmp/mtl-retention-quarantine
while IFS=$'\t' read -r run_id path; do
  tar -C "$(dirname "$path")" -czf "$backup_dir/$run_id.tar.gz" "$run_id" \
    && mv "$path" "/var/tmp/mtl-retention-quarantine/$run_id"
done < /tmp/mtl-retention-candidates.tsv
# 4) 观察一个保留周期后再删除隔离目录；删除前核对 backup_dir 中每个 tar.gz 可解包
```

- 空 `env/runs`、无 summary 的目录：索引直接跳过；目录读失败返回 500 而不是空列表（避免把故障当"没有 run"）。
- `size_bytes` 来自有界目录 walk（每 run ≤10k entries、不跟随 symlink），超大目录为下界；清理前用 `du -sb` 复核实际占用。
- 非回环绑定必须设置 `MTAGENTLENS_AUTH_TOKEN`（ADR-0023），`/api/retention` 与其他 `/api/**` 一样需要 Bearer。

## 4. OTLP / 外部系统

- 导入：`MTL_OTLP_IMPORT=1` 时 `POST /v1/traces` 仅接受回环 peer，16 MiB 上限；导入数据标 `derivation=import`。
- 导出：`MTL_OTLP_EXPORT=<path>` 在预热后单次写入 payload + manifest；默认关闭，不重试 partial_success。
- 不声明与 Langfuse/Phoenix/OpenInference 的实时兼容；它们需要外部服务与网络，属于未验证集成。

## 5. 升级与回滚

1. 停止 collector，保留 artifact 与 DB 的只读备份。
2. 替换二进制/Frontend 静态导出（collector 内嵌前端，需重新构建二进制或设置 `MTAGENTLENS_FRONTEND_DIST` 指向导出目录）。
3. 启动后用 `/ready`、`/api/runs` 与 `/api/sessions` 验证；查看 `/metrics` 的 warming/drop/line-error。
4. 数据库 schema 迁移是事务性的；未知/未来版本会被拒绝写入。回滚前确认旧二进制能读取当前 schema（不能则恢复备份）。

## 6. 当前边界（不掩盖）

- 真实 eBPF attach 需要目标内核权限；本仓库的 CI/开发机可能无该权限，`NOT_RUN` 不等于已验证。
- HTTP/3/QUIC、TLS 1.3 keylog、rustls/Go TLS 抓取未覆盖。
- 投影 materialization 仍为整窗物化（debounce），不是逐事件增量 fold；SQLite 持久化 checkpoint 尚未实现。
- 旧 `/api/observability` 仍在 parity 窗口内保留。
